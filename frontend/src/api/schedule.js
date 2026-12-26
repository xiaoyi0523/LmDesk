// 自动化大模块 API：桌面走后端 schedule_* 命令，浏览器预览用同字段
// 模拟数据（可增删改/执行/审批/回滚，标注模拟，方便看 UI 与动画）。
// 数据契约（S01/S02/S03/S12）：
// - Schedule 本体与 spec.schedule 的时间字段一律 Unix 秒（wire 与草稿同口径），
//   0 表示未设置，绝不发 null；UI 显示时 secToMs() 后再格式化，
//   输入框 getTime()/1000。历史/日历/版本接口后端已返回毫秒，不要再乘。
// - missed ∈ skip/run_once/run_all；concurrency（任务防重入）∈
//   skip_if_running/queue/allow_parallel，与 policies.concurrency
//   （目标并发数字）是两个概念，不要混写。
// - 编辑器内部形状与 wire 形状的差异只在 normalizeSchedule（fromWire）
//   与 toWireSchedule 两处转换：维护窗口 object↔array、任务变量
//   array↔object（保留 {value,secret}）、动作 config 字段别名/类型。
// - Tauri 命令参数名：Rust snake_case 参数在 JS 侧传 camelCase
//   （taskId/runId/jsonText），统一经 scheduleArgs 构造，勿手写键名。
// 实现按功能拆在 schedule-core / schedule-normalize / schedule-cron /
// schedule-mock / schedule-dag，本文件保留命令封装并转出口全部公共 API，
// 外部 import 路径与名字不变。
import { inTauriEnv, invoke } from './invoke.js'
import { t as $t } from '../locales/index.js'
import { clone, normalizeRunStatus } from './schedule-core.js'
import { toWireSchedule } from './schedule-normalize.js'
import { nextCronRuns } from './schedule-cron.js'
import { mock, mockList, mockUpsert, mockDelete, mockRunNow, mockDryRun, mockRuns,
  mockCalendar, mockTemplateSave, mockExport, mockImport, mockRollback, mockTrashRestore,
  mockApprove, mockHealth, mockReplay, mockRetryFailed } from './schedule-mock.js'

export { scheduleMock, tsOf, msToSec, secToMs, secOf, MISSED_POLICIES,
  CONCURRENCY_POLICIES, normalizeMissed, normalizeConcurrency, normalizeRunStatus,
  emptySpec, emptyStep } from './schedule-core.js'
export { EDGE_CONDITIONS, normalizeEdgeCondition, normalizeEdges,
  validateDagIr, dagScheduleStep, validateScheduleDag,
  AUTHORIZATION_KEYS, stripAuthorizationFields, isExternalDraft,
  confirmExternalDraft } from './schedule-dag.js'
export { configFromWire, configToWire, normalizeSchedule, toWireSchedule,
  triggerFromWire, triggerToWire, draftToSchedule, newSchedule, computeNext,
  expandRuns, scheduleSummary } from './schedule-normalize.js'
export { parseCron, nextCronRuns, splitCronParts, joinCronParts,
  fmtTime, fmtDateTimeSec, fmtCountdown, fmtTimeSec,
  fmtCountdownSec, fmtDuration, tzOffsetMinutes, tzOffsetLabel } from './schedule-cron.js'

// ---------- 命令封装（桌面真命令 / 浏览器模拟） ----------
// Tauri 参数名契约（S03）：Rust 命令参数为 snake_case，Tauri 默认要求
// JS 侧传 camelCase（task_id->taskId、run_id->runId、json_text->jsonText），
// invoke.js 不做转换。所有参数统一经 scheduleArgs 构造并有契约测试锁定。
export const scheduleArgs = {
  list: () => ({}),
  upsert: (schedule) => ({ schedule: toWireSchedule(schedule) }),
  delete: (id) => ({ id }),
  runNow: (id) => ({ id }),
  dryRun: (schedule) => ({ schedule: toWireSchedule(schedule) }),
  // 全历史：后端 task_id 为 String，空字符串代表全部（不能传 null）
  runs: (taskId, limit = 50) => ({ taskId: taskId || '', limit }),
  // 日历范围与后端 at 均为毫秒，不要换算成秒
  calendar: (from, to) => ({ from, to }),
  nextRuns: (expr, n = 5) => ({ expr, n }),
  templates: () => ({}),
  templateSave: (taskId, name) => ({ taskId, name }),
  export: (ids) => ({ ids }),
  import: (jsonText) => ({ jsonText }),
  versions: (id) => ({ id }),
  rollback: (id, version) => ({ id, version }),
  trashList: () => ({}),
  trashRestore: (id) => ({ id }),
  approve: (runId, approved) => ({ runId, approved }),
  health: () => ({}),
  replay: (runId) => ({ runId }),
  retryFailed: (runId) => ({ runId }),
  globalVarsGet: () => ({}),
  globalVarsSet: (variables) => ({ variables }),
}
async function call(cmd, args, mockFn) {
  if (inTauriEnv()) return invoke(cmd, args)
  await new Promise(r => setTimeout(r, 120))
  return mockFn()
}
/** 历史记录状态归一（S20）：后端 completed 与旧 success 统一为 completed；
 *  started_at/finished_at 后端已是毫秒，不再乘 1000；未结束的 0 -> null */
