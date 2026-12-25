<template>
  <LmDialog preview :title="$t('数据库工作台') + ' · ' + assetName" :width="1180" @close="$emit('close')">
    <div v-if="drafts.length" class="wb-banner">
      <v-icon size="15">mdi-history</v-icon>
      <span>{{ $t('发现 {0} 份未保存草稿（异常退出恢复，恢复后不会自动执行）', [drafts.length]) }}</span>
      <button class="lm-btn" @click="restoreDrafts">{{ $t('恢复草稿') }}</button>
      <button class="lm-btn ghost" @click="discardDrafts">{{ $t('丢弃') }}</button>
    </div>
    <div class="wb-tabs">
      <button v-for="tab in tabs" :key="tab.id" class="wb-tab" :class="{ on: tab.id === activeId }"
        @click="activeId = tab.id">
        <span v-if="tab.taskState && !isTaskTerminal(tab.taskState)" class="wb-dot run"></span>
        <span v-else-if="tab.tx.in_transaction" class="wb-dot tx" :title="$t('事务中')"></span>
        {{ tab.title }}{{ tab.dirty ? ' *' : '' }}
        <span class="wb-tab-x" @click.stop="closeTab(tab)">×</span>
      </button>
      <button class="lm-btn ghost" @click="addTab"><v-icon size="14">mdi-plus</v-icon>{{ $t('新建查询') }}</button>
      <span style="flex:1"></span>
      <div class="seg">
        <button :class="{ on: section === 'query' }" @click="section = 'query'">{{ $t('查询') }}</button>
        <button :class="{ on: section === 'filter' }" @click="section = 'filter'">{{ $t('服务端筛选') }}</button>
        <button :class="{ on: section === 'tools' }" @click="section = 'tools'">{{ $t('工具') }}</button>
      </div>
    </div>

    <template v-if="section === 'query' && active">
      <div class="wb-bar">
        <select v-model="active.database" class="lm-input" style="width:150px" :title="$t('目标库')">
          <option value="">{{ $t('默认库') }}</option>
          <option v-for="db in schemas" :key="db" :value="db">{{ db }}</option>
        </select>
        <button class="lm-btn primary" :disabled="running" @click="run">
          <v-icon size="14">mdi-play</v-icon>{{ $t('运行') }}
        </button>
        <button v-if="running" class="lm-btn" @click="stop"><v-icon size="14">mdi-stop</v-icon>{{ $t('停止') }}</button>
        <button v-if="running" class="lm-btn ghost" @click="abandon">{{ $t('放弃等待') }}</button>
        <span class="wb-sep"></span>
        <label class="wb-check"><input type="checkbox" :checked="active.tx.autocommit" @change="toggleAutocommit">
          {{ $t('自动提交') }}</label>
        <button class="lm-btn" :disabled="active.tx.in_transaction" @click="txAction({ action: 'begin' })">{{ $t('开启事务') }}</button>
        <button class="lm-btn" :disabled="!active.tx.in_transaction" @click="txAction({ action: 'commit' })">{{ $t('提交') }}</button>
        <button class="lm-btn" :disabled="!active.tx.in_transaction" @click="txAction({ action: 'rollback' })">{{ $t('回滚') }}</button>
        <button class="lm-btn ghost" :disabled="!active.tx.in_transaction || !txSemantics.savepoint"
          :title="txSemantics.savepoint ? '' : $t('当前数据源为批处理语义，不支持保存点')" @click="savepoint">{{ $t('保存点') }}</button>
        <span class="lm-tag" :title="$t(txSemantics.note || '')">{{ $t(txSemantics.label || '') }}</span>
        <span v-if="active.tx.in_transaction" class="wb-tx-warn">
          {{ txSemantics.inTxLabel }} · {{ $t('{0} 条未提交', [active.tx.pending_statements]) }}
          <template v-if="active.tx.savepoints.length"> · {{ active.tx.savepoints.join(', ') }}</template>
        </span>
        <span style="flex:1"></span>
        <button class="lm-btn ghost" @click="explain(false)">{{ $t('执行计划') }}</button>
        <button class="lm-btn ghost" @click="explain(true)">{{ $t('实际执行计划') }}</button>
        <button class="lm-btn ghost" @click="saveSnippet">{{ $t('存为模板') }}</button>
        <select class="lm-input" style="width:150px" @change="loadSnippet">
          <option value="">{{ $t('常用模板…') }}</option>
          <option v-for="s in snippets" :key="s.id" :value="s.id">{{ s.category ? s.category + ' / ' : '' }}{{ s.name }}</option>
        </select>
      </div>

      <div v-if="paramDefs.length" class="wb-params">
        <span class="muted">{{ $t('参数') }}：</span>
        <label v-for="p in paramDefs" :key="p.name" class="wb-param">
          {{ p.name }}<span class="muted">({{ p.type }})</span>
          <input v-model="paramValues[p.name]" class="lm-input" :placeholder="p.default || ''">
        </label>
      </div>

      <textarea ref="editor" v-model="active.sql" class="wb-editor mono" spellcheck="false"
        :placeholder="sqlEditorPlaceholder"
        @input="onEdit" @click="saveCursor" @keyup="saveCursor"></textarea>
      <AiSqlInline :get-sql="() => active.sql" :get-error="() => currentOutcome?.error || ''"
        :get-editor="() => editor" :apply-sql="v => { active.sql = v; active.dirty = true }"
        :get-plan-text="() => plan ? JSON.stringify(plan.roots) : ''"
        :asset="asset" :object-name="assetName" />

      <div v-if="active.message" class="wb-msg" :class="{ err: active.taskState === 'failed' }">
        {{ active.message }}
        <span v-if="active.taskState" class="muted"> · {{ $t(TASK_STATE_LABELS[active.taskState] || active.taskState) }}</span>
      </div>

      <div v-if="active.outcomes.length" class="wb-outcomes">
        <div class="wb-outcome-tabs">
          <button v-for="(o, i) in active.outcomes" :key="i" class="wb-otab"
            :class="{ on: active.activeOutcome === i, err: !!o.error }" @click="active.activeOutcome = i">
            #{{ o.index }} {{ o.error ? $t('失败') : (o.result?.columns?.length ? o.result.rows.length + ' ' + $t('行') : $t('影响 {0} 行', [o.result?.affected ?? 0])) }}
            · {{ o.duration_ms }}ms{{ o.result?.truncated ? ' · ' + $t('已截断') : '' }}
          </button>
          <span style="flex:1"></span>
          <AiResultInline v-if="currentOutcome?.result" :cols="currentOutcome.result.columns"
            :rows="currentOutcome.result.rows" :asset="asset" :object-name="assetName" />
          <button class="lm-btn ghost" :disabled="!currentOutcome?.result" @click="exportOutcome('xlsx')">XLSX</button>
          <button class="lm-btn ghost" :disabled="!currentOutcome?.result" @click="exportOutcome('csv')">CSV</button>
        </div>
        <div v-if="currentOutcome?.error" class="wb-msg err">
          {{ currentOutcome.error }}
          <span v-if="currentOutcome.error_position">（{{ $t('位置') }} {{ currentOutcome.error_position }}）</span>
          <button class="lm-btn ghost" @click="aiFixSql({ sql: active.sql, error: currentOutcome.error, asset, objectName: assetName, apply: v => { active.sql = v; active.dirty = true } })">
            <v-icon size="14">mdi-auto-fix</v-icon>{{ $t('修复') }}</button>
        </div>
        <div v-else-if="currentOutcome?.result" class="wb-grid-wrap">
          <table class="wb-grid">
            <thead><tr><th v-for="c in currentOutcome.result.columns" :key="c">{{ c }}</th></tr></thead>
            <tbody>
              <tr v-for="(row, ri) in currentOutcome.result.rows.slice(0, 500)" :key="ri">
                <td v-for="(cell, ci) in row" :key="ci" :class="{ null: cell === null }">{{ fmtCell(cell, currentOutcome.result.columns[ci]) }}</td>
              </tr>
            </tbody>
          </table>
          <p v-if="currentOutcome.result.rows.length > 500" class="muted">
            {{ $t('仅预览前 500 行，导出可得全部 {0} 行', [currentOutcome.result.rows.length]) }}
          </p>
          <p v-if="currentOutcome.result.truncated" class="wb-tx-warn">
            {{ $t('结果超过行数上限 {0} 已截断', [currentOutcome.result.row_limit]) }}
          </p>
        </div>
      </div>

      <div v-if="plan" class="wb-plan">
        <div class="wb-plan-head">
          <b>{{ $t('执行计划') }}</b>
          <span class="muted">{{ plan.mode === 'actual' ? $t('实际执行') : $t('估算（未运行原语句）') }}</span>
          <span v-for="w in plan.warnings" :key="w" class="wb-tx-warn">{{ w }}</span>
          <span style="flex:1"></span>
          <button class="lm-btn ghost" @click="plan = null">{{ $t('关闭') }}</button>
        </div>
        <PlanNodeView v-for="(rootNode, i) in plan.roots" :key="i" :node="rootNode" :depth="0" />
      </div>
    </template>

    <DbWorkbenchFilter v-else-if="section === 'filter'" :asset="asset" :schemas="schemas"
      :database="active?.database || database" />
    <DbWorkbenchTools v-else-if="section === 'tools'" :asset="asset" :asset-name="assetName"
      :schemas="schemas" :database="active?.database || database" />
  </LmDialog>
