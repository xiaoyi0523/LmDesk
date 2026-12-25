<template>
  <div class="er-root">
    <div class="lm-toolbar">
      <v-icon size="16" color="#D64545">mdi-relation-many-to-many</v-icon><b>{{ $t('ER 图') }}</b>
      <select v-if="schemas?.length" v-model="curSchema" class="lm-input" style="width:auto;min-width:130px" @change="load">
        <option v-for="s in schemas" :key="s" :value="s">{{ s }}</option>
      </select>
      <span v-else class="lm-tag">{{ curSchema || database || $t('默认库') }}</span>
      <span class="muted">{{ $t('{0} 张表 · {1} 条外键关系', [tables.length, edgeCount]) }} · {{ $t('逻辑关系 {0} 条（虚线）', [logicalCount]) }}</span>
      <template v-if="tables.length > pageSize">
        <button class="lm-btn ghost" :disabled="page<=0" @click="page--">{{ $t('上一页') }}</button>
        <span class="muted">{{ page+1 }}/{{ pageCount }}</span>
        <button class="lm-btn ghost" :disabled="page>=pageCount-1" @click="page++">{{ $t('下一页') }}</button>
      </template>
      <span class="lm-vline"></span>
      <button class="lm-btn ghost" :disabled="loading" @click="load"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button>
      <button class="lm-btn ghost" :disabled="!tables.length" @click="dictOpen = true"><v-icon size="14">mdi-book-open-variant-outline</v-icon>{{ $t('数据字典') }}</button>
      <button class="lm-btn ghost" @click="autoLayout(true)"><v-icon size="14">mdi-auto-fix</v-icon>{{ $t('自动布局') }}</button>
      <button class="lm-btn ghost" @click="fit"><v-icon size="14">mdi-arrow-expand</v-icon>{{ $t('适应画布') }}</button>
      <button class="lm-icon-btn" :title="$t('缩小')" @click="zoomBy(0.85)"><v-icon size="16">mdi-minus</v-icon></button>
      <span ref="zoomLabelEl" class="muted" style="min-width:42px;text-align:center">100%</span>
      <button class="lm-icon-btn" :title="$t('放大')" @click="zoomBy(1.18)"><v-icon size="16">mdi-plus</v-icon></button>
      <span class="sp"></span>
      <div class="er-search"><v-icon size="15">mdi-magnify</v-icon>
        <input v-model="kwInput" class="lm-input" :placeholder="$t('搜索表（回车定位）')" @input="onKwInput" @keyup.enter="locate"></div>
    </div>
    <div v-if="err" class="lm-msg warn" style="margin:8px 12px 0">{{ $t('加载结构失败：{0}', [err]) }} <button class="lm-btn ghost" @click="load">{{ $t('重试') }}</button></div>
    <div v-if="msg" class="lm-msg" :class="{ ok: msgOk, warn: !msgOk }" style="margin:8px 12px 0">{{ msg }}</div>
    <DesignerSavedNext :asset="props.asset" :db="curSchema" :table="savedTable" :tick="savedTick" />
    <div class="er-body">
      <div ref="canvasEl" class="er-canvas">
        <div v-if="loading" class="er-state">{{ $t('正在加载表结构…') }}</div>
        <div v-else-if="!tables.length && !err" class="er-state">{{ $t('该库下暂无表') }}</div>
        <svg v-else class="er-svg" @pointerdown="onDown" @pointermove="onMove" @pointerup="onUp"
             @pointercancel="onUp" @wheel.prevent="onWheel">
          <defs>
            <marker id="er-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
              <path d="M0,0 L10,5 L0,10 z" fill="var(--muted)" /></marker>
          </defs>
          <g ref="worldEl" class="er-world">
            <path v-for="e in renderEdges" :key="e.key" :data-edge="e.key" :d="e.d" class="er-edge"
                  :class="{ hot: sel && (e.from === sel || e.to === sel), logical: e.logical, confirmed: e.origin!=='inferred' }"
                  :marker-end="lod ? undefined : 'url(#er-arrow)'"><title v-if="!lod">{{ e.label }}</title></path>
            <g v-for="n in renderNodes" :key="n.name" :data-node="n.name"
               :transform="`translate(${n.x},${n.y})`" class="er-node">
              <rect :width="W" :height="n.h" rx="8" class="er-box"
                    :class="{ sel: sel === n.name, hit: n.hit }" />
              <path :d="headPath" :fill="n.color" opacity=".16" />
              <rect :width="4" :height="n.h" :fill="n.color" />
              <text x="14" y="21" class="er-title">{{ n.title }}</text>
              <text :x="W - 10" y="21" text-anchor="end" class="er-sub">{{ n.sub }}</text>
              <template v-if="!lod">
                <g v-for="c in n.cols" :key="c.name">
                  <text x="14" :y="c.y" class="er-col" :class="{ pk: c.pk }">{{ c.label }}</text>
                  <text :x="W - 10" :y="c.y" text-anchor="end" class="er-type">{{ c.type }}</text>
                </g>
                <text v-if="n.more" x="14" :y="n.moreY" class="er-sub">{{ n.more }}</text>
              </template>
            </g>
          </g>
        </svg>
        <div class="er-hint">{{ $t('拖表头移动 · 拖背景平移 · 滚轮缩放 · 点击表查看结构') }}</div>
      </div>
      <!-- 结构编辑面板 -->
      <aside v-if="selTable" class="er-panel">
        <div class="er-panel-head">
          <v-icon size="16" color="#D64545">mdi-table-cog</v-icon><b>{{ selTable.name }}</b>
          <span class="muted">{{ $t('{0} 字段 · {1} 索引 · {2} 外键', [selTable.columns.length, selTable.indexes?.length || 0, selTable.foreign_keys?.length || 0]) }}</span>
          <span style="flex:1"></span>
          <button class="lm-btn primary" @click="designerOpen = true"><v-icon size="14">mdi-pencil-outline</v-icon>{{ $t('设计表') }}</button>
          <button class="lm-icon-btn" :title="$t('关闭面板')" @click="sel = ''"><v-icon size="16">mdi-close</v-icon></button>
        </div>
        <div class="er-actions">
          <button v-for="a in nodeActions" :key="a.key" class="lm-btn ghost"
            @click="runNodeAction(a)">
            <v-icon size="14">{{ a.icon }}</v-icon>{{ $t(a.label) }}</button>
          <button class="lm-btn ghost" @click="aiEr('er.table')">
            <v-icon size="14">mdi-creation-outline</v-icon>{{ $t('关系解读') }}</button>
          <button class="lm-btn ghost" :disabled="!manualToTable" @click="aiEr('er.join')">
            <v-icon size="14">mdi-auto-fix</v-icon>{{ $t('生成 JOIN 草稿') }}</button>
        </div>
        <div class="er-panel-body">
          <div class="er-sec">{{ $t('字段') }}</div>
          <div class="er-grid" :style="{ height: 30 + Math.min(selTable.columns.length, 12) * 28 + 'px' }">
            <CanvasGrid :columns="fieldCols" :rows="sortedFields" :row-height="28" :extra-row="false"
              :sort-key="fieldSort.key" :sort-dir="fieldSort.dir"
              @sort="e => fieldSort = { key: e.key, dir: e.dir }"
              @row-contextmenu="c => copyField(c)" />
          </div>
          <div v-if="selTable.indexes?.length" class="er-note"> {{ $t('索引：') }}{{ selTable.indexes.map(i => `${i.name}(${i.columns.join(',')})${i.unique ? $t(' 唯一') : ''}`).join('；') }}</div>
          <div v-if="selTable.foreign_keys?.length" class="er-note"> {{ $t('外键：{0}', [selTable.foreign_keys.map(f => `${f.name}: ${f.columns.join(',')} → ${f.ref_table}(${f.ref_columns.join(',')})`).join('；')]) }}</div>
          <div class="er-sec">{{ $t('逻辑关系（虚线）') }}</div>
          <div v-for="r in selRelations" :key="r.key" class="er-note">
            {{ r.from_table }}.{{ r.from_columns.join(',') }} → {{ r.to_table }}.{{ r.to_columns.join(',') }}
            （{{ r.origin==='inferred' ? $t('推断') : r.origin==='confirmed' ? $t('已确认') : $t('手工') }}）
            <button v-if="r.origin==='inferred'" class="lm-btn ghost" @click="confirmRelation(r)">{{ $t('确认') }}</button>
            <button class="lm-btn ghost" @click="removeRelation(r)">{{ $t('删除') }}</button>
          </div>
          <div v-if="!selRelations.length" class="er-note">{{ $t('暂无逻辑关系，可手工连线：') }}</div>
          <div style="display:flex;gap:6px;flex-wrap:wrap;margin-top:6px">
            <select v-model="manualFrom" class="lm-input" style="width:auto"><option value="">{{ $t('本表字段') }}</option>
              <option v-for="c in selTable.columns" :key="c.name" :value="c.name">{{ c.name }}</option></select>
            <select v-model="manualToTable" class="lm-input" style="width:auto"><option value="">{{ $t('目标表') }}</option>
              <option v-for="t in tables" :key="t.name" :value="t.name">{{ t.name }}</option></select>
            <select v-model="manualTo" class="lm-input" style="width:auto"><option value="">{{ $t('目标字段') }}</option>
              <option v-for="c in (tables.find(t=>t.name===manualToTable)?.columns||[])" :key="c.name" :value="c.name">{{ c.name }}</option></select>
            <button class="lm-btn" :disabled="!manualFrom||!manualToTable||!manualTo" @click="addManualRelation">{{ $t('连线') }}</button>
          </div>
          <p class="er-note">{{ $t('修改字段、索引、外键请点「设计表」，在表设计器里统一编辑并预览 SQL。') }}</p>
        </div>
        <div class="er-panel-foot">
          <span class="muted">{{ selTable.name }}</span>
          <span style="flex:1"></span>
          <button class="lm-btn" @click="sel = ''">{{ $t('关闭') }}</button>
          <button class="lm-btn primary" @click="designerOpen = true"><v-icon size="14">mdi-pencil-outline</v-icon>{{ $t('设计表') }}</button>
        </div>
      </aside>
    </div>
    <TableDesigner v-if="designerOpen && selTable" :asset="props.asset" :schema="curSchema"
      :table="selTable.name" :kind="kind" @close="designerOpen = false" @done="onDesignerDone" />
    <DataDictionaryDialog v-if="dictOpen" :asset="props.asset" :schema="curSchema"
      :database="database" :schema-data="{ database, tables }"
      @close="dictOpen = false" />
  </div>
