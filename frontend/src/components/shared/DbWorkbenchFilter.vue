<template>
  <div class="wbf">
    <p class="muted wbf-note">
      {{ $t('服务端筛选：条件在数据库全表执行（区别于当前页查找），唯一匹配行在末页也能查到；排序自动追加主键兜底，翻页顺序稳定。') }}
    </p>
    <div class="wbf-bar">
      <select v-model="schema" class="lm-input" style="width:150px">
        <option value="">{{ $t('默认库') }}</option>
        <option v-for="db in schemas" :key="db" :value="db">{{ db }}</option>
      </select>
      <input v-model="table" class="lm-input" style="width:170px" :placeholder="$t('表名')">
      <input v-model="pkText" class="lm-input" style="width:170px" :placeholder="$t('主键列（逗号分隔，稳定排序）')">
      <button class="lm-btn primary" :disabled="!table || loading" @click="search(1)">
        <v-icon size="14">mdi-filter</v-icon>{{ $t('全表查询') }}
      </button>
      <button class="lm-btn ghost" @click="addCondition">{{ $t('加条件') }}</button>
      <button class="lm-btn ghost" @click="addSort">{{ $t('加排序') }}</button>
      <span style="flex:1"></span>
      <select class="lm-input" style="width:160px" @change="loadPreset">
        <option value="">{{ $t('保存的条件…') }}</option>
        <option v-for="p in presets" :key="p.id" :value="p.id">{{ p.name }}（{{ p.table }}）</option>
      </select>
      <button class="lm-btn ghost" :disabled="!table" @click="savePreset">{{ $t('保存条件') }}</button>
    </div>

    <div v-for="(cond, i) in conditions" :key="'c' + i" class="wbf-row">
      <input v-model="cond.column" class="lm-input" style="width:150px" :placeholder="$t('列名')">
      <select v-model="cond.op" class="lm-input" style="width:120px">
        <option v-for="op in OPS" :key="op.value" :value="op.value">{{ $t(op.label) }}</option>
      </select>
      <input v-if="!['is_null', 'is_not_null'].includes(cond.op)" v-model="cond.text"
        class="lm-input" style="flex:1"
        :placeholder="cond.op === 'in' ? $t('多个值逗号分隔') : cond.op === 'between' ? $t('起,止（如 2026-01-01,2026-01-31）') : $t('值')">
      <button class="lm-btn ghost" @click="conditions.splice(i, 1)">×</button>
    </div>
    <div v-for="(sort, i) in sorts" :key="'s' + i" class="wbf-row">
      <span class="muted">{{ $t('排序') }}</span>
      <input v-model="sort.column" class="lm-input" style="width:150px" :placeholder="$t('列名')">
      <select v-model="sort.descending" class="lm-input" style="width:100px">
        <option :value="false">{{ $t('升序') }}</option>
        <option :value="true">{{ $t('降序') }}</option>
      </select>
      <button class="lm-btn ghost" @click="sorts.splice(i, 1)">×</button>
    </div>

    <div v-if="error" class="wbf-msg err">{{ error }}</div>
    <template v-if="result">
      <div class="wbf-bar">
        <span>{{ $t('共 {0} 行', [knownTotal ?? result.page.total]) }} · {{ $t('第 {0} 页', [page]) }}</span>
        <button class="lm-btn ghost" :disabled="page <= 1 || loading" @click="search(page - 1)">{{ $t('上一页') }}</button>
        <button class="lm-btn ghost" :disabled="loading || (knownTotal !== null ? page * pageSize >= knownTotal : !result.page.has_next)" @click="search(page + 1)">{{ $t('下一页') }}</button>
        <select v-model.number="pageSize" class="lm-input" style="width:90px" @change="search(1)">
          <option :value="20">20</option><option :value="50">50</option>
          <option :value="100">100</option><option :value="500">500</option>
        </select>
        <span class="muted mono wbf-sql">{{ result.page_sql }}</span>
      </div>
      <div class="wbf-grid-wrap">
        <table class="wbf-grid">
          <thead><tr><th v-for="c in result.page.columns" :key="c">{{ c }}</th></tr></thead>
          <tbody>
            <tr v-for="(row, ri) in result.page.rows" :key="ri">
              <td v-for="(cell, ci) in row" :key="ci" :class="{ null: cell === null }">{{ fmtCell(cell) }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>
  </div>
</template>

<script setup>
import { ref, onMounted } from 'vue'
import { t as $t } from '../../locales/index.js'
import { errText } from '../../utils/errors.js'
import {
  wbTableFilter, wbFilterPresetsList, wbFilterPresetSave, parseFilterValue,
} from '../../api/db-workbench.js'

const props = defineProps({
  asset: { type: Object, required: true },
  schemas: { type: Array, default: () => [] },
  database: { type: String, default: '' },
})

const OPS = [
  { value: 'eq', label: '等于' }, { value: 'ne', label: '不等于' },
  { value: 'lt', label: '小于' }, { value: 'le', label: '小于等于' },
  { value: 'gt', label: '大于' }, { value: 'ge', label: '大于等于' },
  { value: 'contains', label: '包含' }, { value: 'starts_with', label: '开头是' },
  { value: 'ends_with', label: '结尾是' }, { value: 'is_null', label: '为空' },
  { value: 'is_not_null', label: '不为空' }, { value: 'in', label: '在列表中' },
  { value: 'between', label: '在范围内' },
]

const schema = ref(props.database || '')
const table = ref('')
const pkText = ref('id')
const conditions = ref([{ column: '', op: 'eq', text: '' }])
const sorts = ref([])
const presets = ref([])
const result = ref(null)
const error = ref('')
const loading = ref(false)
const page = ref(1)
const pageSize = ref(50)
const fmtCell = (v) => (v === null || v === undefined ? 'NULL' : (v && typeof v === 'object' && Object.keys(v).length === 1 && typeof v.$lm_bigint === 'string') ? v.$lm_bigint : typeof v === 'object' ? JSON.stringify(v) : String(v)) // DB-05 大整数标签
const toast = (msg) => dispatchEvent(new CustomEvent('lmdesk:toast', { detail: msg }))

function addCondition() { conditions.value.push({ column: '', op: 'eq', text: '' }) }
function addSort() { sorts.value.push({ column: '', descending: false }) }

function buildConditions() {
  return conditions.value
    .filter((c) => c.column.trim())
    .map((c) => {
      if (c.op === 'in' || c.op === 'between') {
        return {
          column: c.column.trim(), op: c.op,
          values: c.text.split(',').map((s) => parseFilterValue(s)),
        }
      }
      if (c.op === 'is_null' || c.op === 'is_not_null') {
        return { column: c.column.trim(), op: c.op, values: [] }
      }
      return { column: c.column.trim(), op: c.op, value: parseFilterValue(c.text), values: [] }
    })
}

// P01：首查/跳页走 COUNT+OFFSET 拿确切总数；顺序翻下一页回传
// 上一页游标走 keyset 续读（无 COUNT、无深 OFFSET），总数沿用首查值。
// 条件/排序/表/页大小任一变化签名即失效，自动回退 OFFSET。
const knownTotal = ref(null)
const cursorState = ref(null) // { signature, page, cursor }
async function search(targetPage) {
  loading.value = true
  error.value = ''
  const conditions = buildConditions()
  const sortList = sorts.value.filter((s) => s.column.trim()).map((s) => ({ column: s.column.trim(), descending: !!s.descending }))
  const tiebreakers = pkText.value.split(',').map((s) => s.trim()).filter(Boolean)
  const signature = JSON.stringify([schema.value || null, table.value.trim(), conditions, sortList, tiebreakers, pageSize.value])
  const useCursor = cursorState.value
    && cursorState.value.signature === signature
    && cursorState.value.page === targetPage - 1
    && cursorState.value.cursor?.length
    ? cursorState.value.cursor
    : null
  page.value = targetPage
  try {
    result.value = await wbTableFilter(
      props.asset,
      schema.value || null,
      table.value.trim(),
      conditions,
      sortList,
      tiebreakers,
      targetPage,
      pageSize.value,
      useCursor,
    )
    if (result.value.page.total_known !== false) knownTotal.value = result.value.page.total
    else if (!useCursor) knownTotal.value = null
    cursorState.value = result.value.next_cursor?.length
      ? { signature, page: targetPage, cursor: result.value.next_cursor }
      : null
  } catch (e) {
    error.value = errText(e)
    result.value = null
    cursorState.value = null
  } finally {
    loading.value = false
  }
}

async function savePreset() {
  const name = prompt($t('条件名称'))
  if (!name) return
  try {
    await wbFilterPresetSave({
      id: '',
      asset_id: props.asset.id || '',
      schema: schema.value || null,
      table: table.value.trim(),
      name,
      conditions: buildConditions(),
      sorts: sorts.value.filter((s) => s.column.trim()),
      updated_at: 0,
    })
    presets.value = await wbFilterPresetsList()
    toast($t('筛选条件已保存'))
  } catch (e) { toast(errText(e)) }
}

function loadPreset(event) {
  const preset = presets.value.find((p) => p.id === event.target.value)
  if (!preset) return
  schema.value = preset.schema || ''
  table.value = preset.table
  conditions.value = (preset.conditions || []).map((c) => ({
    column: c.column,
    op: c.op,
    text: c.values?.length ? c.values.join(',') : (c.value ?? ''),
  }))
  if (!conditions.value.length) conditions.value = [{ column: '', op: 'eq', text: '' }]
  sorts.value = preset.sorts || []
  event.target.value = ''
}

onMounted(async () => {
  try { presets.value = await wbFilterPresetsList() } catch { presets.value = [] }
})
</script>

<style scoped>
.wbf{font-size:12px}
.wbf-note{margin:0 0 8px}
.wbf-bar{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin-bottom:8px}
.wbf-row{display:flex;align-items:center;gap:6px;margin-bottom:6px}
.wbf-msg{padding:6px 2px}
.wbf-msg.err{color:var(--danger)}
.wbf-sql{font-size:11px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:520px}
.wbf-grid-wrap{overflow:auto;max-height:380px;border:1px solid var(--border-soft);border-radius:6px}
.wbf-grid{border-collapse:collapse;width:100%;font-size:12px}
.wbf-grid th,.wbf-grid td{border-bottom:1px solid var(--border-soft);padding:4px 8px;text-align:left;white-space:nowrap;max-width:300px;overflow:hidden;text-overflow:ellipsis}
.wbf-grid th{background:var(--surface-muted,transparent);position:sticky;top:0}
.wbf-grid td.null{color:var(--muted);font-style:italic}
.mono{font-family:ui-monospace,Menlo,Consolas,monospace}
</style>
