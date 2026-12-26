<template>
<div class="qrp">
  <div class="qrp-tabs">
    <v-icon size="15">mdi-table</v-icon><b>{{ $t('结果') }}</b>
    <div class="qrp-tablist">
      <div v-for="r in wb.results.value" :key="r.id" class="qrp-tab"
           :class="{ on: r.id === wb.activeId.value, pinned: r.pinned }"
           :title="tabTitle(r)" @click="wb.activate(r.id)">
        <v-icon v-if="r.pinned" size="12">mdi-pin</v-icon>
        <span class="qrp-tab-name">{{ tabName(r) }}</span>
        <span class="muted">{{ $t('{0} 行', [r.rows.length]) }}</span>
        <span v-if="r.meta?.affected" class="muted">{{ $t('影响 {0}', [r.meta.affected]) }}</span>
        <span v-if="r.meta?.ms != null" class="muted">{{ r.meta.ms }} ms</span>
        <button class="qrp-ico" :title="r.pinned ? $t('取消固定') : $t('固定结果（新查询不清除）')"
                @click.stop="wb.togglePin(r.id)">
          <v-icon size="13">{{ r.pinned ? 'mdi-pin' : 'mdi-pin-outline' }}</v-icon></button>
        <button class="qrp-ico" :title="$t('关闭结果')" @click.stop="closeTab(r)">
          <v-icon size="13">mdi-close</v-icon></button>
      </div>
    </div>
    <span class="sp"></span>
    <button class="lm-btn ghost" :disabled="wb.results.value.length < 2"
            :title="wb.results.value.length < 2 ? $t('至少两个结果集才能对比') : $t('对比两个结果集')"
            @click="compareOpen = !compareOpen">
      <v-icon size="14">mdi-compare-horizontal</v-icon>{{ $t('对比') }}</button>
    <slot name="actions"></slot>
    <button class="lm-btn ghost" :disabled="!active" @click="exportAs('csv')">CSV</button>
    <button class="lm-btn ghost" :disabled="!active" @click="exportAs('json')">JSON</button>
  </div>
  <div v-if="confirmClose" class="qrp-confirm">
    <span>{{ $t('该结果已固定，确定关闭？') }}</span>
    <button class="lm-btn ghost" @click="confirmClose = null">{{ $t('取消') }}</button>
    <button class="lm-btn danger" @click="forceClose">{{ $t('关闭') }}</button>
  </div>
  <div v-if="active?.meta" class="qrp-ctx" :title="active.meta.sql">
    <span class="mono qrp-sql">{{ sqlSummary(active.meta.sql, 72) }}</span>
    <span v-if="active.meta.asset" class="muted">{{ active.meta.asset }}</span>
    <span v-if="active.meta.db" class="muted">{{ active.meta.db }}</span>
    <span v-if="active.meta.at" class="muted">{{ active.meta.at }}</span>
    <span v-if="active.meta.ms != null" class="muted">{{ active.meta.ms }} ms</span>
    <span class="muted" :title="$t('前端内存估算；后端无流式接口，结果已全量返回，导出为前端分片生成')">
      {{ $t('约 {0}', [formatBytes(estimateResultBytes(active))]) }}</span>
    <span v-if="active.meta.totalRows > active.rows.length" class="muted">
      {{ $t('仅显示前 {0} 行', [active.rows.length]) }}</span>
  </div>
  <div v-if="compareOpen" class="qrp-compare">
    <div class="qrp-cmp-bar">
      <select v-model="cmpA" class="lm-input qrp-sel">
        <option v-for="r in wb.results.value" :key="r.id" :value="r.id">{{ tabName(r) }} · {{ $t('{0} 行', [r.rows.length]) }}</option>
      </select>
      <v-icon size="15">mdi-compare-horizontal</v-icon>
      <select v-model="cmpB" class="lm-input qrp-sel">
        <option v-for="r in wb.results.value" :key="r.id" :value="r.id">{{ tabName(r) }} · {{ $t('{0} 行', [r.rows.length]) }}</option>
      </select>
      <span v-if="diff" class="muted">
        {{ diff.mode === 'key' ? $t('按主键 {0} 对齐', [diff.keyColumn]) : $t('无可用主键，按行序对比') }}
        · {{ $t('行 {0} → {1}', [diff.rowCounts.a, diff.rowCounts.b]) }}
        · <span class="qrp-add">+{{ diff.added.length }}</span>
        <span class="qrp-del">−{{ diff.removed.length }}</span>
        <span class="qrp-chg">~{{ diff.changed.length }}</span>
        <span v-if="diff.truncated">{{ $t('（差异过多，仅显示前 {0} 条）', [500]) }}</span>
      </span>
      <span class="sp"></span>
      <button class="lm-icon-btn" :title="$t('关闭对比')" @click="compareOpen = false">
        <v-icon size="14">mdi-close</v-icon></button>
    </div>
    <div v-if="diff && (diff.columns.onlyA.length || diff.columns.onlyB.length)" class="qrp-cmp-cols muted">
      <span v-if="diff.columns.onlyA.length">{{ $t('仅左侧列：{0}', [diff.columns.onlyA.join(', ')]) }}</span>
      <span v-if="diff.columns.onlyB.length">{{ $t('仅右侧列：{0}', [diff.columns.onlyB.join(', ')]) }}</span>
    </div>
    <div v-if="diff" class="qrp-cmp-list">
      <div v-for="c in diff.changed" :key="'c' + c.key" class="qrp-cmp-row chg">
        <b class="mono">{{ c.key }}</b>
        <span v-for="cell in c.cells" :key="cell.column" class="qrp-cell">
          {{ cell.column }}: <s>{{ fmt(cell.a) }}</s> → <b>{{ fmt(cell.b) }}</b></span>
      </div>
      <div v-for="c in diff.added" :key="'a' + c.key" class="qrp-cmp-row add">
        <b class="mono">+ {{ c.key }}</b><span class="muted">{{ rowText(c.row, cmpResultB) }}</span>
      </div>
      <div v-for="c in diff.removed" :key="'r' + c.key" class="qrp-cmp-row del">
        <b class="mono">− {{ c.key }}</b><span class="muted">{{ rowText(c.row, cmpResultA) }}</span>
      </div>
      <div v-if="!diff.changed.length && !diff.added.length && !diff.removed.length" class="muted qrp-cmp-row">
        {{ $t('两个结果集无差异') }}</div>
    </div>
  </div>
  <div v-if="error" class="msg warn qrp-err">{{ error }}<slot name="error-action"></slot></div>
  <div v-else-if="active" class="grid-wrap qrp-grid">
    <CanvasGrid :columns="gridCols" :rows="pageRows" :table-ui="tableUi"
                :hidden-keys="hiddenCols" :row-offset="(page - 1) * pageSize" />
  </div>
  <div v-if="active && active.rows.length > pageSize" class="qrp-pager">
    <span class="muted">{{ $t('共 {0} 行，每页 {1} 行渲染', [active.rows.length, pageSize]) }}</span>
    <span class="sp"></span>
    <button class="lm-icon-btn" :title="$t('上一页')" :disabled="page <= 1" @click="page--">
      <v-icon size="14">mdi-chevron-left</v-icon></button>
    <span>{{ page }} / {{ totalPages }}</span>
    <button class="lm-icon-btn" :title="$t('下一页')" :disabled="page >= totalPages" @click="page++">
      <v-icon size="14">mdi-chevron-right</v-icon></button>
    <select v-model.number="pageSize" class="lm-input qrp-pagesize" :title="$t('每页行数')">
      <option :value="100">100</option><option :value="500">500</option><option :value="1000">1000</option>
    </select>
  </div>
