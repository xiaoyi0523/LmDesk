<template>
  <LmDialog ref="dlg" :title="$t('AI 补全注释')" :width="760" @close="$emit('close')">
    <div class="ai-comment">
      <div class="row muted">
        <span class="lm-tag"><v-icon size="12">mdi-database-outline</v-icon>{{ asset?.name || $t('当前连接') }}</span>
        <span v-if="target" class="lm-tag">{{ target.database }}</span>
        <span v-if="target && target.schema !== target.database" class="lm-tag">{{ target.schema }}</span>
        <span v-if="dialect" class="lm-tag">{{ dialect }}</span>
        <span class="sp"></span>
        <select v-if="models.length" v-model="modelId" class="lm-input model-sel" :title="$t('选择模型')">
          <option v-for="m in models" :key="m.id" :value="m.id">{{ m.name || m.model }}</option>
        </select>
      </div>
      <div v-if="targetError" class="lm-msg warn">{{ $t('目标未锁定：{0}', [targetError]) }}</div>
      <div v-if="!models.length" class="lm-msg warn">
        {{ $t('尚未配置 AI 模型，当前为本地模拟生成。') }}
        <button class="lm-btn ghost sm" @click="goAiSettings">{{ $t('去设置页配置模型') }}</button>
      </div>
      <div class="row">
        <span class="muted hint">{{ scanNote }}</span>
        <span v-if="batchNote" class="muted hint">{{ batchNote }}</span>
        <span class="sp"></span>
        <label class="chk"><input type="checkbox" v-model="includeColumns" @change="rescan">{{ $t('含无注释字段') }}</label>
        <button v-if="generating" class="lm-btn danger" @click="stop"><v-icon size="14">mdi-stop</v-icon>{{ $t('停止生成') }}</button>
        <button v-else class="lm-btn primary" :disabled="loading || !missingCount || !!targetError" @click="generate">
          <v-icon size="14">mdi-creation-outline</v-icon>{{ failedBatches.length ? $t('重试失败批次') : drafts.length ? $t('重新生成') : $t('生成注释草稿') }}</button>
      </div>
      <div v-if="error" class="lm-msg warn">{{ error }}</div>
      <div v-if="validationNote" class="lm-msg warn">{{ validationNote }}</div>
      <div v-if="!loading && !missingCount && !targetError" class="lm-msg">{{ $t('当前库的表和字段都有注释，没有需要补全的') }}</div>
      <template v-if="drafts.length">
        <div class="row">
          <label class="chk"><input type="checkbox" :checked="allChecked" @change="toggleAll($event.target.checked)">{{ $t('全选') }}</label>
          <span class="muted hint">{{ $t('已勾选 {0} / {1} 条，逐条可改，确认后才写回数据库', [checkedDraftCount, drafts.length]) }}</span>
          <span v-if="isMock" class="lm-tag mock">{{ $t('模拟') }}</span>
          <span v-if="loadingDefs" class="muted hint">{{ $t('正在读取完整列定义… {0}/{1} 张表', [defsProgress.done, defsProgress.total]) }}</span>
        </div>
        <div class="draft-list">
          <div v-for="d in drafts" :key="d.key" class="draft-row" :class="{ off: !d.checked }">
            <input type="checkbox" v-model="d.checked">
            <span class="lm-tag" :class="d.column ? '' : 'tbl'">{{ d.column ? $t('字段') : $t('表') }}</span>
            <span class="target mono" :title="d.column ? `${d.table}.${d.column}` : d.table">{{ d.column ? `${d.table}.${d.column}` : d.table }}</span>
            <input v-model="d.comment" class="lm-input comment-input" :disabled="!d.checked" maxlength="200">
          </div>
        </div>
        <div v-if="kind === 'mysql' && drafts.some(d => d.checked && d.column)" class="lm-msg warn">
          {{ $t('MySQL 字段注释用 SHOW CREATE TABLE 原样列定义只换 COMMENT；拿不到完整定义的字段拒绝写入，只写表注释') }}
        </div>
        <div v-if="preview.rejected.length && !loadingDefs" class="lm-msg warn">
          <div>{{ $t('不可写 {0} 条（不会执行）', [preview.rejected.length]) }}</div>
          <div v-for="r in preview.rejected" :key="r.key" class="mono sub">
            {{ r.column ? `${r.table}.${r.column}` : r.table }}：{{ $t(r.reason || '') }}
          </div>
        </div>
        <div v-if="preview.statements.length" class="preview">
          <div class="preview-head">{{ $t('完整差异 SQL 预览（{0} 条）', [preview.statements.length]) }}</div>
          <div v-for="s in preview.statements" :key="s.key" class="preview-item">
            <div class="muted sub">{{ $t('原注释：{0} → 新注释：{1}', [s.before || $t('（无）'), s.after]) }} · {{ $t('风险：{0}', [s.risk]) }}</div>
            <pre class="mono sql">{{ s.sql }}</pre>
          </div>
        </div>
        <div class="row foot">
          <span class="muted hint">{{ $t('只补无注释项，不覆盖已有注释；执行走写入审批') }}</span>
          <span class="sp"></span>
          <button class="lm-btn" :disabled="!preview.statements.length || applying" @click="copySql">
            <v-icon size="14">{{ copied ? 'mdi-check' : 'mdi-content-copy' }}</v-icon>{{ $t('复制 SQL') }}</button>
          <button class="lm-btn primary" :disabled="!preview.statements.length || applying || loadingDefs" @click="apply">
            <v-icon size="14">mdi-check</v-icon>{{ applying ? $t('写入中…') : $t('确认写入 {0} 条', [preview.statements.length]) }}</button>
        </div>
      </template>
      <div v-if="results.length" class="preview">
        <div class="preview-head">{{ $t('写入结果') }}</div>
        <div v-for="r in results" :key="r.key + r.status" class="result-row">
          <span class="lm-tag" :class="r.status">{{ statusLabel(r.status) }}</span>
          <span class="mono">{{ r.column ? `${r.table}.${r.column}` : r.table }}</span>
          <span v-if="r.message" class="muted sub">{{ r.message }}</span>
        </div>
      </div>
    </div>
  </LmDialog>
