// 聊天会话列表纯工具：按更新时间分组与紧凑时间标签（可单测）。
import { t as $t } from '../../locales/index.js'

export function sessionTs(s) {
  const raw = s?.updated_at || s?.created_at
  if (!raw) return 0
  const d = typeof raw === 'number' ? new Date(raw < 1e12 ? raw * 1000 : raw) : new Date(raw)
  const t = d.getTime()
  return Number.isNaN(t) ? 0 : t
}

const startOfDay = (t) => { const d = new Date(t); d.setHours(0, 0, 0, 0); return d.getTime() }

// 分组键：today / yesterday / week（近 7 天）/ earlier；无时间归 earlier
export function sessionGroupKey(ts, now = Date.now()) {
  if (!ts) return 'earlier'
  const day = startOfDay(now)
  if (ts >= day) return 'today'
  if (ts >= day - 864e5) return 'yesterday'
  if (ts >= day - 6 * 864e5) return 'week'
  return 'earlier'
}

const GROUP_ORDER = ['today', 'yesterday', 'week', 'earlier']

// 按更新时间倒序后分组，组内保持倒序；空组不输出
export function groupSessions(sessions, now = Date.now()) {
  const sorted = [...(sessions || [])].sort((a, b) => sessionTs(b) - sessionTs(a))
  return GROUP_ORDER
    .map(key => ({ key, items: sorted.filter(s => sessionGroupKey(sessionTs(s), now) === key) }))
    .filter(g => g.items.length)
}

// 紧凑时间：今天/昨天只给时分（组名已说明日期），本周内给月日，跨年带年份
export function sessionTimeLabel(ts, now = Date.now()) {
  if (!ts) return ''
  const d = new Date(ts)
  const pad = n => String(n).padStart(2, '0')
  const key = sessionGroupKey(ts, now)
  if (key === 'today' || key === 'yesterday') return `${pad(d.getHours())}:${pad(d.getMinutes())}`
  return d.getFullYear() === new Date(now).getFullYear()
    ? $t('{0}月{1}日', [d.getMonth() + 1, d.getDate()])
    : $t('{0}年{1}月{2}日', [d.getFullYear(), d.getMonth() + 1, d.getDate()])
}
