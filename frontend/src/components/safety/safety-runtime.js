// 安全运行时（SAFE02/03/05/06）：脱敏策略持久化、变更预览确认总线、
// 写前快照本地存储、终端行追踪。纯逻辑在 safety.js，本文件管状态与副作用。
import { t as $t } from '../../locales/index.js'
import {
  defaultPrivacyPolicy, defaultProtectionPolicy, maskTextForExit,
  classifyCommand, basePreview, assetEnvOf, targetLabel, RECOVERY_NOTES,
} from './safety.js'

const PRIVACY_KEY = 'lmdesk-privacy-policy'
const SNAPSHOT_KEY = 'lmdesk-change-snapshots'
const SNAPSHOT_CAP = 100
const SNAPSHOT_BYTES_CAP = 256 * 1024

function lsGet(key, fallback) {
  try { return JSON.parse(localStorage.getItem(key) || 'null') ?? fallback }
  catch { return fallback }
}
function lsSet(key, value) {
  try { localStorage.setItem(key, JSON.stringify(value)); return true }
  catch { return false }
}

// ---------- SAFE05 脱敏策略（审计面板开关 <-> 四出口消费） ----------
let privacyCache = null
export function loadPrivacy() {
  if (!privacyCache) privacyCache = { ...defaultPrivacyPolicy(), ...lsGet(PRIVACY_KEY, {}) }
  return privacyCache
}
export function savePrivacy(policy) {
  privacyCache = { ...defaultPrivacyPolicy(), ...policy }
  lsSet(PRIVACY_KEY, privacyCache)
  if (typeof dispatchEvent === 'function') {
    dispatchEvent(new CustomEvent('lmdesk:privacy-changed', { detail: { ...privacyCache } }))
  }
  return privacyCache
}
export const maskForCurrentExit = (text, exit) => maskTextForExit(text, exit, loadPrivacy())
/** 复制出口统一入口：按 copy 策略脱敏后写剪贴板 */
export async function copyMasked(text) {
  const out = maskForCurrentExit(text, 'copy')
  await navigator.clipboard.writeText(out)
  return out
}

// ---------- SAFE02/03 变更预览确认总线 ----------
// App.vue 挂 SafetyConfirmHost 监听 lmdesk:change-preview 并渲染
// ChangePreviewDialog；无宿主（单测/嵌入）时降级为 confirm() 文本摘要，
// 无 confirm 的环境（node 单测）视为通过，取消一律返回 false 无写入。
let hostReady = false
export const setConfirmHostReady = (v) => { hostReady = !!v }
export function previewSummaryText({ action, target, preview, recoverySupport }) {
  const lines = [$t('高风险操作确认：{0}', [target || preview?.assetName || ''])]
  if (preview?.summary) lines.push(preview.summary)
  if (preview?.database || preview?.table) {
    lines.push($t('目标：{0}', [[preview.database, preview.schema, preview.table].filter(Boolean).join(' / ')]))
  }
  for (const c of (preview?.changes || []).slice(0, 10)) {
    lines.push(`${c.field}: ${c.before ?? 'NULL'} -> ${c.after ?? 'NULL'}`)
  }
  lines.push(preview?.estimatedRows == null
    ? $t('预计影响行数未知') : $t('预计影响 {0} 行', [preview.estimatedRows]))
  if (preview?.deleteCount) lines.push($t('删除 {0} 行', [preview.deleteCount]))
  if (preview?.deleteCount === null) lines.push($t('删除行数未知'))
  lines.push($t(RECOVERY_NOTES[recoverySupport || 'unsupported']))
  lines.push($t('确定执行吗？取消则不写入。'))
  return maskForCurrentExit(lines.join('\n'), 'screen')
}
export function requestChangePreview(req) {
  if (hostReady && typeof dispatchEvent === 'function') {
    return new Promise((resolve) => {
      dispatchEvent(new CustomEvent('lmdesk:change-preview', { detail: { ...req, resolve } }))
    })
  }
  if (typeof globalThis.confirm === 'function') {
    return Promise.resolve(!!globalThis.confirm(previewSummaryText(req)))
  }
  return Promise.resolve(true)
}

