// 自定义快捷键：动作注册表 + 绑定持久化 + 全局分发。
// 存储规范化字符串如 "Mod+Shift+F"、"Ctrl+L"、"Alt+Home"；Mod = macOS Cmd / 其他平台 Ctrl。
// 冲突判定按同 group：同组同键是硬冲突（录制时拒绝保存）；跨组同键允许，
// 按当前视图上下文生效（各视图只响应自己关心的动作），UI 上给提示。
import { inTauriEnv, settingGet, settingSet } from '../api/tauri.js'
import { t as $t } from '../locales/index.js'
import { storage } from './storage.js'

export const GROUPS = [
  { group: 'basic', get title() { return $t('基础快捷键') }, page: 'hotkey-basic' },
  { group: 'editor', get title() { return $t('编辑器快捷键') }, page: 'hotkey-editor' },
  { group: 'ssh', get title() { return $t('SSH/终端快捷键') }, page: 'hotkey-ssh' },
  { group: 'db', get title() { return $t('数据库快捷键') }, page: 'hotkey-db' },
  { group: 'docker', get title() { return $t('Docker 快捷键') }, page: 'hotkey-docker' },
]

// 动作注册表。注意两处与原设置页默认值的差异（原默认值本身冲突）：
// - newQuery 原为 Mod+T，与 newTerminal 同键，改为 Mod+Shift+T。
// - saveQuery 原为 Mod+S，与 editor 的 save 同键，改为 Mod+Shift+S。
// 跨组同键的默认值（按当前视图生效）：refreshTables/dockerRefresh Mod+R、
// executeQuery/dockerTerminal Mod+Enter、saveQuery/dockerStart Mod+Shift+S。
export const ACTIONS = [
  // 基础
  { id: 'globalSearch', get label() { return $t('全局搜索') }, group: 'basic', default: 'Mod+Shift+F' },
  { id: 'recentHistory', get label() { return $t('最近历史标签') }, group: 'basic', default: 'Mod+E' },
  { id: 'goHome', get label() { return $t('回到首页') }, group: 'basic', default: 'Alt+Home' },
  { id: 'closeTab', get label() { return $t('关闭当前标签') }, group: 'basic', default: 'Mod+W' },
  { id: 'switchList', get label() { return $t('切换到列表') }, group: 'basic', default: 'Alt+`' },
  { id: 'switchTab1', get label() { return $t('切换到标签1') }, group: 'basic', default: 'Alt+1' },
  { id: 'switchTab2', get label() { return $t('切换到标签2') }, group: 'basic', default: 'Alt+2' },
  { id: 'newConnection', get label() { return $t('新建连接') }, group: 'basic', default: 'Mod+N' },
  { id: 'nextTab', get label() { return $t('下一个标签') }, group: 'basic', default: 'Mod+Tab' },
  { id: 'prevTab', get label() { return $t('上一个标签') }, group: 'basic', default: 'Mod+Shift+Tab' },
  { id: 'toggleAgent', get label() { return $t('Agent 面板') }, group: 'basic', default: 'Ctrl+Shift+A' },
  { id: 'toggleTree', get label() { return $t('显示/隐藏连接树') }, group: 'basic', default: 'Ctrl+Shift+B' },
  { id: 'togglePin', get label() { return $t('窗口置顶') }, group: 'basic', default: 'Ctrl+Shift+P' },
  // 编辑器
  { id: 'save', get label() { return $t('保存') }, group: 'editor', default: 'Mod+S' },
  { id: 'find', get label() { return $t('查找') }, group: 'editor', default: 'Mod+F' },
  { id: 'replace', get label() { return $t('替换') }, group: 'editor', default: 'Mod+Alt+F' },
  { id: 'formatDoc', get label() { return $t('格式化文档') }, group: 'editor', default: 'Alt+Shift+F' },
  { id: 'commentLine', get label() { return $t('注释行') }, group: 'editor', default: 'Mod+/' },
  { id: 'gotoLine', get label() { return $t('跳转到行') }, group: 'editor', default: 'Ctrl+G' },
  // SSH/终端（清屏只保留 termClear 一个动作）
  { id: 'termCopy', get label() { return $t('复制') }, group: 'ssh', default: 'Mod+C' },
  { id: 'termPaste', get label() { return $t('粘贴') }, group: 'ssh', default: 'Mod+V' },
  { id: 'termClear', get label() { return $t('清屏') }, group: 'ssh', default: 'Ctrl+L' },
  { id: 'termInterrupt', get label() { return $t('中断命令') }, group: 'ssh', default: 'Ctrl+C' },
  { id: 'newTerminal', get label() { return $t('新建终端标签') }, group: 'ssh', default: 'Mod+T' },
  { id: 'splitScreen', get label() { return $t('分屏') }, group: 'ssh', default: 'Mod+D' },
  // 数据库
  { id: 'executeQuery', get label() { return $t('执行查询') }, group: 'db', default: 'Mod+Enter' },
  { id: 'executeSelected', get label() { return $t('执行选中语句') }, group: 'db', default: 'Mod+Shift+Enter' },
  { id: 'refreshTables', get label() { return $t('刷新表列表') }, group: 'db', default: 'Mod+R' },
  { id: 'newQuery', get label() { return $t('新建查询') }, group: 'db', default: 'Mod+Shift+T' },
  { id: 'saveQuery', get label() { return $t('保存查询') }, group: 'db', default: 'Mod+Shift+S' },
  { id: 'exportResult', get label() { return $t('导出结果') }, group: 'db', default: 'Mod+Shift+E' },
  // Docker
  { id: 'dockerRefresh', get label() { return $t('刷新容器列表') }, group: 'docker', default: 'Mod+R' },
  { id: 'dockerTerminal', get label() { return $t('打开容器终端') }, group: 'docker', default: 'Mod+Enter' },
  { id: 'dockerLogs', get label() { return $t('查看日志') }, group: 'docker', default: 'Mod+L' },
  { id: 'dockerStart', get label() { return $t('启动容器') }, group: 'docker', default: 'Mod+Shift+S' },
  { id: 'dockerStop', get label() { return $t('停止容器') }, group: 'docker', default: 'Mod+Shift+X' },
  { id: 'dockerRemove', get label() { return $t('删除容器') }, group: 'docker', default: 'Mod+Backspace' },
]
export const actionById = Object.fromEntries(ACTIONS.map(a => [a.id, a]))
export const defaultBindings = () => Object.fromEntries(ACTIONS.map(a => [a.id, a.default]))