</template>

<script setup>
import { ref, computed, onMounted, onUnmounted, defineComponent, h } from 'vue'
import LmDialog from './LmDialog.vue'
import AiSqlInline from '../ai-inline/AiSqlInline.vue'
import AiResultInline from '../ai-inline/AiResultInline.vue'
import { aiFixSql } from '../ai-inline/ai-inline.js'
import DbWorkbenchFilter from './DbWorkbenchFilter.vue'
import DbWorkbenchTools from './DbWorkbenchTools.vue'
import { t as $t } from '../../locales/index.js'
import { errText } from '../../utils/errors.js'
import { useSqlHighlight } from '../../utils/sql-highlight.js'
import {
  createQueryTab, tabToDraft, draftToTab, isTaskTerminal, TASK_STATE_LABELS,
  wbQueryStart, wbQueryStatus, wbQueryStop, wbQueryAbandon, wbQueryExportResult,
  wbTxAction, wbSessionClose, wbDraftsList, wbDraftSave, wbDraftDelete,
  wbSnippetsList, wbSnippetSave, wbTemplateParams, wbExplain,
} from '../../api/db-workbench.js'
import { maskRowsForExit } from '../safety/safety.js'
import { loadPrivacy } from '../safety/safety-runtime.js'

const props = defineProps({
  asset: { type: Object, required: true },
  assetName: { type: String, default: '' },
  database: { type: String, default: '' },
  schemas: { type: Array, default: () => [] },
})
defineEmits(['close'])