</div>
</template>
<script setup>
// 多结果集标签面板：切换/固定/关闭（固定需确认）、执行上下文、
// 结果对比、分片导出、大结果分页渲染。状态来自 useQueryWorkbench。
import { ref, computed, watch } from 'vue'
import CanvasGrid from './CanvasGrid.vue'
import { t as $t } from '../../locales/index.js'
import { sqlSummary } from '../../composables/use-query-workbench.js'
import { compareResults } from '../../utils/result-compare.js'
import { estimateResultBytes, formatBytes, downloadResultChunked } from '../../utils/result-export.js'

const props = defineProps({
  wb: { type: Object, required: true },
  error: { type: String, default: '' },
  hiddenCols: { type: Array, default: () => [] },
  tableUi: { type: Object, default: null },
})
const active = computed(() => props.wb.active.value)
const gridCols = computed(() => (active.value?.columns || []).map((c, ci) => ({ key: ci, title: c })))
const pageSize = ref(500), page = ref(1)
const totalPages = computed(() => Math.max(1, Math.ceil((active.value?.rows.length || 0) / pageSize.value)))
const pageRows = computed(() => {
  const rows = active.value?.rows || []
  return rows.length > pageSize.value
    ? rows.slice((page.value - 1) * pageSize.value, page.value * pageSize.value) : rows
})
watch(() => props.wb.activeId.value, () => { page.value = 1 })
watch(pageSize, () => { page.value = 1 })

const tabName = (r) => /^\d+$/.test(r.title || '')
  ? $t('结果集 {0}', [r.title]) : (r.title || $t('结果'))
const tabTitle = (r) => [r.meta?.sql, r.meta?.db, r.meta?.at].filter(Boolean).join(' · ')
const confirmClose = ref(null)
function closeTab(r) {
  if (r.pinned) { confirmClose.value = r; return }
  props.wb.closeResult(r.id)
}
function forceClose() {
  props.wb.closeResult(confirmClose.value.id, { force: true })
  confirmClose.value = null
}

