// 自动更新（Tauri updater 插件 → GitHub Releases latest.json）。
// 检查/下载/安装走插件，签名校验在 Rust 侧按 tauri.conf.json 的 pubkey 做；
// 浏览器预览没有插件，返回模拟结果不崩。依赖可注入便于单测。
import { inTauriEnv } from './invoke.js'

export const RELEASES_URL = 'https://github.com/xiaoyi0523/LmDesk/releases'

/** 下载进度百分比（总大小未知时返回 null，界面显示已下载字节）。 */
export function progressPercent(downloaded, total) {
  if (!total || total <= 0) return null
  return Math.min(100, Math.floor((downloaded / total) * 100))
}

export function formatBytes(n) {
  if (!Number.isFinite(n) || n < 0) return '0 B'
  if (n < 1024) return `${n} B`
  const units = ['KB', 'MB', 'GB']
  let v = n / 1024
  let i = 0
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++ }
  return `${v.toFixed(v >= 100 ? 0 : 1).replace(/\.0$/, '')} ${units[i]}`
}

/** 把插件 Update 对象归一成界面模型；null 表示已是最新。 */
export function normalizeUpdate(update) {
  if (!update) return null
  return {
    version: update.version || '',
    currentVersion: update.currentVersion || '',
    date: update.date || '',
    notes: update.body || '',
    raw: update,
  }
}

async function defaultCheck() {
  const { check } = await import('@tauri-apps/plugin-updater')
  return check({ timeout: 30000 })
}

/**
 * 检查更新。返回 { status:'latest'|'available'|'preview', update? }；
 * 网络/签名/清单错误向上抛，由界面友好提示（不吞错假装最新）。
 */
export async function checkForUpdate(deps = {}) {
  const inTauri = deps.inTauri ?? inTauriEnv()
  if (!inTauri) return { status: 'preview', update: null }
  const check = deps.check || defaultCheck
  const update = normalizeUpdate(await check())
  return update ? { status: 'available', update } : { status: 'latest', update: null }
}

/**
 * 下载并安装。onProgress({downloaded,total,percent,finished}) 实时回调；
 * 装完不自动重启，界面提示用户点「立即重启」（relaunchApp）。
 */
export async function downloadAndInstall(update, onProgress = () => {}) {
  const raw = update?.raw || update
  if (!raw || typeof raw.downloadAndInstall !== 'function')
    throw new Error('更新对象已失效，请重新检查更新')
  let downloaded = 0
  let total = 0
  await raw.downloadAndInstall((event) => {
    if (event.event === 'Started') {
      total = event.data?.contentLength || 0
      onProgress({ downloaded, total, percent: progressPercent(downloaded, total), finished: false })
    } else if (event.event === 'Progress') {
      downloaded += event.data?.chunkLength || 0
      onProgress({ downloaded, total, percent: progressPercent(downloaded, total), finished: false })
    } else if (event.event === 'Finished') {
      onProgress({ downloaded, total: total || downloaded, percent: 100, finished: true })
    }
  })
  return { downloaded, total }
}

/** 关闭未安装的更新资源（放弃更新时调用，失败忽略）。 */
export async function closeUpdate(update) {
  try { await (update?.raw || update)?.close?.() } catch { /* 资源已释放 */ }
}

/** 安装完成后重启应用（process 插件 relaunch）。 */
export async function relaunchApp(deps = {}) {
  const inTauri = deps.inTauri ?? inTauriEnv()
  if (!inTauri) return false
  const relaunch = deps.relaunch || (await import('@tauri-apps/plugin-process')).relaunch
  await relaunch()
  return true
}
