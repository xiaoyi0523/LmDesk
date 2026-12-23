// 安全运行时（SAFE02/03/05/06）：脱敏策略持久化、变更预览确认总线、
// 写前快照本地存储、终端行追踪。纯逻辑在 safety.js，本文件管状态与副作用。
import { t as $t } from '../../locales/index.js'
import {
  defaultPrivacyPolicy, defaultProtectionPolicy, maskTextForExit,
  classifyCommand, basePreview, assetEnvOf, targetLabel, RECOVERY_NOTES,
} from './safety.js'
import { guardGet, guardSet, guardCached } from '../../api/guard-state.js'
import { invoke, inTauriEnv } from '../../api/invoke.js'

// ---------- SAFE05 脱敏策略（审计面板开关 <-> 四出口消费） ----------
let privacyCache = null
export async function warmPrivacy() {
  const saved = await guardGet('privacy_policy', null).catch(() => null)
  privacyCache = { ...defaultPrivacyPolicy(), ...(saved || {}) }
  return privacyCache
}
export function loadPrivacy() {
  if (!privacyCache) {
    privacyCache = { ...defaultPrivacyPolicy(),
      ...(guardCached('privacy_policy', {}) || {}) }
    warmPrivacy().catch(() => {})
  }
  return privacyCache
}
export async function savePrivacy(policy) {
  privacyCache = { ...defaultPrivacyPolicy(), ...policy }
  await guardSet('privacy_policy', privacyCache)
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
export function previewSummaryText({ target, preview, recoverySupport }) {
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

// ---------- SAFE06 写前快照（加密落连接库，35/39） ----------
// 超限后端明确拒绝（不留假快照）；旧 localStorage 快照首次列出时迁移。
let snapshotCache = []
async function migrateLegacySnapshots() {
  let raw
  try { raw = localStorage.getItem('lmdesk-change-snapshots') } catch { return }
  if (!raw) return
  let list
  try { list = JSON.parse(raw) } catch { return }
  for (const snap of Array.isArray(list) ? list : []) {
    await invoke('snapshot_save', {
      id: snap.id || '', title: snap.action || snap.title || '旧快照',
      assetId: String(snap.assetId || ''), payload: snap,
    }).catch(() => null)
  }
  try { localStorage.removeItem('lmdesk-change-snapshots') } catch { /* 下次再清 */ }
}
export async function listSnapshots() {
  if (!inTauriEnv()) return snapshotCache
  await migrateLegacySnapshots()
  const metas = await invoke('snapshot_list')
  const out = []
  for (const meta of metas || []) {
    const payload = await invoke('snapshot_get', { id: meta.id }).catch(() => null)
    out.push({ ...(payload || {}), id: meta.id, createdAt: meta.created_at * 1000,
      status: meta.status, bytes: meta.bytes, hash: meta.hash,
      // R01/R03：尊重快照自身 recoverable（未结算/身份未证明时为 false），
      // 不再有 payload 就一律显示可恢复
      recoverable: !!payload && payload.recoverable !== false
        && payload.settled !== false })
  }
  snapshotCache = out
  return out
}
export function cachedSnapshots() { return snapshotCache }
export async function saveSnapshot(snapshot) {
  if (!snapshot) return null
  const entry = {
    id: snapshot.id || `snap-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`,
    createdAt: Date.now(), status: 'pending', recoverable: snapshot.recoverable !== false,
    ...snapshot,
  }
  if (inTauriEnv()) {
    const meta = await invoke('snapshot_save', {
      id: entry.id, title: entry.action || entry.title || '',
      assetId: String(entry.assetId || ''), payload: entry,
    })
    entry.bytes = meta.bytes
    entry.hash = meta.hash
  }
  snapshotCache = [entry, ...snapshotCache.filter(x => x.id !== entry.id)]
  if (typeof dispatchEvent === 'function') {
    dispatchEvent(new CustomEvent('lmdesk:snapshots-changed', { detail: entry.id }))
  }
  return entry
}
export async function updateSnapshot(id, patch) {
  const i = snapshotCache.findIndex(s => s.id === id)
  if (i >= 0) snapshotCache[i] = { ...snapshotCache[i], ...patch }
  if (inTauriEnv() && patch.status) {
    // 状态经恢复执行/删除维护；此处仅同步展示状态到快照 payload
    const payload = await invoke('snapshot_get', { id }).catch(() => null)
    if (payload) {
      await invoke('snapshot_save', {
        id, title: payload.action || '', assetId: String(payload.assetId || ''),
        payload: { ...payload, ...patch },
      }).catch(() => null)
    }
  }
  if (typeof dispatchEvent === 'function') {
    dispatchEvent(new CustomEvent('lmdesk:snapshots-changed', { detail: id }))
  }
  return snapshotCache[i] || null
}
export async function deleteSnapshot(id) {
  snapshotCache = snapshotCache.filter(s => s.id !== id)
  if (inTauriEnv()) await invoke('snapshot_delete', { id })
}
export async function snapshotUsage() {
  if (!inTauriEnv()) return { count: snapshotCache.length, bytes: 0, near_limit: false }
  return invoke('snapshot_usage')
}

// ---------- SAFE03 终端危险命令拦截 ----------
// 交互式终端逐键直发 PTY，命令在回车时才执行：追踪当前行，
// 回车命中 dangerous/write 时先确认，取消发 Ctrl-C 清行、命令不执行。
export function createLineTracker() {
  // 输入状态机：光标位置、Ctrl-A/E/U/K/W、方向键、Home/End/Delete、
  // bracketed paste（ESC[200~ ... ESC[201~）整段入行不误提交。
  let line = ''
  let cursor = 0
  let inPaste = false
  const insert = (text) => {
    line = line.slice(0, cursor) + text + line.slice(cursor)
    cursor += text.length
  }
  return {
    get line() { return line },
    get cursor() { return cursor },
    reset() { line = ''; cursor = 0; inPaste = false },
    /** OSC 133 A/B：新提示符/命令开始，重置行追踪 */
    promptStart() { line = ''; cursor = 0 },
    feed(data) {
      const d = String(data || '')
      if (d.includes('\x1b[200~')) inPaste = true
      if (d.includes('\x1b[201~')) {
        const text = d.replaceAll('\x1b[200~', '').replaceAll('\x1b[201~', '').replace(/[\r\n]/g, ' ')
        insert(text)
        inPaste = false
        return null
      }
      if (inPaste) { insert(d.replace(/[\r\n]/g, ' ')); return null }
      if (d === '\r' || d === '\n') { const cmd = line; line = ''; cursor = 0; return cmd }
      if (d === '\x7f' || d === '\b') {
        if (cursor > 0) { line = line.slice(0, cursor - 1) + line.slice(cursor); cursor-- }
        return null
      }
      if (d === '\x03' || d === '\x15') { line = ''; cursor = 0; return null } // Ctrl-C/U
      if (d === '\x01') { cursor = 0; return null } // Ctrl-A
      if (d === '\x05') { cursor = line.length; return null } // Ctrl-E
      if (d === '\x0b') { line = line.slice(0, cursor); return null } // Ctrl-K
      if (d === '\x17') { // Ctrl-W 删前一词
        const before = line.slice(0, cursor).replace(/\s+$/, '')
        const cut = before.lastIndexOf(' ')
        line = before.slice(0, cut + 1) + line.slice(cursor)
        cursor = cut + 1
        return null
      }
      if (d === '\x1b[D') { cursor = Math.max(0, cursor - 1); return null }
      if (d === '\x1b[C') { cursor = Math.min(line.length, cursor + 1); return null }
      if (d === '\x1b[H' || d === '\x1bOH' || d === '\x1b[1~') { cursor = 0; return null }
      if (d === '\x1b[F' || d === '\x1bOF' || d === '\x1b[4~') { cursor = line.length; return null }
      if (d === '\x1b[3~') { line = line.slice(0, cursor) + line.slice(cursor + 1); return null }
      if (d.startsWith('\x1b')) return null // 其余转义序列不入行（上下历史由 shell 回显，靠 OSC133 对齐）
      if (d.length >= 1 && ![...d].some(ch => ch.charCodeAt(0) <= 0x1f)) insert(d.replace(/[\r\n]/g, ''))
      return null
    },
  }
}
/** OSC 133 解析：A 提示符开始 B 命令开始 C 输出开始 D;exit 结束 */
export function parseOsc133(data) {
  const marks = []
  // OSC 133 标记：ESC ] 133 ; <A|B|C|D> [;exit] 以 BEL 或 ESC\ 结束
  for (const part of String(data || '').split('\x1b]133;').slice(1)) {
    const m = part.match(/^([ABCD])(?:;(\d+))?/)
    if (!m) continue
    const rest = part.slice(m[0].length)
    if (!rest.startsWith('\x07') && !rest.startsWith('\x1b\\')) continue
    marks.push({ kind: m[1], exitCode: m[2] !== undefined ? Number(m[2]) : null })
  }
  return marks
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
  const approved = await requestChangePreview({
    action: 'terminal_command', env: assetEnvOf(asset || {}),
    target: targetLabel(asset || {}), preview, recoverySupport: 'unsupported',
    policy: defaultProtectionPolicy(),
  })
  // 审计：危险/写命令确认结果落审计（失败不阻断已确认操作，但可见）
  try {
    if (inTauriEnv()) await invoke('audit_append', { entry: {
      entrypoint: entrypoint || 'terminal',
      action: `terminal_command:${level}`,
      result: approved ? 'completed' : 'cancelled',
      target: targetLabel(asset || {}),
      asset_id: asset?.id || '', asset_name: asset?.name || '',
      detail: JSON.stringify({ level, hits, command: String(command).slice(0, 300) }),
    } })
  } catch (e) { console.warn('审计写入失败', e) }
  return approved
}
