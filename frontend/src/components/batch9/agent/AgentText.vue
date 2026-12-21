<template>
  <!-- Agent 文本卡：轻量 Markdown（表格/列表/标题/引用/分隔线/代码块）。
       全部走 Vue 文本渲染不拼 HTML，模型输出无法注入标记。 -->
  <div>
    <template v-for="(seg, i) in segments(content)" :key="i">
      <div v-if="seg.type === 'text'" class="ai-text md">
        <template v-for="(blk, bi) in mdBlocks(seg.text)" :key="bi">
          <component :is="'h' + blk.level" v-if="blk.type === 'heading'" class="md-h">
            <template v-for="(tk, ti) in inline(blk.text)" :key="ti"><strong v-if="tk.t === 'b'">{{ tk.v }}</strong><em v-else-if="tk.t === 'i'">{{ tk.v }}</em><code v-else-if="tk.t === 'c'" class="md-code">{{ tk.v }}</code><a v-else-if="tk.t === 'a'" :href="tk.href" target="_blank" rel="noreferrer">{{ tk.v }}</a><template v-else>{{ tk.v }}</template></template>
          </component>
          <div v-else-if="blk.type === 'table'" class="md-table-wrap"><table class="md-table">
            <thead><tr><th v-for="(c, ci) in blk.head" :key="ci" :style="{ textAlign: blk.align[ci] || 'left' }">
              <template v-for="(tk, ti) in inline(c)" :key="ti"><strong v-if="tk.t === 'b'">{{ tk.v }}</strong><em v-else-if="tk.t === 'i'">{{ tk.v }}</em><code v-else-if="tk.t === 'c'" class="md-code">{{ tk.v }}</code><template v-else>{{ tk.v }}</template></template></th></tr></thead>
            <tbody><tr v-for="(row, ri) in blk.rows" :key="ri"><td v-for="(c, ci) in row" :key="ci" :style="{ textAlign: blk.align[ci] || 'left' }">
              <template v-for="(tk, ti) in inline(c)" :key="ti"><strong v-if="tk.t === 'b'">{{ tk.v }}</strong><em v-else-if="tk.t === 'i'">{{ tk.v }}</em><code v-else-if="tk.t === 'c'" class="md-code">{{ tk.v }}</code><template v-else>{{ tk.v }}</template></template></td></tr></tbody>
          </table></div>
          <component :is="blk.ordered ? 'ol' : 'ul'" v-else-if="blk.type === 'list'" class="md-list">
            <li v-for="(it, ii) in blk.items" :key="ii" :style="{ marginLeft: (it.depth * 18) + 'px' }" :class="{ task: it.task !== null }">
              <input v-if="it.task !== null" type="checkbox" :checked="it.task" disabled>
              <template v-for="(tk, ti) in inline(it.text)" :key="ti"><strong v-if="tk.t === 'b'">{{ tk.v }}</strong><em v-else-if="tk.t === 'i'">{{ tk.v }}</em><code v-else-if="tk.t === 'c'" class="md-code">{{ tk.v }}</code><a v-else-if="tk.t === 'a'" :href="tk.href" target="_blank" rel="noreferrer">{{ tk.v }}</a><template v-else>{{ tk.v }}</template></template>
            </li>
          </component>
          <blockquote v-else-if="blk.type === 'quote'" class="md-quote">{{ blk.text }}</blockquote>
          <hr v-else-if="blk.type === 'hr'" class="md-hr">
          <p v-else class="md-p">
            <template v-for="(tk, ti) in inline(blk.text)" :key="ti"><strong v-if="tk.t === 'b'">{{ tk.v }}</strong><em v-else-if="tk.t === 'i'">{{ tk.v }}</em><code v-else-if="tk.t === 'c'" class="md-code">{{ tk.v }}</code><a v-else-if="tk.t === 'a'" :href="tk.href" target="_blank" rel="noreferrer">{{ tk.v }}</a><template v-else>{{ tk.v }}</template></template>
          </p>
        </template>
      </div>
      <div v-else class="code-wrap">
        <div class="code-head">
          <span class="hx-tag">{{ seg.lang || 'code' }}</span>
          <span class="sp"></span>
          <button class="hx-btn ghost sm" @click="copyCode(i, seg.code)">
            <v-icon size="13">{{ copied === i ? 'mdi-check' : 'mdi-content-copy' }}</v-icon>{{ $t('复制') }}</button>
          <button class="hx-btn ghost sm" @click="fillCode(i, seg)">
            <v-icon size="13">mdi-arrow-down-bold-box-outline</v-icon>{{ filled === i ? $t('已填入编辑器') : $t('填入编辑器') }}</button>
        </div>
        <pre class="code mono">{{ seg.code }}</pre>
      </div>
    </template>
  </div>