</template>
<script setup>
import { ref, shallowRef, computed, watch, onMounted, onBeforeUnmount, nextTick, markRaw } from 'vue'
import TableDesigner from './TableDesigner.vue'
import CanvasGrid from './CanvasGrid.vue'
import { dbSchema, dbExportDdl } from '../../api/tauri.js'
import DesignerSavedNext from './DesignerSavedNext.vue'
import DataDictionaryDialog from './DataDictionaryDialog.vue'
import { erTableActions } from '../../scene-actions2.js'
import { runAiAction } from '../ai-inline/ai-inline.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { isReal, rawOf } from '../../api/real.js'
import { mockSchema, getSetting, setSetting, typeKind } from '../../api/tools.js'
import { errText } from '../../utils/errors.js'
import { erNodeHeight, erColAnchorY, erViewportRect, erRectIntersects,
  erIsLod, erEdgeGeometry, erEdgeIntersects, ER_NODE_W, ER_HEAD, ER_ROW, ER_MAXROW } from '../../utils/er-perf.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ asset: { type: Object, default: null }, schema: { type: String, default: '' },
  schemas: { type: Array, default: null },
  focusTable: { type: String, default: '' } })
const emit = defineEmits(['changed', 'open-data'])
const W = ER_NODE_W, HEAD = ER_HEAD
const headPath = `M0,8 a8,8 0 0 1 8,-8 h${W - 16} a8,8 0 0 1 8,8 v${HEAD - 8} h-${W} z`
const real = computed(() => isReal(props.asset))
const kind = computed(() => props.asset?.raw?.kind || typeKind[props.asset?.type] || 'mysql')
const curSchema = ref(props.schema || '')
watch(() => props.schema, v => { if (v && v !== curSchema.value) { curSchema.value = v; load() } })
// 表结构只整体替换、不深改：shallowRef + markRaw，避免上千表×字段的深响应式代理
const tables = shallowRef([]), database = ref(''), loading = ref(false), err = ref(''), msg = ref(''), msgOk = ref(true)
const dictOpen = ref(false)
const logicalRelations = shallowRef([]), savedRelations = ref({ confirmed: [], manual: [], removed: [] })
const manualFrom = ref(''), manualToTable = ref(''), manualTo = ref('')
const page = ref(0), pageSize = 200
const pageCount = computed(() => Math.max(1, Math.ceil(tables.value.length / pageSize)))
const kw = ref(''), kwInput = ref('')
let kwTimer = null
function onKwInput() {
  clearTimeout(kwTimer)
  kwTimer = setTimeout(() => { kw.value = kwInput.value.trim(); page.value = 0 }, 150)
}
const pageTables = computed(() => {
  const q = kw.value.toLowerCase()
  const list = q ? tables.value.filter(t => t.name.toLowerCase().includes(q)) : tables.value
  return list.length > pageSize ? list.slice(page.value * pageSize, (page.value + 1) * pageSize) : list
})
const relKey = r => [r.from_table, r.from_columns.join(','), r.to_table, r.to_columns.join(',')].join('|')
const allRelations = computed(() => {
  const removed = new Set(savedRelations.value.removed || [])
  const confirmed = new Set((savedRelations.value.confirmed || []).map(relKey))
  const out = []
  for (const r of logicalRelations.value) {
    if (removed.has(relKey(r))) continue
    out.push({ ...r, key: relKey(r), origin: confirmed.has(relKey(r)) ? 'confirmed' : (r.origin || 'inferred') })
  }
  for (const r of savedRelations.value.manual || []) out.push({ ...r, key: relKey(r), origin: 'manual' })
  return out
})
const sel = ref('')
const selRelations = computed(() => allRelations.value.filter(r => r.from_table === sel.value || r.to_table === sel.value))
const relationsKey = () => 'er_relations_' + (props.asset?.raw?.id || props.asset?.id || props.asset?.name || 'asset') + '_' + (curSchema.value || database.value || 'default')
async function persistRelations() {
  try { await setSetting(relationsKey(), JSON.stringify(savedRelations.value)) }
  catch (e) { showMsg($t('逻辑关系保存失败：') + errText(e), false) }
}
async function confirmRelation(r) {
  savedRelations.value.confirmed = [...(savedRelations.value.confirmed || []), r]
  await persistRelations(); showMsg($t('逻辑关系已确认'), true)
}
async function removeRelation(r) {
  if (r.origin === 'manual') savedRelations.value.manual = (savedRelations.value.manual || []).filter(x => relKey(x) !== r.key)
  else savedRelations.value.removed = [...(savedRelations.value.removed || []), r.key]
  await persistRelations()
}
async function addManualRelation() {
  savedRelations.value.manual = [...(savedRelations.value.manual || []),
    { from_table: sel.value, from_columns: [manualFrom.value], to_table: manualToTable.value, to_columns: [manualTo.value], origin: 'manual' }]
  manualFrom.value = manualTo.value = ''
  await persistRelations(); showMsg($t('手工连线已保存'), true)
}
/* ---- 渲染性能核心 ----
   pos/view 为普通对象：拖动/平移/缩放直接改 DOM transform，不触发 Vue 整图
   重渲染；viewTick/posTick 只在需要重算视口裁剪时递增（rAF 合并）。 */
