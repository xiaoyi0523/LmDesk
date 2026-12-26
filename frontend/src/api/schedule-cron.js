// 自动化 cron 解析与时间格式化（由 schedule.js 拆出，schedule.js 转出口）。
// 纯逻辑（解析/下次执行/六段拆分/时长/时区偏移）在 cron-pure.js，
// 本文件只留带 i18n 的倒计时与不带秒的 fmtTime，并转出口纯逻辑。
import { tsOf, secToMs } from './schedule-core.js'
import { t as $t } from '../locales/index.js'

export { parseCron, nextCronRuns, splitCronParts, joinCronParts,
  fmtDateTimeSec, fmtDuration, tzOffsetMinutes, tzOffsetLabel } from './cron-pure.js'

// ---------- 格式化（fmtTime/fmtCountdown 入参毫秒：历史/日历/预览；
// 任务本体时间字段为秒，用 fmtTimeSec/fmtCountdownSec，勿混乘） ----------
export function fmtTime(ms) {
  const t = tsOf(ms)
  if (!t) return '—'
  const d = new Date(t), p = (v) => String(v).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
}
export function fmtCountdown(ms, now = Date.now()) {
  const t = tsOf(ms)
  if (!t) return '—'
  let diff = Math.floor((t - now) / 1000)
  if (diff <= 0) return $t('即将执行')
  const d = Math.floor(diff / 86400); diff %= 86400
  const h = Math.floor(diff / 3600), m = Math.floor((diff % 3600) / 60), sec = diff % 60
  const p = (v) => String(v).padStart(2, '0')
  if (d > 0) return $t('{0}天 {1}小时后', [d, h])
  if (h > 0) return `${p(h)}:${p(m)}:${p(sec)}`
  return `${p(m)}:${p(sec)}`
}
export const fmtTimeSec = (sec) => fmtTime(secToMs(sec))
export const fmtCountdownSec = (sec, now = Date.now()) =>
  fmtCountdown(secToMs(sec), now)
