// cron 纯逻辑（无 Vue/i18n/Tauri 依赖，可直接 node --test）：
// 解析与下次执行（5 段 / 6 段含秒，与 Rust parse_cron 同口径）、
// 六段可视化拆分/拼回、时长格式化、IANA 时区当前偏移。
// schedule-cron.js 转出口 parseCron/nextCronRuns/fmtDuration，
// 公共 API 与调用方不变。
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

// ---------- 六段可视化拆分/拼回（秒字段不丢失） ----------
// split 恒返回 6 段 [秒,分,时,日,月,周]；5 段表达式秒位补 '0'
// 并记 hasSec=false。join 时：原为 6 段、或秒位被改成非 '0'
// （含 */n、*）就拼 6 段，否则拼回原 5 段，避免无谓改写表达式。
// 别名（@daily 等）与段数不对返回 null，调用方保留原可视化状态。
export function splitCronParts(expr) {
  const f = String(expr || '').trim().split(/\s+/).filter(Boolean)
  if (f.length === 6) return { parts: f, hasSec: true }
  if (f.length === 5) return { parts: ['0', ...f], hasSec: false }
  return null
}
export function joinCronParts(parts, hasSec) {
  const p = (parts || []).map(v => String(v ?? '*'))
  while (p.length < 6) p.unshift('0')
  return (hasSec || p[0] !== '0') ? p.slice(0, 6).join(' ') : p.slice(1, 6).join(' ')
}

// ---------- 格式化 ----------
/** 带秒的日期时间（cron 预览用；fmtTime 不带秒，秒级任务看不出差别） */
export function fmtDateTimeSec(ms) {
  const t = typeof ms === 'number' ? ms : Date.parse(ms)
  if (!t) return '—'
  const d = new Date(t), p = (v) => String(v).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ` +
    `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
}
export function fmtDuration(ms) {
  if (ms == null) return '—'
  if (ms < 1000) return `${Math.round(ms)}ms`
  // 先四舍五入到 0.1 秒再判档：59.95s 不出 60.0s，119.9s 不出 1m 60s
  const tenth = Math.round(ms / 100)
  if (tenth < 600) return `${(tenth / 10).toFixed(1)}s`
  const totalSec = Math.round(ms / 1000)
  return `${Math.floor(totalSec / 60)}m ${totalSec % 60}s`
}

// ---------- IANA 时区当前偏移（夏令时） ----------
// 后端按 tz_name（chrono_tz）做 DST 墙钟求解；前端 tz_offset_minutes
// 只是当前偏移缓存、标签也按当前日期算，不能写死标准时偏移
// （伦敦夏令时 +01:00、纽约夏令时 -04:00）。未知时区返回 null。
export function tzOffsetMinutes(name, date = new Date()) {
  if (!name) return null
  try {
    const parts = new Intl.DateTimeFormat('en-US', {
      timeZone: name, hour12: false, year: 'numeric', month: '2-digit',
      day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit',
    }).formatToParts(date)
    const v = {}
    for (const p of parts) if (p.type !== 'literal') v[p.type] = Number(p.value)
    // 该时区墙钟当作 UTC 的时刻与真实时刻之差即偏移
    const wallAsUtc = Date.UTC(v.year, v.month - 1, v.day, v.hour % 24, v.minute, v.second)
    return Math.round((wallAsUtc - Math.floor(date.getTime() / 1000) * 1000) / 60000)
  } catch { return null }
}
export function tzOffsetLabel(name, date = new Date()) {
  const off = tzOffsetMinutes(name, date)
  if (off == null) return ''
  const sign = off < 0 ? '-' : '+', abs = Math.abs(off)
  const p = (v) => String(v).padStart(2, '0')
  return `${sign}${p(Math.floor(abs / 60))}:${p(abs % 60)}`
}
