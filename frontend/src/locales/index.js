// vue-i18n 实例与语言切换。key 为中文源串（zh-CN 恒等包 / en-US 翻译包）。
// 本模块不静态依赖 app-settings（避免与 api/tauri.js 等模块循环依赖）：
// 初始语言从 localStorage 设置镜像同步读取，之后由 main.js 监听设置变更调用 setLocale。
import { createI18n } from 'vue-i18n'
import zhCN from './zh-CN.js'
import enUS from './en-US.js'

export const LOCALES = [
  { value: '简体中文', code: 'zh-CN', label: '简体中文' },
  { value: 'English', code: 'en-US', label: 'English' },
]
export const codeOf = (value) => (value === 'English' ? 'en-US' : 'zh-CN')
export const valueOf = (code) => (code === 'en-US' ? 'English' : '简体中文')

function initialCode() {
  try {
    const blob = JSON.parse(localStorage.getItem('lmdesk-settings') || '{}')
    return codeOf(blob['setting:general/基本/语言'])
  } catch { return 'zh-CN' }
}

export const i18n = createI18n({
  legacy: false,
  locale: initialCode(),
  fallbackLocale: 'zh-CN',
  missingWarn: false,
  fallbackWarn: false,
  messages: { 'zh-CN': zhCN, 'en-US': enUS },
})

// 全站文案调用入口：$t('中文源串') / $t('共 {0} 条', [n])。
// 未收录字符串（用户数据等）原样返回，可安全用于 $t(变量)。
export function t(key, ...args) {
  if (key == null) return ''
  return i18n.global.t(String(key), ...args)
}
export const currentLocale = () => i18n.global.locale.value
export function setLocale(code) {
  if (code !== 'zh-CN' && code !== 'en-US') code = 'zh-CN'
  i18n.global.locale.value = code
  try {
    document.documentElement.lang = code
    document.title = code === 'en-US' ? 'LmDesk' : 'LmDesk 还原版 5.5.0'
  } catch {}
  return code
}
setLocale(i18n.global.locale.value)
