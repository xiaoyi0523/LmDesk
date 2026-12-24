// R01/R02：DAG IR 校验/调度与外部草稿预授权剥除（纯函数）。
// 从 schedule.js 拆出（单文件规范），schedule.js 转出口保持 API 不变；
// 语义与 Rust schedule_dag.rs 一致，两边键表/谓词必须同步修改。
import { t as $t } from '../locales/index.js'

// ---------- DAG IR（R01：编辑器与执行器同一模型）----------
// 持久化形状：spec.steps 是节点（id 不可变、target_asset_id/target_type
// 是节点自己的实际目标、approval=true 是执行前安全屏障、join_policy
// all=全部入边满足才跑 / any=任一入边满足即跑），spec.edges 是边
// [{id, from, to, condition: success|failure|always}]。spec 含 edges
// 数组即 DAG 模式，执行器按就绪节点调度、不按 steps 数组顺序；
// 无 edges 的存量任务仍走线性/parallel_group 旧语义。steps[].condition
// 仅作单入边时的展示兼容，DAG 模式以 edges 为准。
export const EDGE_CONDITIONS = ['success', 'failure', 'always']
const EDGE_CONDITION_ALIAS = { '': 'success', success: 'success',
  on_success: 'success', succeeded: 'success', failure: 'failure',
  on_failure: 'failure', failed: 'failure', always: 'always' }
export const normalizeEdgeCondition = (v) =>
  EDGE_CONDITION_ALIAS[String(v ?? '').trim().toLowerCase()] || null
export function normalizeEdges(rawEdges) {
  if (!Array.isArray(rawEdges)) return undefined
  const used = new Set()
  return rawEdges.map((e) => {
    const from = String(e?.from ?? ''), to = String(e?.to ?? '')
    const condition = normalizeEdgeCondition(e?.condition) || String(e?.condition ?? '')
    let id = String(e?.id || `e:${from}->${to}:${condition}`)
    if (used.has(id)) { let n = 2; while (used.has(`${id}#${n}`)) n++; id = `${id}#${n}` }
    used.add(id)
    return { ...(e && typeof e === 'object' ? e : {}), id, from, to, condition }
  })
}
/** 校验 DAG IR：返回 {ok, errors, order}（order 为拓扑序，仅供展示；
 *  真实执行顺序由边谓词与节点结果决定）。不支持的边条件、环、重复
 *  节点 id、悬空边一律报错，保存前必须通过，不无提示丢弃。 */
export function validateDagIr(nodes = [], edges = []) {
  const errors = []
  const ids = new Set()
  for (const n of nodes || []) {
    const id = String(n?.id ?? '')
    if (!id) errors.push($t('存在缺少 id 的节点'))
    else if (ids.has(id)) errors.push($t('节点 id 重复：{0}', [id]))
    ids.add(id)
    const join = n?.join_policy || n?.join || 'all'
    if (!['all', 'any'].includes(join))
      errors.push($t('节点 {0} 汇合策略不支持：{1}（只支持 all/any）', [id, join]))
  }
  const edgeIds = new Set()
  const indeg = new Map([...ids].map(id => [id, 0]))
  const adj = new Map([...ids].map(id => [id, []]))
  for (const e of normalizeEdges(edges) || []) {
    if (edgeIds.has(e.id)) errors.push($t('边 id 重复：{0}', [e.id]))
    edgeIds.add(e.id)
    if (!ids.has(e.from) || !ids.has(e.to)) {
      errors.push($t('边 {0} 引用不存在的节点：{1} → {2}', [e.id, e.from, e.to]))
      continue
    }
    if (e.from === e.to) {
      errors.push($t('节点 {0} 不能指向自己', [e.from])); continue
    }
    if (!EDGE_CONDITIONS.includes(e.condition)) {
      errors.push($t('边 {0} 条件不可表达：{1}（只支持 success/failure/always），已拒绝保存而非丢弃该边',
        [e.id, e.condition || $t('（空）')]))
      continue
    }
    adj.get(e.from).push(e.to)
    indeg.set(e.to, indeg.get(e.to) + 1)
  }
  const order = []
  const queue = [...ids].filter(id => indeg.get(id) === 0)
  while (queue.length) {
    const id = queue.shift()
    order.push(id)
    for (const to of adj.get(id) || []) {
      indeg.set(to, indeg.get(to) - 1)
      if (indeg.get(to) === 0) queue.push(to)
    }
  }
  if (!errors.length && order.length < ids.size)
    errors.push($t('编排存在环，无法确定执行顺序'))
  return { ok: !errors.length, errors, order }
}
/** 与 Rust 执行器 dag_ready 同语义的纯调度步：outcomes 为
 *  {nodeId: success|failure|skipped}（缺省未终结），返回本轮
 *  {ready, skipped} 节点 id。全部前驱终结后才判定汇合。 */