export function detectPlatform() {
  if (typeof navigator === 'undefined') return 'other'
  const s = navigator.platform || navigator.userAgent || ''
  return /Mac|iPhone|iPad|iPod/i.test(s) ? 'mac' : 'other'
}
export const IS_MAC = detectPlatform() === 'mac'

/* ---------- combo 解析 / 规范化 / 显示 ---------- */

const KEY_ALIASES = {
  esc: 'Escape', escape: 'Escape', del: 'Delete', delete: 'Delete',
  return: 'Enter', enter: 'Enter', space: 'Space', spacebar: 'Space',
  backspace: 'Backspace', tab: 'Tab', home: 'Home', end: 'End',
  pageup: 'PageUp', pagedown: 'PageDown',
  arrowup: 'ArrowUp', arrowdown: 'ArrowDown', arrowleft: 'ArrowLeft', arrowright: 'ArrowRight',
  '⌫': 'Backspace', '⌦': 'Delete', '⏎': 'Enter', '↩': 'Enter',
  '↑': 'ArrowUp', '↓': 'ArrowDown', '←': 'ArrowLeft', '→': 'ArrowRight',
}
export function normalizeKey(key) {
  if (!key) return ''
  if (key === ' ') return 'Space'
  const alias = KEY_ALIASES[key.toLowerCase?.()] || KEY_ALIASES[key]
  if (alias) return alias
  if (/^f\d{1,2}$/i.test(key)) return key.toUpperCase()
  return key.length === 1 ? key.toUpperCase() : key
}

