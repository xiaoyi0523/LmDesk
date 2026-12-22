// vue-i18n 实例与语言切换。key 为中文源串（zh-CN 恒等包 / en-US 翻译包）。
// 本模块不静态依赖 app-settings（避免与 api/tauri.js 等模块循环依赖）：
// 初始语言从 localStorage 设置镜像同步读取，之后由 main.js 监听设置变更调用 setLocale。
import { createI18n } from 'vue-i18n'
import zhCN from './zh-CN.js'
import enUS from './en-US.js'

export const LOCALES = [
  { value: 'zh-CN', code: 'zh-CN', label: '简体中文' },
  { value: 'en-US', code: 'en-US', label: 'English' },
]
// 设置值存稳定 id（zh-CN/en-US）；存量中文/英文名一并识别迁移
export const codeOf = (value) => (value === 'en-US' || value === 'English' ? 'en-US' : 'zh-CN')
export const valueOf = (code) => (code === 'en-US' ? 'en-US' : 'zh-CN')

function initialCode() {
  try {
    const blob = JSON.parse(localStorage.getItem('lmdesk-settings') || '{}')
    return codeOf(blob['setting:general/基本/语言'])
  } catch { return 'zh-CN' }
}

/** 去掉文案里的 {{ }}，避免 vue-i18n 当嵌套插值编译报错；键名含 {{ 的条目一并改写 */
function scrubMessages(msgs) {
  const out = {}
  for (const [k, v] of Object.entries(msgs || {})) {
    const sk = String(k).includes('{{') ? String(k).replaceAll('{{', '『').replaceAll('}}', '』') : k
    const sv = typeof v === 'string' && v.includes('{{') ? v.replaceAll('{{', '『').replaceAll('}}', '』') : v
    out[sk] = sv
  }
  return out
}

export const i18n = createI18n({
  legacy: false,
  locale: initialCode(),
  fallbackLocale: 'zh-CN',
  // 开发模式缺键显著报错；生产回退中文并记日志，不静默显示键名
  missingWarn: import.meta.env?.DEV ?? false,
  fallbackWarn: import.meta.env?.DEV ?? false,
  messages: { 'zh-CN': scrubMessages(zhCN), 'en-US': scrubMessages(enUS) },
  // 缺失 key 时返回已去掉 {{ }} 的串，避免 fallback 再进 message compiler 报错
  missing: (_locale, key) => {
    if (key == null) return ''
    return String(key).replaceAll('{{', '『').replaceAll('}}', '』')
  },
})

// 全站文案调用入口：$t('中文源串') / $t('共 {0} 条', [n])。
// 未收录字符串（用户数据等）原样返回，可安全用于 $t(变量)。
export function t(key, ...args) {
  if (key == null) return ''
  const k = String(key)
  if (k.includes('{{')) return k
  try { return i18n.global.t(k, ...args) }
  catch { return k }
}
export const currentLocale = () => i18n.global.locale.value
export function setLocale(code) {
  if (code !== 'zh-CN' && code !== 'en-US') code = 'zh-CN'
  i18n.global.locale.value = code
  try {
    document.documentElement.lang = code
    document.title = 'LmDesk'
  } catch {}
  return code
}
setLocale(i18n.global.locale.value)
