import { createApp, defineComponent, h, ref } from 'vue'
import { createVuetify } from 'vuetify'
// 全站（除 Vuetify 演示页）只用到 v-icon，只注册它，避免把整个 Vuetify 打进首屏。
// 演示页用到的其余组件在 VuetifyDemo.vue 内局部引入，随其懒加载 chunk 一起下载。
import { VIcon } from 'vuetify/components/VIcon'
import './styles/mdi-subset.css'
import './styles/mdi-subset-2.css'
import './styles/theme.css'
import App from './App.vue'
import { i18n, loadLocale, setLocale, codeOf, currentLocale } from './locales/index.js'
import { appSettings, onSettingsChange } from './api/app-settings.js'
import { installCrashReporting } from './api/crash-report.js'
import { installGlobalTooltip } from './utils/global-tooltip.js'

// 全局悬停提示：桌面 WebView 不显示原生 title，自绘 tooltip 统一接管
installGlobalTooltip()

// 前端崩溃收集：error/unhandledrejection/Vue 错误落本地盘，不自动上传
const vueErrorHandler = installCrashReporting()

const vuetify = createVuetify({ components: { VIcon }, theme: { defaultTheme: 'light' } })

// 语言切换整树 remount：各视图在 setup 期用 $t() 构建的菜单/标签/列定义
// 都是当期语言的字符串，remount 保证无旧语言残留（设置本身已持久化）。
// 英文包按需加载：切换时先 await 加载完再 remount，否则 setup 期文案会是中文。
const localeKey = ref(currentLocale())
onSettingsChange(async (key) => {
  if (key && key !== 'general/基本/语言') return
  const code = codeOf(appSettings['general/基本/语言'])
  if (code === currentLocale()) return
  try {
    // setLocale 返回实际生效语言（快速来回切时旧请求会被丢弃）
    if (await setLocale(code) === code) localeKey.value = code
  } catch { /* 英文包加载失败保持当前语言，不 remount 成半中文界面 */ }
})
const Root = defineComponent({
  setup: () => () => h(App, { key: localeKey.value }),
})
const app = createApp(Root).use(vuetify).use(i18n)
app.config.errorHandler = vueErrorHandler
// 初始语言为英文时先把英文包加载完再挂载（中文恒等包无需下载，立即挂载）；
// 加载失败回退中文挂载，不能让首屏白等一个坏 chunk。
loadLocale(localeKey.value)
  .catch(async () => { localeKey.value = await setLocale('zh-CN') })
  .finally(() => app.mount('#app'))
