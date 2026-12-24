<template>
  <div class="er-root">
    <div class="lm-toolbar">
      <v-icon size="16" color="#D64545">mdi-relation-many-to-many</v-icon><b>{{ $t('ER 图') }}</b>
      <select v-if="schemas?.length" v-model="curSchema" class="lm-input" style="width:auto;min-width:130px" @change="load">
        <option v-for="s in schemas" :key="s" :value="s">{{ s }}</option>
      </select>
      <span v-else class="lm-tag">{{ curSchema || database || $t('默认库') }}</span>
      <span class="muted">{{ $t('{0} 张表 · {1} 条外键关系', [tables.length, edgeCount]) }} · {{ $t('逻辑关系 {0} 条（虚线）', [logicalEdges.length]) }}</span>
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
      <span class="muted" style="min-width:42px;text-align:center">{{ Math.round(view.k * 100) }}%</span>
      <button class="lm-icon-btn" :title="$t('放大')" @click="zoomBy(1.18)"><v-icon size="16">mdi-plus</v-icon></button>
      <span class="sp"></span>
      <div class="er-search"><v-icon size="15">mdi-magnify</v-icon>
        <input v-model="kw" class="lm-input" :placeholder="$t('搜索表（回车定位）')" @keyup.enter="locate"></div>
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
            <pattern id="er-grid" width="24" height="24" patternUnits="userSpaceOnUse">
              <circle cx="1" cy="1" r="1" fill="var(--border)" opacity=".45" /></pattern>
          </defs>
          <rect x="-100000" y="-100000" width="200000" height="200000" fill="url(#er-grid)" />
          <g :transform="`translate(${view.x},${view.y}) scale(${view.k})`">
            <path v-for="e in edges" :key="e.key" :d="e.d" class="er-edge"
                  :class="{ hot: sel && (e.from === sel || e.to === sel), logical: e.logical, confirmed: e.origin!=='inferred' }" marker-end="url(#er-arrow)">
              <title>{{ e.label }}</title></path>
            <g v-for="t in visibleTables" :key="t.name" :data-node="t.name"
               :transform="`translate(${pos[t.name]?.x || 0},${pos[t.name]?.y || 0})`" class="er-node">
              <rect :width="W" :height="nodeH(t)" rx="8" class="er-box"
                    :class="{ sel: sel === t.name, hit: kw && t.name.toLowerCase().includes(kw.toLowerCase()) }" />
              <path :d="`M0,8 a8,8 0 0 1 8,-8 h${W - 16} a8,8 0 0 1 8,8 v${HEAD - 8} h-${W} z`"
                    :fill="colorOf(t.name)" opacity=".16" />
              <rect :width="4" :height="nodeH(t)" :fill="colorOf(t.name)" />
              <text x="14" y="21" class="er-title">{{ trunc(t.name, 24) }}</text>
              <text :x="W - 10" y="21" text-anchor="end" class="er-sub">{{ $t('{0} 字段', [t.columns.length]) }}</text>
              <g v-for="(c, i) in shownCols(t)" :key="c.name">
                <text x="14" :y="HEAD + i * ROW + 15" class="er-col" :class="{ pk: c.primary_key }">
                  {{ c.primary_key ? '🔑 ' : fkCols(t).has(c.name) ? '🔗 ' : '' }}{{ trunc(c.name, 20) }}</text>
                <text :x="W - 10" :y="HEAD + i * ROW + 15" text-anchor="end" class="er-type">
                  {{ trunc(c.data_type, 16) }}{{ c.nullable ? '' : ' ·NN' }}</text>
              </g>
              <text v-if="t.columns.length > MAXROW" x="14" :y="HEAD + MAXROW * ROW + 15" class="er-sub"> {{ $t('… 还有 {0} 个字段（点表查看）', [t.columns.length - MAXROW]) }}</text>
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
import { ref, reactive, computed, watch, onMounted, nextTick } from 'vue'
import TableDesigner from './TableDesigner.vue'
import CanvasGrid from './CanvasGrid.vue'
import { dbSchema, dbExportDdl } from '../../api/tauri.js'
import DesignerSavedNext from './DesignerSavedNext.vue'
import DataDictionaryDialog from './DataDictionaryDialog.vue'
import { erTableActions } from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { isReal, rawOf } from '../../api/real.js'
import { mockSchema, getSetting, setSetting, typeKind } from '../../api/tools.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ asset: { type: Object, default: null }, schema: { type: String, default: '' },
  schemas: { type: Array, default: null },
  focusTable: { type: String, default: '' } })
