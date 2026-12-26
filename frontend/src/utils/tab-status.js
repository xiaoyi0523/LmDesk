// 标签状态与执行上下文共享层（第 4 批）：各工作区把未保存/执行中/
// 断线/失败/传输/只读状态发布到这里，App 标签栏与顶部上下文条
// 统一渲染。状态按连接 id 隔离，视图卸载不清（后台标签仍要显示），
// 连接关闭时由 App 调 clearTabStatus。
import { reactive } from 'vue'
import { t as $t } from '../locales/index.js'

export const tabStatus = reactive({}) // assetId -> status
export const execContext = reactive({}) // assetId -> context

const blank = () => ({ dirty: false, running: false, startedAt: 0,
  sshDisconnected: false, failed: false, transferPct: null,
  readonly: false, connected: null })

export function publishTabStatus(assetId, patch = {}) {
  if (assetId == null || assetId === '') return
  const key = String(assetId)
  tabStatus[key] = { ...(tabStatus[key] || blank()), ...patch }
}
export function clearTabStatus(assetId) {
  delete tabStatus[String(assetId)]
  delete execContext[String(assetId)]
}
export const statusOfTab = (assetId) => tabStatus[String(assetId)] || blank()

/** 执行上下文：环境/连接/库或路径/当前查询/连接态/只读/事务/耗时 */
export function publishExecContext(assetId, patch = {}) {
  if (assetId == null || assetId === '') return
  const key = String(assetId)
  execContext[key] = { ...(execContext[key] || {}), ...patch }
}
export const contextOfTab = (assetId) => execContext[String(assetId)] || null

/** 环境色：生产红、预发/测试橙、开发绿、其余中性（布局表达不堆说明） */
export function envTone(env) {
  const s = String(env || '')
  if (/生产|prod/i.test(s)) return 'prod'
  if (/预发|staging|uat/i.test(s)) return 'staging'
  if (/测试|test|qa/i.test(s)) return 'test'
  if (/开发|dev|local|本地/i.test(s)) return 'dev'
  return 'neutral'
}

/**
 * 标签徽标推导（纯函数）：按优先级返回要渲染的标识列表，
 * App 标签栏与单测共用同一口径。
 * transfer: {pct} | null（App 从 transferTasks 汇总传入）
 */
export function tabBadges(status = {}, transfer = null, now = Date.now()) {
  const out = []
  if (status.sshDisconnected)
    out.push({ key: 'ssh-off', icon: 'mdi-lan-disconnect', tone: 'danger',
      title: 'SSH 已断线' })
  if (status.failed)
    out.push({ key: 'failed', dot: true, tone: 'danger',
      title: '后台任务失败' })
  if (status.running)
    out.push({ key: 'running', icon: 'mdi-loading', spin: true,
      tone: 'primary',
      title: status.startedAt
        ? $t('查询执行中 {0} 秒',
          [Math.max(0, Math.round((now - status.startedAt) / 1000))])
        : '查询执行中' })
  if (transfer && transfer.pct != null)
    out.push({ key: 'transfer', tone: 'primary',
      text: `${Math.round(transfer.pct)}%`, title: '文件传输中' })
  if (status.dirty)
    out.push({ key: 'dirty', dot: true, tone: 'warning', title: '未保存' })
  if (status.readonly)
    out.push({ key: 'readonly', icon: 'mdi-lock-outline', tone: 'muted',
      title: '只读连接' })
  return out
}

/** 从传输任务汇总某连接的传输进度（无进行中任务返回 null） */
export function transferSummary(tasks = [], assetId) {
  const mine = tasks.filter(t => String(t.assetId) === String(assetId)
    && ['running', 'queued', 'paused'].includes(t.status))
  if (!mine.length) return null
  const total = mine.reduce((n, t) => n + (t.total || 0), 0)
  const done = mine.reduce((n, t) => n + (t.transferred || 0), 0)
  return { count: mine.length,
    pct: total > 0 ? Math.min(100, done / total * 100) : null }
}