const pos = {}
const view = { x: 20, y: 20, k: 1 }
const viewTick = ref(0), posTick = ref(0)
const canvasEl = ref(null), worldEl = ref(null), zoomLabelEl = ref(null)
const canvasSize = ref({ w: 0, h: 0 })
const selTable = computed(() => tables.value.find(t => t.name === sel.value) || null)
const layoutKey = () => `er_layout_${props.asset?.raw?.id || props.asset?.id || props.asset?.name || 'asset'}_${curSchema.value || database.value || 'default'}`
const trunc = (s, n) => String(s ?? '').length > n ? String(s).slice(0, n - 1) + '…' : String(s ?? '')
const palette = ['#E48E00', '#3671E8', '#2E9E5B', '#7C4DBE', '#D64545', '#0E9BB5', '#D9930D', '#E5639B']
const colorOf = name => palette[[...name].reduce((a, c) => a + c.charCodeAt(0), 0) % palette.length]
// 节点视图模型在数据加载时预计算一次：高度/颜色/截断/字段行/fk 标记，
// 模板渲染期不再逐列建 Set、逐节点算颜色与高度
const nodeVm = computed(() => {
  const map = new Map()
  for (const t of tables.value) {
    const fk = new Set((t.foreign_keys || []).flatMap(f => f.columns))
    const colY = new Map(t.columns.map((c, i) => [c.name, erColAnchorY(i)]))
    map.set(t.name, { table: t, name: t.name, lower: t.name.toLowerCase(),
      h: erNodeHeight(t.columns.length), color: colorOf(t.name),
      title: trunc(t.name, 24), sub: $t('{0} 字段', [t.columns.length]), colY,
      cols: t.columns.slice(0, ER_MAXROW).map((c, i) => ({ name: c.name, pk: !!c.primary_key,
        y: HEAD + i * ER_ROW + 15,
        label: (c.primary_key ? '🔑 ' : fk.has(c.name) ? '🔗 ' : '') + trunc(c.name, 20),
        type: trunc(c.data_type, 16) + (c.nullable ? '' : ' ·NN') })),
      more: t.columns.length > ER_MAXROW
        ? ' ' + $t('… 还有 {0} 个字段（点表查看）', [t.columns.length - ER_MAXROW]) : '',
      moreY: HEAD + ER_MAXROW * ER_ROW + 15 })
  }
  return map
})
// 静态边表：只随表结构/关系变化，不随拖动重算；路径在裁剪阶段按需生成
const staticEdges = computed(() => {
  const out = []
  for (const t of tables.value) for (const fk of t.foreign_keys || []) {
    const refVm = nodeVm.value.get(fk.ref_table), fromVm = nodeVm.value.get(t.name)
    if (!refVm || !fromVm) continue
    out.push({ key: t.name + ':' + fk.name, from: t.name, to: fk.ref_table,
      fromY: fromVm.colY.get(fk.columns[0]) ?? erColAnchorY(0),
      toY: refVm.colY.get(fk.ref_columns[0]) ?? erColAnchorY(0),
      label: `${fk.name}: ${t.name}.${fk.columns.join(',')} → ${fk.ref_table}.${fk.ref_columns.join(',')}` })
  }
  for (const r of allRelations.value) {
    const fromVm = nodeVm.value.get(r.from_table), toVm = nodeVm.value.get(r.to_table)
    if (!fromVm || !toVm) continue
    out.push({ key: 'logical:' + r.key, from: r.from_table, to: r.to_table, logical: true, origin: r.origin,
      fromY: fromVm.colY.get(r.from_columns[0]) ?? erColAnchorY(0),
      toY: toVm.colY.get(r.to_columns[0]) ?? erColAnchorY(0),
      label: `${$t('逻辑关系')}（${r.origin}）: ${r.from_table}.${r.from_columns.join(',')} → ${r.to_table}.${r.to_columns.join(',')}` })
  }
  return out
})
const edgeCount = computed(() => staticEdges.value.filter(e => !e.logical).length)
const logicalCount = computed(() => staticEdges.value.filter(e => e.logical).length)
const edgesByNode = computed(() => {
  const map = new Map()
  for (const e of staticEdges.value) {
    for (const name of [e.from, e.to]) {
      if (!map.has(name)) map.set(name, [])
      map.get(name).push(e)
    }
  }
  return map
})
// 视口裁剪 + LOD：只渲染看得见的表/边；缩放过小或同屏过多时省略字段行
const renderState = computed(() => {
  void viewTick.value; void posTick.value
  const rect = erViewportRect(view, canvasSize.value)
  const q = kw.value.toLowerCase()
  const nodes = []
  const pageNames = new Set()
  for (const t of pageTables.value) {
    pageNames.add(t.name)
    const vm = nodeVm.value.get(t.name), p = pos[t.name]
    if (!vm || !p) continue
    if (erRectIntersects(rect, p.x, p.y, W, vm.h))
      nodes.push({ ...vm, x: p.x, y: p.y, hit: !!q && vm.lower.includes(q) })
  }
  const lod = erIsLod(view.k, nodes.length)
  const edges = []
  for (const e of staticEdges.value) {
    if (!pageNames.has(e.from) || !pageNames.has(e.to)) continue
    const fp = pos[e.from], tp = pos[e.to]
    if (!fp || !tp) continue
    const g = erEdgeGeometry(fp, tp, e.fromY, e.toY)
    if (erEdgeIntersects(rect, g)) edges.push({ ...e, d: g.d })
  }
  return { nodes, edges, lod }
})
const renderNodes = computed(() => renderState.value.nodes)
const renderEdges = computed(() => renderState.value.edges)
const lod = computed(() => renderState.value.lod)