const emit = defineEmits(['changed', 'open-data'])
const W = 236, HEAD = 32, ROW = 21, MAXROW = 16
const real = computed(() => isReal(props.asset))
const kind = computed(() => props.asset?.raw?.kind || typeKind[props.asset?.type] || 'mysql')
const curSchema = ref(props.schema || '')
watch(() => props.schema, v => { if (v && v !== curSchema.value) { curSchema.value = v; load() } })
const tables = ref([]), database = ref(''), loading = ref(false), err = ref(''), msg = ref(''), msgOk = ref(true)
const dictOpen = ref(false)
const logicalRelations = ref([]), savedRelations = ref({ confirmed: [], manual: [], removed: [] })
const manualFrom = ref(''), manualToTable = ref(''), manualTo = ref('')
const page = ref(0), pageSize = 200
const pageCount = computed(() => Math.max(1, Math.ceil(tables.value.length / pageSize)))
const visibleTables = computed(() => {
  const list = kw.value ? tables.value.filter(t => t.name.toLowerCase().includes(kw.value.toLowerCase())) : tables.value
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
const pos = reactive({}), view = reactive({ x: 20, y: 20, k: 1 }), sel = ref(''), kw = ref('')
const canvasEl = ref(null)
const selTable = computed(() => tables.value.find(t => t.name === sel.value) || null)
const layoutKey = () => `er_layout_${props.asset?.raw?.id || props.asset?.id || props.asset?.name || 'asset'}_${curSchema.value || database.value || 'default'}`
const trunc = (s, n) => String(s ?? '').length > n ? String(s).slice(0, n - 1) + '…' : String(s ?? '')
const shownCols = t => t.columns.slice(0, MAXROW)
const nodeH = t => HEAD + Math.min(t.columns.length, MAXROW) * ROW + (t.columns.length > MAXROW ? ROW : 0) + 8
const fkCols = t => new Set((t.foreign_keys || []).flatMap(f => f.columns))
const palette = ['#E48E00', '#3671E8', '#2E9E5B', '#7C4DBE', '#D64545', '#0E9BB5', '#D9930D', '#E5639B']
const colorOf = name => palette[[...name].reduce((a, c) => a + c.charCodeAt(0), 0) % palette.length]
const colY = (t, colName) => {
  const i = t.columns.findIndex(c => c.name === colName)
  return HEAD + Math.min(i < 0 ? 0 : i, MAXROW - 1) * ROW + ROW / 2
}
const edges = computed(() => {
  const byName = Object.fromEntries(tables.value.map(t => [t.name, t]))
  const out = []
  for (const t of tables.value) for (const fk of t.foreign_keys || []) {
    const ref = byName[fk.ref_table]; if (!ref || !pos[t.name] || !pos[ref.name]) continue
    const fromRight = pos[ref.name].x >= pos[t.name].x
    const x1 = pos[t.name].x + (fromRight ? W : 0), y1 = pos[t.name].y + colY(t, fk.columns[0])
    const x2 = pos[ref.name].x + (fromRight ? 0 : W), y2 = pos[ref.name].y + colY(ref, fk.ref_columns[0])
    const dx = Math.max(50, Math.abs(x2 - x1) / 2) * (fromRight ? 1 : -1)
    out.push({ key: t.name + ':' + fk.name, from: t.name, to: ref.name,
      label: `${fk.name}: ${t.name}.${fk.columns.join(',')} → ${ref.name}.${fk.ref_columns.join(',')}`,
      d: `M${x1},${y1} C${x1 + dx},${y1} ${x2 - dx},${y2} ${x2},${y2}` })
  }
  for (const r of allRelations.value) {
    const from = byName[r.from_table], to = byName[r.to_table]
    if (!from || !to || !pos[from.name] || !pos[to.name]) continue
    const fromRight = pos[to.name].x >= pos[from.name].x
    const x1 = pos[from.name].x + (fromRight ? W : 0), y1 = pos[from.name].y + colY(from, r.from_columns[0])
    const x2 = pos[to.name].x + (fromRight ? 0 : W), y2 = pos[to.name].y + colY(to, r.to_columns[0])
    const dx = Math.max(50, Math.abs(x2 - x1) / 2) * (fromRight ? 1 : -1)
    out.push({ key: 'logical:' + r.key, from: from.name, to: to.name, logical: true, origin: r.origin,
      label: `${$t('逻辑关系')}（${r.origin}）: ${from.name}.${r.from_columns.join(',')} → ${to.name}.${r.to_columns.join(',')}`,
      d: `M${x1},${y1} C${x1 + dx},${y1} ${x2 - dx},${y2} ${x2},${y2}` })
  }
  return out
})
const logicalEdges = computed(() => edges.value.filter(e => e.logical))
const edgeCount = computed(() => edges.value.filter(e => !e.logical).length)

async function load() {
  loading.value = true; err.value = ''
  try {
    const res = real.value ? await dbSchema(rawOf(props.asset), curSchema.value || null)
      : mockSchema(curSchema.value)
    database.value = res?.database || curSchema.value || ''
    tables.value = (res?.tables || []).map(t => ({ ...t, columns: t.columns || [],
      indexes: t.indexes || [], foreign_keys: t.foreign_keys || [] }))
    logicalRelations.value = res?.logical_relations || []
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
  await nextTick(); fit()
}
let saveTimer = null
function persistLayout() {
  clearTimeout(saveTimer)
  saveTimer = setTimeout(() => setSetting(layoutKey(), JSON.stringify(pos)).catch(() => {}), 400)
}
function autoLayout(save) {
  // 按外键依赖分层：被引用表在左，引用方在右；同层纵向堆叠
  const byName = Object.fromEntries(tables.value.map(t => [t.name, t]))
  const depth = {}
  const calc = (name, seen) => {
    if (depth[name] !== undefined) return depth[name]
    if (seen.has(name)) return 0
    seen.add(name)
    const refs = (byName[name]?.foreign_keys || []).map(f => f.ref_table).filter(r => byName[r] && r !== name)
    depth[name] = refs.length ? Math.max(...refs.map(r => calc(r, seen))) + 1 : 0
    return depth[name]
  }
  tables.value.forEach(t => calc(t.name, new Set()))
  const layers = {}
  for (const t of tables.value) (layers[depth[t.name]] ||= []).push(t)
  for (const [d, list] of Object.entries(layers)) {
    let y = 30
    for (const t of list) { pos[t.name] = { x: 30 + Number(d) * (W + 110), y }; y += nodeH(t) + 36 }
  }
  if (save) { persistLayout(); fit(); showMsg($t('已自动布局'), true) }
}
function fit() {
  const el = canvasEl.value; if (!el || !tables.value.length) return
  const xs = tables.value.map(t => pos[t.name]?.x || 0), ys = tables.value.map(t => pos[t.name]?.y || 0)
  const x2 = Math.max(...tables.value.map(t => (pos[t.name]?.x || 0) + W))
  const y2 = Math.max(...tables.value.map(t => (pos[t.name]?.y || 0) + nodeH(t)))
  const w = el.clientWidth || 800, h = el.clientHeight || 500
  view.k = Math.min(1.1, Math.max(0.15, Math.min((w - 40) / Math.max(1, x2 - Math.min(...xs)),
    (h - 40) / Math.max(1, y2 - Math.min(...ys)))))
  view.x = 20 - Math.min(...xs) * view.k; view.y = 20 - Math.min(...ys) * view.k
}
function zoomBy(f, cx, cy) {
  const el = canvasEl.value, w = el?.clientWidth || 800, h = el?.clientHeight || 500
  cx = cx ?? w / 2; cy = cy ?? h / 2
  const k2 = Math.min(2.5, Math.max(0.1, view.k * f))
  view.x = cx - (cx - view.x) * k2 / view.k; view.y = cy - (cy - view.y) * k2 / view.k; view.k = k2
}
function onWheel(e) {
  const r = canvasEl.value.getBoundingClientRect()
  zoomBy(e.deltaY < 0 ? 1.1 : 0.9, e.clientX - r.left, e.clientY - r.top)
}
let drag = null
function onDown(e) {
  const node = e.target.closest?.('[data-node]')
  drag = { name: node?.dataset.node || '', sx: e.clientX, sy: e.clientY,
    ox: node ? pos[node.dataset.node].x : view.x, oy: node ? pos[node.dataset.node].y : view.y, moved: false }
  e.currentTarget.setPointerCapture(e.pointerId)
}
function onMove(e) {
  if (!drag) return
  const dx = e.clientX - drag.sx, dy = e.clientY - drag.sy
  if (Math.abs(dx) + Math.abs(dy) > 3) drag.moved = true
  if (drag.name) pos[drag.name] = { x: drag.ox + dx / view.k, y: drag.oy + dy / view.k }
  else { view.x = drag.ox + dx; view.y = drag.oy + dy }
}
function onUp() {
  if (!drag) return
  if (drag.name && !drag.moved) selectTable(drag.name)
  else if (drag.name) persistLayout()
  drag = null
}
function locate() {
  const t = tables.value.find(t => t.name.toLowerCase().includes(kw.value.toLowerCase()))
  if (!t) { showMsg($t('未找到匹配的表'), false); return }
  selectTable(t.name)
  const el = canvasEl.value
  view.x = (el.clientWidth - (selTable.value ? 340 : 0)) / 2 - (pos[t.name].x + W / 2) * view.k
  view.y = el.clientHeight / 2 - (pos[t.name].y + nodeH(t) / 2) * view.k
}
function showMsg(m, ok) { msg.value = m; msgOk.value = ok; setTimeout(() => { if (msg.value === m) msg.value = '' }, 4000) }

/* ---- 结构编辑：统一走表设计器 ---- */
/* ---- 字段小表（CanvasGrid）：排序受控，右键复制字段名 ---- */
const fieldSort = ref({ key: undefined, dir: 1 })
const fieldCols = computed(() => [
  { key: 'name', title: $t('字段'), width: 130, mono: true,
    format: c => ({ text: c.name, bold: !!c.primary_key,
      icons: c.primary_key ? [{ name: 'mdi-key-outline', size: 13, color: 'var(--warning)' }]
        : fkCols(selTable.value).has(c.name) ? [{ name: 'mdi-link-variant', size: 13, color: 'var(--primary)' }] : [] }) },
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
    view.y = el.clientHeight / 2 - (pos[name].y + nodeH(t) / 2) * view.k
  }
}
watch(() => props.focusTable, v => { if (v) focusOn(v) })
onMounted(async () => { await load(); if (props.focusTable) focusOn(props.focusTable) })
</script>
<style scoped>
.er-root{height:100%;min-height:0;display:flex;flex-direction:column;background:var(--surface)}
.er-actions{display:flex;gap:4px;flex-wrap:wrap;padding:6px 12px;border-bottom:1px solid var(--border)}
.er-search{position:relative;width:190px}.er-search input{height:26px;padding-left:26px}
.er-search .v-icon{position:absolute;left:6px;top:5px;color:var(--muted)}
.er-body{flex:1;min-height:0;display:flex}
.er-canvas{flex:1;min-width:0;position:relative;overflow:hidden;background:var(--surface-2)}
.er-svg{width:100%;height:100%;display:block;cursor:grab;touch-action:none}
.er-svg:active{cursor:grabbing}
.er-node{cursor:pointer}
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
