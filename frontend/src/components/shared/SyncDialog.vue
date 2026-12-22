<template>
  <LmDialog ref="dlg" :title="$t('数据同步')" :width="1020" preview @close="$emit('close')">
    <div class="sync-top">
      <label class="sync-field">{{ $t('源连接') }} <select v-model="sourceId" class="lm-input" @change="resetCompare">
          <option value="">{{ $t('请选择…') }}</option>
          <option v-for="a in dbAssets" :key="a.id" :value="String(a.id)">{{ a.name }}（{{ a.type }}）</option>
        </select></label>
      <button class="lm-icon-btn" :title="$t('交换源与目标')" style="margin-top:18px" @click="swap">
        <v-icon size="17">mdi-swap-horizontal</v-icon></button>
      <label class="sync-field">{{ $t('目标连接') }} <select v-model="targetId" class="lm-input" @change="resetCompare">
          <option value="">{{ $t('请选择…') }}</option>
          <option v-for="a in dbAssets" :key="a.id" :value="String(a.id)">{{ a.name }}（{{ a.type }}）</option>
        </select></label>
      <label class="sync-field" style="max-width:210px">{{ $t('库 / 模式') }} <span style="display:flex;gap:6px">
          <input v-model="schema" class="lm-input" :placeholder="$t('如 order_db')" list="sync-schemas" @change="resetCompare">
          <datalist id="sync-schemas"><option v-for="s in schemaList" :key="s" :value="s" /></datalist>
          <button class="lm-btn" :disabled="!source || loadingSchemas" :title="$t('从源连接加载库列表')" @click="loadSchemas">{{ $t('加载') }}</button>
        </span></label>
    </div>
    <div v-if="kindWarn" class="lm-msg warn" style="margin-top:10px">{{ kindWarn }}</div>
    <div v-else-if="source && target" class="lm-msg" style="margin-top:10px"> {{ $t('将把「{0}」{1} 同步到「{2}」，执行前请核对勾选项。', [source.name, schema ? ' / ' + schema : '', target.name]) }}
      <span v-if="kindOf(source)!==kindOf(target)">{{ $t('跨类型同步：字段类型按映射矩阵转换，无精确对应时降级并在差异说明标注。') }}</span></div>
    <div v-if="checkpoint" class="lm-msg warn" style="margin-top:10px">
      {{ $t('有未完成的同步任务（已完成 {0}/{1} 项），可断点续传跳过已完成项。', [checkpoint.doneIds.length, checkpoint.total]) }}
      <button class="lm-btn" @click="resumeCheckpoint">{{ $t('断点续传') }}</button>
      <button class="lm-btn ghost" @click="clearCheckpoint">{{ $t('放弃任务') }}</button>
    </div>

    <div style="display:flex;gap:10px;align-items:center;margin:14px 0 10px;flex-wrap:wrap">
      <span class="lm-seg">
        <button :class="{ on: mode === 'schema' }" @click="mode = 'schema'">{{ $t('结构同步') }}</button>
        <button :class="{ on: mode === 'data' }" @click="mode = 'data'">{{ $t('数据同步') }}</button>
      </span>
      <template v-if="mode === 'schema'">
        <button class="lm-btn primary" :disabled="!canCompare || busy" @click="compareSchema">
          <v-icon size="15">mdi-compare-horizontal</v-icon>{{ busy ? $t('对比中…') : $t('开始对比') }}</button>
        <span v-if="schemaItems.length" class="muted">{{ $t('共 {0} 项差异，已勾选 {1} 项', [schemaItems.length, checkedSchema.length]) }}</span>
      </template>
      <template v-else>
        <button class="lm-btn" :disabled="!source || busy" @click="loadTables">
          <v-icon size="15">mdi-table-search</v-icon>{{ $t('加载表列表') }}</button>
        <label class="sync-check"><input v-model="allowFullReplace" type="checkbox">{{ $t('无主键表整表覆盖') }}</label>
        <button class="lm-btn primary" :disabled="!canCompare || !pickedTables.length || busy" @click="compareData">
          <v-icon size="15">mdi-compare-horizontal</v-icon>{{ busy ? $t('对比中…') : $t('开始对比') }}</button>
        <span v-if="dataGroups.length" class="muted">{{ $t('已勾选 {0} 行变更', [checkedData.length]) }}</span>
      </template>
    </div>

    <!-- 结构对比 -->
    <template v-if="mode === 'schema'">
      <div v-if="schemaItems.length" class="lm-checks" style="margin-bottom:10px">
        <span class="muted">{{ $t('分类筛选：') }}</span>
        <button class="lm-btn" :class="{ primary: catFilter === '' }" @click="catFilter = ''">{{ $t('全部') }}</button>
        <button v-for="c in categories" :key="c" class="lm-btn" :class="{ primary: catFilter === c }"
                @click="catFilter = c">{{ catLabel(c) }}（{{ schemaItems.filter(i => i.category === c).length }}）</button>
        <span style="flex:1"></span>
        <button class="lm-btn ghost" @click="toggleAllSchema(true)">{{ $t('全选') }}</button>
        <button class="lm-btn ghost" @click="toggleAllSchema(false)">{{ $t('全不选') }}</button>
        <label class="sync-check"><input v-model="showAllSql" type="checkbox">{{ $t('预览全部勾选 SQL') }}</label>
      </div>
      <div v-if="schemaItems.length" class="sync-split">
        <div class="lm-grid-wrap sync-grid" style="flex:1.25;height:360px">
          <CanvasGrid :columns="schemaCols" :rows="sortedSchema" selectable :extra-row="false"
            :sort-key="schemaSort.key" :sort-dir="schemaSort.dir"
            :selected-indexes="schemaSelIdx" :active-index="schemaActiveIdx" :selection-highlight="false"
            :empty-text="$t('该分类下无差异')"
            @selection="onSchemaSelection" @sort="e => schemaSort = { key: e.key, dir: e.dir }"
            @row-click="(r, i, e) => { if (!e._cgInCheck) selItem = r }"
            @row-contextmenu="r => { if (r) selItem = r }" />
        </div>
        <div style="flex:1;min-width:0">
          <div class="sync-pane-h">{{ $t('SQL 预览') }}{{ showAllSql ? $t('（已勾选 {0} 项）', [checkedSchema.length]) : selItem ? ' · ' + selItem.table : '' }}</div>
          <pre class="lm-sql mono" style="max-height:322px;border-radius:0 0 8px 8px">{{ previewSql || $t('选择左侧差异项查看 SQL') }}</pre>
        </div>
      </div>
      <div v-else-if="comparedSchema" class="lm-msg ok">{{ $t('对比完成：源与目标结构一致，无差异。') }}</div>
      <div v-else class="muted" style="padding:18px 0">{{ $t('选择源、目标与库后点击「开始对比」。') }}</div>
    </template>

    <!-- 数据对比 -->
    <template v-else>
      <div v-if="tableList.length" style="margin-bottom:10px">
        <div class="lm-checks" style="margin-bottom:8px">
          <span class="muted">{{ $t('选择要对比的表（已选 {0} / {1}）：', [pickedTables.length, tableList.length]) }}</span>
          <button class="lm-btn ghost" @click="pickedTables = [...tableList]">{{ $t('全选') }}</button>
          <button class="lm-btn ghost" @click="pickedTables = []">{{ $t('清空') }}</button>
        </div>
        <div class="sync-tables">
          <label v-for="t in tableList" :key="t" class="sync-table-chip" :class="{ on: pickedTables.includes(t) }">
            <input type="checkbox" :value="t" v-model="pickedTables">{{ t }}</label>
        </div>
      </div>
      <div v-if="dataGroups.length" class="sync-split">
        <div style="flex:1.25;min-width:0;max-height:380px;overflow:auto" class="lm-grid-wrap">
          <template v-for="g in dataGroups" :key="g.table">
            <div class="sync-group-h">
              <input type="checkbox" :checked="groupAllChecked(g)" @change="toggleGroup(g, $event.target.checked)">
              <v-icon size="15">mdi-table</v-icon><b>{{ g.table }}</b>
              <span class="muted">{{ g.primary_key?.length ? $t('主键 ') + g.primary_key.join(',') : $t('无主键') }} · {{ g.items.length }} {{ $t('行变更') }}</span>
            </div>
            <div v-if="g.warning" class="lm-msg warn" style="margin:8px">{{ g.warning }}</div>
            <div v-if="g.items.length" class="sync-grid" :style="{ height: Math.min(g.items.length, 8) * 30 + 'px' }">
              <CanvasGrid :columns="dataCols" :rows="sortedGroupItems(g)" selectable hide-header :extra-row="false"
                :selected-indexes="groupSelIdx(g)" :active-index="groupActiveIdx(g)" :selection-highlight="false"
                @selection="idx => onGroupSelection(g, idx)"
                @row-click="(r, i, e) => { if (!e._cgInCheck) selItem = r }"
                @row-contextmenu="r => { if (r) selItem = r }" />
            </div>
          </template>
        </div>
        <div style="flex:1;min-width:0">
          <div class="sync-pane-h">{{ $t('SQL 预览{0}', [selItem ? ' · ' + (selItem.table || '') : '']) }}</div>
          <pre class="lm-sql mono" style="max-height:342px;border-radius:0 0 8px 8px">{{ selItem?.sql || $t('选择左侧行变更查看 SQL') }}</pre>
        </div>
      </div>
      <div v-else-if="comparedData" class="lm-msg ok">{{ $t('对比完成：所选表数据一致，无行变更。') }}</div>
      <div v-else class="muted" style="padding:18px 0">{{ $t('先加载表列表并勾选表，再点击「开始对比」。无主键表默认跳过，开启整表覆盖后全量替换。') }}</div>
    </template>

    <div v-if="err" class="lm-msg warn" style="margin-top:12px">{{ err }}</div>
    <div v-if="progress" style="margin-top:14px">
      <div style="display:flex;justify-content:space-between;margin-bottom:6px">
        <span>{{ $t('正在执行同步…') }}</span><span class="muted">{{ progress.done }} / {{ progress.total }}</span></div>
      <div class="lm-progress"><i :style="{ width: (progress.total ? progress.done / progress.total * 100 : 0) + '%' }"></i></div>
    </div>
    <div v-if="report" class="lm-msg" :class="{ ok: !report.failed?.length, warn: report.failed?.length }" style="margin-top:12px">
      <b>{{ $t('同步报告：') }}</b>{{ $t('共 {0} 项，成功 {1} 项，失败 {2} 项，跳过 {3} 项{4}', [report.total, report.success, report.failed?.length || 0, report.skipped || 0, mockNote]) }} <div v-for="f in report.failed || []" :key="f.id" style="margin-top:6px">✕ {{ f.id }}：{{ f.error }}</div>
    </div>
    <template #footer>
      <span class="muted" style="margin-right:auto">{{ mode === 'schema' ? $t('已勾选 {0} 项结构变更', [checkedSchema.length]) : $t('已勾选 {0} 行数据变更', [checkedData.length]) }}</span>
      <button class="lm-btn" :disabled="executing" @click="$refs.dlg.close()">{{ $t('关闭') }}</button>
      <button class="lm-btn primary" :disabled="executing || !(mode === 'schema' ? checkedSchema.length : checkedData.length)"
              @click="execute"><v-icon size="15">mdi-table-sync</v-icon>{{ executing ? $t('执行中…') : $t('执行同步到目标') }}</button>
    </template>
  </LmDialog>