// 裁剪重算调度：平移/缩放每帧只改 DOM transform（GPU 合成）。
// 平移节流 90ms 重算裁剪；滚轮缩放防抖——停下 160ms 后才重算，
// 缩放过程中不触发 Vue 整图重渲染（400 表实测每帧/每 90ms 重渲染
// 都会掉帧）。缩放中已渲染的是超集（放大）或靠 0.6 屏外扩边距
// 兜底（缩小）；缩小超过上次裁剪的 1.8 倍则立即重算防露白。
let tickTimer = null, lastTickAt = 0
let lastCull = { x: 20, y: 20, k: 1 }
function doViewTick() {
  lastTickAt = performance.now()
  lastCull = { ...view }
  viewTick.value++; updateGrid()
}
function scheduleViewTick(debounce = false) {
  if (view.k < lastCull.k / 1.8) { clearTimeout(tickTimer); doViewTick(); return }
  if (debounce) {
    clearTimeout(tickTimer)
    tickTimer = setTimeout(doViewTick, 160)
    return
  }
  const wait = 90 - (performance.now() - lastTickAt)
  if (wait <= 0) { requestAnimationFrame(doViewTick); return }
  clearTimeout(tickTimer)
  tickTimer = setTimeout(doViewTick, wait)
}
function applyView(withGrid = false) {
  worldEl.value?.setAttribute('transform', `translate(${view.x},${view.y}) scale(${view.k})`)
  if (zoomLabelEl.value) zoomLabelEl.value.textContent = Math.round(view.k * 100) + '%'
  if (withGrid) updateGrid()
}
// 背景网格改 backgroundSize 会整画布重绘渐变，400 表实测是滚轮缩放
// 掉帧主因（p95 33ms）；只在节流 tick 与定位/适应时同步，缩放过程
// 中网格短暂不跟随、停下即对齐。
function updateGrid() {
  const el = canvasEl.value
  if (!el) return
  el.style.backgroundSize = `${24 * view.k}px ${24 * view.k}px`
  el.style.backgroundPosition = `${view.x}px ${view.y}px`
}