</template>
<script setup>
import { ref } from 'vue'
import { t as $t } from '../../../locales/index.js'

defineProps({ content: { type: String, default: '' } })
const emit = defineEmits(['fill'])
const copied = ref(-1), filled = ref(-1)

function segments(content) {
  const out = [], re = /```([\w+-]*)\n?([\s\S]*?)```/g
  let last = 0, m
  const text = String(content || '')
  while ((m = re.exec(text))) {
    if (m.index > last) out.push({ type: 'text', text: text.slice(last, m.index).trim() })
    out.push({ type: 'code', lang: (m[1] || '').toLowerCase(), code: m[2].trim() })
    last = m.index + m[0].length
  }
  const tail = text.slice(last)
  // 流式生成中未闭合的代码块也先按代码展示
  const open = tail.indexOf('```')
  if (open >= 0) {
    if (tail.slice(0, open).trim()) out.push({ type: 'text', text: tail.slice(0, open).trim() })
    const rest = tail.slice(open + 3)
    const nl = rest.indexOf('\n')
    out.push({ type: 'code', lang: (nl >= 0 ? rest.slice(0, nl) : '').trim().toLowerCase(), code: nl >= 0 ? rest.slice(nl + 1) : rest })
  } else if (tail.trim()) out.push({ type: 'text', text: tail.trim() })
  return out.filter(s => s.type === 'code' ? s.code : s.text)
}
function inline(text) {
  const out = [], re = /(\*\*([^*]+)\*\*)|(\*([^*]+)\*)|(`([^`]+)`)|(\[([^\]]+)\]\((https?:[^)\s]+)\))/g
  let last = 0, m
  const src = String(text || '')
  while ((m = re.exec(src))) {
    if (m.index > last) out.push({ t: 'x', v: src.slice(last, m.index) })
    if (m[2] !== undefined) out.push({ t: 'b', v: m[2] })
    else if (m[4] !== undefined) out.push({ t: 'i', v: m[4] })
    else if (m[6] !== undefined) out.push({ t: 'c', v: m[6] })
    else out.push({ t: 'a', v: m[8], href: m[9] })
    last = m.index + m[0].length
  }
  if (last < src.length) out.push({ t: 'x', v: src.slice(last) })
  return out
}
const splitRow = (line) => line.trim().replace(/^\||\|$/g, '').split('|').map(c => c.trim())
function mdBlocks(text) {
  const lines = String(text || '').split('\n'), out = []
  let i = 0
  while (i < lines.length) {
    const line = lines[i]
    if (!line.trim()) { i++; continue }
    const h = line.match(/^(#{1,6})\s+(.*)$/)
    if (h) { out.push({ type: 'heading', level: Math.min(h[1].length + 2, 6), text: h[2] }); i++; continue }
    if (/^\s*(-{3,}|\*{3,}|_{3,})\s*$/.test(line)) { out.push({ type: 'hr' }); i++; continue }
    if (line.includes('|') && i + 1 < lines.length && /^\s*\|?[\s:|-]+\|?\s*$/.test(lines[i + 1]) && lines[i + 1].includes('-')) {
      const head = splitRow(line)
      const align = splitRow(lines[i + 1]).map(c => c.startsWith(':') && c.endsWith(':') ? 'center' : c.endsWith(':') ? 'right' : 'left')
      const rows = []; i += 2
      while (i < lines.length && lines[i].includes('|') && lines[i].trim()) {
        const cells = splitRow(lines[i])
        while (cells.length < head.length) cells.push('')
        rows.push(cells.slice(0, head.length)); i++
      }
      out.push({ type: 'table', head, align, rows }); continue
    }
    if (/^\s*>\s?/.test(line)) {
      const buf = []
      while (i < lines.length && /^\s*>\s?/.test(lines[i])) buf.push(lines[i++].replace(/^\s*>\s?/, ''))
      out.push({ type: 'quote', text: buf.join(' ') }); continue
    }
    const li = line.match(/^(\s*)([-*+]|\d+[.)])\s+(.*)$/)
    if (li) {
      const ordered = /\d/.test(li[2]), items = []
      while (i < lines.length) {
        const m2 = lines[i].match(/^(\s*)([-*+]|\d+[.)])\s+(.*)$/)
        if (!m2) break
        let txt = m2[3], task = null
        const tm = txt.match(/^\[([ xX])\]\s+(.*)$/)
        if (tm) { task = tm[1].toLowerCase() === 'x'; txt = tm[2] }
        items.push({ depth: Math.min(Math.floor(m2[1].length / 2), 3), text: txt, task }); i++
      }
      out.push({ type: 'list', ordered, items }); continue
    }
    const buf = [line.trim()]; i++
    while (i < lines.length && lines[i].trim() && !/^(#{1,6}\s|\s*>|\s*([-*+]|\d+[.)])\s)/.test(lines[i])
      && !(lines[i].includes('|') && i + 1 < lines.length && lines[i + 1].includes('---'))) buf.push(lines[i++].trim())
    out.push({ type: 'p', text: buf.join(' ') })
  }
  return out
}
async function copyCode(i, text) { try { await navigator.clipboard.writeText(text); copied.value = i } catch {} }
function fillCode(i, seg) { emit('fill', seg.code); filled.value = i }
</script>
<style scoped>
.ai-text{white-space:pre-wrap;word-break:break-word}
.code-wrap{margin:9px 0 4px}
.code-head{display:flex;align-items:center;gap:5px;margin-bottom:4px}
.sp{flex:1}
.code{background:var(--terminal);border:1px solid var(--border-soft);border-radius:8px;padding:10px 13px;
  font-size:12px;line-height:1.6;overflow:auto;margin:0;white-space:pre-wrap}
.hx-btn.sm{padding:0 8px;font-size:12px}
.md-p{margin:4px 0;white-space:pre-wrap;word-break:break-word}
.md-h{margin:10px 0 6px;line-height:1.4}
h3.md-h{font-size:16px}h4.md-h{font-size:14.5px}h5.md-h,h6.md-h{font-size:13px}
.md-list{margin:4px 0;padding-left:20px}
.md-list li{margin:2px 0;word-break:break-word}
.md-list li.task{list-style:none;margin-left:-18px}
.md-quote{margin:6px 0;padding:4px 10px;border-left:3px solid var(--border);color:var(--text-2)}
.md-hr{border:none;border-top:1px solid var(--border-soft);margin:10px 0}
.md-code{background:var(--surface-2);border:1px solid var(--border-soft);border-radius:4px;padding:0 4px;font-size:12px}
.md-table-wrap{overflow-x:auto;margin:8px 0}
.md-table{border-collapse:collapse;font-size:12.5px;min-width:50%}
.md-table th,.md-table td{border:1px solid var(--border-soft);padding:5px 9px;word-break:break-word}
.md-table th{background:var(--surface-2);font-weight:600}
</style>
