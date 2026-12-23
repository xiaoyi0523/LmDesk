<template>
  <LmDialog ref="dlg" :title="title" :width="620" @close="$emit('close')">
    <div class="seg" style="margin-bottom:12px">
      <button :class="{on:mode==='export'}" @click="mode='export'"><v-icon size="15">mdi-export</v-icon> {{ $t('导出') }}</button>
      <button :class="{on:mode==='import'}" @click="mode='import'"><v-icon size="15">mdi-import</v-icon> {{ $t('导入') }}</button>
    </div>

    <template v-if="mode==='export'">
      <LmField :label="$t('导出内容')" row>
        <div class="checks">
          <label><input type="radio" value="table" v-model="exportKind" :disabled="!table"> {{ $t('表数据{0}', [table ? '（'+table+'）' : '']) }}</label>
          <label v-if="hasSnapshot"><input type="radio" value="snapshot" v-model="exportKind"> {{ $t('已显示结果（不重新执行）') }}（{{ snapshotRows.length }} {{ $t('行') }}）</label>
          <label><input type="radio" value="query" v-model="exportKind" :disabled="!sql"> {{ $t('重新查询并导出') }}</label>
          <label><input type="radio" value="ddl" v-model="exportKind" :disabled="isMongo"> {{ table ? $t('表结构') : $t('整库表结构') }}（DDL）</label>
        </div>
      </LmField>
      <p v-if="exportKind==='query'" class="small-note" style="color:var(--warning)">{{ $t('将再次执行编辑器中的 SQL；若含写语句会再次写入。推荐改用「已显示结果」。') }}</p>
      <LmField v-if="exportKind!=='ddl'" :label="$t('格式')" row>
        <select v-model="format" class="lm-input" style="width:auto">
          <option value="csv">CSV</option><option value="json">JSON</option><option v-if="!isMongo" value="sql">{{ $t('SQL（INSERT 语句）') }}</option>
        </select>
      </LmField>
      <LmField :label="$t('保存到')" row>
        <div style="display:flex;gap:6px;flex:1">
          <input v-model="exportPath" class="lm-input mono" style="flex:1" :placeholder="$t('选择保存路径')">
          <button class="lm-btn" @click="pickSave">{{ $t('浏览…') }}</button>
        </div>
      </LmField>
      <p class="small-note">{{ $t('表数据分批拉取流式写入，大表不会全量进内存。SQL 格式导出为 INSERT 语句，可再导入恢复。') }}</p>
    </template>

    <template v-else>
      <LmField :label="$t('导入类型')" row>
        <div class="checks">
          <template v-if="isMongo">
            <label><input type="radio" value="json" v-model="importKind" :disabled="!table"> {{ $t('JSON 文档到集合{0}', [table ? '（'+table+'）' : '']) }}</label>
            <label><input type="radio" value="csv" v-model="importKind" :disabled="!table"> {{ $t('CSV 文档到集合{0}', [table ? '（'+table+'）' : '']) }}</label>
          </template>
          <template v-else>
            <label><input type="radio" value="csv" v-model="importKind" :disabled="!table"> {{ $t('CSV 到表{0}', [table ? '（'+table+'）' : '']) }}</label>
            <label><input type="radio" value="sql" v-model="importKind"> {{ $t('SQL 文件执行') }}</label>
          </template>
        </div>
      </LmField>
      <LmField :label="$t('源文件')" row>
        <div style="display:flex;gap:6px;flex:1">
          <input v-model="importPath" class="lm-input mono" style="flex:1" :placeholder="$t('选择要导入的文件')">
          <button class="lm-btn" @click="pickOpen">{{ $t('浏览…') }}</button>
        </div>
      </LmField>
      <LmField v-if="importKind==='csv'" :label="$t('选项')" row>
        <label class="checks"><input type="checkbox" v-model="hasHeader"> {{ $t('首行为表头（按列名映射）') }}</label>
      </LmField>
      <LmField :label="$t('文件编码')" row>
        <select v-model="encoding" class="lm-input" style="width:auto">
          <option value="auto">{{ $t('自动检测（UTF-8 / GBK）') }}</option>
          <option value="utf-8">UTF-8</option>
          <option value="gbk">GBK</option>
          <option value="gb18030">GB18030</option>
          <option value="big5">{{ $t('Big5（繁体）') }}</option>
          <option value="shift_jis">{{ $t('Shift_JIS（日文）') }}</option>
          <option value="euc-kr">{{ $t('EUC-KR（韩文）') }}</option>
          <option value="utf-16le">UTF-16LE</option>
          <option value="utf-16be">UTF-16BE</option>
          <option value="windows-1252">Windows-1252</option>
          <option value="iso-8859-1">ISO-8859-1</option>
        </select>
      </LmField>
      <p class="small-note" v-if="importKind==='json'">{{ $t('支持 JSON 数组、NDJSON（每行一篇）和单个对象；$oid/$date 等 Extended JSON 会还原为对应 BSON 类型。失败文档逐条报告。') }}</p>
      <p class="small-note" v-else-if="importKind==='csv'">{{ $t('空值与 NULL 导入为 NULL，数字/布尔自动识别，前导零数字串按文本保留。失败行会逐行报告。') }}</p>
      <p class="small-note" v-else>{{ $t('按分号切分逐条执行，失败语句收集报告后继续执行其余语句。') }}</p>
      <div v-if="progress" class="small-note">{{ $t('进度 {0} / {1} 条', [progress.done, progress.total]) }}</div>
    </template>

    <div v-if="msg" class="msg" :class="{ok:msgOk,warn:!msgOk}" style="margin-top:10px">{{ msg }}</div>
    <div v-if="errors.length" class="log" style="margin-top:8px">
      <div v-for="(e,i) in errors" :key="i">{{ e }}</div>
    </div>

    <template #footer>
      <span v-if="!realEnv" class="small-note" style="margin-right:auto">{{ $t('浏览器预览模式，桌面版可用') }}</span>
      <button class="lm-btn" @click="$refs.dlg.close()">{{ $t('关闭') }}</button>
      <button class="lm-btn primary" :disabled="busy || !realEnv" @click="run">
        <v-icon size="15">mdi-play</v-icon>{{ busy ? $t('处理中…') : $t('开始') + (mode==='export' ? $t('导出') : $t('导入')) }}
      </button>
    </template>
  </LmDialog>
