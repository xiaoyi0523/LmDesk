<template>
  <!-- 事故工作台：incident 列表 + 时间线 + 证据 + 诊断（ai_fusion_diagnose） -->
  <section class="af-sec">
    <h3 class="af-sec-t"><v-icon size="16">mdi-bell-alert-outline</v-icon>{{ $t('事故工作台') }}
      <span class="muted">{{ $t('相关性不等于因果，未知不当正常') }}</span>
      <span style="flex:1"></span>
      <button class="lm-btn ghost" :disabled="loading" @click="load">
        <v-icon size="14">mdi-refresh</v-icon>{{ loading ? $t('加载中…') : $t('刷新') }}</button>
    </h3>
    <div v-if="error" class="af-err" role="alert">{{ $t('事故列表加载失败：{0}', [error]) }}</div>
    <div v-else-if="loading && !items.length" class="af-empty">{{ $t('正在加载事故…') }}</div>
    <div v-else-if="!items.length" class="af-empty">{{ $t('暂无事故') }}<br>
      <span class="muted">{{ $t('告警关联成事故后会出现在这里，可查看时间线与证据并一键诊断') }}</span></div>
    <div v-else class="af-split">
      <div class="af-list">
        <button v-for="it in items" :key="it.id" class="af-item"
          :class="{ on: current?.id === it.id }" @click="select(it)">
          <span class="t"><span v-if="it.severity" class="af-sev" :class="it.severity">{{ it.severity }}</span>
            {{ it.title || it.id }}</span>
          <span class="d">{{ [it.assetName, it.state, fmtTime(it.updatedAtMs || it.startedAtMs)]
            .filter(Boolean).join(' · ') }}</span>
        </button>
      </div>
      <div v-if="current" class="af-card">
        <div class="af-row">
          <b style="font-size:13px">{{ current.title || current.id }}</b>
          <span v-if="current.state" class="af-sev" :class="current.state">{{ current.state }}</span>
          <span style="flex:1"></span>
          <button class="lm-btn primary" :disabled="diagnosing" @click="diagnose">
            <v-icon size="14">mdi-stethoscope</v-icon>
            {{ diagnosing ? $t('诊断中…') : $t('AI 诊断') }}</button>
          <button class="lm-btn" :disabled="creatingRun" @click="createRun">
            {{ creatingRun ? $t('创建中…') : $t('创建运行记录') }}</button>
        </div>
        <p v-if="current.detail" style="margin:8px 0 0;color:var(--text-2);line-height:1.65">{{ current.detail }}</p>
        <div class="af-row muted" style="margin-top:8px">
          <span>{{ $t('事故 ID') }}: {{ current.id }}</span>
          <span v-if="current.assetId">{{ $t('连接') }}: {{ current.assetName || current.assetId }}</span>
          <span>{{ $t('开始') }}: {{ fmtTime(current.startedAtMs) }}</span>
          <span>{{ $t('更新') }}: {{ fmtTime(current.updatedAtMs) }}</span>
        </div>
        <h4 class="af-sec-t" style="margin-top:16px">{{ $t('时间线') }}</h4>
        <div v-if="!current.timeline.length" class="muted">{{ $t('暂无时间线事件') }}</div>
        <div v-else class="af-tl">
          <div v-for="e in current.timeline" :key="e.id" class="af-tl-it">
            <div class="when">{{ fmtTime(e.tsMs) }}
              <span v-if="e.severity" class="af-sev" :class="e.severity">{{ e.severity }}</span></div>
            <div><b>{{ e.title }}</b>
              <span v-if="e.detail" class="muted"> — {{ e.detail }}</span></div>
          </div>
        </div>
        <h4 class="af-sec-t" style="margin-top:16px">{{ $t('证据') }}</h4>
        <div v-if="!current.evidence.length" class="muted">{{ $t('暂无证据引用') }}</div>
        <ul v-else class="tight">
          <li v-for="e in current.evidence" :key="e.id">
            <b>{{ e.title || e.id }}</b>
            <span v-if="e.kind" class="muted"> ({{ e.kind }})</span>
            <span v-if="e.detail"> — {{ e.detail }}</span>
            <span class="muted"> · {{ e.id }}</span></li>
        </ul>
        <div v-if="diagError" class="af-err" role="alert" style="margin-top:12px">
          {{ $t('诊断失败：{0}', [diagError]) }}</div>
        <div v-if="diagnosis" style="margin-top:14px;border-top:1px solid var(--border-soft);padding-top:12px">
          <h4 class="af-sec-t"><v-icon size="15">mdi-creation-outline</v-icon>{{ $t('诊断结果') }}
            <span v-if="diagnosis.runId" class="muted">run: {{ diagnosis.runId }}</span></h4>
          <p v-if="diagnosis.summary" style="line-height:1.7;color:var(--text-2)">{{ diagnosis.summary }}</p>
          <template v-for="part in diagParts" :key="part.key">
            <template v-if="part.items.length">
              <b>{{ $t(part.label) }}</b>
              <ul class="tight"><li v-for="(x, i) in part.items" :key="i">{{ x }}</li></ul>
            </template>
          </template>
          <div v-if="diagnosis.plan" class="af-json">{{ JSON.stringify(diagnosis.plan, null, 2) }}</div>
        </div>
      </div>
    </div>
  </section>
</template>
<script setup>
import { computed, onMounted, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { fusionIncidents, fusionDiagnose, fusionRunCreate,
  buildContext, errText, fmtTime } from '../../api/ai-fusion.js'

const props = defineProps({
  assets: { type: Array, default: () => [] },
  toast: { type: Function, required: true },
  action: { type: Function, required: true },
})
const items = ref([]); const current = ref(null)
const loading = ref(false); const error = ref('')
const diagnosing = ref(false); const diagnosis = ref(null); const diagError = ref('')
const creatingRun = ref(false)
const diagParts = computed(() => [
  { key: 'facts', label: '事实（有证据）', items: diagnosis.value?.facts || [] },
  { key: 'hyp', label: '假设（待验证）', items: diagnosis.value?.hypotheses || [] },
  { key: 'rec', label: '建议下一步', items: diagnosis.value?.recommendations || [] },
])
async function load() {
  loading.value = true; error.value = ''
  try {
    items.value = await fusionIncidents()
    if (items.value.length && !items.value.some(i => i.id === current.value?.id))
      current.value = items.value[0]
  } catch (e) { error.value = errText(e); items.value = [] }
  finally { loading.value = false }
}
onMounted(load)
function select(it) { current.value = it; diagnosis.value = null; diagError.value = '' }
function contextOf(it) {
  const asset = props.assets.find(a => String(a.id) === String(it.assetId)) || null
  return buildContext({ scene: 'incident', asset,
    selection: { incident_id: it.id },
    evidenceRefs: it.evidence.map(e => e.id) })
}
async function diagnose() {
  diagnosing.value = true; diagError.value = ''; diagnosis.value = null
  try {
    diagnosis.value = await fusionDiagnose(
      { incidentId: current.value.id, context: contextOf(current.value) })
  } catch (e) { diagError.value = errText(e) }
  finally { diagnosing.value = false }
}
async function createRun() {
  creatingRun.value = true
  try {
    const run = await fusionRunCreate({ scene: 'incident',
      title: current.value.title || current.value.id,
      assetId: current.value.assetId ?? null, context: contextOf(current.value) })
    props.toast($t('运行记录已创建：{0}', [run.id]))
    props.action('runs')
  } catch (e) { props.toast($t('创建运行记录失败：{0}', [errText(e)])) }
  finally { creatingRun.value = false }
}
</script>