// 整段不经 $t 插值；{{ }} 会触发 vue-i18n Message compilation error
const sqlEditorPlaceholder = $t('输入 SQL 占位提示')

const tabs = ref([createQueryTab(props.asset, props.database)])
const activeId = ref(tabs.value[0].id)
const section = ref('query')
const drafts = ref([])
const snippets = ref([])
const paramDefs = ref([])
const paramValues = ref({})
const plan = ref(null)
const editor = ref(null)
const pollers = new Map()
let draftTimer = null

const active = computed(() => tabs.value.find((t) => t.id === activeId.value) || tabs.value[0])
useSqlHighlight(editor, () => active.value?.sql || '')
const running = computed(() => active.value?.taskState && !isTaskTerminal(active.value.taskState))
const currentOutcome = computed(() => active.value?.outcomes[active.value.activeOutcome] || null)
const fmtCell = (v, _col) => {
  if (v === null || v === undefined) return 'NULL'
  const text = (v && typeof v === 'object' && Object.keys(v).length === 1 && typeof v.$lm_bigint === 'string')
    ? v.$lm_bigint // DB-05 大整数标签显示十进制原文
    : typeof v === 'object' ? JSON.stringify(v) : String(v)
  // 屏幕展示是用户看自己的数据，不脱敏；导出仍走 export 出口（见下方）
  return text
}
const toast = (msg) => dispatchEvent(new CustomEvent('lmdesk:toast', { detail: msg }))
// 事务语义按 kind 渲染（第 1 条）：真事务/实验事务/批处理/补偿批
const txSemantics = computed(() => {
  const kind = String(props.asset?.kind || props.asset?.raw?.kind || '').toLowerCase()
  if (['mysql','postgres','sqlite','duckdb','sql_server','doris','starrocks','mongo','redis'].includes(kind))
    return { label: $t('真事务'), inTxLabel: $t('事务中'), savepoint: !['mongo','redis'].includes(kind),
      note: kind==='mongo' ? $t('Mongo 多文档事务（单机退补偿批并标注）') : kind==='redis' ? $t('Redis MULTI/EXEC') : $t('固定会话真事务') }
  if (kind === 'clickhouse')
    return { label: $t('实验事务'), inTxLabel: $t('实验事务中'), savepoint: false, note: $t('ClickHouse 实验事务，需服务端开启') }
  if (kind === 'cassandra')
    return { label: $t('BATCH 批'), inTxLabel: $t('BATCH 缓冲中'), savepoint: false, note: $t('Cassandra BATCH 原子批，非隔离事务') }
  return { label: $t('补偿批'), inTxLabel: $t('补偿批缓冲中'), savepoint: false,
    note: $t('无原生事务：写缓冲，提交逐条执行，失败报第几条且已生效不可回滚') }
})

