<template>
  <LmDialog ref="dlg" :title="queryKind === 'mongo' ? $t('AI 写 Mongo 查询') : queryKind === 'es' ? $t('AI 写 ES DSL') : $t('AI 写 SQL')" :width="640" @close="$emit('close')">
    <div class="ai-dlg">
      <div class="row muted">
        <span class="lm-tag"><v-icon size="12">mdi-database-outline</v-icon>{{ asset?.name || $t('当前连接') }}</span>
        <span v-if="database" class="lm-tag">{{ database }}</span>
        <span v-if="dialect" class="lm-tag">{{ dialect }}</span>
        <span class="sp"></span>
        <select v-if="models.length" v-model="modelId" class="lm-input model-sel" :title="$t('选择模型')">
          <option v-for="m in models" :key="m.id" :value="m.id">{{ m.name || m.model }}</option>
        </select>
      </div>
      <div v-if="!models.length" class="lm-msg warn"> {{ $t('尚未配置 AI 模型，当前为本地模拟生成。') }} <button class="lm-btn ghost sm" @click="goAiSettings">{{ $t('去设置页配置模型') }}</button>
      </div>
      <label class="lb">{{ $t('用自然语言描述你想查什么') }}</label>
      <textarea v-model="requirement" class="lm-input req" rows="3"
        :placeholder="$t('例如：统计近 7 天每天的订单量和总金额，只看已支付的，按日期倒序')"
        @keydown.enter.exact.prevent="generate"></textarea>
      <div class="row">
        <button v-if="generating" class="lm-btn danger" @click="stop"><v-icon size="14">mdi-stop</v-icon>{{ $t('停止生成') }}</button>
        <button v-else class="lm-btn primary" :disabled="!requirement.trim()" @click="generate">
          <v-icon size="14">mdi-creation-outline</v-icon>{{ output ? $t('重新生成') : queryKind === 'mongo' ? $t('生成 Pipeline') : queryKind === 'es' ? $t('生成 DSL') : $t('生成 SQL') }}</button>
        <span class="muted hint">{{ schemaNote }}</span>
      </div>
      <div v-if="error" class="lm-msg warn">{{ error }}</div>
      <template v-if="output">
        <label class="lb">{{ $t('生成结果') }}<span v-if="isMock" class="lm-tag mock">{{ $t('模拟') }}</span></label>
        <pre class="code mono">{{ output }}</pre>
        <div class="row foot">
          <span class="muted hint">{{ $t('只填入编辑器，不会自动执行，请检查后再运行') }}</span>
          <span class="sp"></span>
          <button class="lm-btn" :disabled="!sqlOut" @click="copy"><v-icon size="14">{{ copied ? 'mdi-check' : 'mdi-content-copy' }}</v-icon>{{ $t('复制') }}</button>
          <button class="lm-btn primary" :disabled="!sqlOut || generating" @click="fill">
            <v-icon size="14">mdi-arrow-down-bold-box-outline</v-icon>{{ $t('填入编辑器') }}</button>
        </div>
      </template>
    </div>
  </LmDialog>
</template>
<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import LmDialog from './LmDialog.vue'
import { dbSchema } from '../../api/tauri.js'
import { isReal, rawOf } from '../../api/real.js'
import { mockSchema } from '../../api/tools.js'
import { aiModelsList, pickModel, createChatStream, extractSql, schemaToContext, goAiSettings } from '../../api/ai.js'
import { errText } from '../../utils/errors.js'
import { aiQueryPrompt, extractQueryForKind } from '../../scene-actions2.js'
import { t as $t } from '../../locales/index.js'
const dlg = ref(null) // LmDialog ref：内部关闭先退场再 emit close

const props = defineProps({ asset: { type: Object, default: null }, database: { type: String, default: '' }, dialect: { type: String, default: '' }, queryKind: { type: String, default: 'sql' } })
const emit = defineEmits(['close', 'fill'])
const models = ref([]), modelId = ref('')
const requirement = ref(''), output = ref(''), error = ref(''), schemaNote = ref('')
const generating = ref(false), isMock = ref(false), copied = ref(false)
let handle = null
const sqlOut = computed(() => extractQueryForKind(props.queryKind, output.value) || (props.queryKind === 'sql' ? extractSql(output.value) : ''))

onMounted(async () => {
  try { models.value = await aiModelsList(); modelId.value = await pickModel(models.value) || '' }
  catch (e) { error.value = $t('模型列表加载失败：') + errText(e) }
})
onUnmounted(() => handle?.cancel())

async function buildContext() {
  if (isReal(props.asset)) {
    try {
      const res = await dbSchema(rawOf(props.asset), props.database || null)
      schemaNote.value = $t('已带入 {0} 张表的结构作为上下文', [(res?.tables || []).length])
      return schemaToContext(res, { dialect: props.dialect || props.asset?.type || '', database: props.database })
    } catch (e) {
      schemaNote.value = $t('表结构读取失败，将不带结构生成：') + errText(e)
      return $t('数据库类型：{0}；当前库/模式：{1}（表结构读取失败）', [props.dialect || props.asset?.type || $t('未知'), props.database || $t('未知')])
    }
  }
  const res = mockSchema(props.database || undefined)
  schemaNote.value = $t('浏览器预览：带入模拟表结构（{0} 张表）', [res.tables.length])
  return schemaToContext(res, { dialect: props.dialect || props.asset?.type || '', database: props.database })
}

async function generate() {
  const req = requirement.value.trim()
  if (!req || generating.value) return
  error.value = ''; output.value = ''; copied.value = false; generating.value = true
  try {
    const context = await buildContext()
    handle = createChatStream({
      modelId: modelId.value || null, scene: 'sql_generate', context,
      messages: [{ role: 'user', content: aiQueryPrompt(props.queryKind, req) }],
      onDelta: (_d, full) => { output.value = full },
    })
    isMock.value = handle.mock
    const r = await handle.promise
    output.value = r.text
    if (!r.cancelled && !sqlOut.value) error.value = $t('生成结果里没有提取到可用查询，可换个说法重新生成')
  } catch (e) {
    error.value = $t('生成失败：') + errText(e)
  } finally { generating.value = false; handle = null }
}
function stop() { handle?.cancel() }
function fill() { if (sqlOut.value) { emit('fill', sqlOut.value); dlg.value?.close() } }
async function copy() { try { await navigator.clipboard.writeText(sqlOut.value); copied.value = true } catch {} }
</script>
<style scoped>
.ai-dlg{display:flex;flex-direction:column;gap:9px}
.row{display:flex;align-items:center;gap:7px;flex-wrap:wrap}
.sp{flex:1}
.model-sel{width:auto;min-width:150px;height:27px}
.lb{font-size:12px;color:var(--muted);display:flex;align-items:center;gap:7px}
.req{line-height:1.55}
.hint{font-size:11.5px}
.code{background:var(--terminal);border:1px solid var(--border-soft);border-radius:8px;padding:10px 13px;font-size:12px;line-height:1.6;overflow:auto;max-height:260px;white-space:pre-wrap;margin:0}
.lm-btn.sm{padding:2px 8px;font-size:12px}
.lm-btn:disabled{opacity:.45;cursor:default}
.lm-tag.mock{color:var(--warning)}
.foot{margin-top:2px}
</style>
