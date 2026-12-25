// 自动化中心 API：桌面优先走后端 automation_* 命令（lm-core 并行实现中），
// invoke 失败 / 浏览器预览时回退本地镜像与纯函数计算，桌面真数据优先。
// 本地注册表与 components/schedule/schedule-meta.js 的 ACTION_TYPES 对齐
// （31 个现行动作为 + remind/script/backup/check 4 个旧版兼容动作 = 35），
// automation.test.mjs 会逐项核对中文名/分类/参数名，不在此另编动作。
import { t as $t } from '../locales/index.js'
import { invoke, inTauriEnv } from './invoke.js'
import { normalizeAlertRule as normalizeSharedRule, canonicalMetric,
  evaluateRuleSamples } from './alert-engine.js'

export const AUTOMATION_COMMANDS = {
  registry: 'automation_registry',
  validateDag: 'automation_validate_dag',
  preview: 'automation_preview',
  runCenter: 'automation_run_center',
  workerPlan: 'automation_worker_plan',
  backupVerify: 'automation_backup_verify',
  alertEval: 'automation_alert_eval',
  agentDraft: 'automation_agent_draft',
  modelDraft: 'automation_model_draft',
  teamExport: 'automation_team_export',
  learning: 'automation_learning',
}

// 目标类型口径：local 本机 / ssh 远程主机 / docker 容器 /
// database 数据库连接 / redis Redis 连接 / any 不绑定目标
export const TARGET_TYPES = ['local', 'ssh', 'docker', 'database', 'redis', 'any']

// effect: read 只读 / write 写入 / mixed 视参数 / control 流程控制
// supported: true 现行可用 / 'legacy' 旧版兼容（仅存量任务，新建禁用）
const A = (id, label, group, targets, effect, params, extra = {}) =>
  ({ id, label, group, targets, effect, params,
     danger: false, supported: true, preview: true, ...extra })

export const LOCAL_ACTION_REGISTRY = [
  A('local_command', '本地命令', '命令', ['local'], 'mixed', ['command', 'workdir', 'env']),
  A('ssh_command', 'SSH 远程命令', '命令', ['ssh'], 'mixed', ['command', 'workdir', 'env', 'sudo']),
  A('docker_command', 'Docker 容器命令', '命令', ['docker'], 'mixed', ['container', 'command', 'workdir', 'env']),
  A('terminal_script', '交互式终端脚本', '命令', ['local', 'ssh'], 'mixed', ['script', 'stop_on_error']),
  A('sql', '执行 SQL', '数据库', ['database'], 'mixed', ['sql', 'preauthorized'], { danger: true }),
  A('backup_db', '备份库/表', '数据库', ['database'], 'write',
    ['schema', 'tables', 'dir', 'keep', 'include_structure', 'include_data']),
  A('sync', '数据同步', '数据库', ['database'], 'write', ['items']),
  A('cleanup_data', '清理旧数据', '数据库', ['database'], 'write',
    ['table', 'where', 'batch_size', 'max_rows', 'allow_all'], { danger: true }),
  A('slow_query', '慢查询采集', '数据库', ['database'], 'read', ['limit']),
  A('transfer', '文件上传/下载', '文件', ['ssh', 'local'], 'write',
    ['direction', 'local_path', 'remote_path']),
  A('compress', '压缩文件', '文件', ['local', 'ssh'], 'write', ['path', 'dest', 'format']),
  A('decompress', '解压文件', '文件', ['local', 'ssh'], 'write', ['path', 'dest']),
  A('cleanup_files', '清理日志/缓存', '文件', ['local', 'ssh'], 'write',
    ['path', 'keep_days', 'max_delete', 'pattern'], { danger: true }),
  A('disk_analysis', '磁盘分析', '文件', ['local', 'ssh'], 'read', ['path', 'threshold_percent']),
  A('disk_cleanup_safe', '安全磁盘清理', '文件', ['local'], 'write',
    ['path', 'preauthorized', 'max_bytes', 'max_items', 'min_age_days'], { danger: true }),
  A('health', '健康检查', '运维', ['local', 'ssh'], 'read',
    ['threshold_cpu', 'threshold_memory', 'threshold_disk']),
  A('restart_service', '服务重启', '运维', ['local', 'ssh', 'docker'], 'write',
    ['service', 'sudo', 'command'], { danger: true }),
  A('cert_check', '证书检查', '运维', ['any'], 'read', ['host', 'port', 'warn_days']),
  A('patrol', '一键巡检', '运维', ['any'], 'read', ['allow_offline']),
  A('redis_bigkeys', 'Redis 大 key 分析', '运维', ['redis'], 'read',
    ['threshold_kb', 'pattern', 'fail_if_big']),
  A('port_probe', '端口探活', '网络', ['any'], 'read', ['host', 'port', 'protocol', 'timeout_secs']),
  A('url', '执行 URL', '网络', ['any'], 'mixed',
    ['method', 'url', 'headers', 'query', 'body', 'bearer_token', 'basic_user',
     'basic_password', 'expect_status', 'contains', 'json_path', 'equals',
     'allow_private', 'timeout_secs', 'max_redirects']),
  A('dns', '域名解析检查', '网络', ['any'], 'read',
    ['host', 'record_type', 'expect_contains', 'fail_on_change']),
  A('notify', '推送通知', '通知', ['any'], 'write',
    ['title', 'text', 'level', 'channels', 'webhook_url', 'email_host', 'email_to',
     'system_sound', 'system_target']),
  A('report', '日报/周报', '通知', ['any'], 'mixed', ['title', 'path']),
  A('approval', '等待审批', '组合', ['any'], 'control', ['message']),
  A('condition', '条件分支', '组合', ['any'], 'control', ['expression']),
  A('loop', '循环执行', '组合', ['any'], 'mixed',
    ['items', 'count', 'inner_action', 'inner_command']),
  A('subtask', '调用子任务', '组合', ['any'], 'mixed', ['task_id', 'params']),
  A('js_script', 'JavaScript 脚本', '脚本', ['local'], 'mixed', ['code', 'node_path']),
  A('python', 'Python 脚本', '脚本', ['local'], 'mixed', ['code', 'python_path']),
  // 旧版兼容动作（任务中心旧表单 payload.action）：存量可执行，新建请用现行动作为
  A('remind', '提醒', '通知', ['any'], 'write', ['body'],
    { supported: 'legacy', preview: false, replacedBy: 'notify',
      unsupportedReason: '旧版兼容动作，新建请用「推送通知」' }),
  A('script', '本机脚本', '脚本', ['local'], 'mixed', ['body'],
    { supported: 'legacy', preview: false, replacedBy: 'local_command',
      unsupportedReason: '旧版兼容动作，新建请用「本地命令」' }),
  A('backup', '备份连接库', '数据库', ['database'], 'write', ['dir'],
    { supported: 'legacy', preview: false, replacedBy: 'backup_db',
      unsupportedReason: '旧版兼容动作，新建请用「备份库/表」' }),
  A('check', '巡检', '运维', ['database', 'ssh'], 'read', ['thresholds'],
    { supported: 'legacy', preview: false, replacedBy: 'patrol',
      unsupportedReason: '旧版兼容动作，新建请用「一键巡检」' }),
]
export const actionById = (id) => LOCAL_ACTION_REGISTRY.find(a => a.id === id) || null