</template>
<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import LmDialog from './LmDialog.vue'
import { dbSchema, dbExecute } from '../../api/tauri.js'
import { isReal, rawOf } from '../../api/real.js'
import { mockSchema } from '../../api/tools.js'
import { aiModelsList, pickModel, createChatStream, goAiSettings } from '../../api/ai.js'
import { errText } from '../../utils/errors.js'
import {
  scanMissingComments, planAiCommentBatches, parseAiCommentResponse,
  mockCommentDrafts, buildCommentStatements, normalizeCommentTarget,
  parseMysqlCreateTableColumns, extractCreateTableDdl,
  recheckCommentDrafts, dedupCommentDrafts,
} from './ai-comment.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  asset: { type: Object, default: null },
  // 目标锁定（R07）：database+schema 显式传，不再用单个 scope 猜
  database: { type: String, default: '' },
  schema: { type: String, default: '' },
  kind: { type: String, default: 'mysql' },
  dialect: { type: String, default: '' },
})
const emit = defineEmits(['close', 'done'])
const dlg = ref(null)
const models = ref([]), modelId = ref('')
const loading = ref(true), generating = ref(false), applying = ref(false), loadingDefs = ref(false)
const defsProgress = ref({ done: 0, total: 0 })
const error = ref(''), validationNote = ref(''), batchNote = ref('')
const isMock = ref(false), copied = ref(false)
const includeColumns = ref(true)
const schemaData = ref(null)
const scan = ref({ tables: [], missingTables: 0, missingColumns: 0, totalTables: 0 })
const drafts = ref([]), results = ref([]), definitions = ref({})
const failedBatches = ref([])
let handle = null, cancelled = false, batchPlan = []

