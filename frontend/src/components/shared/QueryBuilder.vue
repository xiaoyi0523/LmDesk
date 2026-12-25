<template>
  <component :is="embedded ? 'div' : LmDialog" v-bind="embedded ? { class: 'qb-embed' } : { title: $t('可视化查询构建器'), width: 1160 }" @close="$emit('close')">
    <div class="qb">
      <div v-if="usingSample" class="lm-msg warn">
        {{ $t('当前连接没有可用的表结构，画布使用示例表演示；连接真实库后显示真实表') }}</div>
      <div v-if="notice" class="lm-msg" :class="{ warn: pureSql }">{{ notice }}</div>
      <div class="qb-main">
        <div class="qb-side">
          <input v-model="kw" class="lm-input" :placeholder="$t('搜索表')">
          <div class="qb-table-list">
            <div v-for="t in filteredTables" :key="t.name" class="qb-table-item"
              draggable="true" :title="$t('点击或拖到画布添加')"
              @click="addTable(t.name)" @dragstart="onDragStart($event, t.name)">
              <v-icon size="13">mdi-table</v-icon>
              <span class="name">{{ t.name }}</span>
              <span class="muted">{{ $t('{0} 字段', [t.columns.length]) }}</span>
              <v-icon size="13" class="add">mdi-plus</v-icon>
            </div>
            <div v-if="!filteredTables.length" class="muted empty">{{ $t('没有匹配的表') }}</div>
          </div>
          <button class="lm-btn ghost" :disabled="model.tables.length < 2" @click="applySuggestedJoins">
            <v-icon size="13">mdi-link-variant</v-icon>{{ $t('按外键建议 JOIN') }}</button>
          <div v-if="pendingLink" class="lm-msg">
            {{ $t('正在连线：{0}，再点另一张表的字段完成 JOIN', [`${pendingLink.alias}.${pendingLink.field}`]) }}
            <button class="lm-btn ghost sm" @click="pendingLink = null">{{ $t('取消') }}</button>
          </div>
        </div>
        <div ref="canvasEl" class="qb-canvas" @dragover.prevent @drop="onDrop">
          <svg class="qb-lines">
            <line v-for="(j, i) in model.joins" :key="i" v-bind="lineOf(j)" />
          </svg>
          <div v-if="!model.tables.length" class="qb-canvas-empty muted">
            <v-icon size="26">mdi-table-plus</v-icon>
            <span>{{ $t('从左侧点选或拖入表，勾选字段生成 SELECT，点字段右侧连线按钮建 JOIN') }}</span>
          </div>
          <div v-for="t in model.tables" :key="t.alias" class="qb-card"
            :style="{ left: posOf(t.alias).x + 'px', top: posOf(t.alias).y + 'px' }">
            <div class="qb-card-head" @pointerdown="startDrag($event, t.alias)">
              <v-icon size="13">mdi-table</v-icon>
              <span class="name" :title="t.name">{{ t.name }}</span>
              <input v-model="t.alias" class="lm-input alias" :title="$t('别名')"
                @pointerdown.stop @focus="aliasBefore = t.alias" @change="renameAlias(t)">
              <button class="lm-icon-btn" :title="$t('移出画布')" @pointerdown.stop
                @click="removeTable(t.alias)"><v-icon size="13">mdi-close</v-icon></button>
            </div>
            <div class="qb-fields">
              <div v-for="c in fieldsOf(t.name)" :key="c.name" class="qb-field"
                :class="{ linking: pendingLink && pendingLink.alias !== t.alias }">
                <label class="chk">
                  <input type="checkbox" :checked="isSelected(t.alias, c.name)"
                    @change="toggleSelect(t.alias, c.name, $event.target.checked)">
                  <span class="fname">{{ c.name }}</span>
                </label>
                <span class="muted ftype">{{ c.type }}</span>
                <button class="lm-icon-btn" :title="$t('连线 JOIN')"
                  @click="linkField(t.alias, c.name)">
                  <v-icon size="12">mdi-link-variant-plus</v-icon></button>
              </div>
              <div v-if="!fieldsOf(t.name).length" class="muted empty">
                {{ $t('该表字段未知（元数据未加载）') }}</div>
            </div>
          </div>
        </div>
      </div>
      <div v-if="model.joins.length" class="qb-joins">
        <div v-for="(j, i) in model.joins" :key="i" class="qb-row">
          <select v-model="j.type" class="lm-input join-type">
            <option v-for="jt in JOIN_TYPES" :key="jt" :value="jt">{{ jt }} JOIN</option>
          </select>
          <span class="mono">{{ j.leftTable }}.{{ j.leftField }}</span>
          <span class="muted">=</span>
          <span class="mono">{{ j.rightTable }}.{{ j.rightField }}</span>
          <span class="sp"></span>
          <button class="lm-icon-btn" :title="$t('删除')" @click="model.joins.splice(i, 1)">
            <v-icon size="13">mdi-delete-outline</v-icon></button>
        </div>
      </div>
      <div class="qb-tabs">
        <button v-for="tab in TABS" :key="tab.key" class="qb-tab"
          :class="{ on: activeTab === tab.key }" @click="activeTab = tab.key">
          {{ tab.label }}<span v-if="tabCount(tab.key)" class="badge">{{ tabCount(tab.key) }}</span>
        </button>
      </div>
      <div class="qb-tab-body">
        <template v-if="activeTab === 'selects'">
          <div v-if="!model.selects.length" class="muted empty">
            {{ $t('在画布表卡片上勾选字段后，这里可设聚合与别名') }}</div>
          <div v-for="(s, i) in model.selects" :key="i" class="qb-row">
            <span class="mono grow">{{ s.table }}.{{ s.field }}</span>
            <select v-model="s.agg" class="lm-input agg">
              <option value="">{{ $t('无聚合') }}</option>
              <option v-for="a in AGGS" :key="a" :value="a">{{ a }}</option>
            </select>
            <input v-model="s.alias" class="lm-input alias-in" :placeholder="$t('别名')">
            <button class="lm-icon-btn" :title="$t('删除')" @click="model.selects.splice(i, 1)">
              <v-icon size="13">mdi-delete-outline</v-icon></button>
          </div>
        </template>
        <template v-else-if="activeTab === 'conditions' || activeTab === 'having'">
          <div v-for="(c, i) in model[activeTab]" :key="i" class="qb-row">
            <select v-if="i > 0" v-model="c.connector" class="lm-input conn">
              <option>AND</option><option>OR</option>
            </select>
            <select v-model="c.table" class="lm-input tbl" @change="c.field = fieldsOfAlias(c.table)[0]?.name || ''">
              <option v-for="t in model.tables" :key="t.alias" :value="t.alias">{{ t.alias }}</option>
            </select>
            <select v-model="c.field" class="lm-input fld">
              <option v-for="f in fieldsOfAlias(c.table)" :key="f.name" :value="f.name">{{ f.name }}</option>
            </select>
            <select v-model="c.op" class="lm-input op">
              <option v-for="op in OPS" :key="op" :value="op">{{ op }}</option>
            </select>
            <input v-if="!['IS NULL', 'IS NOT NULL'].includes(c.op)" v-model="c.value"
              class="lm-input grow" :placeholder="$t('值（字符串自动加引号由生成器处理）')">
            <button class="lm-icon-btn" :title="$t('删除')" @click="model[activeTab].splice(i, 1)">
              <v-icon size="13">mdi-delete-outline</v-icon></button>
          </div>
          <button class="lm-btn ghost sm" :disabled="!model.tables.length"
            @click="addCondition(activeTab)">
            <v-icon size="12">mdi-plus</v-icon>{{ $t('添加条件') }}</button>
        </template>
        <template v-else-if="activeTab === 'groupBy' || activeTab === 'orderBy'">
          <div v-for="(g, i) in model[activeTab]" :key="i" class="qb-row">
            <select v-model="g.table" class="lm-input tbl" @change="g.field = fieldsOfAlias(g.table)[0]?.name || ''">
              <option v-for="t in model.tables" :key="t.alias" :value="t.alias">{{ t.alias }}</option>
            </select>
            <select v-model="g.field" class="lm-input fld">
              <option v-for="f in fieldsOfAlias(g.table)" :key="f.name" :value="f.name">{{ f.name }}</option>
            </select>
            <select v-if="activeTab === 'orderBy'" v-model="g.dir" class="lm-input conn">
              <option>ASC</option><option>DESC</option>
            </select>
            <span class="sp"></span>
            <button class="lm-icon-btn" :title="$t('删除')" @click="model[activeTab].splice(i, 1)">
              <v-icon size="13">mdi-delete-outline</v-icon></button>
          </div>
          <button class="lm-btn ghost sm" :disabled="!model.tables.length"
            @click="addGroupOrder(activeTab)">
            <v-icon size="12">mdi-plus</v-icon>{{ activeTab === 'groupBy' ? $t('添加分组字段') : $t('添加排序字段') }}</button>
        </template>
        <template v-else>
          <div class="qb-row">
            <span>{{ $t('最多返回行数（留空不限）') }}</span>
            <input v-model.number="limitInput" type="number" min="1" class="lm-input limit-in"
              :placeholder="$t('不限')">
          </div>
        </template>
      </div>
      <div class="qb-sql-head">
        <b>SQL</b>
        <span v-if="pureSql" class="lm-tag">{{ $t('纯 SQL 模式') }}</span>
        <span v-else-if="manual" class="lm-tag">{{ $t('已手改，未同步画布') }}</span>
        <span v-if="genError" class="muted">{{ genError }}</span>
        <span class="sp"></span>
        <button class="lm-btn ghost sm" :disabled="!sqlText.trim()" @click="parseBack">
          <v-icon size="12">mdi-undo-variant</v-icon>{{ $t('解析回画布') }}</button>
        <button class="lm-btn ghost sm" :disabled="!sqlText.trim()" @click="copySql">
          <v-icon size="12">mdi-content-copy</v-icon>{{ $t('复制 SQL') }}</button>
      </div>
      <textarea v-model="sqlText" class="qb-sql mono" spellcheck="false"
        :placeholder="$t('画布生成的 SQL 显示在这里，可直接手改')" @input="onSqlInput"></textarea>
    </div>
    <div v-if="embedded" class="qb-foot">
      <button class="lm-btn" @click="$emit('close')">{{ $t('关闭') }}</button>
      <button class="lm-btn" :disabled="!sqlText.trim()" @click="$emit('save', sqlText)">
        <v-icon size="14">mdi-content-save-outline</v-icon>{{ $t('存草稿') }}</button>
      <button class="lm-btn primary" :disabled="!sqlText.trim()" @click="$emit('execute', sqlText)">
        <v-icon size="14">mdi-play-circle-outline</v-icon>{{ $t('执行') }}</button>
    </div>
    <template v-if="!embedded" #footer>
      <button class="lm-btn" @click="$emit('close')">{{ $t('关闭') }}</button>
      <button class="lm-btn" :disabled="!sqlText.trim()" @click="$emit('save', sqlText)">
        <v-icon size="14">mdi-content-save-outline</v-icon>{{ $t('存草稿') }}</button>
      <button class="lm-btn primary" :disabled="!sqlText.trim()" @click="$emit('execute', sqlText)">
        <v-icon size="14">mdi-play-circle-outline</v-icon>{{ $t('执行') }}</button>
    </template>
  </component>
