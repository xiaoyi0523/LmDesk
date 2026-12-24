// 表格 UI 自定义：全局设置（app-settings）+ 按连接覆盖（localStorage）+
// 显示层格式化纯函数。红线：格式化只影响屏幕显示，编辑/复制/导出用原值。
import { reactive } from 'vue'
import { appSettings, setAppSetting, SETTING_DEFAULTS } from '../../api/app-settings.js'

// 面板字段 -> 全局设置键（字体大小/NULL 斜体复用已有键，不造新键）
export const TABLE_UI_KEYS = {
  showType: 'database/表格/表头显示类型',
  showComment: 'database/表格/表头显示注释',
  showPk: 'database/表格/表头显示主键标记',
  vDivider: 'database/表格/纵向分割线',
  hDivider: 'database/表格/横向分割线',
  stripe: 'database/表格/斑马纹',
  density: 'database/表格/行高密度',
  fontSize: 'database/查询/结果集字体大小',
  nullText: 'database/表格/NULL 显示文本',
  nullItalic: 'database/查询/NULL 显示为斜体',
  rowNumber: 'database/表格/显示行号',
  rememberWidths: 'database/表格/记住列宽',
  emptyMark: 'database/表格/空字符串显示',
  thousands: 'database/表格/数字千分位',
  numberAlign: 'database/表格/数字对齐',
  dateFormat: 'database/表格/日期时间格式',
  boolFormat: 'database/表格/布尔显示',
  mono: 'database/表格/等宽字体',
  wrapText: 'database/表格/长文本换行',
}
export const DENSITY_HEIGHTS = { compact: 24, standard: 30, loose: 36 }

const bool = (v, d) => v === true || v === 'true' ? true : v === false || v === 'false' ? false : d

/** 从设置对象（默认 appSettings）解析出一份完整的表格 UI 配置。 */
export function resolveTableUi(settings = appSettings, overrides = null) {
  const get = (field) => {
    if (overrides && field in overrides) return overrides[field]
    const key = TABLE_UI_KEYS[field]
    return settings[key] ?? SETTING_DEFAULTS[key]
  }
  const density = ['compact', 'standard', 'loose'].includes(get('density')) ? get('density') : 'standard'
  return {
    showType: bool(get('showType'), true),
    showComment: bool(get('showComment'), true),
    showPk: bool(get('showPk'), true),
    vDivider: bool(get('vDivider'), true),
    hDivider: bool(get('hDivider'), true),
    stripe: ['none', 'odd', 'third'].includes(get('stripe')) ? get('stripe') : 'third',
    density,
    rowHeight: DENSITY_HEIGHTS[density],
    fontSize: parseFloat(get('fontSize')) || 12,
    nullText: get('nullText') == null ? 'NULL' : String(get('nullText')),
    nullItalic: bool(get('nullItalic'), true),
    rowNumber: bool(get('rowNumber'), true),
    rememberWidths: bool(get('rememberWidths'), true),
    emptyMark: ['blank', 'empty'].includes(get('emptyMark')) ? get('emptyMark') : 'blank',
    thousands: bool(get('thousands'), false),
    numberAlign: ['auto', 'left', 'right'].includes(get('numberAlign')) ? get('numberAlign') : 'auto',
    dateFormat: ['original', 'datetime', 'date', 'short'].includes(get('dateFormat')) ? get('dateFormat') : 'original',
    boolFormat: ['truefalse', '10', 'yesno'].includes(get('boolFormat')) ? get('boolFormat') : 'truefalse',
    mono: bool(get('mono'), true),
    wrapText: bool(get('wrapText'), false),
  }
}

/* ---------- 按连接覆盖 ---------- */
// 覆盖只存与全局不同的字段；version 递增驱动各视图 computed 重算。
export const connUiVersion = reactive({ v: 0 })
const connKey = (connId) => 'lmdesk-table-ui-conn-' + connId
export function loadConnOverrides(connId) {
  if (!connId) return null
  try {
    const v = JSON.parse(localStorage.getItem(connKey(connId)) || 'null')
    return v && typeof v === 'object' && Object.keys(v).length ? v : null
  } catch { return null }
}
export function saveConnOverrides(connId, overrides) {
  if (!connId) return
  try {
    if (overrides && Object.keys(overrides).length) localStorage.setItem(connKey(connId), JSON.stringify(overrides))
    else localStorage.removeItem(connKey(connId))
  } catch { /* 存储不可用时静默 */ }
  connUiVersion.v++
}
/** 当前连接生效的表格 UI（全局 + 连接覆盖）。读 connUiVersion 保证响应式。 */
export function effectiveTableUi(connId) {
  void connUiVersion.v
  return resolveTableUi(appSettings, loadConnOverrides(connId))
}
/** 面板写值：scope=global 写全局设置；scope=connection 只写当前连接覆盖。 */
export function setTableUiValue(field, value, { scope = 'global', connId = null } = {}) {
  if (scope === 'connection' && connId) {
    const next = { ...(loadConnOverrides(connId) || {}), [field]: value }
    saveConnOverrides(connId, next)
  } else {
    setAppSetting(TABLE_UI_KEYS[field], value)
  }
}
export function resetTableUi({ scope = 'global', connId = null } = {}) {
  if (scope === 'connection' && connId) { saveConnOverrides(connId, null); return }
  for (const key of Object.values(TABLE_UI_KEYS)) setAppSetting(key, SETTING_DEFAULTS[key])
}

