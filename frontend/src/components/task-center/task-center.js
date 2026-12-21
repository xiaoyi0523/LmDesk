// 统一任务中心纯逻辑（TASK01-04），与后端 lm-core::task_center 同口径。
import { reactive } from 'vue'
import { t as $t } from '../../locales/index.js'

export const TASK_STATUS = {
  queued: '排队中', running: '运行中', paused: '已暂停', completed: '已完成',
  partial: '部分成功', failed: '失败', cancelled: '已取消', unknown: '结果未知，需核对',
}
export const SCHEDULE_EXIT_NOTE = '定时任务由 LmDesk 进程内调度，应用退出后不会执行；下次启动按错过策略处理'

let seq = 0
export function createTask({ kind, title, source = '', project = '', assetId = '', target = '',
  supportsPause = false, supportsCancel = true, supportsRetry = false, isWrite = false,
  resumeOffset = null, run = null }) {
  return reactive({
    id: `task-${Date.now().toString(36)}-${++seq}-${Math.random().toString(36).slice(2, 8)}`,
    kind, title, source, project, assetId, target, status: 'queued', progress: -1,
    startedAt: 0, finishedAt: 0, error: '', detail: '',
    supportsPause, supportsCancel, supportsRetry, isWrite, resumeOffset,
    _cancelRequested: false, _run: run,
  })
}
/** 全局注册表：切换页面任务继续（模块级 reactive，不随组件销毁）。 */
export const taskRegistry = reactive([])
export function registerTask(task) { taskRegistry.unshift(task); return task }

/** 运行任务：取消信号只影响本任务（独立标志），进度事件按任务对象归属。 */
export async function runTask(task, run) {
  const fn = run || task._run
  task.status = 'running'; task.startedAt = Date.now(); task.error = ''
  try {
    const result = await fn(task, {
      progress: (p) => { task.progress = p },
      cancelled: () => task._cancelRequested,
    })
    if (task._cancelRequested) { task.status = 'cancelled'; task.error = $t('已取消') }
    else { task.status = result?.partial ? 'partial' : 'completed'; task.progress = 1 }
    return result
  } catch (e) {
    if (task._cancelRequested) { task.status = 'cancelled'; task.error = $t('已取消') }
    else { task.status = 'failed'; task.error = String(e?.message || e) }
    throw e
  } finally { task.finishedAt = Date.now() }
}
export function cancelTask(task) {
  if (!task?.supportsCancel || !['queued', 'running'].includes(task.status)) return false
  task._cancelRequested = true
  if (task.status === 'queued') { task.status = 'cancelled'; task.finishedAt = Date.now() }
  return true
}
export function pauseTask(task) {
  if (!task?.supportsPause || task.status !== 'running') return false
  task.status = 'paused'; return true
}
export const canRetry = (task) =>
  !(task.status === 'unknown' && task.isWrite) && task.supportsRetry
  && ['failed', 'cancelled', 'partial', 'paused'].includes(task.status)
export const retryBlockReason = (task) =>
  task.status === 'unknown' && task.isWrite
    ? $t('写入结果未知，请先核对目标数据，确认未生效后才能重试')
    : (!task.supportsRetry ? $t('该任务不支持重试') : '')
export function availableActions(task) {
  const a = ['detail']
  if (task.supportsPause && task.status === 'running') a.push('pause')
  if (task.supportsCancel && ['queued', 'running'].includes(task.status)) a.push('cancel')
  if (canRetry(task)) a.push('retry')
  return a
}
export const filterTasks = (tasks, { project = '', status = '' } = {}) =>
  tasks.filter(t => (!project || t.project === project) && (!status || t.status === status))
export function clearFinished(tasks = taskRegistry) {
  let n = 0
  for (let i = tasks.length - 1; i >= 0; i--)
    if (['completed', 'partial', 'failed', 'cancelled'].includes(tasks[i].status)) {
      tasks.splice(i, 1); n++
    }
  return n
}
/** TASK03 重启核对（与后端 reconcile_task 一致）。 */
export function reconcileTask(task, now = Date.now()) {
  if (!['running', 'queued'].includes(task.status)) return task
  if (task.kind === 'transfer' && task.resumeOffset != null) {
    task.status = 'paused'
    task.detail = $t('应用重启，已确认偏移 {0} 字节，可继续传输', [task.resumeOffset])
  } else if (task.isWrite) {
    task.status = 'unknown'
    task.error = $t('应用重启时任务未完成，写入结果未知，请核对后再决定是否重试')
  } else {
    task.status = 'cancelled'; task.error = $t('应用重启，任务未自动重跑')
  }
  task.finishedAt = now
  return task
}

// TASK04 定时：interval/daily/weekly + 时区偏移 + 错过/并发策略（秒级时间戳）
export function nextRun(schedule, afterSec) {
  if (!schedule.enabled) return null
  if (schedule.kind === 'interval')
    return schedule.intervalMinutes ? afterSec + schedule.intervalMinutes * 60 : null
  if (schedule.kind !== 'daily' && schedule.kind !== 'weekly') return null
  const tz = (schedule.tzOffsetMinutes ?? 480) * 60
  const local = afterSec + tz
  const dayStart = Math.floor(local / 86400) * 86400
  const tod = schedule.hour * 3600 + schedule.minute * 60
  for (let add = 0; add < 8; add++) {
    const cand = dayStart + add * 86400 + tod
    if (cand <= local) continue
    if (schedule.kind === 'weekly'
      && ((Math.floor(cand / 86400) + 4) % 7 + 7) % 7 !== schedule.weekday) continue
    return cand - tz
  }
  return null
}
export function missedCount(schedule, lastRunSec, nowSec) {
  let count = 0; let cursor = lastRunSec
  while (count < 1000) {
    const t = nextRun(schedule, cursor)
    if (t == null || t > nowSec) break
    count++; cursor = t
  }
  return count
}
export function catchupRuns(schedule, lastRunSec, nowSec) {
  const missed = missedCount(schedule, lastRunSec, nowSec)
  return schedule.missed === 'skip' ? 0
    : schedule.missed === 'run_all' ? Math.min(missed, 100) : Math.min(missed, 1)
}
export const shouldStart = (schedule, runningSame) =>
  schedule.concurrency === 'allow_parallel' || runningSame === 0
