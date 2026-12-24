// 自动化 cron 解析与时间格式化（由 schedule.js 拆出，schedule.js 转出口）。
import { tsOf, secToMs } from './schedule-core.js'
import { t as $t } from '../locales/index.js'

// ---------- cron 解析与下次执行（5 段 / 6 段含秒，与 Rust parse_cron 同口径） ----------
const MONTH_NAMES = ['JAN', 'FEB', 'MAR', 'APR', 'MAY', 'JUN',
  'JUL', 'AUG', 'SEP', 'OCT', 'NOV', 'DEC']
const DOW_NAMES = ['SUN', 'MON', 'TUE', 'WED', 'THU', 'FRI', 'SAT']
const CRON_ALIASES = { '@yearly': '0 0 1 1 *', '@annually': '0 0 1 1 *',
  '@monthly': '0 0 1 * *', '@weekly': '0 0 * * 0', '@daily': '0 0 * * *',
  '@midnight': '0 0 * * *', '@hourly': '0 * * * *', '@minutely': '* * * * *' }
function cronValue(tok, names, base) {
  const up = String(tok).toUpperCase()
  const i = names.indexOf(up)
  if (i >= 0) return base + i
  if (!/^\d+$/.test(tok)) return null
  return Number(tok)
}
function parseField(field, min, max, names = [], base = min) {
  const parts = String(field).split(',')
  if (parts.length > 64) return null
  const out = new Set()
  for (const part of parts) {
    if (!part) return null
    const seg = part.split('/')
    if (seg.length > 2) return null
    const [range, stepRaw] = seg
    let step = 1
    if (stepRaw !== undefined) {
      if (!/^\d+$/.test(stepRaw)) return null
      step = Number(stepRaw)
      // */0 非法；步长设上限防极端值（循环本身按值域有界）
      if (step < 1 || step > 100000) return null
    }
    let lo, hi
    if (range === '*' || range === '?') { lo = min; hi = max } else {
      const bounds = range.split('-')
      if (bounds.length > 2 || bounds.some(b => b === '')) return null
      lo = cronValue(bounds[0], names, base)
      if (lo === null) return null
      if (bounds.length === 2) {
        hi = cronValue(bounds[1], names, base)
        if (hi === null) return null
      } else hi = stepRaw !== undefined ? max : lo // 2/5 = 2..max 每 5
    }
    if (lo < min || hi > max || lo > hi) return null
    for (let v = lo; v <= hi; v += step) out.add(v)
  }
  return out.size ? out : null
}
export function parseCron(expr) {
  const raw = String(expr || '').trim()
  if (!raw || raw.length > 512) return null
  const f = (CRON_ALIASES[raw.toLowerCase()] || raw).split(/\s+/).filter(Boolean)
  if (f.length !== 5 && f.length !== 6) return null
  const hasSec = f.length === 6
  const [sec, min, hour, dom, mon, dow] = hasSec ? f : ['0', ...f]
  const sets = {
    sec: parseField(sec, 0, 59), min: parseField(min, 0, 59),
    hour: parseField(hour, 0, 23), dom: parseField(dom, 1, 31),
    mon: parseField(mon, 1, 12, MONTH_NAMES, 1),
    dow: parseField(dow, 0, 7, DOW_NAMES, 0),
    domAny: dom === '*' || dom === '?', dowAny: dow === '*' || dow === '?', hasSec,
  }
  if (Object.values(sets).some(v => v === null)) return null
  if (sets.dow.has(7)) { sets.dow.delete(7); sets.dow.add(0) }
  return sets
}
function cronMatch(c, d) {
  if (!c.sec.has(d.getSeconds()) || !c.min.has(d.getMinutes()) ||
      !c.hour.has(d.getHours()) || !c.mon.has(d.getMonth() + 1)) return false
  const domOk = c.dom.has(d.getDate()), dowOk = c.dow.has(d.getDay())
  // crontab 语义：dom 与 dow 都受限时取或
  if (!c.domAny && !c.dowAny) return domOk || dowOk
  return domOk && dowOk
}
/** expr 下 n 次执行时刻（毫秒数组，UI 预览用）；非法表达式返回 [] */
export function nextCronRuns(expr, n = 5, fromMs = Date.now()) {
  const c = parseCron(expr)
  if (!c) return []
  const want = Math.min(100, Math.max(0, Math.floor(n) || 0))
  const out = []
  const d = new Date(fromMs)
  d.setMilliseconds(0)
  if (c.hasSec) d.setSeconds(d.getSeconds() + 1)
  else { d.setSeconds(0); d.setMinutes(d.getMinutes() + 1) }
  const limit = fromMs + 5 * 366 * 86400000
  let guard = 0
  while (out.length < want && d.getTime() < limit && guard++ < 600000) {
    if (!c.mon.has(d.getMonth() + 1)) { d.setMonth(d.getMonth() + 1, 1); d.setHours(0, 0, 0, 0); continue }
    const domOk = c.dom.has(d.getDate()), dowOk = c.dow.has(d.getDay())
    const dayOk = (!c.domAny && !c.dowAny) ? (domOk || dowOk) : (domOk && dowOk)
    if (!dayOk) { d.setDate(d.getDate() + 1); d.setHours(0, 0, 0, 0); continue }
    if (!c.hour.has(d.getHours())) { d.setHours(d.getHours() + 1, 0, 0, 0); continue }
    if (!c.min.has(d.getMinutes())) { d.setMinutes(d.getMinutes() + 1, 0, 0); continue }
    if (cronMatch(c, d)) {
      out.push(d.getTime())
      if (c.hasSec) d.setSeconds(d.getSeconds() + 1)
      else d.setMinutes(d.getMinutes() + 1)
    } else if (c.hasSec) d.setSeconds(d.getSeconds() + 1)
    else d.setMinutes(d.getMinutes() + 1)
  }
  return out
}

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
export function fmtDuration(ms) {
  if (ms == null) return '—'
  if (ms < 1000) return `${Math.round(ms)}ms`
  if (ms < 60000) return `${(ms / 1000).toFixed(1)}s`
  return `${Math.floor(ms / 60000)}m ${Math.round((ms % 60000) / 1000)}s`
}