// 打开时冻结目标身份：资产 id + database + schema + 方言，
// 写入前与当前 props 核对，变了就取消，防切库后写错目标。
const frozenAssetId = String(rawOf(props.asset)?.id ?? props.asset?.id ?? '')
const norm = normalizeCommentTarget({
  kind: props.kind, database: props.database, schema: props.schema,
  assetId: frozenAssetId, assetName: props.asset?.name || '', dialect: props.dialect,
})
const targetError = ref(norm.ok ? '' : norm.error)
const target = ref(norm.ok ? norm.target : null)
// DuckDB 的 database 是 catalog，靠三段限定名锁定，后端连接不切库
const databaseLock = () => (target.value?.kind === 'duckdb' ? null : target.value?.database)

const missingCount = computed(() => scan.value.missingTables + scan.value.missingColumns)
const checkedDraftCount = computed(() => drafts.value.filter(d => d.checked && d.comment.trim()).length)
const allChecked = computed(() => drafts.value.length > 0 && drafts.value.every(d => d.checked))
const preview = computed(() => target.value
  ? buildCommentStatements(target.value, drafts.value.filter(d => d.checked), scan.value,
    { definitions: definitions.value })
  : { statements: [], rejected: [] })
const scanNote = computed(() => loading.value
  ? $t('正在扫描表结构…')
  : $t('共 {0} 张表，{1} 张无表注释，{2} 个字段无注释',
    [scan.value.totalTables, scan.value.missingTables, scan.value.missingColumns]))
const statusLabel = (s) => ({
  success: $t('成功'), conflict: $t('冲突跳过'), failed: $t('失败'),
  rejected: $t('已拒绝'), cancelled: $t('已取消'),
}[s] || s)

onMounted(async () => {
  try { models.value = await aiModelsList(); modelId.value = await pickModel(models.value) || '' }
  catch (e) { error.value = $t('模型列表加载失败：') + errText(e) }
  if (!target.value) { loading.value = false; return }
  try {
    schemaData.value = await fetchSchemaLocked()
    rescan()
    await fetchSqlMode()
  } catch (e) {
    error.value = $t('表结构读取失败：') + errText(e)
  } finally { loading.value = false }
})
onUnmounted(() => { cancelled = true; handle?.cancel() })

async function fetchSchemaLocked() {
  if (!isReal(props.asset)) return mockSchema(target.value.database)
  const data = await dbSchema(rawOf(props.asset), target.value.schema, target.value.database)
  // MySQL 兼容/CH 的返回库名须与锁定目标一致，不一致说明串库，直接停
  if (['mysql', 'doris', 'starrocks', 'clickhouse'].includes(target.value.kind)
    && data?.database && data.database !== target.value.database) {
    throw new Error($t('扫描返回的库「{0}」与锁定目标「{1}」不一致，已停止',
      [data.database, target.value.database]))
  }
  return data
}
async function fetchSqlMode() {
  if (!isReal(props.asset) || !['mysql', 'doris', 'starrocks'].includes(target.value.kind)) return
  try {
    const res = await dbExecute(rawOf(props.asset), 'SELECT @@SESSION.sql_mode',
      { databaseLock: databaseLock() })
    const mode = res?.[0]?.rows?.[0]?.[0]
    if (typeof mode === 'string') target.value = { ...target.value, sqlMode: mode }
  } catch { /* 取不到保持 null，字符串引用走通用安全编码 */ }
}

function rescan() {
  if (!schemaData.value) return
  scan.value = scanMissingComments(schemaData.value, { includeColumns: includeColumns.value })
  drafts.value = []; results.value = []; definitions.value = {}
  failedBatches.value = []; batchPlan = []; validationNote.value = ''; batchNote.value = ''
}
function toggleAll(on) { drafts.value.forEach(d => { d.checked = on }) }