const PlanNodeView = defineComponent({
  props: { node: Object, depth: Number },
  setup(p) {
    return () => h('div', { class: 'wb-plan-node', style: { marginLeft: p.depth * 18 + 'px' } }, [
      h('span', { class: ['wb-scan', p.node.scan_type] }, p.node.label),
      p.node.table ? h('span', { class: 'muted' }, ` ${p.node.table}`) : null,
      p.node.index ? h('span', { class: 'muted' }, ` · ${$t('索引')} ${p.node.index}`) : null,
      p.node.estimated_rows != null ? h('span', { class: 'muted' }, ` · ${$t('估算')} ${p.node.estimated_rows} ${$t('行')}`) : null,
      p.node.cost != null ? h('span', { class: 'muted' }, ` · ${$t('代价')} ${Number(p.node.cost).toFixed(2)}`) : null,
      p.node.actual_rows != null ? h('span', {}, ` · ${$t('实际')} ${p.node.actual_rows} ${$t('行')}`) : null,
      p.node.detail ? h('div', { class: 'muted wb-plan-detail' }, p.node.detail) : null,
      ...(p.node.children || []).map((child, i) => h(PlanNodeView, { node: child, depth: p.depth + 1, key: i })),
    ])
  },
})

function addTab() {
  const tab = createQueryTab(props.asset, active.value?.database || props.database)
  tabs.value.push(tab)
  activeId.value = tab.id
}

async function closeTab(tab) {
  if (tab.tx.in_transaction && tab.tx.pending_statements > 0) {
    if (!confirm($t('该标签事务有 {0} 条语句未提交，关闭将回滚。确定关闭？', [tab.tx.pending_statements]))) return
  }
  try { await wbSessionClose(tab.id, true) } catch { /* 会话可能已不存在 */ }
  stopPolling(tab.id)
  wbDraftDelete(tab.id).catch(() => {})
  tabs.value = tabs.value.filter((t) => t.id !== tab.id)
  if (!tabs.value.length) addTab()
  if (activeId.value === tab.id) activeId.value = tabs.value[0].id
}

function onEdit() {
  active.value.dirty = true
  refreshParams()
  clearTimeout(draftTimer)
  draftTimer = setTimeout(() => {
    if (active.value.sql.trim()) wbDraftSave(tabToDraft(active.value)).catch(() => {})
  }, 800)
}
function saveCursor() { if (editor.value) active.value.cursor = editor.value.selectionStart || 0 }

async function refreshParams() {
  try {
    paramDefs.value = await wbTemplateParams(active.value.sql)
    for (const p of paramDefs.value) {
      if (paramValues.value[p.name] === undefined) paramValues.value[p.name] = p.default || ''
    }
  } catch (e) { paramDefs.value = []; toast($t('模板参数解析失败：') + errText(e)) }
}

async function run() {
  const tab = active.value
  plan.value = null
  try {
    const values = {}
    for (const p of paramDefs.value) {
      const raw = paramValues.value[p.name]
      values[p.name] = raw === '' && p.type === 'null' ? null : raw
    }
    const snap = await wbQueryStart(props.asset, {
      tab_id: tab.id,
      sql: tab.sql,
      database: tab.database || null,
      param_values: paramDefs.value.length ? values : null,
    })
    tab.taskId = snap.task_id
    tab.taskState = snap.state
    tab.message = snap.message
    tab.dirty = false
    poll(tab)
  } catch (e) {
    tab.message = errText(e)
    tab.taskState = 'failed'
  }
}

function poll(tab) {
  stopPolling(tab.id)
  const timer = setInterval(async () => {
    try {
      const snap = await wbQueryStatus(tab.taskId)
      tab.taskState = snap.state
      tab.message = snap.message
      if (snap.outcomes?.length) {
        tab.outcomes = snap.outcomes
        tab.activeOutcome = 0
      }
      if (isTaskTerminal(snap.state)) {
        stopPolling(tab.id)
        refreshTx(tab)
      }
    } catch { stopPolling(tab.id) }
  }, 400)
  pollers.set(tab.id, timer)
}
function stopPolling(tabId) {
  if (pollers.has(tabId)) { clearInterval(pollers.get(tabId)); pollers.delete(tabId) }
}

