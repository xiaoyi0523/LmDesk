<template>
  <!-- 参考实现形态（2026-12-21 实测）：条纹终端全区、面包屑=连接名、右键菜单见下。
       桌面版走真 PTY（local_terminal_* 命令，Shell/工作路径/初始命令真生效）；
       浏览器预览无后端时降级模拟 Shell。文件面板与本地文件列表联动：
       点目录真 cd、点文件把路径填入终端、「打开目录」在系统文件管理器打开。 -->
  <div class="lt" @contextmenu.prevent="openMenu">
    <div class="term-wrap" :class="splitDir">
      <div class="term-main" @mouseup="onTermMouseUp">
        <div ref="hostRef" class="term-host" :class="{ striped: stripedOn }"></div>
        <button v-if="!filePanel" class="file-toggle" :title="$t('文件面板')" @click="toggleFilePanel">
          <v-icon size="16">mdi-folder-outline</v-icon>
        </button>
        <div v-if="filePanel" class="file-panel">
          <div class="fp-head">
            <button class="fp-btn" :title="$t('上级目录')" @click="fileUp"><v-icon size="15">mdi-arrow-up</v-icon></button>
            <span class="fp-path" :title="panelDir">{{ panelDir || '~' }}</span>
            <button class="fp-btn" :title="$t('刷新')" @click="loadFiles(panelDir)"><v-icon size="15">mdi-refresh</v-icon></button>
            <button class="fp-btn" :title="$t('在文件管理器中打开目录')" @click="openPanelDir"><v-icon size="15">mdi-folder-open-outline</v-icon></button>
            <button class="fp-btn" :title="$t('关闭文件面板')" @click="filePanel = false"><v-icon size="15">mdi-close</v-icon></button>
          </div>
          <div v-if="fileErr" class="fp-err">{{ fileErr }}</div>
          <div class="fp-list">
            <div v-for="f in files" :key="f.path" class="fp-item" :title="f.path" @click="fileClick(f)">
              <v-icon size="15" :class="{ 'fp-dir-icon': f.is_dir }">{{ f.is_dir ? 'mdi-folder' : 'mdi-file-outline' }}</v-icon>
              <span class="fp-name">{{ f.name }}</span>
              <span v-if="!f.is_dir" class="fp-size">{{ fmtSize(f.size) }}</span>
            </div>
            <div v-if="!files.length && !fileErr" class="fp-empty">{{ fileLoading ? $t('加载中…') : $t('空目录') }}</div>
          </div>
        </div>
      </div>
      <div v-if="splitDir && !embedded" class="split-pane"><LocalTerminalView :asset="asset" embedded /></div>
    </div>
    <AiSelectionBar v-if="selBar.bar.text" class="ai-sel" :actions="actionsFor('terminal')"
      :style="{ left: selBar.bar.x + 'px', top: selBar.bar.y + 'px' }" @action="aiSelAction" />
    <div v-if="note" class="term-notice">{{ note }}</div>
    <div v-if="inputBox" class="cmd-mask" @click.self="inputBox = false">
      <div class="cmd-dialog">
        <div class="cmd-title">{{ $t('输入命令') }}</div>
        <input ref="boxInp" v-model="boxDraft" class="lm-input mono" spellcheck="false"
          :placeholder="$t('输入要执行的命令，回车发送')" @keydown.enter="runBox" @keydown.esc="inputBox = false">
        <div class="cmd-actions">
          <button class="lm-btn" @click="inputBox = false">{{ $t('取消') }}</button>
          <button class="lm-btn primary" @click="runBox">{{ $t('发送') }}</button>
        </div>
      </div>
    </div>
    <div v-if="ctxMenu" class="lm-menu" :style="{ left: ctxMenu.x + 'px', top: ctxMenu.y + 'px' }" @click.stop>
      <div class="mi disabled">{{ $t('操作') }}</div><div class="sep"></div>
      <template v-for="(m, i) in menuItems" :key="i">
        <div v-if="m.sep" class="sep"></div>
        <div v-else class="mi" :class="{ danger: m.danger }" @click="menuAct(m)">
          <v-icon size="15">{{ m.icon }}</v-icon><span>{{ $t(m.label || '') }}</span>
          <span v-if="m.key" class="sub">{{ m.key }}</span>
        </div>
      </template>
    </div>
  </div>
