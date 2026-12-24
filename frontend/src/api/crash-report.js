// 前端崩溃收集：window error / unhandledrejection / Vue errorHandler。
// 桌面版经 crash_log_report_frontend 落本地盘（后端再脱敏一次）；
// 浏览器预览只存 localStorage 环形缓冲模拟，绝不联网上报。
// 同一错误 5 秒内去重；单次会话上限可配置（localStorage
// lmdesk-crash-max，默认 200），后端按大小轮转，不再 20 条截断丢关键错误。
import { t as $t } from '../locales/index.js'
import { invoke, inTauriEnv } from './invoke.js'

export function crashMaxPerSession(storage) {
  try {
    const store = storage || (typeof localStorage !== 'undefined' ? localStorage : null)
    const n = Number(store?.getItem('lmdesk-crash-max'))
    return Number.isFinite(n) && n > 0 ? Math.min(n, 5000) : 200
  } catch { return 200 }
}
const DEDUPE_MS = 5000
const PREVIEW_KEY = 'lmdesk-crash-preview'
const PREVIEW_MAX = 200

let installed = false
let sentCount = 0
const recent = new Map() // 指纹 -> 时间戳

/** 前端先脱一遍（后端落盘前还会再脱）：key=value、Bearer、URL 凭据。 */
export function redactText(text) {
  return String(text ?? '')
    // Bearer 先脱：否则 authorization: Bearer xxx 只会把 Bearer 当值脱掉、漏掉令牌
    .replace(/Bearer\s+[A-Za-z0-9._~+/=-]{8,}/g, 'Bearer ***已脱敏***')
    .replace(/(password|passwd|pwd|token|secret|api[_-]?key|authorization|cookie|private[_-]?key)(\s*[:=]\s*)("[^"]*"|'[^']*'|[^\s,;}&]+)/gi,
      '$1$2***已脱敏***')
    .replace(/([a-z][a-z0-9+.-]*:\/\/)[^/@\s]+:[^/@\s]+@/gi, '$1***已脱敏***@')
    .replace(/\b(ghp_|github_pat_|sk-)[A-Za-z0-9_-]{8,}/g, '***已脱敏***')
}

/** 把任意错误值归一成 {kind,message,stack}。 */
export function formatError(kind, err) {
  if (err instanceof Error)
    return { kind, message: err.message || String(err), stack: err.stack || '' }
  if (typeof err === 'string') return { kind, message: err, stack: '' }
  try { return { kind, message: JSON.stringify(err) ?? String(err), stack: '' } }
  catch { return { kind, message: String(err), stack: '' } }
}

function shouldSend(fingerprint, now = Date.now()) {
  if (sentCount >= crashMaxPerSession()) return false
  const last = recent.get(fingerprint)
  if (last && now - last < DEDUPE_MS) return false
  recent.set(fingerprint, now)
  if (recent.size > 100) recent.clear()
  return true
}

/** 上报一条前端错误（本地落盘/预览缓冲）。deps 可注入便于单测。 */
export async function reportCrash(kind, err, deps = {}) {
  const { message, stack } = formatError(kind, err)
  const fingerprint = `${kind}:${message}`.slice(0, 300)
  if (!shouldSend(fingerprint, deps.now)) return false
  sentCount++
  const payload = {
    kind,
    message: redactText(message).slice(0, 4000),
    stack: redactText(stack).slice(0, 16000),
    url: deps.url ?? (typeof location !== 'undefined' ? location.href : ''),
  }
  const inTauri = deps.inTauri ?? inTauriEnv()
  try {
    if (inTauri) {
      await (deps.invoke || invoke)('crash_log_report_frontend', payload)
    } else {
      const store = deps.storage || (typeof localStorage !== 'undefined' ? localStorage : null)
      if (store) {
        const list = JSON.parse(store.getItem(PREVIEW_KEY) || '[]')
        list.unshift({ ...payload, at: Date.now() })
        store.setItem(PREVIEW_KEY, JSON.stringify(list.slice(0, PREVIEW_MAX)))
      }
    }
  } catch { /* 崩溃收集本身绝不能再抛错 */ }
  return true
}

/** 安装全局监听（幂等）。返回 Vue errorHandler 供 main.js 挂载。 */
export function installCrashReporting(target = typeof window !== 'undefined' ? window : null) {
  const vueHandler = (err, _instance, info) => {
    reportCrash(`vue:${info || 'error'}`, err)
  }
  if (!target || installed) return vueHandler
  installed = true
  target.addEventListener('error', (e) => {
    // 资源加载错误（img/script）target 不是 window，单独标注不刷屏
    if (e.target && e.target !== target) {
      reportCrash('resource', $t("资源加载失败：{0}", [e.target.src || e.target.href || e.target.tagName || '']))
      return
    }
    reportCrash('error', e.error || e.message || '未知错误')
  }, true)
  target.addEventListener('unhandledrejection', (e) => {
    reportCrash('unhandledrejection', e.reason)
  })
  return vueHandler
}

/** 仅供测试重置模块状态。 */
export function _resetForTest() {
  installed = false
  sentCount = 0
  recent.clear()
}
