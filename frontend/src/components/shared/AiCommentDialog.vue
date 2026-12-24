<template>
  <LmDialog ref="dlg" :title="$t('AI 补全注释')" :width="720" @close="$emit('close')">
    <div class="ai-comment">
      <div class="row muted">
        <span class="lm-tag"><v-icon size="12">mdi-database-outline</v-icon>{{ asset?.name || $t('当前连接') }}</span>
        <span v-if="scope" class="lm-tag">{{ scope }}</span>
        <span v-if="dialect" class="lm-tag">{{ dialect }}</span>
        <span class="sp"></span>
        <select v-if="models.length" v-model="modelId" class="lm-input model-sel" :title="$t('选择模型')">
          <option v-for="m in models" :key="m.id" :value="m.id">{{ m.name || m.model }}</option>
        </select>
      </div>
      <div v-if="!models.length" class="lm-msg warn">
        {{ $t('尚未配置 AI 模型，当前为本地模拟生成。') }}
        <button class="lm-btn ghost sm" @click="goAiSettings">{{ $t('去设置页配置模型') }}</button>
      </div>
      <div class="row">
        <span class="muted hint">{{ scanNote }}</span>
        <span class="sp"></span>
        <label class="chk"><input type="checkbox" v-model="includeColumns" @change="rescan">{{ $t('含无注释字段') }}</label>
        <button v-if="generating" class="lm-btn danger" @click="stop"><v-icon size="14">mdi-stop</v-icon>{{ $t('停止生成') }}</button>
        <button v-else class="lm-btn primary" :disabled="loading || !missingCount" @click="generate">
          <v-icon size="14">mdi-creation-outline</v-icon>{{ drafts.length ? $t('重新生成') : $t('生成注释草稿') }}</button>
      </div>
      <div v-if="error" class="lm-msg warn">{{ error }}</div>
      <div v-if="!loading && !missingCount" class="lm-msg">{{ $t('当前库的表和字段都有注释，没有需要补全的') }}</div>
      <template v-if="drafts.length">
        <div class="row">
          <label class="chk"><input type="checkbox" :checked="allChecked" @change="toggleAll($event.target.checked)">{{ $t('全选') }}</label>
          <span class="muted hint">{{ $t('已勾选 {0} / {1} 条，逐条可改，确认后才写回数据库', [checkedCount, drafts.length]) }}</span>
          <span v-if="isMock" class="lm-tag mock">{{ $t('模拟') }}</span>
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
          {{ $t('MySQL 改字段注释需重述列定义（类型/可空/默认/自增按当前结构还原），字符集、ON UPDATE 等未带入，执行前请核对预览') }}
        </div>
        <div class="row foot">
          <span class="muted hint">{{ $t('只补无注释项，不覆盖已有注释；执行走写入审批') }}</span>
          <span class="sp"></span>
          <button class="lm-btn" :disabled="!checkedCount || applying" @click="copySql">
            <v-icon size="14">{{ copied ? 'mdi-check' : 'mdi-content-copy' }}</v-icon>{{ $t('复制 SQL') }}</button>
          <button class="lm-btn primary" :disabled="!checkedCount || applying" @click="apply">
            <v-icon size="14">mdi-check</v-icon>{{ applying ? $t('写入中…') : $t('确认写入 {0} 条', [checkedCount]) }}</button>
        </div>
      </template>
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
  scanMissingComments, buildAiCommentPrompt, parseAiCommentDrafts,
  mockCommentDrafts, buildCommentStatements,
} from './ai-comment.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  asset: { type: Object, default: null },
  // scope: 库名（MySQL/ClickHouse/Doris/StarRocks）或模式名（PG/SQLServer/DuckDB），
  // 与 db_schema 的 schema 参数同口径
  scope: { type: String, default: '' },
  kind: { type: String, default: 'mysql' },
  dialect: { type: String, default: '' },
})
const emit = defineEmits(['close', 'done'])
const dlg = ref(null)
const models = ref([]), modelId = ref('')
const loading = ref(true), generating = ref(false), applying = ref(false)
const error = ref(''), isMock = ref(false), copied = ref(false)
const includeColumns = ref(true)
const schema = ref(null), scan = ref({ tables: [], missingTables: 0, missingColumns: 0, totalTables: 0 })
const drafts = ref([])
let handle = null

