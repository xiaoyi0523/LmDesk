import { createApp, defineComponent, h, ref } from 'vue'
import { createVuetify } from 'vuetify'
// 全站（除 Vuetify 演示页）只用到 v-icon，只注册它，避免把整个 Vuetify 打进首屏。
// 演示页用到的其余组件在 VuetifyDemo.vue 内局部引入，随其懒加载 chunk 一起下载。
import { VIcon } from 'vuetify/components/VIcon'
import './styles/mdi-subset.css'
import './styles/mdi-subset-2.css'
import './styles/theme.css'
import App from './App.vue'
import { i18n, setLocale, codeOf, currentLocale } from './locales/index.js'
import { appSettings, onSettingsChange } from './api/app-settings.js'
import { installCrashReporting } from './api/crash-report.js'

// 前端崩溃收集：error/unhandledrejection/Vue 错误落本地盘，不自动上传
const vueErrorHandler = installCrashReporting()

const vuetify = createVuetify({ components: { VIcon }, theme: { defaultTheme: 'light' } })

// 语言切换整树 remount：各视图在 setup 期用 $t() 构建的菜单/标签/列定义
// 都是当期语言的字符串，remount 保证无旧语言残留（设置本身已持久化）。
const localeKey = ref(currentLocale())
onSettingsChange((key) => {
  if (key && key !== 'general/基本/语言') return
  const code = codeOf(appSettings['general/基本/语言'])
  if (code !== currentLocale()) {
    setLocale(code)
    localeKey.value = code
  }
})
const Root = defineComponent({
  setup: () => () => h(App, { key: localeKey.value }),
})
const app = createApp(Root).use(vuetify).use(i18n)
app.config.errorHandler = vueErrorHandler
app.mount('#app')