/** 动作对目标类型是否兼容（any 动作兼容全部；目标 any 只接受 any 动作） */
export function actionSupportsTarget(action, targetType) {
  if (!action || !targetType) return false
  if (action.targets.includes('any')) return true
  return action.targets.includes(targetType)
}

/** 后端优先、本地回退的统一调用；返回 {source:'backend'|'local', data} */
export async function callAutomation(command, args, localFn) {
  if (inTauriEnv()) {
    try {
      const data = await invoke(command, args)
      if (data != null) return { source: 'backend', data }
    } catch { /* 命令未就绪/失败：回退本地，不伪装后端结果 */ }
  }
  return { source: 'local', data: localFn() }
}

// ---------- 动作注册表 ----------
function normalizeRegistry(data) {
  const list = Array.isArray(data) ? data : (data?.actions || data?.items || [])
  if (!list.length) return null
  return list.map(raw => {
    const local = actionById(raw.id || raw.action || raw.v)
    return { ...(local || {}), ...raw,
      id: raw.id || raw.action || raw.v,
      label: raw.label || raw.name || local?.label || raw.id,
      group: raw.group || raw.category || local?.group || '组合',
      targets: raw.targets || raw.target_types || local?.targets || ['any'],
      effect: raw.effect || (raw.readonly ? 'read' : local?.effect) || 'mixed',
      danger: raw.danger ?? local?.danger ?? false,
      supported: raw.supported ?? local?.supported ?? true,
      params: raw.params || raw.parameters || local?.params || [] }
  })
}
export async function automationRegistry() {
  const r = await callAutomation(AUTOMATION_COMMANDS.registry, {},
    () => LOCAL_ACTION_REGISTRY)
  const actions = normalizeRegistry(r.data) || LOCAL_ACTION_REGISTRY
  return { source: actions === LOCAL_ACTION_REGISTRY ? 'local' : r.source, actions }
}