/* ---------- 表头副行拼装 ---------- */
/** 按开关拼表头第二行；ui 为空时保持旧行为（col.sub + subSuffix）。 */
export function headerSubText(col, ui) {
  if (!ui) return [col.sub, col.subSuffix].filter(Boolean).join('  ')
  const parts = []
  if (ui.showType && col.subType) parts.push(col.subType)
  if (ui.showComment && col.subComment) parts.push(col.subComment)
  // 旧列定义只有合并 sub 时退化为整段显示（类型/注释任一开即显示）
  if (!col.subType && !col.subComment && col.sub && (ui.showType || ui.showComment)) parts.push(col.sub)
  let text = parts.join(' · ')
  if (ui.showPk && col.subSuffix) text = text ? text + '  ' + col.subSuffix : col.subSuffix
  return text
}

/* ---------- 显示层格式化（只许 screen 出口调用） ---------- */
// 列类型优先（审计 R12）：有明确列类型时，日期/数字/布尔格式化只认
// 对应类型，varchar/text/json/uuid 等普通文本哪怕以日期开头也原样显示，
// 不截断。无列类型时才按值推断，且字符串必须严格完整解析（整串都是
// 合法日期时间），前缀匹配一律不算。
const NUMERIC_TYPE = /\b(tinyint|smallint|mediumint|bigint|u?int\d*|integer|decimal\d*|dec|numeric|float\d*|double|binary_double|binary_float|real|money|smallmoney|serial|bigserial|smallserial|number|fixed)\b/i
const DATE_TYPE = /\b(datetimeoffset|datetime64|datetimev2|datetime2|datetime|smalldatetime|timestamptz|timestamp|date32|date|timetz|time)\b/i
const BOOL_TYPE = /\b(bool|boolean)\b/i
const colType = (col) => String(col?.dataType || col?.subType || '').trim()
export const isNumericCol = (col) => NUMERIC_TYPE.test(colType(col))
export const isBoolCol = (col) => BOOL_TYPE.test(colType(col))
export const isDateCol = (col) => DATE_TYPE.test(colType(col))

function thousandsText(v) {
  // 纯字符串分组：高精度 decimal 以字符串进来时逐位保留，不经 Number
  const s = String(v)
  const m = s.match(/^(-?)(\d+)(\.\d+)?$/)
  if (!m) return s
  return m[1] + m[2].replace(/\B(?=(\d{3})+(?!\d))/g, ',') + (m[3] || '')
}
const daysInMonth = (y, mo) => [31, (y % 4 === 0 && y % 100 !== 0) || y % 400 === 0 ? 29 : 28,
  31, 30, 31, 30, 31, 31, 30, 31, 30, 31][mo - 1]
/**
 * 严格完整解析日期时间字符串：整串必须是
 * YYYY-MM-DD[ T]HH:MM[:SS[.小数]][Z|±HH:MM|±HHMM] 或纯日期，
 * 且是真实日历日期（2026-02-30、2026-13-01 不算）。
 * 时区与小数秒原样保留在结果里，显示时不静默丢弃/换算。
 */