</template>
<script setup>
import { ref, computed, nextTick, onMounted, onUnmounted, watch } from 'vue'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import '@xterm/xterm/css/xterm.css'
import LocalTerminalView from './LocalTerminalView.vue'
import { rawOf } from '../../api/real.js'
import {
  localTerminalOpen, localTerminalWrite, localTerminalResize,
  localTerminalClose, localTerminalOpenDir, localListDir, onLocalTerminalData, inTauriEnv,
  createOpenGuard, createPendingBuffer, newClientSessionId,
} from '../../api/tauri.js'
import { getAppSetting, settingBool, settingNum, onSettingsChange, fontStack } from '../../api/app-settings.js'
import { createRendererManager } from '../../api/term-renderer.js'
import { t as $t } from '../../locales/index.js'
import { takePendingIntent, markIntentConsumed } from '../../app-intent.js'
import { createLineTracker, confirmTerminalCommand, copyMasked }
  from '../safety/safety-runtime.js'
import AiSelectionBar from '../ai-inline/AiSelectionBar.vue'
import { actionsFor, runAiAction, createSelectionBar } from '../ai-inline/ai-inline.js'
import { entryOf } from '../../api/monitor-store.js'

const props = defineProps({ asset: Object, preview: Boolean, embedded: Boolean })
const name = computed(() => props.asset?.name || $t('本地终端'))
const real = computed(() => inTauriEnv()) // 本地 PTY 不依赖连接库，桌面端一律真终端
const cfg = computed(() => props.asset?.raw?.extra?.config || props.asset?.extra?.config || {})

const hostRef = ref(null), boxInp = ref(null)
const connected = ref(false), connecting = ref(false), note = ref('')
const ctxMenu = ref(null), splitDir = ref(''), inputBox = ref(false), boxDraft = ref('')
const stripedOn = ref(settingBool('appearance-terminal/终端显示/条纹背景'))
let term = null, fit = null, ro = null, unlisten = null, offSettings = null
let sessionId = '', shellName = '', noteTimer = null
const openGuard = createOpenGuard(), pending = createPendingBuffer() // R02/R03
let clientSessionId = ''
// 模拟模式（浏览器预览）行编辑状态
let line = '', hist = [], histIdx = -1, mockCwd = '~'
const prompt = () => `user@MacBook-Pro ${mockCwd} % `

const selBar = createSelectionBar()
function onTermMouseUp(e) { selBar.show(e, term?.getSelection() || '') }
function aiSelAction(id) {
  const text = selBar.bar.text; selBar.hide()
  const sample = entryOf('local')?.sample
  runAiAction(id, { text, title: '分析原因', objectName: name.value,
    asset: props.asset, selection: text,
    evidence: [
      { label: 'Shell', value: shellName || cfg.value.shell || $t('未知') },
      { label: $t('工作目录'), value: panelDir.value || cfg.value.workDir || $t('未知') },
      { label: 'CPU', value: sample?.cpu?.usage != null ? Math.round(sample.cpu.usage) + '%' : $t('未采集') },
      { label: $t('内存'), value: sample?.mem?.usage != null ? Math.round(sample.mem.usage) + '%' : $t('未采集') },
    ] })
}
function flash(m) { note.value = m; clearTimeout(noteTimer); noteTimer = setTimeout(() => note.value = '', 2600) }