</template>
<script setup>
import { ref, reactive, computed, watch, onMounted } from 'vue'
import LmDialog from './LmDialog.vue'
import { buildQuerySql, parseQueryToModel, suggestJoins } from '../../utils/query-builder-sql.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  tables: { type: Array, default: () => [] },
  relations: { type: Array, default: () => [] },
  dialect: { type: String, default: '' },
  initialSql: { type: String, default: '' },
  embedded: { type: Boolean, default: false },
})
defineEmits(['execute', 'save', 'close'])

const JOIN_TYPES = ['INNER', 'LEFT', 'RIGHT', 'FULL', 'CROSS']
const AGGS = ['COUNT', 'SUM', 'AVG', 'MAX', 'MIN']
const OPS = ['=', '<>', '>', '>=', '<', '<=', 'LIKE', 'IN', 'IS NULL', 'IS NOT NULL', 'BETWEEN']
const TABS = computed(() => [
  { key: 'selects', label: 'SELECT' },
  { key: 'conditions', label: 'WHERE' },
  { key: 'groupBy', label: 'GROUP BY' },
  { key: 'having', label: 'HAVING' },
  { key: 'orderBy', label: 'ORDER BY' },
  { key: 'limit', label: 'LIMIT' },
])
const SAMPLE_TABLES = [
  { name: 'users', columns: [{ name: 'id', type: 'bigint' }, { name: 'username', type: 'varchar' }, { name: 'created_at', type: 'datetime' }] },
  { name: 'orders', columns: [{ name: 'id', type: 'bigint' }, { name: 'user_id', type: 'bigint' }, { name: 'amount', type: 'decimal' }, { name: 'status', type: 'tinyint' }] },
]
const usingSample = computed(() => !props.tables.length)
const allTables = computed(() => (props.tables.length ? props.tables : SAMPLE_TABLES).map(t => ({
  name: t.name,
  columns: (t.columns || t.children || []).map(c =>
    typeof c === 'string' ? { name: c, type: '' } : { name: c.name, type: c.type || c.data_type || '' }),
})))
const kw = ref('')
const filteredTables = computed(() => allTables.value
  .filter(t => !kw.value || t.name.toLowerCase().includes(kw.value.toLowerCase())))

