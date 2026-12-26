// 文件操作共享工具：ShellView 文件面板与 Ftp 双栏共用。
// 选择器走 Tauri dialog 插件（桌面壳）；浏览器预览降级为原生 input /
// 目录选择说明，绝不 prompt 手输路径、不写死 ~/Downloads。
import { inTauriEnv, settingGet, settingSet } from './tauri.js'
import { t as $t } from '../locales/index.js'
import { storage } from '../utils/storage.js'
import { maskForCurrentExit } from '../components/safety/safety-runtime.js'

export const ARCHIVE_RE = /\.(tar\.gz|tgz|tar\.bz2|tbz2?|tar\.xz|txz|tar|zip|gz|bz2|xz)$/i
export const isArchive = (name) => ARCHIVE_RE.test(name || '')

// 由保存名称扩展名识别压缩格式（参考实现压缩弹窗只有保存名称输入）
export function formatFromSaveName(name) {
  const n = String(name || '').trim().toLowerCase()
  if (/\.(tar\.gz|tgz)$/.test(n)) return 'tar.gz'
  if (/\.(tar\.bz2|tbz2?)$/.test(n)) return 'tar.bz2'
  if (/\.(tar\.xz|txz)$/.test(n)) return 'tar.xz'
  if (/\.tar$/.test(n)) return 'tar'
  if (/\.zip$/.test(n)) return 'zip'
  if (/\.gz$/.test(n)) return 'gz'
  if (/\.bz2$/.test(n)) return 'bz2'
  if (/\.xz$/.test(n)) return 'xz'
  return null
}
export const FORMAT_EXT = { 'tar.gz': 'tar.gz', 'tar.bz2': 'tar.bz2', 'tar.xz': 'tar.xz', tar: 'tar', zip: 'zip', gz: 'gz', bz2: 'bz2', xz: 'xz' }

// 同目录粘贴/重名自动改名：name -> name-1 -> name-2（扩展名保留在后）
export function uniqueName(name, existing) {
  const set = existing instanceof Set ? existing : new Set(existing || [])
  if (!set.has(name)) return name
  const dot = name.lastIndexOf('.')
  const stem = dot > 0 ? name.slice(0, dot) : name
  const ext = dot > 0 ? name.slice(dot) : ''
  for (let i = 1; ; i++) {
    const cand = `${stem}-${i}${ext}`
    if (!set.has(cand)) return cand
  }
}
export const baseName = (p) => String(p || '').replace(/[\\/]+$/, '').split(/[\\/]/).pop() || ''
export const joinRemote = (dir, name) => (!dir || dir === '/' ? '/' + name : dir.replace(/\/+$/, '') + '/' + name)
export const joinLocal = (dir, name) => {
  if (!dir) return name
  const sep = dir.includes('\\') && !dir.includes('/') ? '\\' : '/'
  return dir.replace(/[\\/]+$/, '') + sep + name
}

export async function copyText(t) {
  const out = maskForCurrentExit(t, 'copy')
  try { await navigator.clipboard.writeText(out); return true } catch {
    const ta = document.createElement('textarea')
    ta.value = out; ta.style.position = 'fixed'; ta.style.opacity = '0'
    document.body.appendChild(ta); ta.select()
    let ok = false
    try { ok = document.execCommand('copy') } catch { /* 剪贴板不可用 */ }
    ta.remove()
    return ok
  }
}

// ---- 本地选择器（Tauri dialog；浏览器预览降级）----
// 返回 {path} | {cancelled:true} | {preview:true, name?}（预览无法拿到真实路径）
async function tauriOpen(opts) {
  const { open } = await import('@tauri-apps/plugin-dialog')
  const picked = await open(opts)
  if (!picked) return { cancelled: true }
  return { path: Array.isArray(picked) ? picked[0] : picked }
}
function browserPick({ directory = false } = {}) {
  return new Promise((resolve) => {
    const input = document.createElement('input')
    input.type = 'file'
    if (directory) input.webkitdirectory = true
    input.style.display = 'none'
    document.body.appendChild(input)
    let done = false
    const finish = (v) => { if (!done) { done = true; input.remove(); resolve(v) } }
    input.addEventListener('change', () => {
      const f = input.files?.[0]
      // 浏览器拿不到本地真实路径，只能说明降级，不能假装已选到可上传路径
      finish(f ? { preview: true, name: directory ? (f.webkitRelativePath || f.name).split('/')[0] : f.name } : { cancelled: true })
    })
    input.addEventListener('cancel', () => finish({ cancelled: true }))
    input.click()
  })
}
export async function pickLocalFile(title = $t('选择要上传的文件')) {
  if (inTauriEnv()) return tauriOpen({ title, multiple: false, directory: false })
  return browserPick()
}
export async function pickLocalDir(title = $t('选择文件夹')) {
  if (inTauriEnv()) return tauriOpen({ title, multiple: false, directory: true })
  return browserPick({ directory: true })
}
// 下载目标：选目录（文件落到 目录/文件名；文件夹落到 目录/文件夹名）
export async function pickDownloadDir(title = $t('选择下载保存目录')) {
  if (inTauriEnv()) return tauriOpen({ title, multiple: false, directory: true })
  // 浏览器预览无法选本地目录落盘，明确降级说明（调用方 flash 提示）
  return { preview: true }
}

// ---- 收藏路径持久化：localStorage 即时 + 设置存储（setting_get/set）双写 ----
const FAV_KEY = 'lmdesk:fav-paths'
export function loadFavPaths(assetKey) {
  const all = storage.read(FAV_KEY, {},
    { validate: (v) => !!v && typeof v === 'object' && !Array.isArray(v) })
  return Array.isArray(all[assetKey]) ? all[assetKey] : []
}
export async function loadFavPathsRemote(assetKey) {
  const local = loadFavPaths(assetKey)
  if (!inTauriEnv()) return local
  try {
    const raw = await settingGet(FAV_KEY)
    if (raw) {
      const all = JSON.parse(raw)
      if (Array.isArray(all[assetKey])) return all[assetKey]
    }
  } catch { /* 设置存储不可用时用 localStorage */ }
  return local
}
export function loadAllFavPaths() {
  return storage.read(FAV_KEY, {},
    { validate: (v) => !!v && typeof v === 'object' && !Array.isArray(v) })
}
export function saveFavPaths(assetKey, paths) {
  const all = storage.read(FAV_KEY, {},
    { validate: (v) => !!v && typeof v === 'object' && !Array.isArray(v) })
  all[assetKey] = paths
  storage.write(FAV_KEY, all)
  if (inTauriEnv()) settingSet(FAV_KEY, JSON.stringify(all)).catch(() => {})
}

// 浏览器预览模拟传输：进度推进 + 可取消（轮询 _cancelRequested）
export function mockTransferRun(total = 8 * 1024 * 1024, ms = 6000) {
  return (transferId, task) => new Promise((resolve, reject) => {
    task.total = total
    const t0 = Date.now()
    const timer = setInterval(() => {
      if (task._cancelRequested) { clearInterval(timer); reject(new Error($t('传输已取消'))); return }
      const p = Math.min(1, (Date.now() - t0) / ms)
      task.transferred = Math.round(total * p)
      task.speed = total / (ms / 1000)
      if (p >= 1) { clearInterval(timer); resolve(total) }
    }, 150)
  })
}