// ---------- DAG 校验（节点/边、分支并行汇合、子任务/超时/审批/回滚） ----------
export function validateDagLocal(dag = {}) {
  const nodes = Array.isArray(dag.nodes) ? dag.nodes : []
  const edges = Array.isArray(dag.edges) ? dag.edges : []
  const errors = [], warnings = []
  const ids = new Set()
  for (const n of nodes) {
    if (!n.id) errors.push('存在缺少 id 的节点')
    else if (ids.has(n.id)) errors.push($t("节点 id 重复：{0}", [n.id]))
    ids.add(n.id)
    const action = actionById(n.action)
    if (!action) errors.push($t("节点 {0} 动作未知：{1}", [n.id, n.action || '（空）']))
    else if (action.supported !== true)
      errors.push($t("节点 {0} 使用不支持新建的动作：{1}", [n.id, action.label]))
    if (n.target_type && action && !actionSupportsTarget(action, n.target_type))
      errors.push($t("节点 {0} 目标类型 {1} 与动作 {2} 不兼容", [n.id, n.target_type, action.label]))
    if (n.timeout_secs != null && !(Number(n.timeout_secs) >= 0))
      errors.push($t("节点 {0} 超时须为非负秒数（0 为默认）", [n.id]))
    if (n.action === 'subtask' && !n.config?.task_id && !n.subtask_id)
      errors.push($t("节点 {0} 子任务缺少 task_id", [n.id]))
    if (n.rollback && !ids.has(n.rollback) && !nodes.some(x => x.id === n.rollback))
      errors.push($t("节点 {0} 回滚节点不存在：{1}", [n.id, n.rollback]))
    if (n.approval && n.parallel_group)
      errors.push($t("节点 {0} 审批不能放在并行组内（须作汇合屏障）", [n.id]))
    if (action?.danger && !n.approval)
      warnings.push($t("节点 {0} 为危险动作，建议前置审批", [n.id]))
  }
  const indeg = new Map([...ids].map(id => [id, 0]))
  const adj = new Map([...ids].map(id => [id, []]))
  for (const e of edges) {
    if (!ids.has(e.from) || !ids.has(e.to)) {
      errors.push($t("边引用不存在的节点：{0} → {1}", [e.from, e.to])); continue
    }
    if (e.from === e.to) { errors.push($t("节点 {0} 不能指向自己", [e.from])); continue }
    adj.get(e.from).push(e.to)
    indeg.set(e.to, indeg.get(e.to) + 1)
  }
  // Kahn 拓扑：顺带给出可并行的分层（同层无依赖）
  const layers = [], queue = [...ids].filter(id => indeg.get(id) === 0)
  const seen = new Set()
  while (queue.length) {
    layers.push([...queue])
    const next = []
    for (const id of queue) {
      seen.add(id)
      for (const to of adj.get(id)) {
        indeg.set(to, indeg.get(to) - 1)
        if (indeg.get(to) === 0) next.push(to)
      }
    }
    queue.length = 0; queue.push(...next)
  }
  if (seen.size < ids.size) errors.push('编排存在环，无法确定执行顺序')
  if (nodes.length && !edges.length && nodes.length > 1)
    warnings.push('多个节点但没有边，将按并行无依赖处理')
  return { ok: !errors.length, errors, warnings, layers,
    order: layers.flat(), nodeCount: nodes.length, edgeCount: edges.length }
}
export const automationValidateDag = (dag) =>
  callAutomation(AUTOMATION_COMMANDS.validateDag, { dag }, () => validateDagLocal(dag))

// ---------- 影响预览 ----------
export function previewLocal(spec = {}) {
  const nodes = Array.isArray(spec.nodes) ? spec.nodes
    : (spec.steps || []).map((s, i) => ({ id: s.id || `s${i + 1}`, action: s.action,
        target_type: s.target_type, config: s.config }))
  const rows = nodes.map(n => {
    const action = actionById(n.action)
    return { id: n.id, action: n.action, label: action?.label || n.action,
      effect: action?.effect || 'mixed', danger: !!action?.danger,
      supported: action?.supported ?? false,
      targetOk: n.target_type ? actionSupportsTarget(action, n.target_type) : null,
      note: !action ? '未知动作' : action.supported !== true
        ? action.unsupportedReason : action.danger ? '危险动作，执行前需审批/预授权' : '' }
  })
  return { rows, writes: rows.filter(r => r.effect === 'write' || r.effect === 'mixed').length,
    dangers: rows.filter(r => r.danger).length,
    unsupported: rows.filter(r => r.supported !== true).length,
    validation: validateDagLocal({ nodes, edges: spec.edges || [] }) }
}
export const automationPreview = (spec) =>
  callAutomation(AUTOMATION_COMMANDS.preview, { spec }, () => previewLocal(spec))

