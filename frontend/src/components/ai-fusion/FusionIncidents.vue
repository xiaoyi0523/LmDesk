<template>
  <!-- 事故工作台：incident 列表 + 证据引用 + 诊断（ai_fusion_diagnose） -->
  <section class="af-sec">
    <h3 class="af-sec-t"><v-icon size="16">mdi-bell-alert-outline</v-icon>{{ $t('事故工作台') }}
      <span class="muted">{{ $t('相关性不等于因果，未知不当正常') }}</span>
      <span style="flex:1"></span>
      <button class="lm-btn ghost" :disabled="loading" @click="load">
        <v-icon size="14">mdi-refresh</v-icon>{{ loading ? $t('加载中…') : $t('刷新') }}</button>
    </h3>
    <div v-if="error" class="af-err" role="alert">{{ $t('事故列表加载失败：{0}', [error]) }}</div>
    <template v-else>
      <ul v-if="notes.length" class="tight" style="margin-bottom:8px">
        <li v-for="(n, i) in notes" :key="i">{{ n }}</li>
      </ul>
      <div v-if="loading && !items.length" class="af-empty">{{ $t('正在加载事故…') }}</div>
      <div v-else-if="!items.length" class="af-empty">{{ $t('暂无事故') }}<br>
        <span class="muted">{{ $t('告警关联成事故后会出现在这里，可查看时间线与证据并一键诊断') }}</span></div>
      <div v-else class="af-split">
        <div class="af-list">
          <button v-for="it in items" :key="it.id" class="af-item"
            :class="{ on: current?.id === it.id }" @click="select(it)">
            <span class="t"><span v-if="it.severity" class="af-sev"
              :class="it.severity">{{ it.severity }}</span>{{ it.title || it.id }}</span>
            <span class="d">{{ [it.assetName, it.state,
              it.count > 1 ? $t('出现 {0} 次', [it.count]) : '',
              fmtTime(it.updatedAtMs || it.startedAtMs)]
              .filter(Boolean).join(' · ') }}</span>
          </button>
        </div>
        <div v-if="current" class="af-card">
          <div class="af-row">
            <b style="font-size:13px">{{ current.title || current.id }}</b>
            <span v-if="current.state" class="af-sev" :class="current.state">
              {{ current.state }}</span>
            <span v-if="current.severity" class="af-sev" :class="current.severity">
              {{ current.severity }}</span>
            <span style="flex:1"></span>
            <button class="lm-btn primary" :disabled="diagnosing" @click="diagnose">
              <v-icon size="14">mdi-stethoscope</v-icon>
              {{ diagnosing ? $t('诊断中…') : $t('AI 诊断') }}</button>
            <button class="lm-btn" :disabled="creatingRun" @click="createRun">
              {{ creatingRun ? $t('创建中…') : $t('创建运行记录') }}</button>
          </div>
          <p v-if="current.detail"
            style="margin:8px 0 0;color:var(--text-2);line-height:1.65">
            {{ current.detail }}</p>
          <div class="af-row muted" style="margin-top:8px">
            <span>{{ $t('事故 ID') }}: {{ current.id }}</span>
            <span v-if="current.scene">{{ $t('场景') }}: {{ current.scene }}</span>
            <span v-if="current.assetId">{{ $t('连接') }}:
              {{ current.assetName || current.assetId }}</span>
            <span v-if="current.sources.length">{{ $t('来源') }}:
              {{ current.sources.join(' / ') }}</span>
            <span>{{ $t('开始') }}: {{ fmtTime(current.startedAtMs) }}</span>
            <span>{{ $t('更新') }}: {{ fmtTime(current.updatedAtMs) }}</span>
            <span v-if="current.count">{{ $t('出现 {0} 次', [current.count]) }}</span>
          </div>
          <h4 class="af-sec-t" style="margin-top:16px">{{ $t('证据引用') }}</h4>
          <div v-if="!current.evidence.length" class="muted">
            {{ $t('暂无证据引用') }}</div>
          <ul v-else class="tight">
            <li v-for="e in current.evidence" :key="e.id">{{ e.id }}</li>
          </ul>
          <div v-if="diagError" class="af-err" role="alert" style="margin-top:12px">
            {{ $t('诊断失败：{0}', [diagError]) }}</div>
          <div v-if="diagnosis"
            style="margin-top:14px;border-top:1px solid var(--border-soft);padding-top:12px">
            <h4 class="af-sec-t"><v-icon size="15">mdi-creation-outline</v-icon>
              {{ $t('诊断结果') }}
              <span v-if="diagnosis.severity" class="af-sev"
                :class="diagnosis.severity">{{ diagnosis.severity }}</span>
              <span v-if="diagnosis.isFallback" class="af-sev warning">
                {{ $t('规则兜底') }}</span>
              <span v-else-if="diagnosis.generatedBy" class="af-sev ok">
                {{ diagnosis.generatedBy }}{{ diagnosis.modelId
                  ? ` · ${diagnosis.modelId}` : '' }}</span>
              <span v-if="diagnosis.runId" class="muted">
                run: {{ diagnosis.runId }}</span></h4>
            <div v-if="diagnosis.fallbackReason" class="muted" style="margin:4px 0">
              {{ $t('兜底原因：{0}', [diagnosis.fallbackReason]) }}</div>
            <p v-if="diagnosis.summary"
              style="line-height:1.7;color:var(--text-2)">{{ diagnosis.summary }}</p>
            <template v-if="diagnosis.facts.length">
              <b>{{ $t('事实（有证据）') }}</b>
              <ul class="tight">
                <li v-for="(f, i) in diagnosis.facts" :key="i">{{ f.text }}
                  <span v-if="f.evidenceIds.length" class="muted">
                    [{{ f.evidenceIds.join(', ') }}]</span></li>
              </ul>
            </template>
            <template v-if="diagnosis.hypotheses.length">
              <b>{{ $t('假设（待验证）') }}</b>
              <ul class="tight">
                <li v-for="(h, i) in diagnosis.hypotheses" :key="i">{{ h.text }}
                  <span v-if="h.evidenceIds.length" class="muted">
                    [{{ h.evidenceIds.join(', ') }}]</span>
                  <span v-if="h.verification" class="muted">
                    — {{ $t('验证方式') }}：{{ h.verification }}</span></li>
              </ul>
            </template>
            <template v-if="diagnosis.recommendations.length">
              <b>{{ $t('建议下一步') }}</b>
              <ul class="tight">
                <li v-for="(r, i) in diagnosis.recommendations" :key="r.id || i">
                  {{ r.title }}
                  <span v-if="r.risk" class="af-sev" :class="r.risk">{{ r.risk }}</span>
                  <span v-if="r.actionKind" class="muted">({{ r.actionKind }})</span>
                  <span v-if="r.rationale" class="muted"> — {{ r.rationale }}</span>
                  <span v-if="r.evidenceIds.length" class="muted">
                    [{{ r.evidenceIds.join(', ') }}]</span></li>
              </ul>
            </template>
            <template v-if="diagnosis.missingEvidence.length">
              <b>{{ $t('缺失证据') }}</b>
              <ul class="tight">
                <li v-for="(m, i) in diagnosis.missingEvidence" :key="i">{{ m }}</li>
              </ul>
            </template>
            <template v-if="diagnosis.proposal?.steps?.length">
              <b>{{ $t('计划（审批后执行）') }}</b>
              <ul class="tight">
                <li v-for="st in diagnosis.proposal.steps" :key="st.id">
                  <label v-if="st.side_effect === 'write' || st.side_effect === 'destructive'">
                    <input type="checkbox" :value="st.id" v-model="confirmedSteps">
                    {{ $t('确认执行') }}</label>
                  {{ st.title || st.tool || st.id }}
                  <span class="muted">({{ st.side_effect || 'read' }}{{ st.tool ? ` · ${st.tool}` : '' }})</span>
                  <span v-if="st.expected_effect" class="muted"> — {{ st.expected_effect }}</span>
                </li>
              </ul>
              <button class="lm-btn primary" :disabled="executing" @click="executePlan">
                {{ executing ? $t('执行中…') : $t('执行计划') }}</button>
              <div v-if="planResult" class="muted" style="margin-top:6px">
                {{ $t('执行结果') }}: {{ planResult.status || planResult.run?.status || '' }}
                <ul class="tight">
                  <li v-for="o in (planResult.outcomes || planResult.steps || [])" :key="o.step_id">
                    {{ o.step_id }} · {{ o.status }}<span v-if="o.detail"> — {{ o.detail }}</span></li>
                </ul>
              </div>
              <div v-if="planError" class="af-err" role="alert">{{ planError }}</div>
            </template>
            <h4 class="af-sec-t" style="margin-top:14px">
              {{ $t('证据') }}（{{ diagnosis.evidence.length }}）</h4>
            <div v-if="!diagnosis.evidence.length" class="muted">
              {{ $t('暂无证据引用') }}</div>
            <div v-else style="display:flex;flex-direction:column;gap:6px">
              <div v-for="e in diagnosis.evidence" :key="e.id" class="af-item"
                style="cursor:default">
                <span class="t"><b>{{ e.title || e.id }}</b>
                  <span v-if="e.status" class="af-sev"
                    :class="e.status === 'ok' ? 'ok' : 'warning'">{{ e.status }}</span>
                  <span v-if="e.source" class="muted">{{ e.source }}{{ e.kind
                    ? ` / ${e.kind}` : '' }}</span>
                  <span style="flex:1"></span>
                  <button v-if="canJump(e)" class="lm-btn ghost"
                    :title="$t('跳转到来源')" @click="jumpEvidence(e)">
                    <v-icon size="13">mdi-arrow-right</v-icon>{{ $t('跳转') }}</button>
                </span>
                <span v-if="e.detail" class="d">{{ e.detail }}</span>
                <span class="d muted">{{ e.id }} · {{ fmtTime(e.collectedAtMs) }}
                  <template v-if="e.assetId"> · asset_id: {{ e.assetId }}</template>
                  <template v-if="e.jumpRef"> · jump_ref: {{ e.jumpRef }}</template>
                  <template v-if="e.redactionLevel">
                    · {{ e.redactionLevel }}</template></span>
              </div>
            </div>
            <div v-if="diagnosis.routing || diagnosis.usage"
              class="af-row muted" style="margin-top:10px">
              <span v-if="diagnosis.routing">{{ $t('模型路由') }}:
                {{ diagnosis.routing.tier }}{{ diagnosis.routing.modelId
                  ? ` · ${diagnosis.routing.modelId}` : '' }}
                — {{ diagnosis.routing.reason }}</span>
              <span v-if="diagnosis.usage">{{ $t('用量') }}:
                {{ diagnosis.usage.totalTokens }} tokens{{
                  diagnosis.usage.estimated ? `（${$t('估算')}）` : '' }}</span>
            </div>
            <details v-if="diagnosis.outboundPreview" style="margin-top:10px">
              <summary class="muted" style="cursor:pointer">
                {{ $t('出站预览（脱敏后）') }} · {{ diagnosis.outboundPreview.destination }}
                · {{ diagnosis.outboundPreview.sentBytes }}/{{
                  diagnosis.outboundPreview.originalBytes }} B{{
                  diagnosis.outboundPreview.truncated
                    ? ` · ${$t('已截断')}` : '' }}{{
                  diagnosis.outboundPreview.redactions.length
                    ? ` · ${diagnosis.outboundPreview.redactions
                      .map(r => `${r.kind}×${r.count}`).join(', ')}` : '' }}
              </summary>
              <div class="af-json" style="margin-top:8px">
                {{ diagnosis.outboundPreview.text }}</div>
            </details>
          </div>
        </div>
      </div>
    </template>
  </section>