</template>
<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import LmDialog from './LmDialog.vue'
import CanvasGrid from './CanvasGrid.vue'
import { inTauriEnv, dbMetadata, dbSchema, dbSyncCompareSchema, dbSyncCompareData, dbSyncExecute, onEvent } from '../../api/tauri.js'
import { flattenMeta } from '../../api/real.js'
import { loadAssets, mockSchema, mockSyncSchema, mockSyncData } from '../../api/tools.js'
// 全部已知种类可同步（跨类型走 lm-db 类型映射矩阵，命令层
// sync_kind_check 放行 13 种数据源任意源→目标）
const SYNC_KINDS = ['mysql','mariadb','postgres','postgresql','sqlite','sqlite3','duckdb','sql_server','sqlserver',
  'clickhouse','doris','starrocks','tdengine','cassandra','mongo','mongodb','elasticsearch','redis']
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ sourceAsset: { type: Object, default: null }, assets: { type: Array, default: null },
  schema: { type: String, default: '' } })
defineEmits(['close'])
const real = inTauriEnv()
const assets = ref(props.assets || [])
const dbAssets = computed(() => assets.value.filter(a => SYNC_KINDS.includes(String(a.kind || a.raw?.kind || '').toLowerCase())))
const sourceId = ref(''), targetId = ref(''), schema = ref(props.schema || ''), schemaList = ref([])
const source = computed(() => dbAssets.value.find(a => String(a.id) === sourceId.value) || null)
const target = computed(() => dbAssets.value.find(a => String(a.id) === targetId.value) || null)
const kindOf = a => a?.kind || a?.raw?.kind
const kindWarn = computed(() => {
  if (source.value && target.value && sourceId.value === targetId.value) return $t('源与目标不能是同一连接，请另选目标。')
  if (source.value && !SYNC_KINDS.includes(String(kindOf(source.value) || '').toLowerCase()))
    return $t('源连接类型暂不支持同步。')
  if (target.value && !SYNC_KINDS.includes(String(kindOf(target.value) || '').toLowerCase()))
    return $t('目标连接类型暂不支持同步。')
  return ''
})
const canCompare = computed(() => source.value && target.value && !kindWarn.value)
const mode = ref('schema'), busy = ref(false), executing = ref(false), err = ref('')
const schemaItems = ref([]), comparedSchema = ref(false), catFilter = ref(''), showAllSql = ref(false)
const tableList = ref([]), pickedTables = ref([]), allowFullReplace = ref(false)
const dataGroups = ref([]), comparedData = ref(false)
const checkedIds = ref(new Set()), selItem = ref(null), progress = ref(null), report = ref(null)
const loadingSchemas = ref(false)
// 断点续传检查点（任务中心本地记录）：执行前落盘，成功后清除
const checkpoint = ref(null)
const checkpointKey = () => 'lmdesk-sync-checkpoint-' + (sourceId.value || '') + '-' + (targetId.value || '') + '-' + (schema.value || '') + '-' + mode.value
function loadCheckpoint() {
  try { checkpoint.value = JSON.parse(localStorage.getItem(checkpointKey()) || 'null') } catch { checkpoint.value = null }
}
function clearCheckpoint() { localStorage.removeItem(checkpointKey()); checkpoint.value = null }
async function resumeCheckpoint() {
  if (!checkpoint.value) return
  const done = new Set(checkpoint.value.doneIds || [])
  checkedIds.value = new Set([...checkedIds.value].filter(id => !done.has(id)))
  err.value = $t('已跳过 {0} 项已完成，重新勾选后执行剩余项', [done.size])
}
const mockNote = computed(() => real ? '' : $t('（浏览器模拟，未真正写入目标库）'))
const categories = computed(() => [...new Set(schemaItems.value.map(i => i.category))])
const shownSchema = computed(() => catFilter.value ? schemaItems.value.filter(i => i.category === catFilter.value) : schemaItems.value)
const checkedSchema = computed(() => schemaItems.value.filter(i => checkedIds.value.has(i.id)))
const allDataItems = computed(() => dataGroups.value.flatMap(g => g.items || []))
const checkedData = computed(() => allDataItems.value.filter(i => checkedIds.value.has(i.id)))
const previewSql = computed(() => showAllSql.value
  ? checkedSchema.value.map(i => `-- ${i.table} · ${catLabel(i.category)}\n${i.sql}`).join('\n\n')
  : selItem.value?.sql || '')