const compareOpen = ref(false), cmpA = ref(null), cmpB = ref(null)
watch(compareOpen, (open) => {
  if (!open) return
  const list = props.wb.results.value
  cmpA.value = list[0]?.id ?? null
  cmpB.value = (list.find((r) => r.id !== cmpA.value) || list[0])?.id ?? null
})
const cmpResultA = computed(() => props.wb.results.value.find((r) => r.id === cmpA.value) || null)
const cmpResultB = computed(() => props.wb.results.value.find((r) => r.id === cmpB.value) || null)
const diff = computed(() => (cmpResultA.value && cmpResultB.value && cmpA.value !== cmpB.value)
  ? compareResults(cmpResultA.value, cmpResultB.value) : null)
const fmt = (v) => (v == null ? 'NULL' : typeof v === 'object' ? JSON.stringify(v) : String(v))
const rowText = (row, result) => (result?.columns || [])
  .map((c, i) => c + '=' + fmt(Array.isArray(row) ? row[i] : row?.[c])).join(' · ')

async function exportAs(format) {
  if (!active.value) return
  const name = 'query-result-' + new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-') + '.' + format
  const { chunks } = await downloadResultChunked(active.value, format, name)
  dispatchEvent(new CustomEvent('lmdesk:toast',
    { detail: $t('已分片导出 {0} 行（{1} 片）', [active.value.rows.length, chunks]) }))
}
</script>
<style scoped>
.qrp{flex:1;min-height:0;display:flex;flex-direction:column}
.qrp-tabs{flex:none;display:flex;flex-wrap:wrap;align-items:center;gap:6px 8px;min-height:32px;padding:2px 10px;font-size:12px;border-top:1px solid var(--border-soft);border-bottom:1px solid var(--border-soft);background:var(--surface-2)}
.qrp-tabs>b{white-space:nowrap}
.qrp-tablist{flex:1 1 340px;min-width:300px;display:flex;gap:4px;overflow-x:auto;scrollbar-width:none}
.qrp-tablist::-webkit-scrollbar{display:none}
.qrp-tab{display:inline-flex;align-items:center;gap:5px;padding:3px 6px 3px 9px;border:1px solid var(--border-soft);border-radius:6px;background:var(--surface);cursor:pointer;white-space:nowrap;font-size:12px}
.qrp-tab.on{border-color:var(--primary);background:var(--primary-soft)}
.qrp-tab-name{max-width:105px;overflow:hidden;text-overflow:ellipsis}
.qrp-ico{display:inline-flex;border:0;background:transparent;color:var(--muted);cursor:pointer;padding:1px;border-radius:4px}
.qrp-ico:hover{background:var(--hover);color:var(--text)}
.sp{flex:1}
.muted{color:var(--muted)}
.mono{font-family:var(--mono)}
.qrp-confirm{flex:none;display:flex;align-items:center;gap:8px;padding:6px 10px;font-size:12px;border-bottom:1px solid var(--border-soft);background:var(--surface-2)}
.qrp-ctx{flex:none;display:flex;align-items:center;gap:10px;padding:4px 10px;font-size:11.5px;border-bottom:1px solid var(--border-soft);overflow:hidden;white-space:nowrap}
.qrp-sql{overflow:hidden;text-overflow:ellipsis;color:var(--text-2)}
.qrp-compare{flex:none;max-height:46%;display:flex;flex-direction:column;border-bottom:1px solid var(--border-soft)}
.qrp-cmp-bar{display:flex;align-items:center;gap:8px;padding:6px 10px;font-size:12px;flex-wrap:wrap}
.qrp-sel{width:auto;max-width:280px;height:26px}
.qrp-cmp-cols{display:flex;gap:14px;padding:0 10px 4px;font-size:11.5px}
.qrp-cmp-list{overflow:auto;padding:0 10px 8px;font-size:12px}
.qrp-cmp-row{display:flex;gap:10px;padding:3px 6px;border-radius:4px;flex-wrap:wrap}
.qrp-cmp-row.add{background:var(--primary-soft)}
.qrp-cmp-row.del{opacity:.75}
.qrp-cmp-row.chg{background:var(--row-highlight)}
.qrp-cell s{color:var(--muted)}
.qrp-add{color:var(--success)} .qrp-del{color:var(--danger)} .qrp-chg{color:var(--warning)}
.qrp-err{margin:8px 12px}
.qrp-grid{flex:1;min-height:0}
.qrp-pager{flex:none;display:flex;align-items:center;gap:8px;padding:4px 10px;font-size:12px;border-top:1px solid var(--border-soft)}
.qrp-pagesize{width:auto;height:24px}
</style>