</template>
<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import LmDialog from './LmDialog.vue'
import LmField from './LmField.vue'
import { inTauriEnv, dbExportTable, dbExportQuery, dbExportDdl, dbImportCsv, dbImportSql, dbImportDocuments, localWriteFile, onEvent, dbExecute } from '../../api/tauri.js'
import { maskRowsForExit } from '../safety/safety.js'
import { loadPrivacy } from '../safety/safety-runtime.js'
import { errText } from '../../utils/errors.js'
import { bigIntText, fmtCell } from '../../api/real.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  asset: { type: Object, default: null },   // 原始连接（raw）
  schema: { type: String, default: '' },
  table: { type: String, default: '' },
  sql: { type: String, default: '' },
  /** A06: 已展示的结果集；导出时默认用它，避免再次执行 SQL */
  resultCols: { type: Array, default: () => [] },
  resultRows: { type: Array, default: () => [] },
  initialMode: { type: String, default: 'export' },
  initialKind: { type: String, default: '' }, // table|query|snapshot|ddl|csv|sql
})
const emit = defineEmits(['close', 'done'])
const realEnv = inTauriEnv()
const mode = ref(props.initialMode)
const snapshotCols = computed(() => props.resultCols || [])
const snapshotRows = computed(() => props.resultRows || [])
const hasSnapshot = computed(() => snapshotCols.value.length > 0)
function pickExportKind() {
  if (props.initialKind === 'query' && hasSnapshot.value) return 'snapshot'
  if (props.initialKind === 'snapshot' && hasSnapshot.value) return 'snapshot'
  if (props.initialKind && ['table','query','ddl'].includes(props.initialKind)) return props.initialKind
  return props.table ? 'table' : (hasSnapshot.value ? 'snapshot' : props.sql ? 'query' : 'ddl')
}
const exportKind = ref(pickExportKind())
const isMongo = computed(() => ['mongo', 'mongodb'].includes(String(props.asset?.kind || '').toLowerCase()))
const importKind = ref(['sql', 'json', 'csv'].includes(props.initialKind) ? props.initialKind : (['mongo', 'mongodb'].includes(String(props.asset?.kind || '').toLowerCase()) ? 'json' : 'csv'))
const encoding = ref('auto')
const format = ref('csv')
const hasHeader = ref(true)
const exportPath = ref('')
const importPath = ref('')
const busy = ref(false)
const msg = ref(''); const msgOk = ref(true)
const errors = ref([])
const progress = ref(null)
let unlisten = null
const title = computed(() => (mode.value === 'export' ? $t('导出') : $t('导入')) + (props.table ? ' · ' + props.table : ''))

