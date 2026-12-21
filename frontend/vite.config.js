import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

// 代码分割：框架与重型库各自成 chunk，重视图（数据库/Docker/Redis/SSH 等）
// 由 registry.js 的 import.meta.glob 懒加载，打开时才下载。
function manualChunks(id) {
  if (!id.includes('node_modules')) return undefined
  if (/node_modules\/(@codemirror|@lezer|codemirror|crelt|style-mod|w3c-keyname)/.test(id)) return 'codemirror'
  if (id.includes('node_modules/@xterm/')) return 'xterm'
  if (id.includes('node_modules/@tauri-apps/')) return 'tauri'
  if (id.includes('node_modules/vuetify/')) {
    // 首屏只用 VIcon + framework，单独成 vuetify chunk；
    // 其余 Vuetify 模块（仅演示页用）交 Rollup 自然分包随演示页懒加载，
    // 若强行归入同一 chunk，composables 对组件的引用会把整包拖回首屏 preload。
    if (/vuetify\/lib\/(components\/VIcon\/|framework\.js)/.test(id)) return 'vuetify'
    return undefined
  }
  if (/node_modules\/(vue|@vue)\//.test(id)) return 'vue'
  return 'vendor'
}
export default defineConfig({
  plugins: [vue()],
  server: { host: '127.0.0.1', port: 18767 },
  build: {
    chunkSizeWarningLimit: 500,
    rollupOptions: { output: { manualChunks } },
  },
})