</template>
<script setup>
import { onMounted, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { fusionIncidentList, fusionDiagnose, fusionRunCreate, fusionPlanExecute,
  buildContext, errText, fmtTime } from '../../api/ai-fusion.js'

const props = defineProps({
  assets: { type: Array, default: () => [] },
  toast: { type: Function, required: true },
  action: { type: Function, required: true },
  jump: { type: Function, default: null },
})
const items = ref([]); const current = ref(null); const notes = ref([])
const loading = ref(false); const error = ref('')
const diagnosing = ref(false); const diagnosis = ref(null); const diagError = ref('')
const creatingRun = ref(false)
const confirmedSteps = ref([]); const executing = ref(false)
const planResult = ref(null); const planError = ref('')
async function load() {
  loading.value = true; error.value = ''
  try {
    const res = await fusionIncidentList()
    items.value = res.items; notes.value = res.availabilityNotes
    if (items.value.length && !items.value.some(i => i.id === current.value?.id))
      current.value = items.value[0]
  } catch (e) { error.value = errText(e); items.value = [] }
  finally { loading.value = false }
}
onMounted(load)
function select(it) { current.value = it; diagnosis.value = null; diagError.value = ''; planResult.value = null; planError.value = ''; confirmedSteps.value = [] }
function assetOf(id) {
  return props.assets.find(a => String(a.id) === String(id)) || null
}
function contextOf(it) {
  return buildContext({ scene: it.scene || 'incident',
    asset: assetOf(it.assetId),
    assetIds: it.assetId ? [it.assetId] : [],
    incidentId: it.id, evidenceRefs: it.evidenceRefs })
}
async function diagnose() {
  diagnosing.value = true; diagError.value = ''; diagnosis.value = null
  try {
    diagnosis.value = await fusionDiagnose(
      { incidentId: current.value.id, context: contextOf(current.value) })
  } catch (e) { diagError.value = errText(e) }
  finally { diagnosing.value = false }
}
async function executePlan() {
  executing.value = true; planError.value = ''
  try {
    planResult.value = await fusionPlanExecute(diagnosis.value.runId,
      diagnosis.value.proposal, confirmedSteps.value)
    props.toast($t('计划已执行，结果见下方'))
  } catch (e) { planError.value = errText(e) }
  finally { executing.value = false }
}
async function createRun() {
  creatingRun.value = true
  try {
    const run = await fusionRunCreate({
      title: current.value.title || current.value.id,
      context: contextOf(current.value) })
    props.toast($t('运行记录已创建：{0}', [run.id]))
    props.action('runs')
  } catch (e) { props.toast($t('创建运行记录失败：{0}', [errText(e)])) }
  finally { creatingRun.value = false }
}
/** jump_ref 跳转：资产证据开连接页，审计/任务证据开枢纽对应页签。 */
function canJump(e) {
  return !!assetOf(e.jumpRef || e.assetId)
    || e.source === 'audit' || e.source === 'task'
}
function jumpEvidence(e) {
  const asset = assetOf(e.jumpRef || e.assetId)
  if (asset && props.jump) props.jump({ kind: 'open-conn' }, asset, 'incident')
  else if (e.source === 'audit') props.action('hub:audit')
  else if (e.source === 'task') props.action('hub:tasks')
}
</script>