// ---------- 运行中心（本地由真实任务清单派生，不编造运行记录） ----------
export function runCenterLocal(tasks = [], nowSec = Math.floor(Date.now() / 1000)) {
  const list = Array.isArray(tasks) ? tasks : []
  const byLast = [...list].filter(t => t.last_run_at)
    .sort((a, b) => b.last_run_at - a.last_run_at)
  const byNext = [...list].filter(t => t.enabled && t.next_run_at)
    .sort((a, b) => a.next_run_at - b.next_run_at)
  // R11 本地回退没有运行级采样：按稳定 target_id 列目标，
  // 状态 unsampled，不按 label 合并、不显示成功
  const targetProgress = []
  for (const t of list) {
    for (const tg of t.payload?.spec?.targets || []) {
      const targetId = tg.asset_id || tg.target_id || tg.id
        || (tg.type === 'local' ? 'local'
          : tg.host || tg.container
            ? `${tg.type || ''}:${tg.host || ''}:${tg.port || 0}:${tg.container || ''}`
            : '')
      targetProgress.push({ run_id: '', schedule_id: t.id,
        target_id: targetId, target_label: tg.label || tg.host || tg.type || '',
        step_id: '', action: '', status: 'unsampled', sampled: false })
    }
  }
  const pick = (t) => ({ id: t.id, name: t.name, status: t.last_status || '',
    last_run_at: t.last_run_at || 0, next_run_at: t.next_run_at || 0, enabled: !!t.enabled })
  return {
    recent: byLast.slice(0, 8).map(pick),
    upcoming: byNext.slice(0, 8).map(pick),
    missed: byNext.filter(t => t.next_run_at < nowSec).map(pick),
    queue: list.filter(t => ['queued', 'running'].includes(t.last_status)).map(pick),
    awaitingApproval: list.filter(t => t.last_status === 'awaiting_approval').map(pick),
    needsReconcile: list.filter(t => ['unknown', 'cancelled', 'partial']
      .includes(t.last_status)).map(pick),
    failed: list.filter(t => ['failed', 'partial', 'timeout']
      .includes(t.last_status)).map(pick),
    targetProgress,
    targetSummary: [],
    unsampledRuns: targetProgress.length,
    counts: { total: list.length, enabled: list.filter(t => t.enabled).length },
  }
}
export async function automationRunCenter(tasks = []) {
  const r = await callAutomation(AUTOMATION_COMMANDS.runCenter, { limit: 20, offset: 0 },
    () => runCenterLocal(tasks))
  // 后端形状未知时只认带 recent/upcoming 的对象，否则用本地派生
  if (r.source === 'backend' && !(r.data?.recent || r.data?.upcoming))
    return { source: 'local', data: runCenterLocal(tasks) }
  return r
}

// ---------- 后台 Worker 计划（只展示计划与说明，不承诺睡眠可跑） ----------
export function workerPlanLocal(platform = '') {
  const plans = [
    { platform: 'macos', name: 'macOS LaunchAgent', mechanism: 'LaunchAgent',
      location: '~/Library/LaunchAgents/com.lmdesk.worker.plist',
      installed: 'unknown', install_verified: false, cold_start_verified: false,
      note: '浏览器预览读不到本机安装状态；登录后由 launchd 拉起，机器睡眠/关机不执行' },
    { platform: 'windows', name: 'Windows Task Scheduler', mechanism: 'Task Scheduler',
      location: '任务计划程序库 \\LmDesk\\Worker',
      installed: 'unknown', install_verified: false, cold_start_verified: false,
      note: '浏览器预览读不到本机安装状态；睡眠期间不保证执行' },
    { platform: 'linux', name: 'Linux systemd user service', mechanism: 'systemd --user',
      location: '~/.config/systemd/user/lmdesk-worker.service',
      installed: 'unknown', install_verified: false, cold_start_verified: false,
      note: '浏览器预览读不到本机安装状态；未启用 linger 时注销即停，睡眠不执行' },
  ]
  return { plans: platform ? plans.filter(p => p.platform === platform) : plans,
    modes: [
      { mode: 'tray_keepalive', label: '托盘保活（已解锁应用关窗常驻）',
        implementation: '进程内调度，关窗隐藏到托盘继续跑；退出应用即停',
        available: true, requires_unlocked_store: true,
        note: '已解锁应用关窗留托盘可跑；退出整个应用即停，库锁定后调度等待解锁' },
      { mode: 'standalone_worker', label: '独立 Worker（系统调度冷启动）',
        implementation: '独立 lm-worker 二进制由系统单元拉起（daemon 常驻保活或 oneshot 冷启动），桌面应用关闭后仍跑已授权任务',
        available: false, requires_unlocked_store: true,
        install_verified: false, cold_start_verified: false,
        unattended_ready: false,
        note: '浏览器预览读不到本机安装状态；在桌面应用无人值守 Worker 面板开启后真安装并验证心跳；需凭证动作暂不执行，不明文存主密码' },
    ],
    status: { worker_id: null, mode: null, pid: null, started_at: null,
      last_heartbeat_at: null, heartbeat_fresh: false,
      store_locked: null, store_lock: 'unknown',
      cold_start_verified: false, install_verified: false,
      master_password_stored: false, unattended_ready: false },
    current: '浏览器预览：读不到本机 Worker 安装状态，请在桌面应用查看',
    sleepNote: '不承诺睡眠/关机期间执行；错过计划在恢复后按错过策略补跑或跳过' }
}
export const automationWorkerPlan = (platform = '') =>
  callAutomation(AUTOMATION_COMMANDS.workerPlan, { platform },
    () => workerPlanLocal(platform))