// ---------- SAFE06 写前快照（本地存储，审计面板查看/恢复） ----------
export function listSnapshots() {
  const list = lsGet(SNAPSHOT_KEY, [])
  return Array.isArray(list) ? list : []
}
export function saveSnapshot(snapshot) {
  if (!snapshot) return null
  const entry = {
    id: snapshot.id || `snap-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`,
    createdAt: Date.now(), status: 'pending', recoverable: snapshot.recoverable !== false,
    ...snapshot,
  }
  const bytes = new TextEncoder().encode(JSON.stringify(entry)).length
  if (bytes > SNAPSHOT_BYTES_CAP) {
    // 超限不落大对象：保留记录并明示不可自动恢复，避免撑爆本地存储
    entry.recoverable = false
    entry.note = $t('快照内容超过 {0}KB 上限，未保存原值，无法自动恢复', [SNAPSHOT_BYTES_CAP / 1024])
    entry.before = null; entry.after = null
    delete entry.restoreSql; delete entry.beforeLines; delete entry.afterLines
  }
  const list = [entry, ...listSnapshots()].slice(0, SNAPSHOT_CAP)
  if (!lsSet(SNAPSHOT_KEY, list)) {
    // 存储满：砍半重试一次，仍失败则如实标不可恢复
    if (!lsSet(SNAPSHOT_KEY, list.slice(0, Math.ceil(list.length / 2)))) {
      entry.recoverable = false
      entry.note = $t('本地存储写入失败，快照未保存，无法自动恢复')
    }
  }
  if (typeof dispatchEvent === 'function') {
    dispatchEvent(new CustomEvent('lmdesk:snapshots-changed', { detail: entry.id }))
  }
  return entry
}
export function updateSnapshot(id, patch) {
  const list = listSnapshots()
  const i = list.findIndex(s => s.id === id)
  if (i < 0) return null
  list[i] = { ...list[i], ...patch }
  lsSet(SNAPSHOT_KEY, list)
  if (typeof dispatchEvent === 'function') {
    dispatchEvent(new CustomEvent('lmdesk:snapshots-changed', { detail: id }))
  }
  return list[i]
}
export function deleteSnapshot(id) {
  lsSet(SNAPSHOT_KEY, listSnapshots().filter(s => s.id !== id))
}

// ---------- SAFE03 终端危险命令拦截 ----------
// 交互式终端逐键直发 PTY，命令在回车时才执行：追踪当前行，
// 回车命中 dangerous/write 时先确认，取消发 Ctrl-C 清行、命令不执行。
export function createLineTracker() {
  let line = ''
  return {
    get line() { return line },
    reset() { line = '' },
    /** 返回提交的整行命令（回车时），其余返回 null */
    feed(data) {
      const d = String(data || '')
      if (d === '\r' || d === '\n') { const cmd = line; line = ''; return cmd }
      if (d === '\x7f' || d === '\b') { line = line.slice(0, -1); return null }
      if (d === '\x03' || d === '\x15') { line = ''; return null }
      if (d.length === 1 && d >= ' ') line += d
      else if (d.length > 1 && !d.startsWith('\x1b')) line += d.replace(/[\r\n]/g, '')
      return null
    },
  }
}
/** 危险/写命令弹统一确认；read 直通。返回 true 才可发送执行。 */
export async function confirmTerminalCommand(asset, command, entrypoint = 'terminal') {
  const { level, hits } = classifyCommand(command)
  if (level === 'read') return true
  const preview = basePreview(asset || {}, {
    summary: hits.length
      ? $t('危险命令（{0}）：{1}', [hits.join('、'), String(command).slice(0, 220)])
      : $t('写命令：{0}', [String(command).slice(0, 220)]),
    changes: [{ field: $t('命令'), before: null, after: String(command).slice(0, 300) }],
    filter: String(command),
  })
  return requestChangePreview({
    action: 'terminal_command', env: assetEnvOf(asset || {}),
    target: targetLabel(asset || {}), preview, recoverySupport: 'unsupported',
    policy: defaultProtectionPolicy(),
  })
}