// 解析 "Mod+Shift+F" -> {mod,ctrl,meta,alt,shift,key}；空/'None'/无主键返回 null
export function parseCombo(combo) {
  if (!combo || typeof combo !== 'string') return null
  const s = combo.trim()
  if (!s || s.toLowerCase() === 'none') return null
  const out = { mod: false, ctrl: false, meta: false, alt: false, shift: false, key: '' }
  for (const part of s.split('+').map(p => p.trim()).filter(Boolean)) {
    const low = part.toLowerCase()
    if (low === 'mod' || low === 'cmd' || low === 'command' || part === '⌘') out.mod = true
    else if (low === 'ctrl' || low === 'control' || part === '⌃') out.ctrl = true
    else if (low === 'meta' || low === 'win' || low === 'super') out.meta = true
    else if (low === 'alt' || low === 'option' || low === 'opt' || part === '⌥') out.alt = true
    else if (low === 'shift' || part === '⇧') out.shift = true
    else out.key = normalizeKey(part)
  }
  return out.key ? out : null
}

// 规范化顺序 Mod,Ctrl,Meta,Alt,Shift,Key；无效返回 ''
export function normalizeCombo(combo) {
  const p = parseCombo(combo)
  if (!p) return ''
  const parts = []
  if (p.mod) parts.push('Mod')
  if (p.ctrl) parts.push('Ctrl')
  if (p.meta) parts.push('Meta')
  if (p.alt) parts.push('Alt')
  if (p.shift) parts.push('Shift')
  parts.push(p.key)
  return parts.join('+')
}

const KEY_DISPLAY = { Backspace: '⌫', Delete: '⌦', Escape: 'Esc', ArrowUp: '↑', ArrowDown: '↓', ArrowLeft: '←', ArrowRight: '→' }
// 拆成单个按键标签供 kbd 渲染；未绑定返回 ['None']
export function formatComboKeys(combo, platform = detectPlatform()) {
  const p = parseCombo(combo)
  if (!p) return ['None']
  const key = KEY_DISPLAY[p.key] || p.key
  if (platform === 'mac') {
    const keys = []
    if (p.mod || p.meta) keys.push('⌘')
    if (p.ctrl) keys.push('⌃')
    if (p.alt) keys.push('⌥')
    if (p.shift) keys.push('⇧')
    keys.push(key)
    return keys
  }
  const keys = []
  if (p.mod || p.ctrl) keys.push('Ctrl')
  if (p.meta) keys.push('Win')
  if (p.alt) keys.push('Alt')
  if (p.shift) keys.push('Shift')
  keys.push(key === '⌫' ? 'Backspace' : key === '⌦' ? 'Delete' : key)
  return keys
}
// 显示字符串：mac 如 ⌘⇧F，其他如 Ctrl+Shift+F；未绑定 'None'
export function formatCombo(combo, platform = detectPlatform()) {
  const keys = formatComboKeys(combo, platform)
  return platform === 'mac' ? keys.join('') : keys.join('+')
}

/* ---------- 事件 -> combo / 匹配 ---------- */

// 用 e.code 映射主键，避免 Shift 改变 e.key（如 Shift+/ 得到 '?'）导致录制与匹配不一致
const CODE_KEYS = {
  Slash: '/', Backslash: '\\', Comma: ',', Period: '.', Semicolon: ';', Quote: "'",
  BracketLeft: '[', BracketRight: ']', Minus: '-', Equal: '=', Backquote: '`',
  Space: 'Space', Enter: 'Enter', NumpadEnter: 'Enter', Tab: 'Tab',
  Backspace: 'Backspace', Delete: 'Delete', Home: 'Home', End: 'End',
  PageUp: 'PageUp', PageDown: 'PageDown', Escape: 'Escape',
  ArrowUp: 'ArrowUp', ArrowDown: 'ArrowDown', ArrowLeft: 'ArrowLeft', ArrowRight: 'ArrowRight',
}
export function eventKey(e) {
  const code = e?.code || ''
  if (/^Key[A-Z]$/.test(code)) return code.slice(3)
  if (/^(Digit|Numpad)[0-9]$/.test(code)) return code.slice(-1)
  if (/^F\d{1,2}$/.test(code)) return code
  if (CODE_KEYS[code]) return CODE_KEYS[code]
  if (['Meta', 'Control', 'Alt', 'Shift', 'Dead', 'Unidentified'].includes(e?.key)) return ''
  return normalizeKey(e?.key || '')
}