// ---------- 备份校验/演练/保留/加密 ----------
export function backupVerifyLocal(input = {}) {
  // R08 本地回退读不到实际文件：如实 unknown，绝不按用户填写的
  // exists/size/checksum/drill_ok 判通过（填 not-a-hash 也不行）
  const keepCount = Number(input.keep_count ?? input.keep) || 0
  const keepDays = Number(input.keep_days) || 0
  const checks = [
    { key: 'exists', label: '备份清单与文件存在（按 backup ID 解析）',
      state: 'unknown', ok: false },
    { key: 'checksum', label: '流式校验长度与 sha256（后端证据）',
      state: 'unknown', ok: false },
    { key: 'encrypted', label: '备份加密状态（业务库备份为明文 SQL）',
      state: 'unknown', ok: false, warn: false },
    { key: 'retention', label: '保留策略已配置（keep_count/keep_days）',
      state: keepCount > 0 || keepDays > 0 ? 'ok' : 'failed',
      ok: keepCount > 0 || keepDays > 0 },
    { key: 'drill_isolation', label: '恢复演练目标与生产隔离（仅判定，未实际演练）',
      state: 'unknown', ok: false },
  ]
  return { checks, ok: false, status: 'unknown',
    backup_id: input.backup_id || '', dir: input.dir || '',
    manifest: null, evidence: [], keep_count: keepCount, keep_days: keepDays,
    drill_executed: false,
    passed: checks.filter(c => c.ok).length, total: checks.length,
    note: '本地回退无法读取备份文件，校验状态 unknown；请在桌面端按 backup ID 校验' }
}
export const automationBackupVerify = (input) =>
  callAutomation(AUTOMATION_COMMANDS.backupVerify, { input },
    () => backupVerifyLocal(input))

// ---------- 监控告警评估（统一引擎，阶段 1） ----------
// 与监控页/AlertPanel/自动化指标触发器共用 alert-engine 的一份
// 阈值与评估（字段以后端为准 conn/memory/duration_secs）；这里只做
// 旧形状迁移与后端命令调用，不再自带第二套状态机。
export function normalizeAlertRule(rule = {}) {
  return normalizeSharedRule(rule)
}
export function normalizeAlertSamples(samples = [], rule = {}) {
  const metric = normalizeSharedRule(rule).metric
  return (samples || []).filter(s => s && s.at != null).map(s => ({
    asset_id: s.asset_id || s.assetId || rule.asset_id || '*',
    metric: canonicalMetric(s.metric || metric),
    value: Number(s.value), at: Number(s.at),
  }))
}
export function alertEvalLocal(rule = {}, samples = []) {
  const r = evaluateRuleSamples(rule, samples)
  return { ...r, rule: { ...r.rule,
    recovery: rule.recovery || '低于阈值即恢复通知' } }
}
/** 后端 {events,firing} -> 前端展示形状，与本地镜像同口径。 */
export function normalizeAlertEvalResult(data, rule, samples) {
  if (!data || data.state) return data
  const local = alertEvalLocal(rule, samples)
  const events = Array.isArray(data.events) ? data.events : []
  const last = events[events.length - 1]
  return { ...local, events,
    state: data.firing ? 'firing'
      : last?.kind === 'recovered' ? 'recovered' : local.state,
    shouldNotify: !!data.firing && !local.silenced }
}
export async function automationAlertEval(rule, samples) {
  const canonical = normalizeAlertRule(rule)
  const wireSamples = normalizeAlertSamples(samples, canonical)
  const { name: _name, enabled: _enabled, ...wireRule } = canonical
  const r = await callAutomation(AUTOMATION_COMMANDS.alertEval,
    { rule: wireRule, samples: wireSamples },
    () => alertEvalLocal(canonical, wireSamples))
  return { ...r, data: normalizeAlertEvalResult(r.data, canonical, wireSamples) }
}