async function load() {
  loading.value = true; err.value = ''
  try {
    const res = real.value ? await dbSchema(rawOf(props.asset), curSchema.value || null)
      : mockSchema(curSchema.value)
    database.value = res?.database || curSchema.value || ''
    tables.value = (res?.tables || []).map(t => markRaw({ ...t, columns: t.columns || [],
      indexes: t.indexes || [], foreign_keys: t.foreign_keys || [] }))
    // 后端逻辑关系是 from_column/to_column 单数，前端统一成数组（此前对不上会报错）
    logicalRelations.value = (res?.logical_relations || []).map(r => markRaw({
      ...r,
      from_columns: r.from_columns || (r.from_column ? [r.from_column] : []),
      to_columns: r.to_columns || (r.to_column ? [r.to_column] : []) }))
    try { savedRelations.value = { confirmed: [], manual: [], removed: [], ...JSON.parse(await getSetting(relationsKey()) || '{}') } }
    catch { savedRelations.value = { confirmed: [], manual: [], removed: [] } }
    page.value = 0
    if (sel.value && !tables.value.some(t => t.name === sel.value)) sel.value = ''
    await restoreLayout()
  } catch (e) { err.value = errText(e); tables.value = [] }
  finally { loading.value = false }
}
async function restoreLayout() {
  let saved
  try { saved = JSON.parse(await getSetting(layoutKey()) || '{}') } catch { saved = {} }
  for (const k of Object.keys(pos)) delete pos[k]
  let missing = false
  for (const t of tables.value) {
    if (saved[t.name] && isFinite(saved[t.name].x)) pos[t.name] = { x: saved[t.name].x, y: saved[t.name].y }
    else missing = true
  }
  if (missing) autoLayout(false)
  posTick.value++
  await nextTick(); fit()
}
let saveTimer = null
function persistLayout() {
  clearTimeout(saveTimer)
  saveTimer = setTimeout(() => setSetting(layoutKey(), JSON.stringify(pos)).catch(() => {}), 400)
}
function autoLayout(save) {
  // 按外键依赖分层：被引用表在左，引用方在右；同层纵向堆叠（迭代求深度，防长链递归）
  const byName = new Map(tables.value.map(t => [t.name, t]))
  const depth = new Map()
  for (const t of tables.value) {
    if (depth.has(t.name)) continue
    const stack = [[t.name, false]], visiting = new Set()
    while (stack.length) {
      const [name, expanded] = stack.pop()
      if (depth.has(name)) continue
      if (!expanded) {
        if (visiting.has(name)) { depth.set(name, 0); continue }
        visiting.add(name)
        stack.push([name, true])
        for (const f of byName.get(name)?.foreign_keys || [])
          if (byName.has(f.ref_table) && f.ref_table !== name && !depth.has(f.ref_table))
            stack.push([f.ref_table, false])
      } else {
        let d = 0
        for (const f of byName.get(name)?.foreign_keys || [])
          if (byName.has(f.ref_table) && f.ref_table !== name)
            d = Math.max(d, (depth.get(f.ref_table) ?? 0) + 1)
        depth.set(name, d)
      }
    }
  }
  const layers = new Map()
  for (const t of tables.value) {
    const d = depth.get(t.name) || 0
    if (!layers.has(d)) layers.set(d, [])
    layers.get(d).push(t)
  }
  for (const [d, list] of layers) {
    let y = 30
    for (const t of list) {
      pos[t.name] = { x: 30 + d * (W + 110), y }
      y += (nodeVm.value.get(t.name)?.h || erNodeHeight(t.columns.length)) + 36
    }
  }
  posTick.value++
  if (save) { persistLayout(); fit(); showMsg($t('已自动布局'), true) }
}
function fit() {
  const el = canvasEl.value
  const list = pageTables.value.length ? pageTables.value : tables.value
  if (!el || !list.length) return
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity
  for (const t of list) {
    const p = pos[t.name]; if (!p) continue
    minX = Math.min(minX, p.x); minY = Math.min(minY, p.y)
    maxX = Math.max(maxX, p.x + W)
    maxY = Math.max(maxY, p.y + (nodeVm.value.get(t.name)?.h || 0))
  }
  if (!isFinite(minX)) return
  const w = el.clientWidth || 800, h = el.clientHeight || 500
  canvasSize.value = { w, h }
  view.k = Math.min(1.1, Math.max(0.15, Math.min((w - 40) / Math.max(1, maxX - minX),
    (h - 40) / Math.max(1, maxY - minY))))
  view.x = 20 - minX * view.k; view.y = 20 - minY * view.k
  applyView(true); viewTick.value++
}
function zoomBy(f, cx, cy) {
  const el = canvasEl.value, w = el?.clientWidth || 800, h = el?.clientHeight || 500
  cx = cx ?? w / 2; cy = cy ?? h / 2
  const k2 = Math.min(2.5, Math.max(0.1, view.k * f))
  view.x = cx - (cx - view.x) * k2 / view.k; view.y = cy - (cy - view.y) * k2 / view.k; view.k = k2
  applyView(); scheduleViewTick(true)
}
function onWheel(e) {
  const r = canvasEl.value.getBoundingClientRect()
  zoomBy(e.deltaY < 0 ? 1.1 : 0.9, e.clientX - r.left, e.clientY - r.top)
}
let drag = null
function onDown(e) {
  const node = e.target.closest?.('[data-node]')
  const name = node?.dataset.node || ''
  drag = { name, sx: e.clientX, sy: e.clientY,
    ox: name ? pos[name].x : view.x, oy: name ? pos[name].y : view.y, moved: false,
    nodeEl: node || null, edgeEls: [] }
  if (name && canvasEl.value) {
    // 只缓存与被拖表相连的边元素，拖动时只更新这几条路径
    for (const edge of edgesByNode.value.get(name) || []) {
      const el = canvasEl.value.querySelector(`path[data-edge="${CSS.escape(edge.key)}"]`)
      if (el) drag.edgeEls.push([edge, el])
    }
  }
  e.currentTarget.setPointerCapture(e.pointerId)
}
function onMove(e) {
  if (!drag) return
  const dx = e.clientX - drag.sx, dy = e.clientY - drag.sy
  if (Math.abs(dx) + Math.abs(dy) > 3) drag.moved = true
  if (drag.name) {
    pos[drag.name] = { x: drag.ox + dx / view.k, y: drag.oy + dy / view.k }
    drag.nodeEl?.setAttribute('transform',
      `translate(${pos[drag.name].x},${pos[drag.name].y})`)
    for (const [edge, el] of drag.edgeEls) {
      const fp = pos[edge.from], tp = pos[edge.to]
      if (fp && tp) el.setAttribute('d', erEdgeGeometry(fp, tp, edge.fromY, edge.toY).d)
    }
  } else {
    view.x = drag.ox + dx; view.y = drag.oy + dy
    applyView(); scheduleViewTick()
  }
}
function onUp() {
  if (!drag) return
  if (drag.name && !drag.moved) selectTable(drag.name)
  else if (drag.name) { posTick.value++; persistLayout() }
  else viewTick.value++
  drag = null
}
function locate() {
  kw.value = kwInput.value.trim(); page.value = 0
  const q = kw.value.toLowerCase()
  const t = tables.value.find(t => t.name.toLowerCase().includes(q))
  if (!t) { showMsg($t('未找到匹配的表'), false); return }
  // 目标不在当前页时先翻到它所在页，否则定位到空白
  const idx = tables.value.indexOf(t)
  if (!q && idx >= pageSize) page.value = Math.floor(idx / pageSize)
  selectTable(t.name)
  const el = canvasEl.value
  if (!el || !pos[t.name]) return
  view.x = (el.clientWidth - (selTable.value ? 340 : 0)) / 2 - (pos[t.name].x + W / 2) * view.k
  view.y = el.clientHeight / 2 - (pos[t.name].y + (nodeVm.value.get(t.name)?.h || 0) / 2) * view.k
  applyView(true); viewTick.value++
}
function showMsg(m, ok) { msg.value = m; msgOk.value = ok; setTimeout(() => { if (msg.value === m) msg.value = '' }, 4000) }