async function generate() {
  if (generating.value || !missingCount.value || !target.value) return
  error.value = ''; copied.value = false; generating.value = true; cancelled = false
  try {
    if (!models.value.length) {
      isMock.value = true; definitions.value = {}
      drafts.value = mockCommentDrafts(scan.value, { includeColumns: includeColumns.value })
      await fetchDefinitions(drafts.value)
      return
    }
    isMock.value = false
    // 分批（R06）：失败批次保留，重试只跑失败批；草稿合并去重
    const retrying = failedBatches.value.length > 0 && batchPlan.length > 0
    if (!retrying) {
      batchPlan = planAiCommentBatches(scan.value, {
        dialect: props.dialect || props.kind,
        database: target.value.database, schema: target.value.schema,
        includeColumns: includeColumns.value,
      })
      drafts.value = []; definitions.value = {}
    }
    const todo = retrying
      ? batchPlan.filter(b => failedBatches.value.includes(b.index))
      : batchPlan
    const stillFailed = []
    let validationErrors = 0
    for (const batch of todo) {
      if (cancelled) break
      batchNote.value = $t('正在生成第 {0}/{1} 批…', [batch.index + 1, batchPlan.length])
      try {
        handle = createChatStream({
          modelId: modelId.value || null, scene: 'comment_generate',
          messages: [{ role: 'user', content: batch.prompt }],
        })
        isMock.value = handle.mock
        const r = await handle.promise
        if (r.cancelled || cancelled) break
        const parsed = parseAiCommentResponse(r.text, scan.value,
          { includeColumns: includeColumns.value })
        validationErrors += parsed.errors.length
        drafts.value = dedupCommentDrafts([...drafts.value, ...parsed.drafts])
      } catch (e) {
        stillFailed.push(batch.index)
        error.value = $t('第 {0} 批生成失败，可重试失败批次', [batch.index + 1])
          + '：' + errText(e)
      } finally { handle = null }
    }
    failedBatches.value = stillFailed
    batchNote.value = batchPlan.length > 1
      ? $t('共 {0} 批，已生成 {1} 条草稿', [batchPlan.length, drafts.value.length]) : ''
    validationNote.value = validationErrors
      ? $t('生成结果校验未通过 {0} 项（已丢弃不合规/重复/编造项）', [validationErrors]) : ''
    if (!drafts.value.length && !stillFailed.length && !cancelled) {
      error.value = $t('生成结果里没有可用注释草稿，可重新生成')
    }
    await fetchDefinitions(drafts.value)
  } catch (e) {
    error.value = $t('生成失败：') + errText(e)
  } finally { generating.value = false; handle = null }
}
function stop() { cancelled = true; handle?.cancel() }

// MySQL 字段写回前取 SHOW CREATE TABLE 原样列定义（R05）。
// 取法要稳：结果形态用 extractCreateTableDdl 全扫提取，不认固定下标；
// 锁定库取不到时依次退到不限定连接、库内不限定表名重试；
// 空结果不缓存（下次可重取），失败原因带表名回显，不静默吞掉。
// 多表并发限流，避免逐表串行时预览长时间全是「不可写」。
async function fetchTableDefinitions(tables) {
  const qi = (v) => `\`${String(v).replace(/`/g, '``')}\``
  const out = {}
  const failures = []
  let cursor = 0
  defsProgress.value = { done: 0, total: tables.length }
  const worker = async () => {
    while (cursor < tables.length) {
      const t = tables[cursor++]
      const attempts = [
        { sql: `SHOW CREATE TABLE ${qi(target.value.database)}.${qi(t)}`,
          opts: { databaseLock: databaseLock() } },
        { sql: `SHOW CREATE TABLE ${qi(target.value.database)}.${qi(t)}`, opts: {} },
        { sql: `SHOW CREATE TABLE ${qi(t)}`,
          opts: { databaseLock: databaseLock() } },
      ]
      let lastErr = ''
      for (const a of attempts) {
        try {
          const res = await dbExecute(rawOf(props.asset), a.sql, a.opts)
          const ddl = extractCreateTableDdl(res)
          const cols = ddl ? parseMysqlCreateTableColumns(ddl) : {}
          if (Object.keys(cols).length) { out[t] = cols; lastErr = ''; break }
          lastErr = $t('SHOW CREATE TABLE 未返回可解析的列定义')
        } catch (e) { lastErr = errText(e) }
      }
      if (!out[t]) failures.push(`${t}：${lastErr}`)
      defsProgress.value = { done: defsProgress.value.done + 1, total: tables.length }
    }
  }
  await Promise.all(Array.from(
    { length: Math.min(6, tables.length) }, () => worker()))
  return { definitions: out, failures }
}