const emptyModel = () => ({ tables: [], joins: [], selects: [], conditions: [],
  groupBy: [], having: [], orderBy: [], limit: null })
const model = reactive(emptyModel())
const positions = reactive({})
const activeTab = ref('selects')
const pendingLink = ref(null), aliasBefore = ref('')
const notice = ref(''), pureSql = ref(false), manual = ref(false)
const sqlText = ref(''), canvasEl = ref(null)

const fieldsOf = (name) => allTables.value.find(t => t.name === name)?.columns || []
const fieldsOfAlias = (alias) => {
  const t = model.tables.find(x => x.alias === alias)
  return t ? fieldsOf(t.name) : []
}
const posOf = (alias) => positions[alias] || { x: 16, y: 16 }
const tabCount = (key) => key === 'limit' ? (model.limit ? 1 : 0) : model[key].length

function uniqueAlias(name) {
  const base = name.replace(/[^A-Za-z0-9_]/g, '_')
  let alias = base, n = 2
  while (model.tables.some(t => t.alias === alias)) alias = `${base}_${n++}`
  return alias
}
function addTable(name, pos) {
  const alias = uniqueAlias(name)
  const i = model.tables.length
  positions[alias] = pos || { x: 16 + (i % 3) * 240, y: 16 + Math.floor(i / 3) * 190 }
  model.tables.push({ name, alias })
  pureSql.value = false
}
function removeTable(alias) {
  model.tables = model.tables.filter(t => t.alias !== alias)
  for (const key of ['joins', 'selects', 'conditions', 'groupBy', 'having', 'orderBy']) {
    model[key] = model[key].filter(r =>
      r.table !== alias && r.leftTable !== alias && r.rightTable !== alias)
  }
  delete positions[alias]
  if (pendingLink.value?.alias === alias) pendingLink.value = null
}
function renameAlias(t) {
  const before = aliasBefore.value
  t.alias = (t.alias || t.name).trim().replace(/\s+/g, '_')
  if (model.tables.filter(x => x.alias === t.alias).length > 1) t.alias = uniqueAlias(t.alias)
  if (!before || before === t.alias) return
  // 别名是模型内引用键：改名同步 joins/selects/条件等全部引用与卡片位置
  for (const key of ['joins', 'selects', 'conditions', 'groupBy', 'having', 'orderBy']) {
    for (const r of model[key]) {
      if (r.table === before) r.table = t.alias
      if (r.leftTable === before) r.leftTable = t.alias
      if (r.rightTable === before) r.rightTable = t.alias
    }
  }
  positions[t.alias] = positions[before] || { x: 16, y: 16 }
  delete positions[before]
}
const isSelected = (alias, field) =>
  model.selects.some(s => s.table === alias && s.field === field)
