<template>
  <div class="wbt">
    <div class="seg wbt-nav">
      <button v-for="item in NAV" :key="item.key" :class="{ on: tool === item.key }" @click="tool = item.key">
        {{ $t(item.label || '') }}
      </button>
    </div>

    <!-- DB10 XLSX 导入 -->
    <section v-if="tool === 'xlsx'">
      <div class="wbt-bar">
        <input v-model="xlsx.path" class="lm-input mono" style="flex:1" :placeholder="$t('选择 .xlsx 文件')">
        <button class="lm-btn" @click="pickXlsx">{{ $t('浏览…') }}</button>
        <select v-if="xlsx.preview" v-model="xlsx.sheet" class="lm-input" style="width:160px" @change="applySheet">
          <option v-for="s in xlsx.preview.sheets" :key="s.name" :value="s.name">{{ s.name }}（{{ s.row_count }} {{ $t('行') }}）</option>
        </select>
        <label>{{ $t('表头行') }} <input v-model.number="xlsx.headerRow" type="number" min="1" class="lm-input" style="width:64px" @change="applySheet"></label>
        <input v-model="xlsx.table" class="lm-input" style="width:160px" :placeholder="$t('目标表名')">
      </div>
      <div v-if="xlsx.preview" class="wbt-grid-wrap" style="max-height:180px">
        <table class="wbt-grid">
          <tbody>
            <tr v-for="(row, ri) in currentSheetRows" :key="ri">
              <td class="muted">{{ ri + 1 }}</td>
              <td v-for="(cell, ci) in row" :key="ci">{{ cell ?? '' }}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-for="(m, i) in xlsx.mappings" :key="i" class="wbt-bar">
        <span class="muted">{{ $t('源列') }} {{ m.source_column }}</span>
        <span>→</span>
        <input v-model="m.target_column" class="lm-input" style="width:150px" :placeholder="$t('目标列')">
        <select v-model="m.target_type" class="lm-input" style="width:110px">
          <option value="text">{{ $t('文本') }}</option><option value="integer">{{ $t('整数') }}</option>
          <option value="number">{{ $t('小数') }}</option><option value="date">{{ $t('日期') }}</option>
          <option value="boolean">{{ $t('布尔') }}</option>
        </select>
        <label class="wbt-check"><input type="checkbox" v-model="m.nullable">{{ $t('可空') }}</label>
        <input v-model="m.null_marker" class="lm-input" style="width:110px" :placeholder="$t('NULL 标记（如 \\N）')">
        <label class="wbt-check"><input type="checkbox" v-model="m.keep_empty_string">{{ $t('保留空字符串') }}</label>
      </div>
      <div class="wbt-bar">
        <button class="lm-btn" :disabled="!xlsx.path || !xlsx.table" @click="runXlsxImport(false)">{{ $t('预览导入') }}</button>
        <button class="lm-btn primary" :disabled="!xlsx.path || !xlsx.table" @click="runXlsxImport(true)">{{ $t('执行导入') }}</button>
        <span v-if="xlsx.report && !xlsx.report.applied">
          {{ $t('预览可导入 {0} 行，坏行 {1} 行，跳过空行 {2} 行（尚未写入）',
            [xlsx.report.previewRows, xlsx.report.badRows, xlsx.report.skippedEmpty]) }}
        </span>
        <span v-if="xlsx.report && xlsx.report.applied">
          {{ $t('实写 {0} 行（预览可导入 {1} 行），坏行 {2} 行，跳过空行 {3} 行',
            [xlsx.report.inserted, xlsx.report.previewRows, xlsx.report.badRows, xlsx.report.skippedEmpty]) }}
        </span>
      </div>
      <div v-for="(bad, i) in xlsx.report?.errors || []" :key="i" class="wbt-msg err">
        {{ bad.sheet }} {{ $t('第 {0} 行', [bad.row]) }} {{ bad.column }}：{{ bad.message }}
      </div>
    </section>

    <!-- DB11 数据字典 -->
    <section v-else-if="tool === 'dictionary'">
      <div class="wbt-bar">
        <select v-model="dict.schema" class="lm-input" style="width:160px">
          <option value="">{{ $t('默认库') }}</option>
          <option v-for="db in schemas" :key="db" :value="db">{{ db }}</option>
        </select>
        <select v-model="dict.format" class="lm-input" style="width:130px">
          <option value="markdown">Markdown</option><option value="html">HTML</option><option value="xlsx">Excel</option>
        </select>
        <button class="lm-btn primary" @click="exportDictionary">{{ $t('导出数据字典') }}</button>
      </div>
      <p class="muted">{{ $t('含表目录、字段、类型、默认值、主键、注释、索引与外键关系；Markdown/HTML 目录可跳转到表定义。') }}</p>
    </section>

    <!-- DB12 跨库迁移 -->
    <section v-else-if="tool === 'migrate'">
      <div class="wbt-bar">
        <input v-model="mig.table" class="lm-input" style="width:160px" :placeholder="$t('源表名')">
        <span>→</span>
        <select v-model="mig.targetId" class="lm-input" style="width:220px">
          <option value="">{{ $t('选择目标连接') }}</option>
          <option v-for="a in targetAssets" :key="a.id" :value="a.id">{{ a.name }}（{{ a.kind }}）</option>
        </select>
        <input v-model="mig.targetSchema" class="lm-input" style="width:150px" :placeholder="$t('目标库/模式（可空）')">
        <button class="lm-btn" :disabled="!mig.table || !mig.targetId" @click="planMigrate">{{ $t('生成迁移计划') }}</button>
      </div>
      <p class="muted">{{ $t('目标只列不同引擎连接；同引擎请用结构/数据同步。覆盖时先写暂存表验证再切换，旧表保留可回滚。') }}</p>
      <template v-if="mig.plan">
        <div class="wbt-grid-wrap" style="max-height:220px">
          <table class="wbt-grid">
            <thead><tr><th>{{ $t('列') }}</th><th>{{ $t('源类型') }}</th><th>{{ $t('目标类型') }}</th><th>{{ $t('说明') }}</th></tr></thead>
            <tbody>
              <tr v-for="c in mig.plan.columns" :key="c.name" :class="{ warnrow: c.needs_decision }">
                <td>{{ c.name }}</td><td>{{ c.source_type }}</td><td>{{ c.target_type }}</td>
                <td>{{ c.notes.join('；') }}{{ c.needs_decision ? ' ' + $t('需人工决定') : '' }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <div v-for="(n, i) in mig.plan.constraint_notes || []" :key="i" class="wbt-msg warn">{{ n }}</div>
        <div v-if="migNeedsDecision" class="wbt-msg warn">{{ $t('计划含不可自动转换项，确认降级处理后才能执行') }}</div>
        <div class="wbt-bar">
          <label class="wbt-check"><input type="checkbox" v-model="mig.replace">{{ $t('目标表存在时覆盖（暂存验证后切换，旧表保留可回滚）') }}</label>
          <label v-if="migNeedsDecision" class="wbt-check">
            <input type="checkbox" v-model="mig.confirm">{{ $t('已确认待决定项的降级处理') }}
          </label>
          <button class="lm-btn primary" :disabled="migNeedsDecision && !mig.confirm" @click="runMigrate">
            {{ $t('执行迁移并核对') }}
          </button>
        </div>
        <div v-if="mig.result" class="wbt-msg" :class="{ err: !mig.result.matched }">
          {{ $t('已拷贝 {0} 行', [mig.result.copiedRows]) }}
          · {{ $t('源 {0} 行 / 目标 {1} 行', [mig.result.sourceRows, mig.result.targetRows]) }}
          · {{ mig.result.matched ? $t('内容校验一致') : $t('内容校验不一致') }}
          <span v-if="mig.result.rollbackTable"> · {{ $t('旧表保留为 {0} 可回滚', [mig.result.rollbackTable]) }}</span>
          <span v-if="!mig.result.switched && mig.result.stagingTable"> · {{ $t('未切换，旧表未改动，暂存表 {0} 保留供排查', [mig.result.stagingTable]) }}</span>
        </div>
        <div v-for="(n, i) in mig.result?.notes || []" :key="'mn' + i" class="wbt-msg warn">{{ n }}</div>
      </template>
    </section>

    <!-- DB14 测试数据 -->
    <section v-else-if="tool === 'testdata'">
      <div class="wbt-bar">
        <input v-model="td.table" class="lm-input" style="width:160px" :placeholder="$t('表名')">
        <label>{{ $t('行数') }} <input v-model.number="td.count" type="number" min="1" max="10000" class="lm-input" style="width:80px"></label>
        <label>{{ $t('随机种子') }} <input v-model.number="td.seed" type="number" class="lm-input" style="width:100px"></label>
        <button class="lm-btn" :disabled="!td.table" @click="previewTestdata">{{ $t('预览') }}</button>
        <button class="lm-btn primary" :disabled="!td.table" @click="applyTestdata">{{ $t('生成并插入') }}</button>
        <button class="lm-btn" :disabled="!td.cleanupSql" @click="cleanupTestdata">{{ $t('清理本批数据') }}</button>
      </div>
      <p class="muted">{{ $t('固定种子可重复生成；外键自动取被引用表已有值；唯一列与主键不重复。') }}</p>
      <div v-if="td.preview" class="wbt-grid-wrap" style="max-height:220px">
        <table class="wbt-grid">
          <thead><tr><th v-for="c in td.preview.columns" :key="c">{{ c }}</th></tr></thead>
          <tbody>
            <tr v-for="(row, ri) in td.preview.rows.slice(0, 20)" :key="ri">
              <td v-for="(cell, ci) in row" :key="ci">{{ cell ?? 'NULL' }}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-for="(n, i) in td.notes" :key="i" class="wbt-msg warn">{{ n }}</div>
      <div v-if="td.message" class="wbt-msg">{{ td.message }}</div>
    </section>

    <!-- DB15 批量编辑 -->
    <section v-else-if="tool === 'batch'">
      <div class="wbt-bar">
        <input v-model="batch.table" class="lm-input" style="width:160px" :placeholder="$t('表名')">
        <input v-model="batch.pkText" class="lm-input" style="width:160px" :placeholder="$t('主键列（逗号分隔）')">
        <button class="lm-btn" :disabled="!batch.table || !batch.pkText" @click="loadBatch">{{ $t('加载当前页') }}</button>
        <span class="muted">{{ $t('变更 {0} 行', [batch.changeset.rows.length]) }}</span>
        <button class="lm-btn" :disabled="!batch.changeset.rows.length" @click="previewBatch">{{ $t('预览 UPDATE') }}</button>
        <button class="lm-btn primary" :disabled="!batch.changeset.rows.length" @click="applyBatch">{{ $t('应用变更') }}</button>
      </div>
      <div class="wbt-bar">
        <textarea v-model="batch.paste" class="lm-input mono" rows="2" style="flex:1"
          :placeholder="$t('粘贴 TSV/CSV 到当前页（跳过主键列，超出当前页的行不猜测）')"></textarea>
        <button class="lm-btn" :disabled="!batch.rows.length" @click="pasteBatch">{{ $t('粘贴应用') }}</button>
      </div>
      <div v-if="batch.columns.length" class="wbt-grid-wrap" style="max-height:280px">
        <table class="wbt-grid">
          <thead><tr><th v-for="c in batch.columns" :key="c">{{ c }}{{ batch.pk.includes(c) ? ' 🔑' : '' }}</th><th></th></tr></thead>
          <tbody>
            <tr v-for="(row, ri) in batch.rows" :key="ri">
              <td v-for="(cell, ci) in row" :key="ci">
                <input v-if="!batch.pk.includes(batch.columns[ci])" class="wbt-cell" :value="cell ?? ''"
                  @change="editCell(ri, ci, $event.target.value)">
                <span v-else>{{ cell ?? 'NULL' }}</span>
              </td>
              <td><button class="lm-btn ghost" @click="revertBatchRow(ri)">{{ $t('撤回行') }}</button></td>
            </tr>
          </tbody>
        </table>
      </div>
      <pre v-if="batch.previewSql.length" class="wbt-pre mono">{{ batch.previewSql.join('\n') }}</pre>
      <div v-if="batch.message" class="wbt-msg">{{ batch.message }}</div>
    </section>

    <!-- DB07 业务库备份 -->
    <section v-else-if="tool === 'backup'">
      <div class="wbt-bar">
        <input v-model="backup.dir" class="lm-input mono" style="flex:1" :placeholder="$t('备份目录')">
        <button class="lm-btn" @click="pickBackupDir">{{ $t('浏览…') }}</button>
        <input v-model="backup.tables" class="lm-input" style="width:180px" :placeholder="$t('指定表（逗号分隔，空为整库）')">
        <label class="wbt-check"><input type="checkbox" v-model="backup.structure">{{ $t('结构') }}</label>
        <label class="wbt-check"><input type="checkbox" v-model="backup.data">{{ $t('数据') }}</label>
        <button class="lm-btn primary" :disabled="!backup.dir || (!backup.structure && !backup.data)" @click="createBackup">{{ $t('立即备份') }}</button>
        <button class="lm-btn" :disabled="!backup.dir" @click="listBackups">{{ $t('刷新列表') }}</button>
      </div>
      <div v-for="m in backup.manifests" :key="m.id" class="wbt-bar wbt-backup-row">
        <span>{{ m.asset_name }} · {{ manifestDisplay(m).engine }} · {{ new Date(m.created_at * 1000).toLocaleString() }}
          · {{ manifestDisplay(m).manual ? $t('手工') : $t('计划自动') }}</span>
        <span class="muted">{{ manifestDisplay(m).sizeKb }} KB · {{ $t('校验') }} {{ manifestDisplay(m).checksum }}
          · {{ (m.table_rows || []).map(([t, n]) => t + ':' + n).join(' ') }}</span>
        <span style="flex:1"></span>
        <button class="lm-btn" @click="restoreBackup(m)">{{ $t('恢复到当前连接') }}</button>
      </div>
      <div class="wbt-bar">
        <span>{{ $t('备份计划') }}：</span>
        <label>{{ $t('每') }} <input v-model.number="backup.intervalHours" type="number" min="1" class="lm-input" style="width:64px"> {{ $t('小时') }}</label>
        <label>{{ $t('保留') }} <input v-model.number="backup.retain" type="number" min="0" class="lm-input" style="width:64px"> {{ $t('份（0=不清理）') }}</label>
        <button class="lm-btn" :disabled="!backup.dir || (!backup.structure && !backup.data)" @click="savePlan">{{ $t('保存计划') }}</button>
        <span class="muted">{{ $t('打开工作台时自动执行到期计划，只清理本计划的自动备份，手工备份不删') }}</span>
      </div>
      <div v-if="backup.message" class="wbt-msg">{{ backup.message }}</div>
      <div v-for="(line, i) in backup.restoreLines" :key="'rl' + i" class="wbt-msg"
        :class="{ err: line.kind === 'err', warn: line.kind === 'warn' }">{{ line.text }}</div>
    </section>

    <!-- DB08 连接库恢复 -->
    <section v-else-if="tool === 'store'">
      <div class="wbt-bar">
        <input v-model="store.path" class="lm-input mono" style="flex:1" :placeholder="$t('选择连接库备份文件')">
        <button class="lm-btn" @click="pickStore">{{ $t('浏览…') }}</button>
        <input v-model="store.password" type="password" class="lm-input" style="width:180px" :placeholder="$t('备份主密码')">
        <button class="lm-btn" :disabled="!store.path || !store.password" @click="previewStore">{{ $t('验证并预览') }}</button>
      </div>
      <template v-if="store.preview">
        <p>{{ $t('备份含 {0} 个连接', [store.preview.asset_count]) }}：{{ store.preview.asset_names.join('、') }}</p>
        <p class="muted">{{ $t('恢复将替换当前连接库并用备份主密码解锁；恢复前自动备份当前连接库，失败可还原。') }}</p>
        <button class="lm-btn primary" @click="restoreStore">{{ $t('确认恢复连接库') }}</button>
      </template>
      <div v-if="store.message" class="wbt-msg">{{ store.message }}</div>
    </section>

    <div v-if="error" class="wbt-msg err">{{ error }}</div>
  </div>
</template>

<script setup>
import { ref, reactive, computed, onMounted, watch } from 'vue'
import { t as $t } from '../../locales/index.js'
import { errText } from '../../utils/errors.js'
import { assetList } from '../../api/tauri.js'
import {
  parsePaste, recordChange, revertRow, parseFilterValue,
  wbXlsxPreview, wbXlsxImport, wbDictionaryExport, wbMigratePlan, wbMigrateExecute,
  wbTestdataPreview, wbTestdataApply, wbTestdataCleanup, wbTableFilter,
  wbBatchEditPreview, wbBatchEditApply, wbBackupCreate, wbBackupList, wbBackupRestore,
  wbBackupPlanSave, wbBackupPlansList, wbStoreBackupPreview, wbStoreRestore,
  buildBackupScope, buildBackupPlan, buildXlsxMappings, normalizeXlsxReport,
  migrateNeedsDecision, migrateBindingKey, normalizeMigrateResult,
  restoreResultLines, manifestDisplay,
} from '../../api/db-workbench.js'

const props = defineProps({
  asset: { type: Object, required: true },
  assetName: { type: String, default: '' },
  schemas: { type: Array, default: () => [] },
  database: { type: String, default: '' },
})

const NAV = [
  { key: 'xlsx', label: 'Excel 导入' }, { key: 'dictionary', label: '数据字典' },
  { key: 'migrate', label: '跨库迁移' }, { key: 'testdata', label: '测试数据' },
  { key: 'batch', label: '批量编辑' }, { key: 'backup', label: '备份恢复' },
  { key: 'store', label: '连接库恢复' },
]
const tool = ref('xlsx')
const error = ref('')
const toast = (msg) => dispatchEvent(new CustomEvent('lmdesk:toast', { detail: msg }))
async function guard(fn) {
  error.value = ''
  try { await fn() } catch (e) { error.value = errText(e) }
}

const xlsx = reactive({ path: '', preview: null, sheet: '', headerRow: 1, table: '', mappings: [], report: null })
const currentSheetRows = computed(() =>
  xlsx.preview?.sheets.find((s) => s.name === xlsx.sheet)?.preview_rows || [])
async function pickXlsx() {
  const { open } = await import('@tauri-apps/plugin-dialog')
  const path = await open({ multiple: false, filters: [{ name: 'Excel', extensions: ['xlsx'] }] })
  if (!path) return
  xlsx.path = path
  await guard(async () => {
    xlsx.preview = await wbXlsxPreview(path)
    xlsx.sheet = xlsx.preview.sheets[0]?.name || ''
    applySheet()
  })
}
function applySheet() {
  const rows = currentSheetRows.value
  const header = rows[xlsx.headerRow - 1] || []
  xlsx.mappings = header.map((name, i) => ({
    source_column: String(name || $t("列{0}", [i + 1])),
    source_index: i,
    target_column: String(name || ''),
    target_type: 'text',
    nullable: true,
    null_marker: null,
    keep_empty_string: false,
  }))
}
async function runXlsxImport(apply) {
  await guard(async () => {
    const result = await wbXlsxImport(
      props.asset, xlsx.path, xlsx.sheet, xlsx.headerRow,
      buildXlsxMappings(xlsx.mappings),
      props.database || null, xlsx.table.trim(), apply,
    )
    xlsx.report = normalizeXlsxReport(result, apply)
    toast(apply ? $t('导入完成') : $t('预览完成，尚未写入'))
  })
}

const dict = reactive({ schema: props.database || '', format: 'markdown' })
async function exportDictionary() {
  await guard(async () => {
    const ext = dict.format === 'markdown' ? 'md' : dict.format
    const { save } = await import('@tauri-apps/plugin-dialog')
    const path = await save({ defaultPath: $t("数据字典.{0}", [ext]), filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
    if (!path) return
    await wbDictionaryExport(props.asset, dict.schema || null, dict.format, path)
    toast($t('数据字典已导出到 {0}', [path]))
  })
}

const targetAssets = ref([])
const mig = reactive({ table: '', targetId: '', targetSchema: '', plan: null, planKey: '', replace: false, confirm: false, result: null })
const migNeedsDecision = computed(() => migrateNeedsDecision(mig.plan))
const migKey = () => migrateBindingKey({
  sourceId: props.asset.id, sourceSchema: props.database, table: mig.table,
  targetId: mig.targetId, targetSchema: mig.targetSchema, replace: mig.replace })
// D04：表/目标/模式/覆盖任一变化，旧预览与确认立即失效
watch(() => [mig.table, mig.targetId, mig.targetSchema, mig.replace], () => {
  if (mig.plan && mig.planKey !== migKey()) { mig.plan = null; mig.result = null; mig.confirm = false }
})
const targetAsset = () => targetAssets.value.find((a) => a.id === mig.targetId)
async function planMigrate() {
  await guard(async () => {
    mig.result = null
    mig.confirm = false
    mig.plan = await wbMigratePlan(props.asset, props.database || null, mig.table.trim(),
      targetAsset(), mig.targetSchema || null)
    mig.planKey = migKey()
  })
}
async function runMigrate() {
  await guard(async () => {
    if (!mig.plan || mig.planKey !== migKey()) {
      mig.plan = null
      throw new Error($t('迁移预览已失效（表/目标/模式已变化），请重新生成计划'))
    }
    const result = await wbMigrateExecute(props.asset, props.database || null, mig.table.trim(),
      targetAsset(), mig.targetSchema || null, mig.replace, mig.confirm)
    mig.result = normalizeMigrateResult(result)
  })
}

const td = reactive({ table: '', count: 20, seed: 20261222, preview: null, notes: [], message: '', cleanupSql: '' })
async function previewTestdata() {
  await guard(async () => {
    const generated = await wbTestdataPreview(props.asset, props.database || null, td.table.trim(), td.count, td.seed, [])
    td.preview = generated
    td.notes = generated.notes
    td.cleanupSql = generated.cleanup_sql || ''
  })
}
async function applyTestdata() {
  await guard(async () => {
    const result = await wbTestdataApply(props.asset, props.database || null, td.table.trim(), td.count, td.seed, [])
    td.preview = result.generated
    td.notes = result.generated.notes
    td.cleanupSql = result.generated.cleanup_sql || ''
    td.message = $t('已插入 {0} 行', [result.inserted])
  })
}
async function cleanupTestdata() {
  await guard(async () => {
    const affected = await wbTestdataCleanup(props.asset, td.cleanupSql)
    td.message = $t('已清理 {0} 行', [affected])
    td.cleanupSql = ''
  })
}

const batch = reactive({
  table: '', pkText: 'id', pk: [], columns: [], rows: [], original: [],
  changeset: { rows: [] }, paste: '', previewSql: [], message: '',
})
async function loadBatch() {
  await guard(async () => {
    batch.pk = batch.pkText.split(',').map((s) => s.trim()).filter(Boolean)
    const result = await wbTableFilter(props.asset, props.database || null, batch.table.trim(),
      [], [], batch.pk, 1, 50)
    batch.columns = result.page.columns
    batch.rows = result.page.rows.map((r) => [...r])
    batch.original = result.page.rows.map((r) => [...r])
    batch.changeset = { rows: [] }
    batch.message = $t('已加载 {0} 行（共 {1} 行），按主键定位编辑', [batch.rows.length, result.page.total])
  })
}
function rowPk(ri) {
  return batch.pk.map((col) => [col, batch.original[ri][batch.columns.indexOf(col)]])
}
function editCell(ri, ci, text) {
  const column = batch.columns[ci]
  const value = parseFilterValue(text)
  batch.rows[ri][ci] = value
  recordChange(batch.changeset, rowPk(ri), column, batch.original[ri][ci], value)
}
function pasteBatch() {
  const parsed = parsePaste(batch.paste)
  const editable = batch.columns.map((c, i) => [c, i]).filter(([c]) => !batch.pk.includes(c))
  let applied = 0
  parsed.forEach((cells, ri) => {
    if (ri >= batch.rows.length) return
    cells.forEach((cell, j) => {
      if (j >= editable.length) return
      editCell(ri, editable[j][1], cell)
      applied += 1
    })
  })
  batch.message = $t('粘贴应用 {0} 个单元格（超出当前页的行已跳过）', [applied])
}
function revertBatchRow(ri) {
  revertRow(batch.changeset, rowPk(ri))
  batch.rows[ri] = [...batch.original[ri]]
}
async function previewBatch() {
  await guard(async () => {
    batch.previewSql = await wbBatchEditPreview(props.asset, props.database || null,
      batch.table.trim(), batch.changeset)
  })
}
async function applyBatch() {
  await guard(async () => {
    const result = await wbBatchEditApply(props.asset, props.database || null,
      batch.table.trim(), batch.changeset)
    batch.changeset = result.remaining
    batch.message = $t('已应用 {0} 行，冲突 {1} 行，失败 {2} 行（冲突/失败已保留待处理）',
      [result.applied, result.conflicts, result.failed])
    if (!result.remaining.rows.length) await loadBatch()
  })
}

const backup = reactive({
  dir: '', tables: '', structure: true, data: true, manifests: [],
  intervalHours: 24, retain: 7, message: '', restoreLines: [], plan: null,
})
async function pickBackupDir() {
  const { open } = await import('@tauri-apps/plugin-dialog')
  const path = await open({ directory: true, multiple: false })
  if (path) { backup.dir = path; await listBackups() }
}
function backupScope() {
  return buildBackupScope(backup.tables, backup.structure, backup.data)
}
async function createBackup() {
  await guard(async () => {
    const manifest = await wbBackupCreate(props.asset, props.database || null, backupScope(), backup.dir)
    backup.message = $t('备份完成：{0}（{1} 字节）', [manifest.file, manifest.bytes])
    await listBackups()
  })
}
async function listBackups() {
  await guard(async () => { backup.manifests = await wbBackupList(backup.dir) })
}
async function restoreBackup(manifest) {
  if (!confirm($t('将备份恢复到当前连接「{0}」，同名表会被覆盖。确定？', [props.assetName]))) return
  await guard(async () => {
    const report = await wbBackupRestore(props.asset, backup.dir, manifest.id)
    backup.restoreLines = restoreResultLines(report)
    backup.message = '' 
  })
}
async function savePlan() {
  await guard(async () => {
    backup.plan = await wbBackupPlanSave(buildBackupPlan({
      existing: backup.plan, assetId: props.asset.id, assetName: props.assetName,
      schema: props.database, scope: backupScope(), dir: backup.dir,
      intervalHours: backup.intervalHours, retain: backup.retain,
    }))
    toast($t('备份计划已保存'))
  })
}

const store = reactive({ path: '', password: '', preview: null, message: '' })
async function pickStore() {
  const { open } = await import('@tauri-apps/plugin-dialog')
  const path = await open({ multiple: false })
  if (path) store.path = path
}
async function previewStore() {
  await guard(async () => {
    store.preview = await wbStoreBackupPreview(store.path, store.password)
  })
}
async function restoreStore() {
  if (!confirm($t('恢复将替换当前连接库，确定继续？'))) return
  await guard(async () => {
    const result = await wbStoreRestore(store.path, store.password)
    store.message = $t('连接库已恢复（{0} 个连接），恢复前备份在 {1}，请刷新连接列表',
      [result.preview.asset_count, result.pre_backup_path])
    store.preview = null
  })
}

onMounted(async () => {
  try {
    // 已有计划回填（避免重复建计划）；存量 keep=0 不猜测意图，提示重确认
    const plans = await wbBackupPlansList()
    const mine = (plans || []).find((p) => p.asset_id === props.asset.id)
    if (mine) {
      backup.plan = mine
      backup.dir = mine.dir || ''
      backup.intervalHours = mine.interval_hours || 24
      backup.retain = mine.keep || 0
      backup.tables = (mine.scope?.tables || []).join(',')
      backup.structure = mine.scope?.include_structure !== false
      backup.data = mine.scope?.include_data !== false
      if (!mine.keep) {
        backup.message = $t('已有备份计划保留份数为 0（不清理），请确认后重新保存')
      }
      if (backup.dir) await listBackups()
    }
  } catch { /* 计划列表不可用不阻塞工具页 */ }
  try {
    const assets = await assetList()
    targetAssets.value = (assets || []).filter((a) =>
      ['mysql', 'postgres', 'sqlite'].includes(a.kind) && a.id !== props.asset.id && a.kind !== props.asset.kind)
  } catch { targetAssets.value = [] }
})
</script>

<style scoped>
.wbt{font-size:12px}
.wbt-nav{margin-bottom:10px;flex-wrap:wrap}
.wbt-bar{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin-bottom:8px}
.wbt-check{display:inline-flex;align-items:center;gap:4px}
.wbt-grid-wrap{overflow:auto;border:1px solid var(--border-soft);border-radius:6px;margin-bottom:8px}
.wbt-grid{border-collapse:collapse;width:100%;font-size:12px}
.wbt-grid th,.wbt-grid td{border-bottom:1px solid var(--border-soft);padding:4px 8px;text-align:left;white-space:nowrap;max-width:280px;overflow:hidden;text-overflow:ellipsis}
.wbt-grid th{background:var(--surface-muted,transparent);position:sticky;top:0}
.wbt-grid tr.warnrow td{color:var(--warning,#d9930d)}
.wbt-cell{width:100%;min-width:90px;border:none;background:transparent;color:var(--text);font-size:12px}
.wbt-cell:focus{outline:1px solid var(--primary)}
.wbt-msg{padding:4px 2px}
.wbt-msg.err{color:var(--danger)}
.wbt-msg.warn{color:var(--warning,#d9930d)}
.wbt-pre{border:1px solid var(--border-soft);border-radius:6px;padding:8px;overflow:auto;max-height:180px;font-size:11px}
.wbt-backup-row{border:1px solid var(--border-soft);border-radius:6px;padding:6px 8px}
.mono{font-family:ui-monospace,Menlo,Consolas,monospace}
</style>