// ---------- 起草（R13 两条路分开：本地规则快速起草 vs 已配置模型起草） ----------
// 规则路是关键词解析不是语言模型；模型路只生成 schema 草稿，
// 后端能力校验+影响预览+危险审批，失败保留草稿。两者都不自动授权。
const DRAFT_RULES = [
  [/备份|backup/i, 'backup_db', '备份库/表'],
  [/证书|cert/i, 'cert_check', '证书检查'],
  [/磁盘|disk/i, 'disk_analysis', '磁盘分析'],
  [/清理|删除旧|cleanup/i, 'cleanup_files', '清理日志/缓存'],
  [/慢查询|slow/i, 'slow_query', '慢查询采集'],
  [/巡检|健康|patrol|health/i, 'patrol', '一键巡检'],
  [/通知|提醒|notify/i, 'notify', '推送通知'],
  [/重启|restart/i, 'restart_service', '服务重启'],
  [/sql|查询数据/i, 'sql', '执行 SQL'],
  [/同步|sync/i, 'sync', '数据同步'],
  [/端口|探活|port/i, 'port_probe', '端口探活'],
  [/报告|日报|周报|report/i, 'report', '日报/周报'],
]
export function agentDraftLocal(text = '', assets = []) {
  const input = String(text || '').trim()
  const nodes = []
  for (const [re, action, label] of DRAFT_RULES) {
    if (re.test(input) && !nodes.some(n => n.action === action))
      nodes.push({ id: `n${nodes.length + 1}`, action, name: label,
        target_type: actionById(action).targets[0], config: {},
        timeout_secs: 600, approval: !!actionById(action).danger })
  }
  if (!nodes.length)
    nodes.push({ id: 'n1', action: 'patrol', name: '一键巡检（未识别意图，待确认）',
      target_type: 'any', config: {}, timeout_secs: 600, approval: false })
  const edges = nodes.slice(1).map((n, i) => ({ from: nodes[i].id, to: n.id }))
  const schedule = /每晚|每天|每日|daily/i.test(input) ? '每天（时刻待确认）'
    : /每周|weekly/i.test(input) ? '每周（星期与时刻待确认）'
    : /每小时|hourly/i.test(input) ? '每小时' : '触发方式待确认'
  const hit = knownTargetsFromAssets(assets)
    .find(t => t.name && input.includes(t.name))
  if (hit) for (const n of nodes) n.target_asset_id = hit.asset_id
  return { draft: { name: input.slice(0, 40) || 'AI 草稿', schedule, nodes, edges,
      enabled: false, target_asset_id: hit?.asset_id || null,
      target_label: hit ? `${hit.name}(${hit.kind})` : '',
      missing: hit ? [] : ['目标连接（未匹配到具体连接，保存前请确认）'] },
    preview: previewLocal({ nodes, edges }),
    authorized: false, autoExecute: false, source: 'rules', mode: 'rules',
    note: '本地规则快速起草（关键词解析，非语言模型）：不自动授权、不直接执行，启用前须人工确认目标与危险动作' }
}
export function failureAdviceLocal(errorText = '') {
  const text = String(errorText || '')
  const advice = []
  if (/timeout|超时/i.test(text)) advice.push('先看目标负载与网络延迟，再决定是否调大超时；写入动作超时结果未知，勿直接重试')
  if (/permission|denied|权限|unauthorized|403/i.test(text)) advice.push('核对连接账号权限与预授权范围，不要靠扩大授权掩盖问题')
  if (/connection|refused|连接|offline|离线/i.test(text)) advice.push('先确认目标在线与端口可达，再按失败目标单独重试')
  if (/unknown|结果未知/i.test(text)) advice.push('结果未知须先核对目标实际状态，确认未生效后才可重试写入')
  if (!advice.length) advice.push('保留运行日志与证据链，按失败目标定位后再重试，不要整任务重跑')
  return { advice, autoFix: false, note: 'AI 只给修复建议，不擅自改服务器' }
}
/** 连接清单 -> 后端 KnownTarget（kind: ssh/docker/db/redis/ftp/local）。 */
export function knownTargetsFromAssets(assets = []) {
  const kindOf = (a) => {
    const raw = String(a?.raw?.kind || a?.kind || '').toLowerCase()
    if (['ssh', 'docker', 'redis', 'ftp'].includes(raw)) return raw
    if (raw) return 'db'
    const type = String(a?.type || '')
    if (type === 'SSH' || type === 'SFTP') return 'ssh'
    if (type === 'Docker') return 'docker'
    if (type === 'Redis') return 'redis'
    if (type === 'FTP') return 'ftp'
    if (type.includes('本地')) return 'local'
    return 'db'
  }
  return (assets || []).filter(a => a?.id != null && a?.name)
    .map(a => ({ asset_id: String(a.raw?.id ?? a.id),
      name: a.name, kind: kindOf(a) }))
}
/** 后端草稿形状 -> 前端期望 {draft:{name,schedule,nodes,edges}}。
 *  兼容旧扁平形状（original_text/action/cron/target_asset_id）。 */
