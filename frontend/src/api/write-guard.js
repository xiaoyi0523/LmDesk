// 写入口统一守卫（SAFE01/03/04 + TASK01）：所有经 tauri.js / roadmap-c.js
// 的写操作先过 evaluateWrite（生产默认只读、临时授权到期回收、
// confirm_write 模式需确认），再登记任务中心并写操作审计。
// 审计/任务落盘失败（连接库未解锁等）不阻断业务本身，只吞掉记录错误。
import { t as $t } from '../locales/index.js'
import { assetEnvOf, evaluateWrite, createGrant, targetLabel,
  defaultProtectionPolicy } from '../components/safety/safety.js'
import { createTask, registerTask, nextRun, catchupRuns, shouldStart } from '../components/task-center/task-center.js'
import { auditAppend, taskUpsert, scheduleList } from './safety-tasks.js'

const POLICY_KEY = 'lmdesk-safety-policy'
const GRANTS_KEY = 'lmdesk-safety-grants'
const TICK_KEY = 'lmdesk-schedule-last-run'

function lsGet(key, fallback) {
  try { return JSON.parse(localStorage.getItem(key) || 'null') ?? fallback }
  catch { return fallback }
}
function lsSet(key, value) {
  try { localStorage.setItem(key, JSON.stringify(value)) } catch { /* 预览环境忽略 */ }
}

export function loadPolicy() {
  return { ...defaultProtectionPolicy(), ...lsGet(POLICY_KEY, {}) }
}
export function savePolicy(policy) { lsSet(POLICY_KEY, policy); return policy }
export function grantFor(assetId) {
  if (!assetId) return null
  return lsGet(GRANTS_KEY, {})[assetId] || null
}
export function saveGrant(grant) {
  const all = lsGet(GRANTS_KEY, {})
  all[grant.assetId] = grant
  lsSet(GRANTS_KEY, all)
  return grant
}
/** 顶栏 SafetyBadge「临时授权写入」：问分钟数 -> 落授权 + 审计。取消返回 null。 */
export async function requestGrant(asset) {
  const policy = loadPolicy()
  const input = prompt(
    $t('为生产连接「{0}」临时授权写入（最长 {1} 分钟），请输入分钟数', [asset?.name || '', policy.grantMaxMinutes]),
    String(Math.min(10, policy.grantMaxMinutes || 10)))
  if (input === null) return null
  const grant = createGrant(asset.id, Number(input), policy)
  saveGrant(grant)
  auditAppend({ project: '', asset_id: String(asset.id || ''), asset_name: asset?.name || '',
    env: assetEnvOf(asset), target: targetLabel(asset), entrypoint: 'sql',
    action: '临时授权写入', result: 'completed', task_id: '',
    detail: $t('授权 {0} 分钟，到期自动回收', [Number(input)]) }).catch(() => {})
  return grant
}

const swallow = (p) => Promise.resolve(p).catch(() => null)

/**
 * 包裹一次写操作。meta: {asset, entrypoint, action, title, detail, kind}
 * - blocked_readonly / blocked_grant_expired：记审计（cancelled）后抛错，不执行
 * - needs_confirm：confirm 取消即无写入（SAFE03）
 * - 执行前后 taskUpsert running -> completed/failed，auditAppend 对应结果
 * opts.skipGuard 供内部已确认过的调用显式绕过（调用方需自担审计）。
 */