const CAT = { create_table: $t('新建表'), drop_table: $t('删除表'), add_column: $t('新增字段'), drop_column: $t('删除字段'),
  modify_column: $t('修改字段'), add_index: $t('新增索引'), drop_index: $t('删除索引'), add_foreign_key: $t('新增外键'),
  drop_foreign_key: $t('删除外键'), add_fk: $t('新增外键'), drop_fk: $t('删除外键'),
  insert_row: $t('新增行'), update_row: $t('更新行'), delete_row: $t('删除行'), full_replace: $t('整表覆盖'),
  create: $t('新建'), update: $t('更新'), delete: $t('删除'), drop: $t('删除') }
const CAT_TO_ACTION = { insert_row: 'insert', update_row: 'update', delete_row: 'delete', full_replace: 'replace' }
const catLabel = c => CAT[c] || c
const catColor = c => /drop|delete/.test(c) ? 'var(--danger)' : /create|add|insert/.test(c) ? 'var(--success)' : 'var(--warning)'
/** A03: 真实 SyncItem 用 category（delete_row），模拟数据用 action */
const itemAction = i => i.action || i.kind || i.type || i.op || CAT_TO_ACTION[i.category] || ''
const isDestructive = i => /drop|delete/.test(String(i.category || '')) || itemAction(i) === 'delete' || itemAction(i) === 'replace'
const actionLabel = a => ({ insert: $t('新增行'), update: $t('更新行'), delete: $t('删除行'), replace: $t('整表覆盖') })[a] || a || $t('变更')
const actionColor = a => a === 'insert' ? 'var(--success)' : (a === 'delete' || a === 'replace') ? 'var(--danger)' : 'var(--warning)'
const itemDesc = i => i.description || i.sql || JSON.stringify(i.pk ?? i.key ?? i.row ?? i)
/* ---- 对比网格（CanvasGrid）：勾选与 checkedIds 双向同步，排序受控 ---- */
const schemaCols = [
  { key: 'table', title: $t('表'), width: 150, bold: true },
  { key: 'category', title: $t('分类'), width: 110,
    format: i => ({ text: catLabel(i.category), chip: { bg: 'var(--surface-2)', fg: catColor(i.category), mono: false } }) },
  { key: 'description', title: $t('差异说明'), format: i => ({ text: i.description || '' }) },
]
const dataCols = [
  { key: 'action', title: $t('动作'), width: 92, sortable: false,
    format: i => ({ text: actionLabel(itemAction(i)), chip: { bg: 'var(--surface-2)', fg: actionColor(itemAction(i)), mono: false } }) },
  { key: 'description', title: $t('说明'), sortable: false, format: i => ({ text: itemDesc(i) }) },
]
const schemaSort = ref({ key: undefined, dir: 1 })
const sortedSchema = computed(() => {
  const { key, dir } = schemaSort.value
  if (!key) return shownSchema.value
  const val = i => key === 'category' ? catLabel(i.category) : i[key]
  return [...shownSchema.value].sort((a, b) => String(val(a) ?? '').localeCompare(String(val(b) ?? ''), 'zh', { numeric: true }) * dir)
})
const schemaSelIdx = computed(() => sortedSchema.value.flatMap((i, idx) => checkedIds.value.has(i.id) ? [idx] : []))
const schemaActiveIdx = computed(() => sortedSchema.value.findIndex(i => i.id === selItem.value?.id))
function onSchemaSelection(idx) {
  const s = new Set(checkedIds.value)
  sortedSchema.value.forEach(i => s.delete(i.id))
  idx.forEach(i => sortedSchema.value[i] && s.add(sortedSchema.value[i].id))
  checkedIds.value = s
}
const sortedGroupItems = g => g.items
const groupSelIdx = g => g.items.flatMap((i, idx) => checkedIds.value.has(i.id) ? [idx] : [])
const groupActiveIdx = g => g.items.findIndex(i => i.id === selItem.value?.id)
function onGroupSelection(g, idx) {
  const s = new Set(checkedIds.value)
  g.items.forEach(i => s.delete(i.id))
  idx.forEach(i => g.items[i] && s.add(g.items[i].id))
  checkedIds.value = s
}