export function normalizeAgentDraft(data, text = '') {
  if (data?.draft?.nodes) {
    return { ...data, draft: { ...data.draft, enabled: false,
      nodes: data.draft.nodes || [], edges: data.draft.edges || [] },
      authorized: false, autoExecute: false,
      source: data.source || data.mode || 'rules',
      mode: data.mode || data.source || 'rules',
      preserved: !!data.preserved, error: data.error || '' }
  }
  const flat = data || {}
  const action = flat.action || 'patrol'
  const nodes = flat.action ? [{ id: 'n1', action,
    name: actionById(action)?.label || action,
    target_type: actionById(action)?.targets?.[0] || 'any',
    target_asset_id: flat.target_asset_id || null,
    config: flat.config || {}, timeout_secs: 600,
    approval: !!actionById(action)?.danger }] : []
  return {
    draft: { name: String(text || flat.original_text || 'AI 草稿').slice(0, 40),
      schedule: flat.schedule_desc || flat.cron || '触发方式待确认',
      cron: flat.cron || null, nodes, edges: [], enabled: false,
      target_asset_id: flat.target_asset_id || null,
      target_label: flat.target_label || '',
      missing: flat.missing || [], ambiguities: flat.ambiguities || [] },
    preview: flat.preview || previewLocal({ nodes, edges: [] }),
    missing: flat.missing || [], ambiguities: flat.ambiguities || [],
    authorized: false, autoExecute: false,
    note: flat.note || 'AI 只生成草稿：不自行授权、不直接执行，确认后才保存为自动化任务',
  }
}
export async function automationAgentDraft(text, assets = []) {
  const knownTargets = knownTargetsFromAssets(assets)
  const r = await callAutomation(AUTOMATION_COMMANDS.agentDraft,
    { text, knownTargets }, () => agentDraftLocal(text, assets))
  return { ...r, data: normalizeAgentDraft(r.data, text) }
}
/** R13 模型起草：无后端/无模型时保留草稿骨架并明示失败，
 *  绝不拿规则解析冒充模型结果。 */
export function modelDraftUnavailableLocal(text = '', error = '') {
  return { draft: { name: String(text || '').slice(0, 40) || '模型草稿',
      schedule: '触发方式待确认', cron: null, nodes: [], edges: [],
      enabled: false, original_text: String(text || ''),
      missing: ['模型起草失败，草稿已保留：请修改描述重试或改用本地规则快速起草'],
      ambiguities: [] },
    preview: null, missing: ['模型起草失败，草稿已保留'], ambiguities: [],
    authorized: false, autoExecute: false, source: 'model', mode: 'model',
    preserved: true,
    error: error || '当前环境无法调用已配置模型（浏览器预览或后端未就绪）',
    note: '使用已配置模型起草失败，草稿已保留未启用；模型只生成 schema 草稿，后端校验与影响预览通过、人工确认后才保存' }
}
export async function automationModelDraft(text, assets = [], modelId = null) {
  const knownTargets = knownTargetsFromAssets(assets)
  const r = await callAutomation(AUTOMATION_COMMANDS.modelDraft,
    { text, knownTargets, modelId },
    () => modelDraftUnavailableLocal(text))
  return { ...r, data: normalizeAgentDraft(r.data, text) }
}

// ---------- 团队复用导出（SecretRef 占位、连接重映射、审计/归档） ----------
const SECRET_KEY = /(secret|password|passwd|token|api[_-]?key|private)/i
export function stripSecrets(value, path = '') {
  if (Array.isArray(value)) return value.map((v, i) => stripSecrets(v, `${path}[${i}]`))
  if (value && typeof value === 'object') {
    const out = {}
    for (const [k, v] of Object.entries(value)) {
      if (SECRET_KEY.test(k) && typeof v === 'string' && v)
        out[k] = { secretRef: `secret://${path ? path + '/' : ''}${k}` }
      else out[k] = stripSecrets(v, path ? `${path}/${k}` : k)
    }
    return out
  }
  return value
}
export function teamExportLocal(template = {}) {
  const clean = stripSecrets(JSON.parse(JSON.stringify(template || {})))
  const targets = clean.payload?.spec?.targets || clean.targets || []
  return {
    format: 'lmdesk-automation-template', version: Number(template.version) || 1,
    exportedAt: new Date().toISOString(), template: clean,
    variableGroups: clean.variableGroups || clean.payload?.spec?.variableGroups || [],
    connectionRemap: targets.map(t => ({ from: t.label || t.host || t.type || '',
      to: '', required: true, note: '导入方须重映射到自己的连接，不继承原授权' })),
    permissions: { importEnabled: false, inheritPreauthorized: false,
      note: '导入先落为停用草稿，审查写入与目标后重新授权再启用' },
    audit: [{ event: 'export', at: new Date().toISOString(),
      detail: '导出已剥离密钥明文，仅保留 SecretRef 占位' }],
    archive: { includeRunHistory: false, note: '执行结果归档与模板分开导出' },
  }
}
export const automationTeamExport = (template) =>
  callAutomation(AUTOMATION_COMMANDS.teamExport, { template },
    () => teamExportLocal(template))