async function stop() {
  const tab = active.value
  try {
    const snap = await wbQueryStop(tab.taskId)
    tab.taskState = snap.state
    // 中止三态：服务端已终止 / 本地放弃等待 / 状态未知，如实区分
    tab.message = snap.state === 'server_terminated' ? $t('服务端已终止查询')
      : snap.state === 'unknown' ? $t('中止结果未知：服务端可能仍在执行，请勿重复提交写语句')
      : (snap.message || $t('已请求停止'))
  } catch (e) { toast(errText(e)) }
}
async function abandon() {
  const tab = active.value
  try {
    const snap = await wbQueryAbandon(tab.taskId)
    tab.taskState = snap.state
    tab.message = snap.message
    stopPolling(tab.id)
  } catch (e) { toast(errText(e)) }
}

async function refreshTx(tab) {
  try {
    const { wbTxState } = await import('../../api/db-workbench.js')
    tab.tx = await wbTxState(tab.id)
  } catch (e) { toast($t('事务状态刷新失败（显示本地状态）：') + errText(e)) }
}
async function txAction(action) {
  const tab = active.value
  try {
    tab.tx = await wbTxAction(props.asset, tab.id, action)
    toast($t('事务状态已更新'))
  } catch (e) { toast(errText(e)) }
}
function toggleAutocommit(event) {
  txAction({ action: 'set_autocommit', enabled: event.target.checked })
}
function savepoint() {
  const name = prompt($t('保存点名称'))
  if (name) txAction({ action: 'savepoint', name })
}

async function explain(analyze) {
  try {
    plan.value = await wbExplain(props.asset, active.value.sql, analyze)
  } catch (e) { toast(errText(e)) }
}