onMounted(async () => { unlisten = await onEvent('db-import-progress', (p) => { progress.value = p }) })
onUnmounted(() => { if (unlisten) unlisten() })

async function pickSave() {
  if (!realEnv) return
  const { save } = await import('@tauri-apps/plugin-dialog')
  const ext = exportKind.value === 'ddl' ? 'sql' : format.value
  const base = (props.table || 'query') + '.' + ext
  const p = await save({ defaultPath: base, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
  if (p) exportPath.value = p
}
async function pickOpen() {
  if (!realEnv) return
  const { open } = await import('@tauri-apps/plugin-dialog')
  const ext = importKind.value
  const p = await open({ multiple: false, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
  if (p) importPath.value = p
}
function fmtBytes(n) {
  if (!n && n !== 0) return ''
  if (n < 1024) return n + ' B'
  if (n < 1024 * 1024) return (n / 1024).toFixed(1) + ' KB'
  return (n / 1024 / 1024).toFixed(2) + ' MB'
}
function csvEscape(v) {
  if (v === null || v === undefined) return ''
  const s = fmtCell(v) // DB-05 大整数标签导出十进制原文
  return /[",\n\r]/.test(s) ? '"' + s.replace(/"/g, '""') + '"' : s
}
/** A06: 把当前网格结果写成文件，不重新执行 SQL */
async function exportSnapshot(colsIn, rowsIn) {
  const cols = colsIn || snapshotCols.value
  // SAFE05：导出出口脱敏（开关关时原样）
  const rows = maskRowsForExit(cols, rowsIn || snapshotRows.value, 'export', loadPrivacy())
  let body
  if (format.value === 'json') {
    // DB-05：大整数标签在 JSON 文件里还原为数字原文（哨兵串替换，保精度）
    body = JSON.stringify(rows.map(r => Object.fromEntries(cols.map((c, i) => {
      const v = Array.isArray(r) ? r[i] : r?.[c]
      const big = bigIntText(v)
      return [c, big !== null ? '\u0001lm-bigint:' + big : v]
    }))), null, 2).replace(/"\\u0001lm-bigint:(-?\d+)"/g, '$1')
  } else if (format.value === 'sql') {
    const qi = (s) => '`' + String(s).replace(/`/g, '``') + '`'
    const lit = (v) => v === null || v === undefined ? 'NULL' : (bigIntText(v) ?? ("'" + fmtCell(v).replace(/'/g, "''") + "'"))
    const t = props.table || 'query_result'
    body = rows.map(r => {
      const vals = cols.map((c, i) => lit(Array.isArray(r) ? r[i] : r?.[c]))
      return `INSERT INTO ${qi(t)} (${cols.map(qi).join(', ')}) VALUES (${vals.join(', ')});`
    }).join('\n')
  } else {
    body = [cols.map(csvEscape).join(',')].concat(rows.map(r =>
      cols.map((c, i) => csvEscape(Array.isArray(r) ? r[i] : r?.[c])).join(','))).join('\n')
  }
  await localWriteFile(exportPath.value, body, { skipPreview: true })
  return { rows: rows.length, bytes: new TextEncoder().encode(body).length, path: exportPath.value }
}
async function run() {
  msg.value = ''; errors.value = []; progress.value = null
  if (mode.value === 'export' && !exportPath.value) { msg.value = $t('请先选择保存路径'); msgOk.value = false; return }
  if (mode.value === 'import' && !importPath.value) { msg.value = $t('请先选择源文件'); msgOk.value = false; return }
  busy.value = true
  const t0 = performance.now()
  try {
    if (mode.value === 'export') {
      let r
      if (exportKind.value === 'snapshot') {
        r = await exportSnapshot()
      } else if (exportKind.value === 'table' && loadPrivacy().export) {
        // 脱敏导出走前端取数+脱敏写文件（结果受单次行数上限截断时会提示）
        const qual = (props.schema ? props.schema + '.' : '') + props.table
        const res = await dbExecute(props.asset, 'SELECT * FROM ' + qual)
        const first = Array.isArray(res) ? res[0] : res
        r = await exportSnapshot(first?.columns || [], first?.rows || [])
        if (first?.truncated) errors.value.push($t('结果已按单次查询行数上限截断，脱敏导出仅包含已取回行'))
      } else if (exportKind.value === 'table') {
        r = await dbExportTable(props.asset, props.schema, props.table, format.value, exportPath.value)
      } else if (exportKind.value === 'query' && loadPrivacy().export) {
        const res = await dbExecute(props.asset, props.sql)
        const first = (Array.isArray(res) ? res : [res]).find(x => x?.columns?.length) || {}
        r = await exportSnapshot(first.columns || [], first.rows || [])
        if (first.truncated) errors.value.push($t('结果已按单次查询行数上限截断，脱敏导出仅包含已取回行'))
      } else if (exportKind.value === 'query') {
        r = await dbExportQuery(props.asset, props.sql, format.value, exportPath.value)
      } else {
        r = await dbExportDdl(props.asset, props.schema, props.table, exportPath.value)
      }
      const count = r?.rows ?? r?.tables ?? snapshotRows.value.length
      msg.value = $t('导出完成 · {0} · {1} · {2} · {3} 秒', [exportKind.value === 'ddl' ? count + $t(' 张表结构') : count + $t(' 行'), fmtBytes(r?.bytes), r?.path || exportPath.value, ((performance.now() - t0) / 1000).toFixed(1)])
      msgOk.value = true
    } else if (isMongo.value) {
      const r = await dbImportDocuments(props.asset, props.schema, props.table, importPath.value, importKind.value, hasHeader.value, encoding.value)
      msg.value = $t('导入完成 · 成功 {0} 篇 · 失败 {1} 篇 · {2} 秒', [r?.inserted ?? 0, r?.failed ?? 0, ((performance.now() - t0) / 1000).toFixed(1)])
      msgOk.value = !(r?.failed > 0)
      errors.value = (r?.errors || []).map(e => $t('第 {0} {1}：{2}', [e.index, importKind.value === 'csv' ? $t('行') : $t('篇'), e.error]))
    } else if (importKind.value === 'csv') {
      const r = await dbImportCsv(props.asset, props.schema, props.table, importPath.value, hasHeader.value, encoding.value)
      msg.value = $t('导入完成 · 成功 {0} 行 · 失败 {1} 行 · {2} 秒', [r?.inserted ?? 0, r?.failed ?? 0, ((performance.now() - t0) / 1000).toFixed(1)])
      msgOk.value = !(r?.failed > 0)
      errors.value = (r?.errors || []).map(e => $t('第 {0} 行：{1}', [e.row, e.error]))
    } else {
      const r = await dbImportSql(props.asset, importPath.value, encoding.value)
      msg.value = $t('导入完成 · 共 {0} 条 · 成功 {1} · 失败 {2} · {3} 秒', [r?.total ?? 0, r?.succeeded ?? 0, r?.failed ?? 0, ((performance.now() - t0) / 1000).toFixed(1)])
      msgOk.value = !(r?.failed > 0)
      errors.value = (r?.errors || []).map(e => $t('第 {0} 条 {1}：{2}', [e.index, e.sql || '', e.error]))
    }
    emit('done')
  } catch (e) {
    msg.value = (mode.value === 'export' ? $t('导出失败：') : $t('导入失败：')) + errText(e)
    msgOk.value = false
  } finally { busy.value = false }
}
</script>
<style scoped>
.seg{display:inline-flex;height:28px;border:1px solid var(--input-border);border-radius:4px;overflow:hidden;background:var(--input-bg)}
.seg button{padding:0 14px;font-size:12px;color:var(--muted);background:var(--surface-2);display:inline-flex;gap:5px;align-items:center}
.seg button.on{background:var(--primary);color:#fff}
.checks{display:flex;flex-wrap:wrap;gap:8px 22px;padding:4px 0}
.checks label{display:inline-flex;align-items:center;gap:6px;cursor:pointer}
.small-note{color:var(--muted);font-size:11.5px;line-height:1.6}
.msg{padding:8px 12px;border-radius:6px;background:var(--surface-2);border:1px solid var(--border-soft);font-size:12px}
.msg.ok{color:var(--success);border-color:rgba(46,158,91,.4)}
.msg.warn{color:var(--danger);border-color:rgba(214,69,69,.4);background:rgba(214,69,69,.06)}
.log{font-family:ui-monospace,Menlo,monospace;font-size:12px;line-height:1.7;padding:10px 12px;background:var(--surface-2);border:1px solid var(--border-soft);border-radius:6px;max-height:180px;overflow:auto;white-space:pre-wrap}
</style>