// 键盘事件 -> 规范化 combo；只按修饰键时返回 null
export function eventToCombo(e, platform = detectPlatform()) {
  const key = eventKey(e)
  if (!key) return null
  const parts = []
  if (platform === 'mac') {
    if (e.metaKey) parts.push('Mod')
    if (e.ctrlKey) parts.push('Ctrl')
  } else {
    if (e.ctrlKey) parts.push('Mod')
    if (e.metaKey) parts.push('Meta')
  }
  if (e.altKey) parts.push('Alt')
  if (e.shiftKey) parts.push('Shift')
  parts.push(key)
  return parts.join('+')
}

export function matchEvent(combo, e, platform = detectPlatform()) {
  const p = parseCombo(combo)
  if (!p || !e) return false
  const wantMeta = p.meta || (p.mod && platform === 'mac')
  const wantCtrl = p.ctrl || (p.mod && platform !== 'mac')
  return !!e.metaKey === wantMeta && !!e.ctrlKey === wantCtrl
    && !!e.altKey === p.alt && !!e.shiftKey === p.shift
    && eventKey(e) === p.key
}

/* ---------- 冲突检测 ---------- */

// 同 group 内同键冲突：返回 {actionId: 冲突动作 label}
export function findConflicts(bindings, actions = ACTIONS) {
  const out = {}
  const seen = new Map() // `${group}|${combo}` -> action
  for (const a of actions) {
    const combo = normalizeCombo(bindings?.[a.id])
    if (!combo) continue
    const k = `${a.group}|${combo}`
    const prev = seen.get(k)
    if (prev) {
      if (!(a.id in out)) out[a.id] = prev.label
      if (!(prev.id in out)) out[prev.id] = a.label
    } else seen.set(k, a)
  }
  return out
}

// 跨 group 同键（允许，按当前视图生效）：返回 {actionId: {label, group}}
export function findCrossGroupConflicts(bindings) {
  const out = {}
  const byCombo = new Map()
  for (const a of ACTIONS) {
    const combo = normalizeCombo(bindings?.[a.id])
    if (!combo) continue
    if (!byCombo.has(combo)) byCombo.set(combo, [])
    byCombo.get(combo).push(a)
  }
  for (const list of byCombo.values()) {
    if (list.length < 2) continue
    for (const a of list) {
      const other = list.find(x => x.group !== a.group)
      if (other && !(a.id in out)) out[a.id] = { label: other.label, group: other.group }
    }
  }
  return out
}

// 注册表自检（第 4 批）：重复 id、同组默认冲突、保留键（无修饰
// Esc/Enter/Tab/Space 会与弹窗/输入冲突）、无效默认组合。
export const RESERVED_COMBOS = ['Escape', 'Enter', 'Tab', 'Space']
export function auditRegistry(actions = ACTIONS) {
  const problems = []
  const seen = new Set()
  for (const a of actions) {
    if (seen.has(a.id)) problems.push({ kind: 'duplicate-id', id: a.id,
      message: $t('快捷键动作 id 重复：{0}', [a.id]) })
    seen.add(a.id)
    const combo = normalizeCombo(a.default)
    if (a.default && !combo) problems.push({ kind: 'invalid', id: a.id,
      message: $t('快捷键「{0}」默认组合无效：{1}', [a.label, a.default]) })
    if (RESERVED_COMBOS.includes(combo))
      problems.push({ kind: 'reserved', id: a.id,
        message: $t('快捷键「{0}」占用保留键 {1}，会与弹窗确认/关闭冲突',
          [a.label, combo]) })
  }
  const defaults = Object.fromEntries(actions.map(a => [a.id, a.default]))
  for (const [id, other] of Object.entries(findConflicts(defaults, actions)))
    problems.push({ kind: 'conflict', id,
      message: $t('快捷键默认同组冲突：{0} 与「{1}」同键',
        [actions.find(a => a.id === id)?.label || id, other]) })
  return problems
}