async function exportOutcome(format) {
  const tab = active.value
  try {
    const { save } = await import('@tauri-apps/plugin-dialog')
    const path = await save({ defaultPath: $t("结果.{0}", [format]), filters: [{ name: format.toUpperCase(), extensions: [format] }] })
    if (!path) return
    const result = currentOutcome.value?.result
    if (loadPrivacy().export && result) {
      // SAFE05 导出脱敏：前端按列脱敏后写文件，不走后端原始导出
      const cols = result.columns || []
      const rows = maskRowsForExit(cols, result.rows || [], 'export', loadPrivacy())
      if (format === 'xlsx') {
        const { wbXlsxExport } = await import('../../api/db-workbench.js')
        await wbXlsxExport('结果', cols, rows, [], [], path)
      } else {
        const esc = (v) => v == null ? '' : /[",\n\r]/.test(String(v))
          ? '"' + String(v).replace(/"/g, '""') + '"' : String(v)
        const body = [cols.map(esc).join(',')]
          .concat(rows.map(r => r.map(esc).join(','))).join('\n')
        const { localWriteFile } = await import('../../api/tauri.js')
        await localWriteFile(path, body, { skipPreview: true })
      }
      toast($t('已脱敏导出到 {0}', [path]))
      return
    }
    await wbQueryExportResult(tab.taskId, tab.activeOutcome, format, path)
    toast($t('已导出到 {0}', [path]))
  } catch (e) { toast(errText(e)) }
}

async function saveSnippet() {
  const name = prompt($t('模板名称'))
  if (!name) return
  const category = prompt($t('分类（可空）')) || ''
  try {
    await wbSnippetSave({ id: '', name, category, sql: active.value.sql, updated_at: 0 })
    snippets.value = await wbSnippetsList()
    toast($t('模板已保存（不保存参数实参）'))
  } catch (e) { toast(errText(e)) }
}
function loadSnippet(event) {
  const snippet = snippets.value.find((s) => s.id === event.target.value)
  if (!snippet) return
  active.value.sql = snippet.sql
  active.value.dirty = true
  refreshParams()
  event.target.value = ''
}

function restoreDrafts() {
  for (const draft of drafts.value) {
    if (draft.asset_id && props.asset.id && draft.asset_id !== props.asset.id) {
      toast($t('草稿「{0}」原连接为 {1}，已恢复到标签请核对目标', [draft.title, draft.asset_name]))
    }
    tabs.value.push(draftToTab(draft))
  }
  activeId.value = tabs.value[tabs.value.length - 1].id
  drafts.value = []
  refreshParams()
}
async function discardDrafts() {
  for (const draft of drafts.value) await wbDraftDelete(draft.id).catch(() => {})
  drafts.value = []
}

onMounted(async () => {
  try { drafts.value = (await wbDraftsList()).filter((d) => d.sql?.trim()) } catch (e) { drafts.value = []; toast($t('草稿加载失败：') + errText(e)) }
  try { snippets.value = await wbSnippetsList() } catch (e) { snippets.value = []; toast($t('模板加载失败：') + errText(e)) }
  // 到期备份计划顺手执行（DB07 计划任务）
  try {
    const { wbBackupRunDue } = await import('../../api/db-workbench.js')
    const messages = await wbBackupRunDue()
    for (const m of messages) toast(m)
  } catch (e) { toast($t('到期备份计划执行失败：') + errText(e)) }
})
onUnmounted(() => {
  for (const id of [...pollers.keys()]) stopPolling(id)
  clearTimeout(draftTimer)
})
</script>

<style scoped>
.wb-banner{display:flex;align-items:center;gap:8px;padding:8px 10px;margin-bottom:8px;border:1px solid var(--border-soft);border-radius:6px;background:var(--surface-muted,transparent);font-size:12px}
.wb-tabs{display:flex;align-items:center;gap:4px;flex-wrap:wrap;margin-bottom:8px}
.wb-tab{display:inline-flex;align-items:center;gap:5px;height:26px;padding:0 8px;border:1px solid var(--border-soft);border-radius:4px;background:transparent;color:var(--text);cursor:pointer;font-size:12px}
.wb-tab.on{background:var(--hover);border-color:var(--primary)}
.wb-tab-x{opacity:.6;padding:0 2px}
.wb-dot{width:7px;height:7px;border-radius:50%}
.wb-dot.run{background:#2e9e5b}
.wb-dot.tx{background:#d9930d}
.wb-bar{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin-bottom:8px}
.wb-sep{width:1px;height:18px;background:var(--border-soft)}
.wb-check{display:inline-flex;align-items:center;gap:4px;font-size:12px}
.wb-tx-warn{color:var(--warning,#d9930d);font-size:12px}
.wb-params{display:flex;align-items:center;gap:10px;flex-wrap:wrap;margin-bottom:8px;font-size:12px}
.wb-param{display:inline-flex;align-items:center;gap:4px}
.wb-param input{width:130px}
.wb-editor{width:100%;height:180px;resize:vertical;box-sizing:border-box;padding:8px;border:1px solid var(--border-soft);border-radius:6px;background:var(--input-bg);color:var(--text);font-size:13px;line-height:1.5}
.wb-msg{padding:6px 2px;font-size:12px}
.wb-msg.err{color:var(--danger)}
.wb-outcome-tabs{display:flex;align-items:center;gap:4px;flex-wrap:wrap;margin:4px 0}
.wb-otab{height:24px;padding:0 8px;border:1px solid var(--border-soft);border-radius:4px;background:transparent;color:var(--text);cursor:pointer;font-size:12px}
.wb-otab.on{background:var(--hover);border-color:var(--primary)}
.wb-otab.err{color:var(--danger)}
.wb-grid-wrap{overflow:auto;max-height:320px;border:1px solid var(--border-soft);border-radius:6px}
.wb-grid{border-collapse:collapse;width:100%;font-size:12px}
.wb-grid th,.wb-grid td{border-bottom:1px solid var(--border-soft);padding:4px 8px;text-align:left;white-space:nowrap;max-width:320px;overflow:hidden;text-overflow:ellipsis}
.wb-grid th{background:var(--surface-muted,transparent);position:sticky;top:0}
.wb-grid td.null{color:var(--muted);font-style:italic}
.wb-plan{margin-top:10px;border:1px solid var(--border-soft);border-radius:6px;padding:8px 10px;font-size:12px}
.wb-plan-head{display:flex;align-items:center;gap:8px;margin-bottom:6px}
.wb-plan-node{padding:2px 0}
.wb-scan{font-weight:600}
.wb-scan.seq_scan{color:var(--danger)}
.wb-scan.index_scan,.wb-scan.index_only{color:#2e9e5b}
.wb-plan-detail{font-size:11px}
.mono{font-family:ui-monospace,Menlo,Consolas,monospace}
</style>