export async function guardedWrite(meta, fn, opts = {}) {
  const asset = meta.asset || {}
  const env = assetEnvOf(asset)
  const target = meta.target || targetLabel(asset, meta.database)
  const auditBase = { project: meta.project || '', asset_id: String(asset.id || ''),
    asset_name: asset.name || '', env, target, entrypoint: meta.entrypoint || 'sql',
    action: meta.action || meta.title || '', detail: String(meta.detail || '').slice(0, 500) }
  if (!opts.skipGuard) {
    const decision = evaluateWrite({ env, explicitReadonly: !!opts.explicitReadonly,
      policy: loadPolicy(), grant: grantFor(asset.id), assetId: asset.id })
    if (decision === 'blocked_readonly' || decision === 'blocked_grant_expired') {
      const msg = decision === 'blocked_grant_expired'
        ? $t('生产连接「{0}」的临时写入授权已到期，写入已拦截。请在顶栏重新临时授权后重试', [asset.name || target])
        : $t('生产连接「{0}」处于默认只读保护，写入已拦截。请在顶栏点「临时授权写入」后再重试', [asset.name || target])
      await swallow(auditAppend({ ...auditBase, result: 'cancelled', task_id: '', detail: msg }))
      throw new Error(msg)
    }
    if (decision === 'needs_confirm') {
      const ok = (opts.confirmFn || ((m) => confirm(m)))(
        $t('生产环境写入确认：{0}\n目标：{1}\n\n确定执行吗？', [meta.title || meta.action || '', target]))
      if (!ok) {
        await swallow(auditAppend({ ...auditBase, result: 'cancelled', task_id: '' }))
        throw new Error($t('已取消生产环境写入'))
      }
    }
  }
  const task = registerTask(createTask({ kind: meta.kind || meta.entrypoint || 'write',
    title: meta.title || meta.action || '', source: meta.entrypoint || '',
    project: meta.project || '', assetId: String(asset.id || ''), target,
    supportsCancel: false, supportsRetry: false, isWrite: true }))
  task.status = 'running'; task.startedAt = Date.now()
  await swallow(taskUpsert(task))
  try {
    const result = await fn()
    task.status = 'completed'; task.progress = 1; task.finishedAt = Date.now()
    await swallow(taskUpsert(task))
    await swallow(auditAppend({ ...auditBase, result: 'completed', task_id: task.id }))
    return result
  } catch (e) {
    task.status = 'failed'; task.error = String(e?.message || e); task.finishedAt = Date.now()
    await swallow(taskUpsert(task))
    await swallow(auditAppend({ ...auditBase, result: 'failed', task_id: task.id,
      detail: `${auditBase.detail} ${task.error}`.trim().slice(0, 500) }))
    throw e
  }
}

// ---------- TASK04 定时调度 tick（进程内，应用退出后不执行） ----------
// 到期判定用 task-center.nextRun 同口径的本地实现，避免循环 import 面板逻辑；
// lastRun 存 localStorage。到期动作：登记任务 + 审计 + toast 提醒 +
// 派发 lmdesk:schedule-due 事件（payload 原样带出，供上层绑定具体动作）。
// 未绑定业务动作的定时只提醒，不假装执行了备份/巡检等具体任务。

const runningSchedules = new Set()
export async function scheduleTick(nowSec = Math.floor(Date.now() / 1000), deps = {}) {
  const list = deps.list || scheduleList
  const schedules = (await swallow(list())) || []
  const lastRun = lsGet(TICK_KEY, {})
  const fired = []
  for (const s of schedules) {
    if (!s.enabled) continue
    const norm = { ...s, intervalMinutes: s.interval_minutes, tzOffsetMinutes: s.tz_offset_minutes }
    const since = lastRun[s.id] ?? nowSec // 首次见到只记基线，不补跑历史
    if (lastRun[s.id] === undefined) { lastRun[s.id] = nowSec; continue }
    const due = catchupRuns(norm, since, nowSec)
    if (!due) continue
    if (!shouldStart(s, runningSchedules.has(s.id) ? 1 : 0)) continue
    runningSchedules.add(s.id)
    try {
      for (let i = 0; i < due; i++) {
        const task = registerTask(createTask({ kind: 'schedule',
          title: s.name || $t('定时任务'), source: 'schedule', target: s.name || '',
          supportsCancel: false, isWrite: false }))
        task.status = 'completed'; task.progress = 1
        task.startedAt = Date.now(); task.finishedAt = Date.now()
        task.detail = $t('定时到期触发（进程内调度）')
        await swallow(taskUpsert(task))
        await swallow(auditAppend({ project: '', asset_id: '', asset_name: '', env: '',
          target: s.name || '', entrypoint: 'schedule', action: '定时触发',
          result: 'completed', task_id: task.id, detail: task.detail }))
        fired.push(s)
        if (typeof dispatchEvent === 'function') {
          dispatchEvent(new CustomEvent('lmdesk:schedule-due', { detail: s }))
          dispatchEvent(new CustomEvent('lmdesk:toast',
            { detail: $t('定时任务「{0}」已到期', [s.name || '']) }))
        }
      }
      // 推进基线到 now，避免同一到期点重复触发；nextRun 供面板显示下次时间
      lastRun[s.id] = nowSec
      void nextRun(norm, nowSec)
    } finally { runningSchedules.delete(s.id) }
  }
  lsSet(TICK_KEY, lastRun)
  return fired
}

let tickTimer = null
export function startScheduleTicker(intervalMs = 30000) {
  if (tickTimer) return tickTimer
  const run = () => { scheduleTick().catch(() => {}) }
  run()
  tickTimer = setInterval(run, intervalMs)
  return tickTimer
}
export function stopScheduleTicker() {
  if (tickTimer) clearInterval(tickTimer)
  tickTimer = null
}