export function dagScheduleStep(nodes = [], edges = [], outcomes = {}) {
  const incoming = new Map((nodes || []).map(n => [String(n.id), []]))
  for (const e of normalizeEdges(edges) || [])
    if (incoming.has(e.to)) incoming.get(e.to).push(e)
  const ready = [], skipped = []
  for (const n of nodes || []) {
    const id = String(n.id)
    if (outcomes[id]) continue
    const ins = incoming.get(id) || []
    if (!ins.length) { ready.push(id); continue }
    if (!ins.every(e => outcomes[e.from])) continue
    const satisfied = ins.map(e => e.condition === 'always'
      || (e.condition === 'success' && outcomes[e.from] === 'success')
      || (e.condition === 'failure' && outcomes[e.from] === 'failure'))
    const joinAny = (n.join_policy || n.join) === 'any'
    if (joinAny ? satisfied.some(Boolean) : satisfied.every(Boolean))
      ready.push(id)
    else skipped.push(id)
  }
  return { ready, skipped }
}
/** 任务（编辑器或 wire 形状）DAG 校验；无 edges 的线性任务恒通过。 */
export function validateScheduleDag(task = {}) {
  const spec = task?.payload?.spec || {}
  if (!Array.isArray(spec.edges)) return { ok: true, errors: [], order: [] }
  return validateDagIr(spec.steps || [], spec.edges)
}

// ---------- 外部草稿预授权剥除（R02）----------
// 与 Rust 执行器 strip_authorization_fields 同一份键表：外部草稿
// （场景/AI/DAG）递归清除所有授权字段，含 spec/payload 顶层、
// loop 内层、rollback 对象、subtask 参数。授权只能由用户审查后
// 在编辑器里重新勾选，不能由外部 JSON 携带。
export const AUTHORIZATION_KEYS = ['preauthorized', 'pre_authorized',
  'skip_approval', 'approval_bypass', 'bypass_approval',
  'authorized', 'auto_execute', 'autoExecute']
export function stripAuthorizationFields(value) {
  if (Array.isArray(value)) {
    for (const item of value) stripAuthorizationFields(item)
  } else if (value && typeof value === 'object') {
    for (const key of Object.keys(value)) {
      if (AUTHORIZATION_KEYS.includes(key)) { delete value[key]; continue }
      // subtask 参数的文本形态（k=v 每行一条）同样剥除授权行
      if (key === 'params' && typeof value[key] === 'string') {
        value[key] = value[key].split('\n').filter(line =>
          !AUTHORIZATION_KEYS.includes(line.split('=')[0].trim())).join('\n')
        continue
      }
      stripAuthorizationFields(value[key])
    }
  }
  return value
}
export const isExternalDraft = (task = {}) =>
  task?.payload?.spec?.external_draft === true
/** 用户在编辑器审查并确认启用后调用：清除外部草稿标记。此后用户
 *  自己勾选的预授权才生效；toWire 本身永不自动清除标记，防止
 *  列表页批量启用绕过审查。 */
export function confirmExternalDraft(task = {}) {
  if (task?.payload?.spec) delete task.payload.spec.external_draft
  return task
}