function toggleSelect(alias, field, on) {
  if (on) model.selects.push({ table: alias, field, agg: '', alias: '' })
  else model.selects = model.selects.filter(s => !(s.table === alias && s.field === field))
}
function linkField(alias, field) {
  const from = pendingLink.value
  if (!from || from.alias === alias) { pendingLink.value = { alias, field }; return }
  const dup = model.joins.some(j =>
    (j.leftTable === from.alias && j.leftField === from.field
      && j.rightTable === alias && j.rightField === field)
    || (j.leftTable === alias && j.leftField === field
      && j.rightTable === from.alias && j.rightField === from.field))
  if (!dup) model.joins.push({ type: 'INNER', leftTable: from.alias,
    leftField: from.field, rightTable: alias, rightField: field })
  pendingLink.value = null
}
const lineOf = (j) => {
  const a = posOf(j.leftTable), b = posOf(j.rightTable)
  return { x1: a.x + 220, y1: a.y + 34, x2: b.x, y2: b.y + 34 }
}
function applySuggestedJoins() {
  let suggested
  try { suggested = suggestJoins(model.tables.map(t => t.name), props.relations) || [] } catch { suggested = [] }
  if (!suggested.length) {
    try { suggested = suggestJoins(model.tables, props.relations) || [] } catch { suggested = [] }
  }
  const aliasOfName = (n) => model.tables.find(t => t.name === n || t.alias === n)?.alias
  let added = 0
  for (const s of suggested) {
    const leftTable = aliasOfName(s.leftTable || s.from_table || s.fromTable)
    const rightTable = aliasOfName(s.rightTable || s.to_table || s.toTable)
    const leftField = s.leftField || s.from_columns?.[0] || s.fromField
    const rightField = s.rightField || s.to_columns?.[0] || s.toField
    if (!leftTable || !rightTable || !leftField || !rightField || leftTable === rightTable) continue
    if (model.joins.some(j => j.leftTable === leftTable && j.leftField === leftField
      && j.rightTable === rightTable && j.rightField === rightField)) continue
    const type = String(s.type || 'INNER').toUpperCase().replace(/\s*JOIN$/, '')
    model.joins.push({ type: JOIN_TYPES.includes(type) ? type : 'INNER',
      leftTable, leftField, rightTable, rightField })
    added++
  }
  notice.value = added
    ? $t('已按外键添加 {0} 条 JOIN，可在下方改连接类型', [added])
    : $t('没有可建议的 JOIN（所选表之间无已知外键关系）')
}
function addCondition(key) {
  const t = model.tables[0]
  model[key].push({ table: t.alias, field: fieldsOf(t.name)[0]?.name || '',
    op: '=', value: '', connector: 'AND' })
}
function addGroupOrder(key) {
  const t = model.tables[0]
  const row = { table: t.alias, field: fieldsOf(t.name)[0]?.name || '' }
  if (key === 'orderBy') row.dir = 'ASC'
  model[key].push(row)
}
const limitInput = computed({
  get: () => model.limit ?? '',
  set: (v) => { model.limit = Number(v) > 0 ? Number(v) : null },
})