// ---- 文件面板 ----
const filePanel = ref(false), files = ref([]), panelDir = ref(''), fileErr = ref(''), fileLoading = ref(false)
function fmtSize(n) {
  if (n == null) return ''
  if (n < 1024) return n + ' B'
  if (n < 1024 * 1024) return (n / 1024).toFixed(1) + ' KB'
  if (n < 1024 * 1024 * 1024) return (n / 1048576).toFixed(1) + ' MB'
  return (n / 1073741824).toFixed(2) + ' GB'
}
function parentPath(p) {
  const t = String(p || '').replace(/[\\/]+$/, '')
  const i = Math.max(t.lastIndexOf('/'), t.lastIndexOf('\\'))
  if (i < 0) return ''
  if (i === 0) return '/'
  const parent = t.slice(0, i)
  return /^[A-Za-z]:$/.test(parent) ? parent + '\\' : parent
}
async function loadFiles(dir) {
  if (!real.value) {
    panelDir.value = dir || '/Users/user'
    files.value = ['Applications', 'Desktop', 'Documents', 'Downloads', 'Library', 'Movies', 'Music', 'Pictures']
      .map(n => ({ name: n, path: panelDir.value.replace(/\/$/, '') + '/' + n, is_dir: true, size: 0 }))
    fileErr.value = ''
    return
  }
  fileLoading.value = true
  try {
    const entries = await localListDir(dir || '') || []
    files.value = entries.filter(e => e.name !== '.' && e.name !== '..')
    // 空路径列家目录时从首个条目反推实际目录
    panelDir.value = dir || (entries[0]?.path ? parentPath(entries[0].path) : panelDir.value)
    fileErr.value = ''
  } catch (e) {
    fileErr.value = $t('读取目录失败：') + e
  } finally { fileLoading.value = false }
}
function toggleFilePanel() {
  filePanel.value = !filePanel.value
  if (filePanel.value && !files.value.length) loadFiles(panelDir.value || cfg.value.workDir || '')
  nextTick(() => { try { fit?.fit() } catch {} })
}
function quoteForShell(path) {
  const s = shellName.toLowerCase()
  if (s.includes('cmd')) return '"' + path.replace(/"/g, '') + '"'
  if (s.includes('powershell') || s.includes('pwsh')) return "'" + path.replace(/'/g, "''") + "'"
  return "'" + path.replace(/'/g, "'\\''") + "'"
}
function cdCommand(path) {
  const s = shellName.toLowerCase()
  if (s.includes('cmd')) return `cd /d ${quoteForShell(path)}\r`
  if (s.includes('powershell') || s.includes('pwsh')) return `Set-Location -LiteralPath ${quoteForShell(path)}\r`
  return `cd ${quoteForShell(path)}\r`
}
async function sendInput(data) {
  if (real.value && /[\r\n]/.test(data)
    && !(await confirmTerminalCommand(rawOf(props.asset), data.replace(/[\r\n]+/g, '; ')))) {
    flash($t('已取消，未执行')); return false
  }
  if (real.value) {
    if (!sessionId) { flash($t('终端未连接')); return false }
    localTerminalWrite(sessionId, data).catch(e => flash($t('发送失败：') + e))
    return true
  }
  // 模拟模式：逐字喂行编辑器
  for (const ch of data) onMockData(ch === '\r' ? '\r' : ch)
  return true
}
function fileClick(f) {
  if (f.is_dir) {
    if (sendInput(cdCommand(f.path))) { panelDir.value = f.path; loadFiles(f.path) }
  } else if (sendInput(quoteForShell(f.path) + ' ')) {
    flash($t('已把文件路径填入终端'))
  }
  term?.focus()
}
function fileUp() {
  const parent = parentPath(panelDir.value)
  if (parent && parent !== panelDir.value) fileClick({ name: '..', path: parent, is_dir: true })
}
async function openPanelDir() {
  const dir = panelDir.value || cfg.value.workDir || '~'
  if (!real.value) { flash($t('浏览器预览无法打开系统文件管理器')); return }
  try { await localTerminalOpenDir(dir) } catch (e) { flash($t('打开目录失败：') + e) }
}

// ---- 右键菜单（参考实现项序）----
const menuItems = computed(() => [
  { label: $t('复制'), icon: 'mdi-content-copy', key: 'Ctrl+Shift+C', act: copySel },
  { label: $t('粘贴'), icon: 'mdi-content-paste', key: 'Ctrl+Shift+V', act: pasteText },
  { label: $t('新终端窗口'), icon: 'mdi-console', key: 'Ctrl+Shift+N', act: newTerminal },
  { label: $t('重新连接'), icon: 'mdi-repeat', key: 'Ctrl+Shift+R', act: reconnect },
  { label: $t('清屏'), icon: 'mdi-eraser', key: 'Ctrl+Shift+L', act: () => term?.clear() },
  { label: $t('断开连接'), icon: 'mdi-lan-disconnect', key: 'Ctrl+W', danger: true, act: disconnect },
  { label: $t('唤起输入框输入'), icon: 'mdi-form-textbox', key: 'Ctrl+I', act: openBox },
  { label: $t('文件面板'), icon: 'mdi-folder-outline', act: toggleFilePanel },
  { label: $t('打开当前目录'), icon: 'mdi-folder-open-outline', act: openPanelDir },
  { label: $t('垂直分屏'), icon: 'mdi-arrow-split-horizontal', key: 'Ctrl+Shift+=', act: () => split('vertical') },
  { label: $t('水平分屏'), icon: 'mdi-arrow-split-vertical', key: 'Ctrl+Shift+-', act: () => split('horizontal') },
])
function openMenu(e) { ctxMenu.value = { x: Math.min(e.clientX, innerWidth - 260), y: Math.min(e.clientY, innerHeight - 380) } }
function menuAct(m) { ctxMenu.value = null; m.act && m.act() }
function split(dir) { if (props.embedded) return; splitDir.value = splitDir.value === dir ? '' : dir; emitState(); nextTick(() => { try { fit?.fit() } catch {}; term?.focus() }) }
function newTerminal() { if (!splitDir.value) split('vertical'); else term?.focus() }
function openBox() { inputBox.value = true; boxDraft.value = ''; nextTick(() => boxInp.value?.focus()) }
function runBox() {
  const c = boxDraft.value.trim(); inputBox.value = false
  if (c) sendInput(c + '\r')
  term?.focus()
}
async function copySel() {
  const sel = term?.getSelection() || ''
  try {
    await copyMasked(sel || term?.buffer.active.getLine(0)?.translateToString() || '')
    flash(sel ? $t('已复制选中文本') : $t('没有选中文本'))
  } catch { flash($t('浏览器未授权写入剪贴板')) }
}
async function pasteText() {
  try {
    const t = await navigator.clipboard.readText()
    if (t) sendInput(t.replace(/\r?\n/g, '\r'))
  } catch { flash($t('浏览器未授权读取剪贴板')) }
  term?.focus()
}

// ---- 真 PTY 会话 ----
async function openReal() {
  if (connecting.value) return
  const gen = openGuard.begin(), myClientId = newClientSessionId('local')
  clientSessionId = myClientId; pending.clear(); connecting.value = true
  try {
    if (!unlisten) {
      const off = await onLocalTerminalData(p => {
        if (p.client_session_id && p.client_session_id !== clientSessionId) return
        if (sessionId && p.session_id !== sessionId) return
        if (!sessionId) {
          if (p.client_session_id === clientSessionId) pending.push(p.data)
          return
        }
        term?.write(p.data)
        if (p.data.includes('[进程已完成]')) {
          connected.value = false; sessionId = ''; clientSessionId = ''; pending.clear()
        }
      })
      if (!openGuard.isCurrent(gen)) { off(); return } // 迟到 listener 立刻解除
      unlisten = off
    }
    const opened = await localTerminalOpen(rawOf(props.asset), term?.cols || 80, term?.rows || 24, myClientId)
    if (!openGuard.isCurrent(gen)) {
      // 打开前立即关闭/切资产：迟到 PTY 主动关闭，不接纳
      try { await localTerminalClose(opened.session_id) } catch {}
      return
    }
    sessionId = opened.session_id
    for (const data of pending.drain()) term?.write(data)
    shellName = opened.shell || cfg.value.shell || ''
    if (opened.work_dir && !panelDir.value) panelDir.value = opened.work_dir
    connected.value = true
    term?.focus()
  } catch (e) {
    if (!openGuard.isCurrent(gen)) return
    sessionId = ''; clientSessionId = ''; pending.clear(); connected.value = false
    term?.writeln($t('\x1b[31m本地终端启动失败：{0}\x1b[0m', [e]))
    term?.writeln($t('按任意键重试…'))
    flash($t('本地终端启动失败：') + e)
  } finally { if (openGuard.isCurrent(gen)) connecting.value = false }
}
async function closeReal() {
  const id = sessionId; sessionId = ''
  if (id) { try { await localTerminalClose(id) } catch {} }
}
function disconnect() {
  openGuard.invalidate(); clientSessionId = ''; pending.clear(); connecting.value = false
  if (!connected.value && !sessionId) return
  connected.value = false
  if (real.value) closeReal()
  term?.writeln($t('\r\n[进程已完成]'))
}
function reconnect() {
  if (real.value) { closeReal().then(() => { term?.writeln(''); openReal() }); return }
  connected.value = true; mockBanner()
}

// ---- 模拟 Shell（浏览器预览）----
function mockBanner() {
  term?.writeln('Last login: ' + new Date().toString().slice(0, 24) + ' on ttys000')
  term?.write(prompt())
}
function mockRun(cmd) {
  const [c, ...args] = cmd.split(/\s+/); const arg = args.join(' ')
  if (c === 'exit') { disconnect(); return }
  if (c === 'clear') { term.clear(); term.write(prompt()); return }
  if (c === 'cd') {
    mockCwd = !arg || arg === '~' ? '~' : arg.replace(/^['"]|['"]$/g, '')
    panelDir.value = mockCwd === '~' ? '/Users/user' : mockCwd
    if (filePanel.value) loadFiles(panelDir.value)
  }
  else if (c === 'pwd') term.writeln(mockCwd === '~' ? '/Users/user' : mockCwd)
  else if (c === 'ls') term.writeln('Applications  Desktop  Documents  Downloads  Library  Movies  Music  Pictures')
  else if (c === 'whoami') term.writeln('user')
  else if (c === 'date') term.writeln(new Date().toString())
  else if (c === 'echo') term.writeln(arg)
  else if (c === 'help') term.writeln($t('ls / pwd / whoami / date / echo <文本> / clear / exit'))
  else if (c) term.writeln(`zsh: command not found: ${c}`)
  term.write(prompt())
}
function onMockData(d) {
  if (!connected.value) return
  if (d === '\r') {
    term.write('\r\n'); const cmd = line.trim()
    if (cmd) hist.push(cmd)
    line = ''; histIdx = -1; mockRun(cmd)
  } else if (d === '\x7f') { if (line) { line = line.slice(0, -1); term.write('\b \b') } }
  else if (d === '\x03') { term.write('^C\r\n'); line = ''; term.write(prompt()) }
  else if (d === '\x1b[A') { if (hist.length) { histIdx = histIdx < 0 ? hist.length - 1 : Math.max(0, histIdx - 1); line = hist[histIdx]; term.write('\r\x1b[K' + prompt() + line) } }
  else if (d === '\x1b[B') { if (histIdx >= 0) { histIdx++; line = hist[histIdx] || ''; term.write('\r\x1b[K' + prompt() + line); if (histIdx >= hist.length) histIdx = -1 } }
  else if (d >= ' ' && !d.startsWith('\x1b')) { line += d; term.write(d) }
}

const lineTracker = createLineTracker()
let dangerPending = false
async function onData(d) {
  if (!connected.value) {
    if (!connecting.value && d && !d.startsWith('\x1b')) reconnect()
    return
  }
  if (real.value) {
    if (!sessionId || dangerPending) return
    // SAFE03：回车提交时分类当前行，危险/写命令确认后才发回车
    const submitted = lineTracker.feed(d)
    if (d === '\r' && submitted?.trim()) {
      dangerPending = true
      const ok = await confirmTerminalCommand(rawOf(props.asset), submitted.trim())
      dangerPending = false
      if (!ok) {
        localTerminalWrite(sessionId, '\x03').catch(() => {})
        flash($t('已取消，未执行')); return
      }
    }
    localTerminalWrite(sessionId, d).catch(e => flash($t('发送失败：') + e))
  } else onMockData(d)
}
function onTermKey(e) {
  if (e.type !== 'keydown') return true
  const k = e.key.toLowerCase()
  if (e.ctrlKey && !e.shiftKey && k === 'i') { openBox(); return false }
  if (e.ctrlKey && !e.shiftKey && k === 'w') { disconnect(); return false }
  if (e.ctrlKey && e.shiftKey) {
    if (k === 'c') { copySel(); return false }
    if (k === 'v') { pasteText(); return false }
    if (k === 'n') { newTerminal(); return false }
    if (k === 'r') { reconnect(); return false }
    if (k === 'l') { term?.clear(); return false }
    if (e.key === '+' || e.key === '=') { split('vertical'); return false }
    if (e.key === '_') { split('horizontal'); return false }
  }
  return true
}

function termTheme() {
  const dark = document.documentElement.dataset.theme === 'dark'
  return dark
    ? { background: 'rgba(0,0,0,0)', foreground: '#E0E0E0', cursor: '#919292', selectionBackground: '#6297E0' }
    : { background: 'rgba(0,0,0,0)', foreground: '#000000', cursor: '#929291', selectionBackground: '#6297E0' }
}
function syncStripeLineH() {
  try {
    const h = term?._core?._renderService?.dimensions?.css?.cell?.height
    if (h && hostRef.value) hostRef.value.style.setProperty('--term-line-h', `${h}px`)
  } catch {}
}
const renderer = createRendererManager(() => term, (m) => { note.value = m; setTimeout(() => { if (note.value === m) note.value = '' }, 4000) })
function applyTermSettings() {
  stripedOn.value = settingBool('appearance-terminal/终端显示/条纹背景')
  if (!term) return
  renderer.apply(settingBool('appearance-terminal/终端显示/WebGL 渲染'))
  term.options.letterSpacing = Math.max(0, settingNum('appearance-terminal/终端显示/终端间距', 0) || 0)
  term.options.fontFamily = fontStack(getAppSetting('appearance-terminal/终端显示/终端字体'))
  term.options.fontSize = parseFloat(getAppSetting('appearance-terminal/终端显示/终端字号')) || 13
  term.options.lineHeight = settingNum('appearance-terminal/终端显示/终端行高', 1) || 1
  term.options.theme = termTheme()
  try { fit?.fit() } catch {}
  syncStripeLineH()
}

function emitState() {
  if (props.embedded || !props.asset?.id) return
  dispatchEvent(new CustomEvent('lmdesk:db-state', { detail: {
    assetId: props.asset.id, dbs: [], db: '', cats: [], cat: '',
    breadcrumb: [{ icon: 'mdi-console', label: name.value + (splitDir.value ? ' (2)' : '') }],
    tabLabel: null, tabHidden: false,
  } }))
}
function onDocClick() { ctxMenu.value = null }

onMounted(() => {
  term = new Terminal({
    cursorBlink: true, allowTransparency: true,
    fontSize: parseFloat(getAppSetting('appearance-terminal/终端显示/终端字号')) || 13,
    fontFamily: fontStack(getAppSetting('appearance-terminal/终端显示/终端字体')),
    lineHeight: settingNum('appearance-terminal/终端显示/终端行高', 1) || 1,
    letterSpacing: Math.max(0, settingNum('appearance-terminal/终端显示/终端间距', 0) || 0),
    scrollback: 10000, theme: termTheme(),
  })
  fit = new FitAddon(); term.loadAddon(fit); term.open(hostRef.value)
  renderer.apply(settingBool('appearance-terminal/终端显示/WebGL 渲染'))
  const ff = fontStack(getAppSetting('appearance-terminal/终端显示/终端字体'))
  if (term.element) { term.element.style.fontFamily = ff; term.element.style.letterSpacing = '0' }
  fit.fit(); syncStripeLineH()
  term.onData(onData)
  term.attachCustomKeyEventHandler(onTermKey)
  term.onResize(({ cols, rows }) => {
    if (real.value && sessionId) localTerminalResize(sessionId, cols, rows).catch(() => {})
    syncStripeLineH()
  })
  ro = new ResizeObserver(() => { try { fit.fit(); syncStripeLineH() } catch {} })
  ro.observe(hostRef.value)
  offSettings = onSettingsChange(applyTermSettings)
  addEventListener('lmdesk:theme', applyTermSettings)
  addEventListener('click', onDocClick)
  emitState()
  panelDir.value = cfg.value.workDir || ''
  if (real.value) openReal()
  else { connected.value = true; shellName = cfg.value.shell || '/bin/zsh'; mockBanner(); term.focus() }
})
watch(() => props.asset?.raw?.id || props.asset?.id, async (id, oldId) => {
  if (id === oldId || !term) return
  openGuard.invalidate(); clientSessionId = ''; pending.clear(); connecting.value = false
  await closeReal(); connected.value = false; line = ''; hist = []; term.clear()
  panelDir.value = cfg.value.workDir || ''; files.value = []
  emitState()
  if (real.value) openReal()
  else { connected.value = true; mockBanner() }
})
// 场景链：告警/AI 的 open-terminal 预填排查命令（只填不回车）
function applyTerminalIntent(intent) {
  // 阶段 2 磁盘/传输本地目录：打开文件面板定位（真本地文件浏览器）
  if (intent?.kind === 'open-files' && intent.target?.path) {
    const mine = !intent.target?.assetId
      || String(intent.target.assetId) === String(props.asset?.id)
      || intent.target.assetId === 'builtin:local-terminal'
    if (!mine) return false
    filePanel.value = true
    loadFiles(intent.target.path)
    flash($t('已在文件面板打开 {0}', [intent.target.path]))
    return true
  }
  if (intent?.kind !== 'open-terminal' || !intent.payload?.command) return false
  const mine = !intent.target?.assetId
    || String(intent.target.assetId) === String(props.asset?.id)
  if (!mine) return false
  const cmd = String(intent.payload.command).replace(/[\r\n]+/g, ' ')
  let tries = 0
  const fill = () => {
    if (connected.value || !real.value) {
      sendInput(cmd)
      flash($t('已预填排查命令，确认后回车执行'))
      term?.focus()
    } else if (++tries < 20) setTimeout(fill, 300)
  }
  fill()
  return true
}
function onTerminalIntent(e) {
  if (applyTerminalIntent(e.detail?.intent)) e.detail.ack?.()
}
onMounted(() => {
  addEventListener('lmdesk:intent', onTerminalIntent)
  const pending = takePendingIntent({ kinds: ['open-terminal', 'open-files'],
    assetId: props.asset?.id })
  if (pending && markIntentConsumed(pending.id)) applyTerminalIntent(pending)
})
onUnmounted(() => removeEventListener('lmdesk:intent', onTerminalIntent))
onUnmounted(() => {
  openGuard.invalidate(); clientSessionId = ''; pending.clear()
  removeEventListener('lmdesk:theme', applyTermSettings)
  removeEventListener('click', onDocClick)
  offSettings?.(); ro?.disconnect()
  if (unlisten) unlisten()
  closeReal()
  term?.dispose()
})
</script>
<style scoped>
.lt{display:flex;flex-direction:column;height:100%;min-height:0;position:relative;background:var(--surface)}
.term-wrap{flex:1;min-height:0;display:flex}
.term-wrap.vertical{flex-direction:column}
.term-main{flex:1;min-width:0;min-height:0;display:flex;position:relative}
.term-host{flex:1;min-width:0;min-height:0;padding:2px 4px;overflow:hidden;position:relative;background-color:var(--surface)}
.term-host.striped{
  background-color:var(--surface);
  background-image:repeating-linear-gradient(to bottom,
    var(--surface) 0,var(--surface) var(--term-line-h,17.5px),
    var(--terminal) var(--term-line-h,17.5px),var(--terminal) calc(var(--term-line-h,17.5px)*2));
  background-position:0 2px}
.ai-sel{position:fixed;z-index:60}
.term-host :deep(.xterm){
  height:100%;
  font-family:var(--terminal-font,Menlo,Monaco,ui-monospace,Consolas,monospace)!important;
  letter-spacing:0!important}
.term-host :deep(.xterm-viewport){background-color:transparent!important}
.term-host :deep(.xterm-screen){background-color:transparent}
.term-host :deep(.xterm-width-cache-measure-container),
.term-host :deep(.xterm-char-measure-element){
  font-family:var(--terminal-font,Menlo,Monaco,ui-monospace,Consolas,monospace)!important;
  letter-spacing:0!important;font-kerning:none!important}
.term-host :deep(textarea.xterm-helper-textarea:focus),
.term-host :deep(textarea.xterm-helper-textarea:focus-visible){outline:none!important;box-shadow:none!important}
.split-pane{flex:1;min-width:0;min-height:0;display:flex}
.term-wrap.horizontal .split-pane{border-left:1px solid var(--border-soft)}
.term-wrap.vertical .split-pane{border-top:1px solid var(--border-soft)}
.split-pane .lt{flex:1;min-width:0}
.file-toggle{position:absolute;top:6px;right:8px;z-index:20;display:inline-flex;padding:4px;border-radius:4px;color:var(--muted);background:transparent;border:none;cursor:pointer}
.file-toggle:hover{color:var(--text);background:var(--hover)}
.file-panel{width:260px;flex:none;display:flex;flex-direction:column;min-height:0;border-left:1px solid var(--border-soft);background:var(--surface)}
.fp-head{display:flex;align-items:center;gap:2px;height:32px;padding:0 6px;border-bottom:1px solid var(--border-soft)}
.fp-path{flex:1;min-width:0;font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.fp-btn{display:inline-flex;padding:3px;border-radius:4px;color:var(--muted);background:none;border:none;cursor:pointer}
.fp-btn:hover{color:var(--text);background:var(--hover)}
.fp-err{padding:8px 10px;font-size:12px;color:var(--danger);word-break:break-all}
.fp-list{flex:1;overflow:auto;padding:4px}
.fp-item{display:flex;align-items:center;gap:6px;padding:4px 6px;border-radius:4px;font-size:12.5px;cursor:pointer}
.fp-item:hover{background:var(--hover)}
.fp-dir-icon{color:var(--primary)}
.fp-name{flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.fp-size{color:var(--muted);font-size:11px;flex:none}
.fp-empty{padding:16px;text-align:center;color:var(--muted);font-size:12px}
.term-notice{position:absolute;left:50%;bottom:18px;transform:translateX(-50%);background:var(--text);color:var(--bg);padding:7px 14px;border-radius:4px;font-size:12px;box-shadow:var(--shadow);z-index:50;white-space:nowrap}
.lm-menu .mi.danger{color:var(--danger)}
.cmd-mask{position:fixed;inset:0;background:rgba(0,0,0,.32);display:flex;align-items:center;justify-content:center;z-index:200}
.cmd-dialog{width:min(640px,90vw);background:var(--surface);border-radius:8px;box-shadow:var(--shadow);padding:16px;display:flex;flex-direction:column;gap:12px}
.cmd-title{font-size:13px;font-weight:600}
.cmd-actions{display:flex;justify-content:flex-end;gap:8px}
</style>