onMounted(async () => {
  if (!assets.value.length) { try { assets.value = await loadAssets() } catch (e) { err.value = $t('加载连接失败：') + errText(e) } }
  const preset = props.sourceAsset
  const presetId = preset?.raw?.id ?? preset?.id
  const match = preset && dbAssets.value.find(a => String(a.id) === String(presetId) || a.name === preset.name)
  if (match) sourceId.value = String(match.id)
  else if (dbAssets.value[0]) sourceId.value = String(dbAssets.value[0].id)
  const other = dbAssets.value.find(a => String(a.id) !== sourceId.value && kindOf(a) === kindOf(source.value))
  if (other) targetId.value = String(other.id)
  if (!schema.value) schema.value = source.value?.raw?.database || (real ? '' : 'order_db')
})
function swap() { [sourceId.value, targetId.value] = [targetId.value, sourceId.value]; resetCompare() }
function resetCompare() { loadCheckpoint()
  schemaItems.value = []; dataGroups.value = []; tableList.value = []; pickedTables.value = []
  comparedSchema.value = comparedData.value = false; checkedIds.value = new Set(); selItem.value = null; report.value = null
}
async function loadSchemas() {
  loadingSchemas.value = true; err.value = ''
  try {
    schemaList.value = real ? flattenMeta(await dbMetadata(source.value.raw)).dbs
      : ['order_db', 'user_db', 'report_db']
    if (schemaList.value.length && !schemaList.value.includes(schema.value)) schema.value = schemaList.value[0]
  } catch (e) { err.value = $t('加载库列表失败：') + errText(e) }
  finally { loadingSchemas.value = false }
}
async function compareSchema() {
  busy.value = true; err.value = ''; report.value = null
  try {
    const items = real ? await dbSyncCompareSchema(source.value.raw, target.value.raw, schema.value || null)
      : await mockSyncSchema()
    schemaItems.value = items || []
    comparedSchema.value = true; catFilter.value = ''
    // A03: 删除/覆盖类默认不勾选
    checkedIds.value = new Set(schemaItems.value.filter(i => !isDestructive(i)).map(i => i.id))
    selItem.value = schemaItems.value[0] || null
  } catch (e) { err.value = $t('结构对比失败：') + errText(e) }
  finally { busy.value = false }
}
async function loadTables() {
  busy.value = true; err.value = ''
  try {
    const res = real ? await dbSchema(source.value.raw, schema.value || null) : mockSchema(schema.value)
    tableList.value = (res?.tables || []).map(t => t.name)
    pickedTables.value = [...tableList.value]
  } catch (e) { err.value = $t('加载表列表失败：') + errText(e) }
  finally { busy.value = false }
}
async function compareData() {
  busy.value = true; err.value = ''; report.value = null
  try {
    const groups = real
      ? await dbSyncCompareData(source.value.raw, target.value.raw, schema.value || null, pickedTables.value, allowFullReplace.value)
      : await mockSyncData(pickedTables.value, allowFullReplace.value)
    dataGroups.value = (groups || []).map(g => ({ ...g, items: g.items || [] }))
    comparedData.value = true
    // A03: 仅默认勾选明确安全的新增/更新；delete_row / full_replace 不默认勾选
    checkedIds.value = new Set(allDataItems.value.filter(i => {
      const a = itemAction(i)
      if (a === 'insert' || a === 'update') return true
      if (a === 'delete' || a === 'replace') return false
      return !isDestructive(i)
    }).map(i => i.id))
    selItem.value = allDataItems.value[0] || null
  } catch (e) { err.value = $t('数据对比失败：') + errText(e) }
  finally { busy.value = false }
}
function toggleAllSchema(on) {
  const s = new Set(checkedIds.value)
  shownSchema.value.forEach(i => on ? s.add(i.id) : s.delete(i.id)); checkedIds.value = s
}
const groupAllChecked = g => g.items.length && g.items.every(i => checkedIds.value.has(i.id))
function toggleGroup(g, on) {
  const s = new Set(checkedIds.value)
  g.items.forEach(i => on ? s.add(i.id) : s.delete(i.id)); checkedIds.value = s
}
let offProgress = null
onUnmounted(() => offProgress?.())
async function execute() {
  const items = mode.value === 'schema' ? checkedSchema.value : checkedData.value
  if (!items.length) return
  localStorage.setItem(checkpointKey(), JSON.stringify({ total: items.length, doneIds: [], at: Date.now() }))
  loadCheckpoint()
  // SAFE02/03：删除/整表覆盖默认不勾选（对比时已处理），执行前统一变更预览
  executing.value = true; err.value = ''; report.value = null
  progress.value = { done: 0, total: items.length }
  try {
    if (real) {
      offProgress = await onEvent('sync-progress', p => { progress.value = { done: p.done, total: p.total } })
      const { syncPreview } = await import('../safety/safety.js')
      report.value = await dbSyncExecute(target.value.raw, items, {
        schema: schema.value,
        // 指纹失效：勾选/目标/库变化后旧预览不可确认
        getCurrentPreview: () => syncPreview(target.value.raw,
          mode.value === 'schema' ? checkedSchema.value : checkedData.value, schema.value),
      })
    } else {
      for (let i = 0; i < items.length; i++) {
        await new Promise(r => setTimeout(r, 220)); progress.value = { done: i + 1, total: items.length }
      }
      report.value = { success: items.length, failed: [], total: items.length }
    }
    const failedIds = new Set((report.value.failed || []).map(f => f.id))
    const doneList = items.filter(i => !failedIds.has(i.id)).map(i => i.id)
    if (failedIds.size) {
      localStorage.setItem(checkpointKey(), JSON.stringify({ total: items.length, doneIds: doneList, at: Date.now() }))
      loadCheckpoint()
    } else clearCheckpoint()
    const doneIds = new Set(items.map(i => i.id))
    if (mode.value === 'schema') schemaItems.value = schemaItems.value.filter(i => !doneIds.has(i.id) ||
      (report.value.failed || []).some(f => f.id === i.id))
    else dataGroups.value.forEach(g => g.items = g.items.filter(i => !doneIds.has(i.id) ||
      (report.value.failed || []).some(f => f.id === i.id)))
    checkedIds.value = new Set([...checkedIds.value].filter(id => !doneIds.has(id)))
  } catch (e) { err.value = $t('同步执行失败：') + errText(e) }
  finally { executing.value = false; progress.value = null; offProgress?.(); offProgress = null }
}
</script>
<style scoped>
.sync-top{display:grid;grid-template-columns:1fr auto 1fr auto;gap:12px;align-items:start}
.sync-field{display:flex;flex-direction:column;gap:5px;font-size:12.5px;color:var(--muted)}
.sync-check{display:inline-flex;align-items:center;gap:6px;cursor:pointer}
.sync-split{display:flex;gap:14px;min-height:0}
.sync-pane-h{padding:7px 12px;background:var(--surface-2);border:1px solid var(--border-soft);
  border-radius:8px 8px 0 0;font-weight:550}
.sync-tables{display:flex;flex-wrap:wrap;gap:7px}
.sync-table-chip{display:inline-flex;align-items:center;gap:6px;padding:4px 10px;border:1px solid var(--border-soft);
  border-radius:14px;cursor:pointer;background:var(--surface-2)}
.sync-table-chip.on{border-color:var(--primary);color:var(--primary);background:var(--primary-soft)}
.sync-grid{overflow:hidden}
.sync-group-h{display:flex;align-items:center;gap:7px;padding:8px 10px;background:var(--surface-2);
  border-bottom:1px solid var(--border-soft);position:sticky;top:0}
</style>