// 画布拖表：左侧拖入 + 卡片头部拖动
function onDragStart(e, name) { e.dataTransfer.setData('text/plain', name) }
function onDrop(e) {
  const name = e.dataTransfer.getData('text/plain')
  if (!name || !allTables.value.some(t => t.name === name)) return
  const rect = canvasEl.value.getBoundingClientRect()
  addTable(name, { x: Math.max(4, e.clientX - rect.left - 60),
    y: Math.max(4, e.clientY - rect.top - 16) })
}
function startDrag(e, alias) {
  if (e.button !== 0) return
  const start = posOf(alias), sx = e.clientX, sy = e.clientY
  const move = (ev) => {
    positions[alias] = { x: Math.max(0, start.x + ev.clientX - sx),
      y: Math.max(0, start.y + ev.clientY - sy) }
  }
  const up = () => {
    removeEventListener('pointermove', move)
    removeEventListener('pointerup', up)
  }
  addEventListener('pointermove', move)
  addEventListener('pointerup', up)
}

// SQL 生成 / 手改 / 解析回画布：手改不丢内容，解析不了切纯 SQL 模式
const generatedResult = computed(() => {
  if (!model.tables.length) return { sql: '', error: '' }
  try {
    return { sql: buildQuerySql(JSON.parse(JSON.stringify(model)), props.dialect) || '', error: '' }
  } catch (e) {
    return { sql: '', error: $t('SQL 生成失败：{0}', [errText(e)]) }
  }
})
const generated = computed(() => generatedResult.value.sql)
const genError = computed(() => generatedResult.value.error)
watch(generated, (sql) => { if (!manual.value) sqlText.value = sql })
function onSqlInput() { manual.value = sqlText.value !== generated.value }
function applyModel(m) {
  const next = { ...emptyModel(), ...m }
  next.tables = (next.tables || []).map(t =>
    typeof t === 'string' ? { name: t, alias: t } : { name: t.name, alias: t.alias || t.name })
  for (const key of Object.keys(emptyModel())) model[key] = next[key] ?? emptyModel()[key]
  model.tables.forEach((t, i) => {
    if (!positions[t.alias]) {
      positions[t.alias] = { x: 16 + (i % 3) * 240, y: 16 + Math.floor(i / 3) * 190 }
    }
  })
}
function parseBack() {
  let m
  try { m = parseQueryToModel(sqlText.value) } catch { m = null }
  if (!m) {
    pureSql.value = true
    manual.value = true
    notice.value = $t('这段 SQL 超出构建器可表达范围，已切换纯 SQL 模式，内容保留在下方可直接执行/存草稿')
    return
  }
  applyModel(m)
  pureSql.value = false
  manual.value = false
  notice.value = $t('已解析回画布')
}
async function copySql() {
  try { await navigator.clipboard.writeText(sqlText.value); notice.value = $t('已复制') } catch { /* 剪贴板不可用时静默 */ }
}
onMounted(() => {
  if (!props.initialSql?.trim()) return
  sqlText.value = props.initialSql
  let m
  try { m = parseQueryToModel(props.initialSql) } catch { m = null }
  if (m) { applyModel(m); manual.value = false }
  else { pureSql.value = true; manual.value = true
    notice.value = $t('当前编辑器 SQL 超出构建器可表达范围，已切换纯 SQL 模式，内容未丢失') }
})
</script>
<style scoped>
.qb{display:flex;flex-direction:column;gap:9px}
.qb-main{display:flex;gap:10px}
.qb-side{width:200px;flex:none;display:flex;flex-direction:column;gap:7px}
.qb-table-list{border:1px solid var(--border-soft, rgba(128,128,128,.25));border-radius:8px;
  overflow:auto;max-height:300px;padding:4px}
