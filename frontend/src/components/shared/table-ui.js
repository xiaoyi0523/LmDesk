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
const NUMERIC_TYPE = /int|decimal|float|double|numeric|real|money|serial/i
const DATE_TYPE = /date|time|timestamp/i
const BOOL_TYPE = /bool/i
export const isNumericCol = (col) => NUMERIC_TYPE.test(col?.dataType || col?.subType || '')
export const isBoolCol = (col) => BOOL_TYPE.test(col?.dataType || col?.subType || '')

function thousandsText(v) {
  const s = String(v)
  const m = s.match(/^(-?)(\d+)(\.\d+)?$/)
  if (!m) return s
  return m[1] + m[2].replace(/\B(?=(\d{3})+(?!\d))/g, ',') + (m[3] || '')
}
function parseDateValue(v) {
  if (v instanceof Date) return isNaN(v) ? null : v
  if (typeof v !== 'string') return null
  const m = v.match(/^(\d{4})-(\d{2})-(\d{2})(?:[ T](\d{2}):(\d{2})(?::(\d{2}))?)?/)
  if (!m) return null
  return { y: m[1], mo: m[2], d: m[3], h: m[4] || '00', mi: m[5] || '00', s: m[6] || '00' }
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
  if (format === 'date') return `${p.y}-${p.mo}-${p.d}`
  if (format === 'short') return `${p.mo}-${p.d} ${p.h}:${p.mi}`
  return `${p.y}-${p.mo}-${p.d} ${p.h}:${p.mi}:${p.s}`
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
  if (ui.dateFormat !== 'original' && (DATE_TYPE.test(col?.dataType || col?.subType || '') || typeof raw === 'string')) {
    const t = dateText(raw, ui.dateFormat)
    if (t !== null) return t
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