/* ---------- 绑定状态与持久化 ---------- */
// 先 localStorage 立即生效；Tauri 可用时异步读 setting 键 "hotkeys" 覆盖，保存时双写。
// 连接库未解锁时 setting 读写会失败，降级 localStorage；解锁后 App 再调 loadBindings() 即可读到。

const LS_KEY = 'lmdesk-hotkeys'
const SETTING_KEY = 'hotkeys'
const changeListeners = new Set()
const actionHandlers = new Map() // actionId -> Set<handler>

function mergeBindings(raw) {
  const out = defaultBindings()
  if (raw && typeof raw === 'object') {
    for (const a of ACTIONS) {
      if (a.id in raw) out[a.id] = normalizeCombo(raw[a.id]) // '' 表示已清除绑定
    }
  }
  return out
}
function readLocal() {
  return storage.read(LS_KEY, null,
    { validate: (v) => !!v && typeof v === 'object' })
}

let bindings = mergeBindings(readLocal())
function notifyChange() { for (const fn of [...changeListeners]) { try { fn({ ...bindings }) } catch {} } }

export function getBindings() { return { ...bindings } }
export function getBinding(actionId) { return bindings[actionId] ?? '' }
// 视图内监听/提示统一走注册表：matchAction 按当前绑定匹配事件，
// formatActionBinding 给出当前绑定的显示文案（mac ⌘⇧S / 其他 Ctrl+Shift+S，未绑定 None）
export function matchAction(actionId, e, platform = detectPlatform()) {
  return matchEvent(bindings[actionId], e, platform)
}
export function formatActionBinding(actionId, platform = detectPlatform()) {
  return formatCombo(bindings[actionId], platform)
}
export function onBindingsChange(fn) {
  changeListeners.add(fn)
  return () => changeListeners.delete(fn)
}

// 同步返回当前绑定（localStorage 已即时生效）；Tauri 环境异步读 setting 覆盖后通知订阅者
export async function loadBindings() {
  if (inTauriEnv()) {
    try {
      const v = await settingGet(SETTING_KEY)
      if (v) {
        const next = mergeBindings(typeof v === 'string' ? JSON.parse(v) : v)
        if (JSON.stringify(next) !== JSON.stringify(bindings)) {
          bindings = next
          storage.write(LS_KEY, bindings)
          notifyChange()
        }
      }
    } catch { /* 连接库未解锁：保留 localStorage/默认值，解锁后可再调本函数 */ }
  }
  return getBindings()
}

export function saveBindings(next) {
  bindings = mergeBindings(next)
  storage.write(LS_KEY, bindings)
  if (inTauriEnv()) settingSet(SETTING_KEY, JSON.stringify(bindings)).catch(() => {})
  notifyChange()
  return getBindings()
}

export function setBinding(actionId, combo) {
  if (!actionById[actionId]) return getBindings()
  return saveBindings({ ...bindings, [actionId]: normalizeCombo(combo) })
}

export function resetBindings() {
  return saveBindings(defaultBindings())
}

/* ---------- 动作监听与全局分发 ---------- */

export function onHotkey(actionId, handler) {
  if (!actionHandlers.has(actionId)) actionHandlers.set(actionId, new Set())
  actionHandlers.get(actionId).add(handler)
  return () => actionHandlers.get(actionId)?.delete(handler)
}