// ---------- 动态学习（成功率/耗时趋势/失败模式/下次风险/优化建议） ----------
// 后端 automation_learning（无参）按真实运行历史学习；本地回退只能从任务
// 清单的最近一次状态派生简单结论（无历史样本），如实标注 source 与低置信，
// 不编造成功率/耗时趋势。建议 patch 结构 {field, value, desc}，只供采纳
// 时复制/带入编辑器确认，前端不擅自改任务。
const FAIL_STATUSES = ['failed', 'partial', 'timeout', 'unknown', 'cancelled']
export function learningLocal(tasks = [], nowSec = Math.floor(Date.now() / 1000)) {
  const list = Array.isArray(tasks) ? tasks : []
  const rows = list.map(t => {
    const status = t.last_status === 'success' ? 'completed' : (t.last_status || '')
    const ran = !!t.last_run_at || !!status
    const failed = FAIL_STATUSES.includes(status)
    const missed = !!t.enabled && !!t.next_run_at && t.next_run_at < nowSec
    const steps = t.payload?.spec?.steps || []
    const maxRetry = Math.max(0, ...steps.map(s => Number(s.retry_count) || 0))
    const maxTimeout = Math.max(0, ...steps.map(s => Number(s.timeout_secs) || 0))
    const basis = []
    if (ran) basis.push(failed ? '最近一次运行失败' : status === 'completed'
      ? '最近一次运行成功' : '最近一次运行状态非终态')
    else basis.push('尚无运行记录，样本不足')
    if (missed) basis.push('下一次计划已错过未处理')
    if (!t.enabled) basis.push('任务已停用')
    const risk = !ran ? { level: 'unknown', score: null }
      : failed && missed ? { level: 'high', score: 0.8 }
      : failed || missed ? { level: 'medium', score: 0.55 }
      : status === 'completed' ? { level: 'low', score: 0.15 }
      : { level: 'medium', score: 0.4 }
    const suggestions = []
    if (failed && maxRetry === 0) suggestions.push({
      id: `${t.id}-retry`, kind: 'retry', title: '失败自动重试',
      reason: '最近一次运行失败且步骤未配置重试',
      basis: '本地派生：last_status 与步骤 retry_count', confidence: 0.4,
      patch: { field: 'retry_count', value: 2, desc: '各步骤失败重试 2 次' } })
    if (status === 'timeout') suggestions.push({
      id: `${t.id}-timeout`, kind: 'timeout', title: '调大步骤超时',
      reason: '最近一次运行超时',
      basis: '本地派生：last_status 为 timeout', confidence: 0.4,
      patch: { field: 'timeout_secs',
        value: Math.max(900, maxTimeout * 2 || 900),
        desc: '步骤超时调大，先确认目标负载再采纳' } })
    if (missed) suggestions.push({
      id: `${t.id}-missed`, kind: 'missed', title: '处理错过的计划',
      reason: '下一次计划时间已过仍未执行',
      basis: '本地派生：next_run_at 早于当前时间', confidence: 0.5,
      patch: { field: 'miss', value: 'run_once',
        desc: '错过策略设为恢复后补跑一次' } })
    return { id: t.id, name: t.name,
      learning: { runs: ran ? 1 : 0,
        success_rate: !ran ? null : status === 'completed' ? 1 : failed ? 0 : null,
        avg_duration_secs: null, p95_duration_secs: null,
        duration_trend_per_day: null,
        failure_modes: failed ? [{ kind: status, count: 1, share: 1 }] : [],
        best_hour: null, worst_hour: null,
        habit_note: '本地回退仅按最近一次状态派生，无运行历史样本' },
      prediction: { risk_level: risk.level, risk_score: risk.score,
        est_duration_secs: null,
        likely_failure: failed ? status : null,
        basis, confidence: ran ? 0.35 : 0.1 },
      suggestions }
  })
  return { tasks: rows,
    calibration: { verified: 0, hits: 0, accuracy: null },
    quiet: { active: false, text: '' }, source: 'local' }
}
/** 归一后端/本地学习结果形状，缺字段给空值不编造 */
export function normalizeLearning(data, source = 'local') {
  if (!data || !Array.isArray(data.tasks)) return null
  return { tasks: data.tasks.map(t => ({
      id: t.id, name: t.name || '',
      learning: { runs: 0, success_rate: null, avg_duration_secs: null,
        p95_duration_secs: null, duration_trend_per_day: null,
        failure_modes: [], best_hour: null, worst_hour: null,
        habit_note: '', ...(t.learning || {}) },
      prediction: { risk_level: 'unknown', risk_score: null,
        est_duration_secs: null, likely_failure: null, basis: [],
        confidence: null, ...(t.prediction || {}) },
      suggestions: (t.suggestions || []).map(s => ({
        id: s.id || '', kind: s.kind || '', title: s.title || '',
        reason: s.reason || '', basis: s.basis || '',
        confidence: s.confidence ?? null,
        patch: s.patch ? { field: s.patch.field || '',
          value: s.patch.value ?? null, desc: s.patch.desc || '' } : null })),
    })),
    calibration: { verified: 0, hits: 0, accuracy: null,
      ...(data.calibration || {}) },
    quiet: { active: false, text: '', ...(data.quiet || {}) },
    source: data.source || source }
}
export async function automationLearning(tasks = []) {
  const r = await callAutomation(AUTOMATION_COMMANDS.learning, {},
    () => learningLocal(tasks))
  const data = normalizeLearning(r.data, r.source)
  if (!data) return { source: 'local', data: learningLocal(tasks) }
  return { source: data.source, data }
}