function parseDateValue(v) {
  if (v instanceof Date) return isNaN(v) ? null : v
  if (typeof v !== 'string') return null
  const m = v.match(/^(\d{4})-(\d{2})-(\d{2})(?:[ T](\d{2}):(\d{2})(?::(\d{2})(\.\d+)?)?\s*(Z|[+-]\d{2}:?\d{2})?)?$/)
  if (!m) return null
  const [, y, mo, d, h = '00', mi = '00', s = '00', frac = '', tz = ''] = m
  const [yn, mon, dn, hn, min, sn] = [y, mo, d, h, mi, s].map(Number)
  if (mon < 1 || mon > 12 || dn < 1 || dn > daysInMonth(yn, mon)) return null
  if (hn > 23 || min > 59 || sn > 59) return null
  if (tz && tz !== 'Z') {
    const tzm = tz.match(/^[+-](\d{2}):?(\d{2})$/)
    if (!tzm || Number(tzm[1]) > 14 || Number(tzm[2]) > 59) return null
  }
  return { y, mo, d, h, mi, s, frac, tz, hasTime: m[4] !== undefined }
}
/** 纯时间列（time 类型）的值 HH:MM[:SS[.小数]] 严格解析。 */
function parseTimeValue(v) {
  if (typeof v !== 'string') return null
  const m = v.match(/^(\d{2}):(\d{2})(?::(\d{2})(\.\d+)?)?$/)
  if (!m) return null
  const [, h, mi, s = '00', frac = ''] = m
  if (Number(h) > 23 || Number(mi) > 59 || Number(s) > 59) return null
  return { h, mi, s, frac }
}
function dateText(v, format) {
  const p = parseDateValue(v)
  if (!p) return null
  if (p instanceof Date) {
    const pad = n => String(n).padStart(2, '0')
    const q = { y: p.getFullYear(), mo: pad(p.getMonth() + 1), d: pad(p.getDate()),
      h: pad(p.getHours()), mi: pad(p.getMinutes()), s: pad(p.getSeconds()) }
    return dateText(`${q.y}-${q.mo}-${q.d} ${q.h}:${q.mi}:${q.s}`, format)
  }
  // 时区后缀保留：date 格式也不丢，避免跨时区时日期含义被静默改掉
  if (format === 'date') return `${p.y}-${p.mo}-${p.d}${p.tz}`
  if (format === 'short') return `${p.mo}-${p.d} ${p.h}:${p.mi}${p.tz}`
  return `${p.y}-${p.mo}-${p.d} ${p.h}:${p.mi}:${p.s}${p.frac}${p.tz}`
}
function timeText(v, format) {
  const p = parseTimeValue(v)
  if (!p) return null
  if (format === 'short') return `${p.h}:${p.mi}`
  if (format === 'date') return null // 纯时间没有日期可显示，保持原值
  return `${p.h}:${p.mi}:${p.s}${p.frac}`
}
/**
 * 把原值格式化为显示文本。返回 null 表示不格式化（调用方用原文本）。
 * 只在屏幕显示层调用；复制/编辑/导出绝不经过这里。
 */
export function formatDisplayValue(raw, col, ui) {
  if (!ui || raw === null || raw === undefined) return null
  if (raw === '') return ui.emptyMark === 'empty' ? '(empty)' : null
  if (typeof raw === 'boolean' || (isBoolCol(col) && [0, 1, '0', '1', 'true', 'false'].includes(raw))) {
    const b = raw === true || raw === 1 || raw === '1' || raw === 'true'
    if (ui.boolFormat === '10') return b ? '1' : '0'
    if (ui.boolFormat === 'yesno') return b ? '是' : '否'
    return b ? 'true' : 'false'
  }
  if (ui.dateFormat !== 'original') {
    const type = colType(col)
    // 有明确列类型：只有日期/时间类型才格式化，普通文本永不截断；
    // 无列类型：只认严格完整解析的字符串或 Date 对象
    if (!type || DATE_TYPE.test(type)) {
      // 纯时间值只认 time/timetz 类型列；无类型的时间样字符串不动
      const timeOnly = /\b(timetz|time)\b/i.test(type)
        && !/\b(datetimeoffset|datetime64|datetimev2|datetime2|datetime|smalldatetime|timestamptz|timestamp|date32|date)\b/i.test(type)
      const t = dateText(raw, ui.dateFormat)
        ?? (timeOnly ? timeText(raw, ui.dateFormat) : null)
      if (t !== null) return t
    }
  }
  if (ui.thousands && (typeof raw === 'number' || (isNumericCol(col) && /^-?\d+(\.\d+)?$/.test(String(raw))))) {
    return thousandsText(raw)
  }
  return null
}
/** 数字对齐：auto 沿用列定义；left 全左；right 数字列/数字值右对齐。 */
export function resolveAlign(col, spec, ui) {
  if (!ui || ui.numberAlign === 'auto') return spec.align || col.align || 'left'
  if (ui.numberAlign === 'left') return 'left'
  const numeric = spec.num || isNumericCol(col) || (spec.raw !== undefined && typeof spec.raw === 'number')
  return numeric ? 'right' : (spec.align || col.align || 'left')
}