const missingCount = computed(() => scan.value.missingTables + scan.value.missingColumns)
const checkedCount = computed(() => drafts.value.filter(d => d.checked && d.comment.trim()).length)
const allChecked = computed(() => drafts.value.length > 0 && drafts.value.every(d => d.checked))
const scanNote = computed(() => loading.value
  ? $t('正在扫描表结构…')
  : $t('共 {0} 张表，{1} 张无表注释，{2} 个字段无注释', [scan.value.totalTables, scan.value.missingTables, scan.value.missingColumns]))

onMounted(async () => {
  try { models.value = await aiModelsList(); modelId.value = await pickModel(models.value) || '' }
  catch (e) { error.value = $t('模型列表加载失败：') + errText(e) }
  try {
    schema.value = isReal(props.asset)
      ? await dbSchema(rawOf(props.asset), props.scope || null)
      : mockSchema(props.scope || undefined)
    rescan()
  } catch (e) {
    error.value = $t('表结构读取失败：') + errText(e)
  } finally { loading.value = false }
})
onUnmounted(() => handle?.cancel())

function rescan() {
  if (!schema.value) return
  scan.value = scanMissingComments(schema.value, { includeColumns: includeColumns.value })
  drafts.value = []
}
function toggleAll(on) { drafts.value.forEach(d => { d.checked = on }) }

async function generate() {
  if (generating.value || !missingCount.value) return
  error.value = ''; copied.value = false; generating.value = true
  try {
    if (!models.value.length) {
      // 未配置模型：本地模拟草稿，界面已标注，仍可改可勾选
      isMock.value = true
      drafts.value = mockCommentDrafts(scan.value, { includeColumns: includeColumns.value })
      return
    }
    isMock.value = false
    handle = createChatStream({
      modelId: modelId.value || null, scene: 'comment_generate',
      messages: [{ role: 'user', content: buildAiCommentPrompt(scan.value, {
        dialect: props.dialect || props.kind, database: props.scope, includeColumns: includeColumns.value,
      }) }],
    })
    isMock.value = handle.mock
    const r = await handle.promise
    if (r.cancelled) return
    drafts.value = parseAiCommentDrafts(r.text, scan.value, { includeColumns: includeColumns.value })
    if (!drafts.value.length) error.value = $t('生成结果里没有可用注释草稿，可重新生成')
  } catch (e) {
    error.value = $t('生成失败：') + errText(e)
  } finally { generating.value = false; handle = null }
}
function stop() { handle?.cancel() }

function statements() {
  return buildCommentStatements(props.kind, props.scope,
    drafts.value.filter(d => d.checked), scan.value)
}
async function copySql() {
  try { await navigator.clipboard.writeText(statements().map(s => s.sql).join('\n')); copied.value = true } catch {}
}
async function apply() {
  const stmts = statements()
  if (!stmts.length || applying.value) return
  if (!isReal(props.asset)) {
    error.value = $t('浏览器预览不能写回数据库，请在桌面端打开连接后执行')
    return
  }
  applying.value = true; error.value = ''
  try {
    // 整批一条 dbExecute：走现有写守卫变更预览审批，AI 不自授权
    await dbExecute(rawOf(props.asset), stmts.map(s => s.sql).join('\n'), {
      database: props.scope,
      summary: $t('AI 补全注释 {0} 条', [stmts.length]),
      action: $t('写入注释'),
    })
    dispatchEvent(new CustomEvent('lmdesk:toast', { detail: $t('已写入 {0} 条注释', [stmts.length]) }))
    emit('done')
    dlg.value?.close()
  } catch (e) {
    error.value = $t('写入失败：') + errText(e)
  } finally { applying.value = false }
}
</script>
<style scoped>
.ai-comment{display:flex;flex-direction:column;gap:9px}
.row{display:flex;align-items:center;gap:7px;flex-wrap:wrap}
.sp{flex:1}
.model-sel{width:auto;min-width:150px;height:27px}
.hint{font-size:11.5px}
.chk{display:flex;align-items:center;gap:5px;font-size:12px;color:var(--muted);cursor:pointer}
.lm-btn.sm{padding:2px 8px;font-size:12px}
.lm-btn:disabled{opacity:.45;cursor:default}
.lm-tag.mock{color:var(--warning)}
.lm-tag.tbl{color:var(--primary)}
.draft-list{display:flex;flex-direction:column;gap:4px;max-height:46vh;overflow:auto;padding-right:2px}
.draft-row{display:flex;align-items:center;gap:7px}
.draft-row.off{opacity:.45}
.draft-row .target{width:210px;flex:none;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:12px}
.comment-input{flex:1;min-width:0;height:27px}
.foot{margin-top:2px}
</style>
