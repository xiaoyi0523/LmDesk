<template>
  <!-- 事故工作台：incident 列表 + 证据引用 + 诊断（ai_fusion_diagnose） -->
  <section class="af-sec">
    <h3 class="af-sec-t">{{ $t('事故工作台') }}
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
      <div v-else-if="!items.length" class="af-empty"><v-icon size="20">mdi-bell-outline</v-icon>{{ $t('暂无事故') }}</div>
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
            <span v-if="current.scene">{{ current.scene }}</span>
            <span v-if="current.assetId">{{ $t('连接') }}:
              {{ current.assetName || current.assetId }}</span>
            <span v-if="current.sources.length">{{ $t('来源') }}:
              {{ current.sources.join(' / ') }}</span>
            <span>{{ $t('开始') }}: {{ fmtTime(current.startedAtMs) }}</span>
            <span>{{ $t('更新') }}: {{ fmtTime(current.updatedAtMs) }}</span>
            <span v-if="current.count">{{ $t('出现 {0} 次', [current.count]) }}</span>
          </div>
          <!-- A03：可见的资产/时区/起止范围，诊断实际发送与预览一致 -->
          <div class="af-row" style="margin-top:12px;flex-wrap:wrap;gap:8px">
            <span class="muted">{{ $t('诊断范围') }}:
              {{ current.assetId ? (current.assetName || current.assetId)
                : $t('未指定资产（全局范围）') }}</span>
            <span class="muted">{{ $t('时区') }}: {{ timeZone }}</span>
            <label class="muted">{{ $t('开始') }}
              <input type="datetime-local" class="lm-input" v-model="rangeFrom"></label>
            <label class="muted">{{ $t('结束') }}
              <input type="datetime-local" class="lm-input" v-model="rangeTo"></label>
            <button class="lm-btn ghost" @click="presetRange(24)">{{ $t('近 24 小时') }}</button>
            <button class="lm-btn ghost" @click="presetRange(24 * 7)">{{ $t('近 7 天') }}</button>
            <label class="muted"><input type="checkbox" v-model="allowModel">
              {{ $t('允许发送模型（脱敏后）') }}</label>
          </div>
          <div class="muted" style="margin-top:4px">
            {{ $t('将发送：资产 {0}，历史窗 {1} 至 {2}（{3}），证据按历史事件/当前快照/时间未知分区，当前快照不计入历史结论',
              [current.assetId || $t('全局'), fmtTime(rangeFromMs),
               rangeToMs ? fmtTime(rangeToMs) : $t('当前'), timeZone]) }}
          </div>
          <h4 class="af-sec-t" style="margin-top:16px">{{ $t('证据') }}</h4>
          <div v-if="!current.evidence.length" class="muted">
            {{ $t('暂无证据引用') }}</div>
          <ul v-else class="tight">
            <li v-for="e in current.evidence" :key="e.id">
              <b>{{ e.title || e.id }}</b>
              <span v-if="e.detail"> — {{ e.detail }}</span></li>
          </ul>
          <div v-if="diagError" class="af-err" role="alert" style="margin-top:12px">
            {{ $t('诊断失败：{0}', [diagError]) }}</div>
          <div v-if="diagnosis"
            style="margin-top:14px;border-top:1px solid var(--border-soft);padding-top:12px">
            <h4 class="af-sec-t">{{ $t('诊断结果') }}
              <span v-if="diagnosis.severity" class="af-sev"
                :class="diagnosis.severity">{{ diagnosis.severity }}</span>
              <span v-if="diagnosis.isFallback" class="af-sev warning">
                {{ $t('规则兜底') }}</span>
              <span v-else-if="diagnosis.generatedBy" class="af-sev ok">
                {{ diagnosis.generatedBy }}{{ diagnosis.modelId
                  ? ` · ${diagnosis.modelId}` : '' }}</span></h4>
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
            <div v-if="diagnosis.coverage?.length" class="muted" style="margin-top:10px">
              {{ $t('采集覆盖') }}:
              <span v-for="c in diagnosis.coverage" :key="c.source">
                {{ c.source }} {{ c.returned }}/{{ c.total }}{{ c.truncated
                  ? `（${$t('已截断')}）` : '' }}{{ c.error
                  ? `（${$t('出错')}: ${c.error}）` : '' }}；</span>
            </div>
            <h4 class="af-sec-t" style="margin-top:14px">
              {{ $t('证据') }}（{{ diagnosis.evidence.length }}）</h4>
            <div v-if="!diagnosis.evidence.length" class="muted">
              {{ $t('暂无证据引用') }}</div>
            <template v-for="part in evidencePartitions" :key="part.key">
            <b v-if="part.items.length" style="display:block;margin-top:10px">
              {{ $t(part.label) }}（{{ part.items.length }}）</b>
            <div v-if="part.items.length" style="display:flex;flex-direction:column;gap:6px">
              <div v-for="e in part.items" :key="e.id" class="af-item"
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
                <span class="d muted">
                  <template v-if="e.eventAtMs">{{ $t('事件') }} {{ fmtTime(e.eventAtMs) }} · </template>
                  <template v-if="e.sampledAtMs">{{ $t('采样') }} {{ fmtTime(e.sampledAtMs) }} · </template>
                  {{ $t('采集') }} {{ fmtTime(e.collectedAtMs) }}<template v-if="e.redactionLevel"> · {{ e.redactionLevel }}</template>
                </span>
              </div>
            </div>
            </template>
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
import { computed, onMounted, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { fusionIncidentList, fusionDiagnose, fusionRunCreate, fusionPlanExecute,
  buildContext, errText, fmtTime, requestSourceLocate } from '../../api/ai-fusion.js'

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
// A03 可见范围：默认近 24 小时至当前，时区为本机时区
const timeZone = Intl.DateTimeFormat().resolvedOptions().timeZone || 'local'
const allowModel = ref(true)
const toLocalInput = (ms) => {
  const d = new Date(ms - new Date(ms).getTimezoneOffset() * 60000)
  return d.toISOString().slice(0, 16)
}
const rangeFrom = ref(toLocalInput(Date.now() - 24 * 3600 * 1000))
const rangeTo = ref('')
const rangeFromMs = computed(() => rangeFrom.value
  ? new Date(rangeFrom.value).getTime() : 0)
const rangeToMs = computed(() => rangeTo.value
  ? new Date(rangeTo.value).getTime() : 0)
function presetRange(hours) {
  rangeFrom.value = toLocalInput(Date.now() - hours * 3600 * 1000)
  rangeTo.value = ''
}
// A01 证据分区：历史事件 / 当前快照 / 时间未知
const evidencePartitions = computed(() => {
  const list = diagnosis.value?.evidence || []
  return [
    { key: 'historical', label: '历史事件（计入历史结论）',
      items: list.filter(e => e.timeKind === 'historical') },
    { key: 'current_snapshot', label: '当前快照（不计入历史结论）',
      items: list.filter(e => e.timeKind === 'current_snapshot') },
    { key: 'unknown', label: '时间未知',
      items: list.filter(e => !['historical', 'current_snapshot']
        .includes(e.timeKind)) },
  ]
})
// A04 请求代号：切换事故/刷新后旧结果丢弃，不落新对象
let requestGen = 0
async function load() {
  const gen = ++requestGen
  loading.value = true; error.value = ''
  try {
    const res = await fusionIncidentList()
    if (gen !== requestGen) return
    items.value = res.items; notes.value = res.availabilityNotes
    if (!items.value.some(i => i.id === current.value?.id)) {
      // 刷新后原事故消失：切到首项并清掉旧诊断/计划勾选
      current.value = items.value[0] || null
      diagnosis.value = null; planResult.value = null
      confirmedSteps.value = []
    }
  } catch (e) {
    if (gen === requestGen) { error.value = errText(e); items.value = [] }
  } finally { if (gen === requestGen) loading.value = false }
}
onMounted(load)
function select(it) { requestGen++; diagnosing.value = false; executing.value = false; current.value = it; diagnosis.value = null; diagError.value = ''; planResult.value = null; planError.value = ''; confirmedSteps.value = [] }
function assetOf(id) {
  return props.assets.find(a => String(a.id) === String(id)) || null
}
function contextOf(it) {
  // A03：实际发送的范围与页面预览一致（资产+起止+模型同意）
  return buildContext({ scene: it.scene || 'incident',
    asset: assetOf(it.assetId),
    assetIds: it.assetId ? [it.assetId] : [],
    incidentId: it.id, evidenceRefs: it.evidenceRefs,
    timeRange: { fromMs: rangeFromMs.value, toMs: rangeToMs.value },
    allowModel: allowModel.value })
}
async function diagnose() {
  const gen = ++requestGen
  const incidentId = current.value.id
  diagnosing.value = true; diagError.value = ''; diagnosis.value = null
  confirmedSteps.value = []; planResult.value = null; planError.value = ''
  try {
    const res = await fusionDiagnose(
      { incidentId, context: contextOf(current.value) })
    if (gen !== requestGen || current.value?.id !== incidentId) return
    diagnosis.value = res
  } catch (e) {
    if (gen === requestGen) diagError.value = errText(e)
  } finally { if (gen === requestGen) diagnosing.value = false }
}
async function executePlan() {
  const gen = requestGen
  const incidentId = current.value?.id
  executing.value = true; planError.value = ''
  try {
    const res = await fusionPlanExecute(diagnosis.value.runId,
      diagnosis.value.proposal, confirmedSteps.value)
    if (gen !== requestGen || current.value?.id !== incidentId) return
    planResult.value = res
    props.toast($t('计划已执行，结果见下方'))
  } catch (e) {
    if (gen === requestGen) planError.value = errText(e)
  } finally { if (gen === requestGen) executing.value = false }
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
/** A04 类型化源引用跳转：审计/任务带行 ID 到目标页定位高亮，
 * 资产/健康证据开连接页；源记录已清理时目标页如实说明过期。 */
function canJump(e) {
  return !!assetOf(e.sourceRef?.assetId || e.assetId)
    || ['audit', 'task'].includes(e.sourceRef?.source || e.source)
}
function jumpEvidence(e) {
  const ref = e.sourceRef?.id ? e.sourceRef
    : { source: e.source, id: e.jumpRef, assetId: e.assetId,
        atMs: e.eventAtMs || 0 }
  if (ref.source === 'audit' || ref.source === 'task') {
    requestSourceLocate(ref)
    props.action(ref.source === 'audit' ? 'hub:audit' : 'hub:tasks')
    return
  }
  const asset = assetOf(ref.assetId || e.assetId)
  if (asset && props.jump) props.jump({ kind: 'open-conn' }, asset, 'incident')
  else props.toast($t('源记录已不存在或资产已删除，无法定位'))
}
</script>
