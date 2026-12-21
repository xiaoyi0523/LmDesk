// CanvasGrid 1 万行性能测试页（dev 专用：vite dev 访问 /canvas-perf.html，不进 build 产物）
import { createApp, h, ref } from 'vue'
import './styles/mdi-subset.css'
import './styles/mdi-subset-2.css'
import './styles/theme.css'
import CanvasGrid from './components/shared/CanvasGrid.vue'
import { t as $t } from './locales/index.js'

const N = 10000
const columns = [
  { key: 'id', title: 'id', width: 90, sub: 'bigint', subSuffix: $t('主键') },
  { key: 'order_no', title: 'order_no', width: 170, sub: 'varchar(32)' },
  { key: 'user_id', title: 'user_id', width: 100, sub: 'bigint' },
  { key: 'amount', title: 'amount', width: 120, sub: 'decimal(10,2)' },
  { key: 'status', title: 'status', width: 90, sub: 'tinyint' },
  { key: 'remark', title: 'remark', width: 260, sub: 'varchar(255)' },
  { key: 'created_at', title: 'created_at', width: 170, sub: 'datetime' },
  { key: 'paid', title: 'paid', width: 80, sub: 'boolean' },
]
const rows = Array.from({ length: N }, (_, i) => ({
  id: i + 1, order_no: 'ORD20261221' + String(i).padStart(6, '0'), user_id: 5000 + (i % 977),
  amount: (i % 10000) / 100 + 9.9, status: i % 5,
  remark: i % 7 === 0 ? null : $t('备注文本示例 ') + i + $t('，用于省略与绘制压测'),
  created_at: '2026-12-21 10:' + String(i % 60).padStart(2, '0') + ':00', paid: i % 2 === 0,
}))
const grid = ref(null)
createApp({
  setup() {
    window.__perf = {
      stats: () => grid.value?.getStats(),
      scrollEl: () => document.querySelector('.cg-scroll'),
      // 程序化滚动压测：rAF 逐帧改 scrollTop，量测帧间隔与绘制耗时
      async scrollTest(frames = 120, step = 900) {
        const el = document.querySelector('.cg-scroll')
        el.scrollTop = 0
        await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))
        const before = grid.value.getStats()
        const intervals = []
        let last = performance.now()
        const t0 = last
        for (let i = 0; i < frames; i++) {
          el.scrollTop += step
          if (el.scrollTop + el.clientHeight >= el.scrollHeight - 10) el.scrollTop = 0
          await new Promise(r => requestAnimationFrame(r))
          const now = performance.now()
          intervals.push(now - last); last = now
        }
        const after = grid.value.getStats()
        intervals.sort((a, b) => a - b)
        const draws = after.draws - before.draws
        return {
          rows: N, frames, totalMs: Math.round(last - t0),
          fps: Math.round(frames / ((last - t0) / 1000) * 10) / 10,
          frameMsAvg: Math.round(intervals.reduce((a, b) => a + b, 0) / intervals.length * 100) / 100,
          frameMsP95: Math.round(intervals[Math.floor(intervals.length * .95)] * 100) / 100,
          frameMsMax: Math.round(intervals[intervals.length - 1] * 100) / 100,
          draws, drawMsAvg: draws ? Math.round((after.avgMs * after.draws - before.avgMs * before.draws) / draws * 100) / 100 : 0,
          visibleRows: after.visibleRows, domNodes: document.querySelectorAll('*').length,
        }
      },
    }
    return () => h('div', { style: 'height:100%;display:flex;flex-direction:column' }, [
      h('div', { style: 'padding:8px 12px;font-size:13px' }, $t('CanvasGrid 性能测试 · {0} 行 × {1} 列', [N, columns.length])),
      h('div', { style: 'flex:1;min-height:0' }, [
        h(CanvasGrid, { ref: grid, columns, rows, rowNumber: true, gutterWidth: 40, bordered: true, cellSelect: true, editable: true }),
      ]),
    ])
  },
}).mount('#app')