let recording = false
// 录制状态由 Setting/Hotkey 页开关；录制期间全局分发暂停（录制控件自身 stopPropagation 兜底）
export function setHotkeyRecording(v) { recording = !!v }
export function isHotkeyRecording() { return recording }

function isEditableTarget(e) {
  const t = e.target
  if (!t || typeof t.closest !== 'function') return false
  // xterm 隐藏 textarea 与 CodeMirror 编辑区按终端/编辑器上下文处理，不算普通输入框
  if (t.closest('.xterm-helper-textarea, .cm-editor')) return false
  // 数据库 SQL 编辑器（textarea.code/.sqlbox）同理：executeQuery/executeSelected/saveQuery
  // 等数据库动作必须能在编辑器聚焦时触发，不能被普通输入框过滤挡掉；只读框不豁免
  if (t.closest('textarea.code:not([readonly]), textarea.sqlbox:not([readonly])')) return false
  return !!t.closest('input, textarea, select, [contenteditable="true"], [contenteditable=""]')
}

let uninstallGlobal = null
export function installGlobalHotkeys() {
  if (typeof window === 'undefined') return () => {}
  if (uninstallGlobal) return uninstallGlobal
  loadBindings()
  const onKeydown = (e) => {
    if (recording || e.isComposing) return
    if (!eventKey(e)) return
    let matches = ACTIONS.filter(a => bindings[a.id] && matchEvent(bindings[a.id], e))
    if (!matches.length) return
    if (isEditableTarget(e)) {
      // 输入框中只触发基础动作与保存（Mod 组合），其余不打断输入/原生复制粘贴
      matches = matches.filter(a => a.group === 'basic' || a.id === 'save')
      if (!matches.length) return
    }
    // 有文本选区且不在终端里时，Ctrl+C 留给原生复制，不当中断命令
    if (matches.some(a => a.id === 'termInterrupt')
      && !e.target?.closest?.('.xterm')
      && typeof getSelection === 'function' && getSelection()?.toString()) {
      matches = matches.filter(a => a.id !== 'termInterrupt')
      if (!matches.length) return
    }
    // 基础动作优先分发，其余按注册表顺序（跨组同键全部派发，由当前视图决定响应）
    matches.sort((x, y) => (x.group === 'basic' ? 0 : 1) - (y.group === 'basic' ? 0 : 1))
    // 复制/粘贴不 preventDefault，保留原生行为，处理方只做补充动作
    if (matches.some(a => a.id !== 'termCopy' && a.id !== 'termPaste')) e.preventDefault()
    for (const a of matches) {
      for (const fn of [...(actionHandlers.get(a.id) || [])]) { try { fn(a.id, e) } catch {} }
      window.dispatchEvent(new CustomEvent('lmdesk:hotkey', { detail: a.id }))
    }
  }
  // 捕获阶段：避免被 CodeMirror/xterm 等视图的 keydown 处理吞掉
  window.addEventListener('keydown', onKeydown, true)
  uninstallGlobal = () => {
    window.removeEventListener('keydown', onKeydown, true)
    uninstallGlobal = null
  }
  return uninstallGlobal
}

/* ---------- SQL 语句切分（executeSelected 用） ---------- */
// 按顶层分号切分，尊重字符串/标识符/注释里的分号：
// 单引号（'' 与 \' 转义）、双引号、反引号、[方括号标识符]、
// -- 行注释、/* */ 块注释（可嵌套）、PostgreSQL $tag$ 美元引用。
// 返回 [{ text, start, end }]，start/end 为原文偏移（含尾部分号），text 已 trim。

function scanQuoted(s, i) {
  // s[i] 为引号字符，返回引号结束后的下标（未闭合则到文末）
  const q = s[i]
  i++
  while (i < s.length) {
    if (s[i] === '\\' && q !== '`') { i += 2; continue }
    if (s[i] === q) {
      if (s[i + 1] === q) { i += 2; continue }
      return i + 1
    }
    i++
  }
  return i
}