async function fetchDefinitions(list) {
  if (target.value?.kind !== 'mysql' || !isReal(props.asset)) return
  const tables = [...new Set(list.filter(d => d.column).map(d => d.table))]
    .filter(t => !Object.keys(definitions.value[t] || {}).length)
  if (!tables.length) return
  loadingDefs.value = true
  try {
    const { definitions: got, failures } = await fetchTableDefinitions(tables)
    definitions.value = { ...definitions.value, ...got }
    if (failures.length) {
      error.value = $t('完整列定义读取失败，相关字段将拒绝写入：{0}',
        [failures.slice(0, 3).join('；')])
    }
  } finally { loadingDefs.value = false }
}

async function copySql() {
  try {
    await navigator.clipboard.writeText(preview.value.statements.map(s => s.sql).join('\n'))
    copied.value = true
  } catch {}
}

async function apply() {
  if (!preview.value.statements.length || applying.value || !target.value) return
  if (!isReal(props.asset)) {
    // 浏览器模拟写回：逐条标模拟成功，不真正写库
    applying.value = true; error.value = ''
    await new Promise((r) => setTimeout(r, 400))
    results.value = preview.value.statements.map((s) => ({
      ...s, status: 'success',
      message: $t('浏览器模拟写回，未真正写入数据库') }))
    applying.value = false
    return
  }
  // 资产/目标身份复核：打开后切了连接或库就取消，不写错目标
  const nowId = String(rawOf(props.asset)?.id ?? props.asset?.id ?? '')
  if (nowId !== frozenAssetId || props.database !== target.value.database
    || (props.schema || target.value.schema) !== target.value.schema
    || props.kind !== target.value.kind) {
    error.value = $t('资产或目标库已变更，已取消写入，请重新打开')
    return
  }
  applying.value = true; error.value = ''; results.value = []
  const checked = drafts.value.filter(d => d.checked && d.comment.trim())
  try {
    // 写入前重新扫描确认原注释仍为空 + MySQL 定义指纹未变（R06）
    const fresh = await fetchSchemaLocked()
    let freshDefs = {}
    if (target.value.kind === 'mysql') {
      const tables = [...new Set(checked.filter(d => d.column).map(d => d.table))]
      const got = await fetchTableDefinitions(tables)
      freshDefs = got.definitions
      if (got.failures.length) {
        error.value = $t('完整列定义读取失败，相关字段将拒绝写入：{0}',
          [got.failures.slice(0, 3).join('；')])
      }
    }
    const { ready, conflicts } = recheckCommentDrafts(checked, fresh, {
      kind: target.value.kind,
      previewDefinitions: definitions.value, freshDefinitions: freshDefs,
    })
    for (const c of conflicts) {
      results.value.push({ ...c, status: 'conflict',
        message: c.current ? `${c.reason}（${c.current}）` : c.reason })
    }
    const freshScan = scanMissingComments(fresh, { includeColumns: true })
    const { statements, rejected } = buildCommentStatements(
      target.value, ready, freshScan, { definitions: freshDefs })
    for (const r of rejected) {
      results.value.push({ ...r, status: 'rejected', message: r.reason })
    }
    // 逐条执行、逐条回显；第一条走变更预览审批（带全部差异），
    // 后续条 skipPreview 仍过生产守卫与审计。
    const changes = statements.slice(0, 100).map(s => ({
      field: s.column ? `${s.table}.${s.column}` : s.table,
      before: s.before || null, after: s.after,
    }))
    let aborted = false
    for (let i = 0; i < statements.length; i++) {
      const s = statements[i]
      if (aborted) {
        results.value.push({ ...s, status: 'cancelled', message: $t('已取消，未写入') })
        continue
      }
      try {
        await dbExecute(rawOf(props.asset), s.sql, {
          database: target.value.database, schema: target.value.schema,
          databaseLock: databaseLock(),
          summary: $t('AI 补全注释 {0} 条', [statements.length]),
          action: $t('写入注释'),
          changes, skipPreview: i > 0,
        })
        results.value.push({ ...s, status: 'success', message: '' })
      } catch (e) {
        const msg = errText(e)
        const wasCancelled = /已取消|取消，未写入|cancel/i.test(msg)
        results.value.push({ ...s, status: wasCancelled ? 'cancelled' : 'failed', message: msg })
        if (wasCancelled) aborted = true
      }
    }
    const ok = results.value.filter(r => r.status === 'success').length
    const conflictN = results.value.filter(r => r.status === 'conflict').length
    const badN = results.value.length - ok - conflictN
    // 成功项移出草稿防重复写；冲突/拒绝项取消勾选保留可见
    const doneKeys = new Set(results.value.filter(r => r.status === 'success').map(r => r.key))
    drafts.value = drafts.value.filter(d => !doneKeys.has(d.key))
    const badKeys = new Set(results.value.filter(r => r.status !== 'success').map(r => r.key))
    drafts.value.forEach(d => { if (badKeys.has(d.key)) d.checked = false })
    if (ok) emit('done')
    if (ok && !conflictN && !badN) {
      dispatchEvent(new CustomEvent('lmdesk:toast',
        { detail: $t('已写入 {0} 条注释', [ok]) }))
      dlg.value?.close()
    } else {
      error.value = $t('已写入 {0} 条，冲突跳过 {1} 条，失败/拒绝 {2} 条', [ok, conflictN, badN])
    }
  } catch (e) {
    error.value = $t('写入前复核失败：{0}', [errText(e)])
  } finally { applying.value = false }
}
</script>
<style scoped>
.ai-comment{display:flex;flex-direction:column;gap:9px}
.row{display:flex;align-items:center;gap:7px;flex-wrap:wrap}
.sp{flex:1}
.model-sel{width:auto;min-width:150px;height:27px}
.hint{font-size:11.5px}
.sub{font-size:11.5px}
.chk{display:flex;align-items:center;gap:5px;font-size:12px;color:var(--muted);cursor:pointer}
.lm-btn.sm{padding:2px 8px;font-size:12px}
.lm-btn:disabled{opacity:.45;cursor:default}
.lm-tag.mock{color:var(--warning)}
.lm-tag.tbl{color:var(--primary)}
.lm-tag.success{color:var(--success, #2e7d32)}
.lm-tag.conflict,.lm-tag.rejected{color:var(--warning)}
.lm-tag.failed,.lm-tag.cancelled{color:var(--danger, #c62828)}
.draft-list{display:flex;flex-direction:column;gap:4px;max-height:32vh;overflow:auto;padding-right:2px}
.draft-row{display:flex;align-items:center;gap:7px}
.draft-row.off{opacity:.45}
.draft-row .target{width:210px;flex:none;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:12px}
.comment-input{flex:1;min-width:0;height:27px}
.preview{display:flex;flex-direction:column;gap:6px;max-height:30vh;overflow:auto;
  border:1px solid var(--border, rgba(128,128,128,.25));border-radius:8px;padding:8px}
.preview-head{font-size:12px;font-weight:600}
.preview-item .sql{margin:2px 0 0;white-space:pre-wrap;word-break:break-all;font-size:11.5px}
.result-row{display:flex;align-items:center;gap:7px;font-size:12px}
.foot{margin-top:2px}
</style>