.qb-table-item{display:flex;align-items:center;gap:6px;padding:5px 7px;border-radius:5px;
  cursor:pointer;font-size:12px}
.qb-table-item:hover{background:var(--surface-muted, rgba(128,128,128,.12))}
.qb-table-item .name{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.qb-table-item .add{opacity:.45}
.qb-canvas{position:relative;flex:1;min-width:0;height:344px;overflow:auto;border-radius:8px;
  border:1px dashed var(--border, rgba(128,128,128,.4));
  background:var(--surface-muted, rgba(128,128,128,.06))}
.qb-lines{position:absolute;inset:0;width:100%;height:100%;pointer-events:none}
.qb-lines line{stroke:var(--primary);stroke-width:1.6;stroke-dasharray:5 3;opacity:.75}
.qb-canvas-empty{height:100%;display:flex;flex-direction:column;align-items:center;
  justify-content:center;gap:8px;font-size:12px;padding:0 40px;text-align:center}
.qb-card{position:absolute;width:220px;background:var(--surface);border-radius:8px;
  border:1px solid var(--border-soft, rgba(128,128,128,.3));box-shadow:var(--shadow, 0 2px 8px rgba(0,0,0,.12))}
.qb-card-head{display:flex;align-items:center;gap:5px;padding:5px 7px;cursor:move;
  border-bottom:1px solid var(--border-soft, rgba(128,128,128,.2));font-size:12px;font-weight:600}
.qb-card-head .name{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.qb-card-head .alias{width:64px;height:22px;font-size:11.5px}
.qb-fields{max-height:150px;overflow:auto;padding:3px 5px}
.qb-field{display:flex;align-items:center;gap:5px;padding:2px 3px;border-radius:4px;font-size:12px}
.qb-field:hover,.qb-field.linking{background:var(--surface-muted, rgba(128,128,128,.12))}
.qb-field .chk{display:flex;align-items:center;gap:5px;flex:1;min-width:0;cursor:pointer}
.qb-field .fname{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.qb-field .ftype{font-size:10.5px;flex:none}
.qb-joins{display:flex;flex-direction:column;gap:4px}
.qb-row{display:flex;align-items:center;gap:7px;font-size:12px}
.qb-row .sp{flex:1}.qb-row .grow{flex:1;min-width:0}
.qb-row .lm-input{height:27px}
.qb-row .join-type{width:118px}.qb-row .conn{width:76px}.qb-row .tbl{width:130px}
.qb-row .fld{width:150px}.qb-row .op{width:104px}.qb-row .agg{width:104px}
.qb-row .alias-in{width:130px}.qb-row .limit-in{width:120px}
.qb-tabs{display:flex;gap:2px;border-bottom:1px solid var(--border-soft, rgba(128,128,128,.25))}
.qb-tab{border:0;background:none;padding:5px 11px;font-size:12px;cursor:pointer;
  color:var(--muted);border-bottom:2px solid transparent}
.qb-tab.on{color:var(--text);border-bottom-color:var(--primary);font-weight:600}
.qb-tab .badge{margin-left:4px;padding:0 5px;border-radius:8px;font-size:10.5px;
  background:var(--primary);color:#fff}
.qb-tab-body{display:flex;flex-direction:column;gap:5px;min-height:34px;max-height:150px;overflow:auto}
.qb-sql-head{display:flex;align-items:center;gap:7px;font-size:12px}
.qb-sql-head .sp{flex:1}
.qb-sql{height:104px;resize:vertical;border-radius:8px;padding:8px 10px;font-size:12.5px;
  border:1px solid var(--border-soft, rgba(128,128,128,.3));
  background:var(--surface-muted, rgba(128,128,128,.06));color:var(--text)}
.empty{font-size:12px;padding:4px 2px}
.lm-btn.sm{padding:2px 8px;font-size:12px}
.lm-btn:disabled{opacity:.45;cursor:default}
.qb-embed{display:flex;flex-direction:column;flex:1;min-height:0}
.qb-embed .qb{flex:1;min-height:0}
.qb-embed .qb-canvas{height:min(52vh,560px)}
.qb-foot{display:flex;justify-content:flex-end;gap:8px;padding-top:10px}
</style>