export function normalizeRun(run = {}) {
  return { ...run,
    status: normalizeRunStatus(run.status),
    finished_at: run.finished_at || null,
    duration_ms: run.finished_at ? (run.duration_ms ?? null) : null,
    steps: (run.steps || []).map(st => ({ ...st,
      status: normalizeRunStatus(st.status) })),
  }
}
/** 立即执行/重试/回放的 toast 文案（S20）：区分入队与真执行完成，
 *  后端 schedule_run_now 返回 TaskRecord，status 多为 queued/running */
export function runNowToast(run, name) {
  switch (normalizeRunStatus(run?.status)) {
    case 'queued': return $t('「{0}」已入队，等待执行', [name])
    case 'running': return $t('「{0}」已开始执行', [name])
    case 'awaiting_approval': case 'paused':
      return $t('「{0}」等待审批', [name])
    case 'completed': return $t('「{0}」已执行完成', [name])
    case 'partial': return $t('「{0}」部分目标失败', [name])
    case 'failed': return $t('「{0}」执行失败', [name])
    case 'cancelled': return $t('「{0}」已取消，未执行', [name])
    case 'unknown': return $t('「{0}」结果未知，请核对历史', [name])
    default: return $t('「{0}」已提交执行', [name])
  }
}
export const scheduleList = () =>
  call('schedule_list', scheduleArgs.list(), () => mockList())
export const scheduleUpsert = (schedule) =>
  call('schedule_upsert', scheduleArgs.upsert(schedule), () => mockUpsert(schedule))
export const scheduleDelete = (id) =>
  call('schedule_delete', scheduleArgs.delete(id), () => mockDelete(id))
export const scheduleRunNow = (id) =>
  call('schedule_run_now', scheduleArgs.runNow(id), () => mockRunNow(id))
export const scheduleDryRun = (schedule) =>
  call('schedule_dry_run', scheduleArgs.dryRun(schedule), () => mockDryRun(schedule))
export const scheduleRuns = async (taskId, limit = 50) =>
  (await call('schedule_runs', scheduleArgs.runs(taskId, limit),
    () => mockRuns(taskId, limit)) || []).map(normalizeRun)
export const scheduleCalendar = (from, to) =>
  call('schedule_calendar', scheduleArgs.calendar(from, to),
    () => mockCalendar(from, to))
export const scheduleNextRuns = (expr, n = 5) =>
  call('schedule_next_runs', scheduleArgs.nextRuns(expr, n),
    () => nextCronRuns(expr, n))
export const scheduleTemplates = () =>
  call('schedule_templates', scheduleArgs.templates(), () => clone(mock.templates))
export const scheduleTemplateSave = (taskId, name) =>
  call('schedule_template_save', scheduleArgs.templateSave(taskId, name),
    () => mockTemplateSave(taskId, name))
export const scheduleExport = (ids) =>
  call('schedule_export', scheduleArgs.export(ids), () => mockExport(ids))
export const scheduleImport = (jsonText) =>
  call('schedule_import', scheduleArgs.import(jsonText),
    () => mockImport(jsonText))
export const scheduleVersions = (id) =>
  call('schedule_versions', scheduleArgs.versions(id),
    () => clone(mock.versions[id] || []))
export const scheduleRollback = (id, version) =>
  call('schedule_rollback', scheduleArgs.rollback(id, version),
    () => mockRollback(id, version))
export const scheduleTrashList = async () => {
  const rows = await call('schedule_trash_list', scheduleArgs.trashList(),
    () => clone(mock.trash)) || []
  // 后端返回 [{deleted_at(毫秒), schedule}]，统一摊平为任务对象
  return rows.map(r => (r && r.schedule
    ? { ...r.schedule, deleted_at: r.deleted_at } : r))
}
export const scheduleTrashRestore = (id) =>
  call('schedule_trash_restore', scheduleArgs.trashRestore(id),
    () => mockTrashRestore(id))
export const scheduleApprove = (runId, approved) =>
  call('schedule_approve', scheduleArgs.approve(runId, approved),
    () => mockApprove(runId, approved))
export const scheduleHealth = () =>
  call('schedule_health', scheduleArgs.health(), () => mockHealth())
export const scheduleReplay = (runId) =>
  call('schedule_replay', scheduleArgs.replay(runId), () => mockReplay(runId))
// 只重试失败目标（后端按运行记录裁剪步骤/目标；识别不了报错不整跑）
export const scheduleRetryFailed = (runId) =>
  call('schedule_retry_failed', scheduleArgs.retryFailed(runId),
    () => mockRetryFailed(runId))
export const scheduleGlobalVarsGet = () =>
  call('schedule_global_vars_get', scheduleArgs.globalVarsGet(),
    () => clone(mock.globalVars))
export const scheduleGlobalVarsSet = (variables) =>
  call('schedule_global_vars_set', scheduleArgs.globalVarsSet(variables),
    () => { mock.globalVars = clone(variables); return clone(variables) })