/* ---- 结构编辑：统一走表设计器 ---- */
/* ---- 字段小表（CanvasGrid）：排序受控，右键复制字段名 ---- */
const fieldSort = ref({ key: undefined, dir: 1 })
const selFkCols = computed(() => new Set((selTable.value?.foreign_keys || []).flatMap(f => f.columns)))
const fieldCols = computed(() => [
  { key: 'name', title: $t('字段'), width: 130, mono: true,
    format: c => ({ text: c.name, bold: !!c.primary_key,
      icons: c.primary_key ? [{ name: 'mdi-key-outline', size: 13, color: 'var(--warning)' }]
        : selFkCols.value.has(c.name) ? [{ name: 'mdi-link-variant', size: 13, color: 'var(--primary)' }] : [] }) },
  { key: 'data_type', title: $t('类型'), width: 96, mono: true },
  { key: 'nullable', title: $t('可空'), width: 48, align: 'center',
    format: c => ({ text: c.nullable ? $t('是') : $t('否'), muted: !c.nullable }) },
  { key: 'default', title: $t('默认值'), mono: true,
    format: c => c.default == null ? { text: '—', muted: true } : { text: String(c.default) } },
])
const sortedFields = computed(() => {
  const cols = selTable.value?.columns || []
  const { key, dir } = fieldSort.value
  if (!key) return cols
  return [...cols].sort((a, b) => String(a[key] ?? '').localeCompare(String(b[key] ?? ''), 'zh', { numeric: true }) * dir)
})
async function copyField(c) {
  if (!c) return
  try { await navigator.clipboard.writeText(c.name); showMsg($t('已复制字段名 {0}', [c.name]), true) } catch { showMsg($t('复制失败'), false) }
}
const designerOpen = ref(false)
function selectTable(name) { sel.value = name }
const savedTable = ref(''), savedTick = ref(0)
async function onDesignerDone(info) {
  designerOpen.value = false
  savedTable.value = sel.value
  showMsg(info?.simulated ? $t('表结构已更新（浏览器模拟，未写入数据库）') : $t('表结构已更新，ER 图已刷新'), true)
  await load(); emit('changed'); savedTick.value++
  if (savedTable.value) focusOn(savedTable.value)
}
// 阶段 2 ER 节点五出口：打开数据/新建查询/设计表/问 AI/导出 DDL
// 原位 AI：关系解读只读；JOIN 草稿只复制不执行
function aiEr(id) {
  const t = selTable.value; if (!t) return
  const other = tables.value.find(x => x.name === manualToTable.value)
  runAiAction(id, { title: id === 'er.join' ? $t('生成 JOIN 草稿') : $t('关系解读'),
    asset: props.asset, objectName: other ? `${t.name} × ${other.name}` : t.name,
    table: t, tables: tables.value, a: t, b: other || {}, relations: allRelations.value,
    evidence: [{ label: $t('表'), value: t.name }],
    applyLabel: $t('复制草稿'),
    onApply: text => navigator.clipboard?.writeText(text || '') })
}
const nodeActions = computed(() => selTable.value
  ? erTableActions({ asset: props.asset, db: curSchema.value,
      table: selTable.value.name, columns: selTable.value.columns })
  : [])