export function splitSqlStatements(sql) {
  const s = String(sql ?? '')
  const out = []
  let start = 0
  let i = 0
  while (i < s.length) {
    const c = s[i]
    const n = s[i + 1] || ''
    if (c === '-' && n === '-') {
      i += 2
      while (i < s.length && s[i] !== '\n') i++
      continue
    }
    if (c === '/' && n === '*') {
      let depth = 1
      i += 2
      while (i < s.length && depth > 0) {
        if (s[i] === '/' && s[i + 1] === '*') { depth++; i += 2 }
        else if (s[i] === '*' && s[i + 1] === '/') { depth--; i += 2 }
        else i++
      }
      continue
    }
    if (c === "'" || c === '"' || c === '`') { i = scanQuoted(s, i); continue }
    if (c === '[') {
      i++
      while (i < s.length) {
        if (s[i] === ']') {
          if (s[i + 1] === ']') { i += 2; continue }
          i++
          break
        }
        i++
      }
      continue
    }
    if (c === '$') {
      const m = /^\$(?:[A-Za-z_][A-Za-z0-9_]*)?\$/.exec(s.slice(i))
      if (m) {
        const close = s.indexOf(m[0], i + m[0].length)
        i = close < 0 ? s.length : close + m[0].length
        continue
      }
      i++
      continue
    }
    if (c === ';') {
      out.push({ text: s.slice(start, i + 1).trim(), start, end: i + 1 })
      i++
      start = i
      continue
    }
    i++
  }
  if (start < s.length) out.push({ text: s.slice(start).trim(), start, end: s.length })
  return out
}

// 去掉注释后是否还有可执行内容（只有注释/分号/空白不算）
export function sqlHasCode(text) {
  const s = String(text ?? '')
  let i = 0
  let code = ''
  while (i < s.length) {
    const c = s[i]
    const n = s[i + 1] || ''
    if (c === '-' && n === '-') {
      i += 2
      while (i < s.length && s[i] !== '\n') i++
      continue
    }
    if (c === '/' && n === '*') {
      let depth = 1
      i += 2
      while (i < s.length && depth > 0) {
        if (s[i] === '/' && s[i + 1] === '*') { depth++; i += 2 }
        else if (s[i] === '*' && s[i + 1] === '/') { depth--; i += 2 }
        else i++
      }
      continue
    }
    if (c === "'" || c === '"' || c === '`') {
      const end = scanQuoted(s, i)
      code += s.slice(i, end)
      i = end
      continue
    }
    code += c
    i++
  }
  return code.replace(/;/g, '').trim().length > 0
}

// 光标所在语句：光标恰在分号之后归前一条；文首归第一条
export function statementAtCursor(sql, cursor) {
  const s = String(sql ?? '')
  const pos = Math.max(0, Math.min(Number(cursor) || 0, s.length))
  const segs = splitSqlStatements(s)
  for (const seg of segs) {
    if ((pos > seg.start && pos <= seg.end) || (pos === 0 && seg.start === 0)) return seg
  }
  return null
}

// executeSelected 的取文规则：有选区只执行选区（空白/纯注释选区拒绝，绝不误跑全量）；
// 无选区执行光标所在语句，光标处无可执行语句时拒绝。
// 返回 { sql, source: 'selection'|'cursor' } 或 { sql: null, reason }
export function pickSqlToExecute(sql, selStart, selEnd) {
  const s = String(sql ?? '')
  const a = Math.max(0, Math.min(Number(selStart) || 0, s.length))
  const b = Math.max(a, Math.min(Number(selEnd) || 0, s.length))
  if (b > a) {
    const text = s.slice(a, b)
    if (!sqlHasCode(text)) return { sql: null, reason: 'empty-selection' }
    return { sql: text.trim(), source: 'selection' }
  }
  const seg = statementAtCursor(s, a)
  if (!seg || !sqlHasCode(seg.text)) return { sql: null, reason: 'no-statement' }
  return { sql: seg.text, source: 'cursor' }
}