async function runNodeAction(a) {
  if (a.key === 'design') { designerOpen.value = true; return }
  if (a.key === 'export-ddl') return exportDdl()
  if (a.key === 'open-data') emit('open-data', selTable.value.name)
  if (a.intent) dispatchSceneIntent(a.intent)
}
async function exportDdl() {
  if (!real.value) { showMsg($t('导出 DDL 需在桌面端连接真实数据库后使用'), false); return }
  try {
    const { save } = await import('@tauri-apps/plugin-dialog')
    const path = await save({ defaultPath: selTable.value.name + '.sql',
      filters: [{ name: 'SQL', extensions: ['sql'] }] })
    if (!path) return
    await dbExportDdl(rawOf(props.asset), curSchema.value || null,
      selTable.value.name, path)
    showMsg($t('DDL 已导出到 {0}', [path]), true)
  } catch (e) { showMsg($t('导出 DDL 失败：') + errText(e), false) }
}
function focusOn(name) {
  const t = tables.value.find(x => x.name === name)
  if (!t || !pos[name]) return
  selectTable(name)
  const el = canvasEl.value
  if (el) {
    view.x = (el.clientWidth - 340) / 2 - (pos[name].x + W / 2) * view.k
    view.y = el.clientHeight / 2 - (pos[name].y + (nodeVm.value.get(name)?.h || 0) / 2) * view.k
    applyView(true); viewTick.value++
  }
}
watch(() => props.focusTable, v => { if (v) focusOn(v) })
let resizeObs = null
onMounted(async () => {
  if (canvasEl.value && typeof ResizeObserver !== 'undefined') {
    resizeObs = new ResizeObserver(entries => {
      const r = entries[0]?.contentRect
      if (r && (Math.abs(r.width - canvasSize.value.w) > 1 || Math.abs(r.height - canvasSize.value.h) > 1))
        canvasSize.value = { w: r.width, h: r.height }
    })
    resizeObs.observe(canvasEl.value)
  }
  await load()
  await nextTick(); applyView(true)
  if (props.focusTable) focusOn(props.focusTable)
})
onBeforeUnmount(() => {
  resizeObs?.disconnect()
  clearTimeout(kwTimer); clearTimeout(saveTimer); clearTimeout(tickTimer)
})
</script>
<style scoped>
.er-root{height:100%;min-height:0;display:flex;flex-direction:column;background:var(--surface)}
.er-actions{display:flex;gap:4px;flex-wrap:wrap;padding:6px 12px;border-bottom:1px solid var(--border)}
.er-search{position:relative;width:190px}.er-search input{height:26px;padding-left:26px}
.er-search .v-icon{position:absolute;left:6px;top:5px;color:var(--muted)}
.er-body{flex:1;min-height:0;display:flex}
.er-canvas{flex:1;min-width:0;position:relative;overflow:hidden;background-color:var(--surface-2);background-image:radial-gradient(circle,var(--border) 1px,transparent 1.2px);background-size:24px 24px}
.er-svg{width:100%;height:100%;display:block;cursor:grab;touch-action:none}
.er-svg:active{cursor:grabbing}
.er-node{cursor:pointer}
.er-world{will-change:transform}
.er-box{fill:var(--surface);stroke:var(--border);stroke-width:1}
.er-box.sel{stroke:var(--primary);stroke-width:2}
.er-box.hit{stroke:var(--warning);stroke-width:2}
.er-title{font-size:13px;font-weight:650;fill:var(--text)}
.er-sub{font-size:11px;fill:var(--muted)}
.er-col{font-size:12px;fill:var(--text)}
.er-col.pk{font-weight:600}
.er-type{font-size:11px;fill:var(--muted);font-family:ui-monospace,Menlo,monospace}
.er-edge{fill:none;stroke:var(--muted);stroke-width:1.5;opacity:.65}
.er-edge.hot{stroke:var(--primary);opacity:1;stroke-width:2.2}
.er-edge.logical{stroke-dasharray:6 4;stroke:var(--warning)}
.er-edge.logical.confirmed{stroke:var(--success)}
.er-state{position:absolute;inset:0;display:flex;align-items:center;justify-content:center;color:var(--muted)}
.er-hint{position:absolute;left:10px;bottom:8px;font-size:11px;color:var(--muted);background:var(--surface);
  border:1px solid var(--border-soft);border-radius:6px;padding:3px 8px;pointer-events:none}
.er-panel{width:min(360px,42vw);flex:none;border-left:1px solid var(--border-soft);display:flex;flex-direction:column;min-height:0}
.er-panel-head{display:flex;align-items:center;gap:7px;padding:9px 12px;border-bottom:1px solid var(--border-soft);flex-wrap:wrap}
.er-panel-body{flex:1;min-height:0;overflow:auto;padding:10px 12px}
.er-panel-foot{display:flex;align-items:center;gap:8px;padding:9px 12px;border-top:1px solid var(--border-soft)}
.er-sec{font-weight:600;margin:14px 0 8px}
.er-sec:first-child{margin-top:0}
.er-grid{border:1px solid var(--border-soft);border-radius:6px;overflow:hidden}
.er-note{font-size:11.5px;color:var(--muted);line-height:1.6;margin-top:8px;word-break:break-all}
</style>
