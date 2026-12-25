<template>
  <div class="rh-panel">
    <div class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-creation-outline</v-icon>{{ $t('AI SQL 诊断') }}
        <span class="sp"></span>
        <span class="rh-sub">{{ $t('事实与推断分开；生成的 SQL 只填入不自动执行') }}</span>
        <span class="rh-sub">{{ $t('已接入慢查询 {0} 条 · 已有索引 {1} 条', [slowSamples.length, existingIndexes.length]) }}</span>
      </div>
      <textarea v-model="sql" class="lm-input" rows="3" style="width:100%"
                :placeholder="$t('粘贴要解释/优化的 SQL')"></textarea>
      <div class="rh-grid" style="margin-top:8px">
        <textarea v-model="schema" class="lm-input" rows="3" :placeholder="$t('表结构（选定后才发送）')"></textarea>
        <textarea v-model="plan" class="lm-input" rows="3" :placeholder="$t('执行计划 EXPLAIN 输出')"></textarea>
      </div>
      <div class="rh-row" style="margin-top:8px">
        <button class="lm-btn primary" :disabled="!sql.trim()" @click="analyzeSql">{{ $t('组装诊断材料') }}</button>
        <span v-if="insight" class="rh-sub">{{ $t('数据范围') }}：{{ insight.data_scope.join('；') }}</span>
      </div>
      <template v-if="insight">
        <div class="rh-grid" style="margin-top:8px">
          <div>
            <div class="rh-sub" style="font-weight:600;color:var(--text)">{{ $t('已观测事实') }}</div>
            <div v-for="(f, i) in insight.facts" :key="i" class="rh-kv"><span class="k">{{ f }}</span></div>
            <div v-if="!insight.facts.length" class="rh-sub">{{ $t('未提供结构/计划/样本材料') }}</div>
          </div>
          <div>
            <div class="rh-sub" style="font-weight:600;color:var(--text)">{{ $t('待验证推断') }}</div>
            <div v-for="(f, i) in insight.inferences" :key="i" class="rh-kv"><span class="k">{{ f }}</span></div>
            <div v-if="!insight.inferences.length" class="rh-sub">{{ $t('暂无启发式推断') }}</div>
          </div>
        </div>
        <div class="rh-row" style="margin-top:8px">
          <button class="lm-btn primary" :disabled="modelBusy" @click="sendToModel">
            {{ modelBusy ? $t('模型生成中…') : $t('确认范围后发送给模型') }}</button>
          <button class="lm-btn" @click="showPrompt = !showPrompt">{{ showPrompt ? $t('收起提示词') : $t('查看提示词（已脱敏）') }}</button>
        </div>
        <pre v-if="showPrompt" class="rh-pre" style="margin-top:8px">{{ insight.system_prompt }}

{{ insight.user_prompt }}</pre>
        <div v-if="modelError" class="rh-note" style="margin-top:8px">{{ modelError }}</div>
        <pre v-if="modelResult" class="rh-pre rh-scroll" style="margin-top:8px">{{ modelResult }}</pre>
        <div v-if="modelResult" class="rh-row" style="margin-top:8px">
          <button class="lm-btn" @click="downloadText('ai-insight.md', modelResult)">{{ $t('导出结果') }}</button>
        </div>
      </template>
    </div>

    <div class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-timeline-clock-outline</v-icon>{{ $t('故障时间关联') }}</div>
      <div v-if="!correlations.length" class="rh-empty">{{ $t('暂无带时间的证据（主机/数据库/容器/日志）') }}</div>
      <div v-for="(c, i) in correlations" :key="i" style="margin-bottom:8px">
        <div class="rh-kv">
          <span class="k">{{ fmtTime(c.window_from_ms) }} ~ {{ fmtTime(c.window_to_ms) }} · {{ c.kinds.join('/') }}</span>
          <span class="v">
            <button v-for="id in c.evidence_ids" :key="id" class="lm-btn" @click="$emit('open-evidence', id)">{{ id }}</button>
          </span>
        </div>
        <div class="rh-sub">{{ c.judgment }}</div>
        <div v-if="c.missing.length" class="rh-sub">{{ $t('还缺') }}：{{ c.missing.join('；') }}</div>
      </div>
    </div>

    <div class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-shield-check-outline</v-icon>{{ $t('执行计划审批') }}
        <span class="sp"></span>
        <span v-if="planResult" class="rh-tag" :class="planResult.approval_valid ? 'ok' : 'warn'">
          {{ planResult.approval_valid ? $t('审批有效') : $t('审批未生效/已失效') }}
        </span>
      </div>
      <div v-if="!steps.length" class="rh-empty">{{ $t('暂无待审批步骤') }}</div>
      <div v-else class="lm-grid-wrap">
        <table class="lm-grid">
          <thead><tr><th>{{ $t('目标') }}</th><th>{{ $t('动作') }}</th><th>{{ $t('影响范围') }}</th>
            <th>{{ $t('可恢复性') }}</th><th>{{ $t('审批') }}</th></tr></thead>
          <tbody>
            <tr v-for="s in steps" :key="s.id">
              <td class="rh-mono">{{ s.target }}</td><td>{{ s.action }}</td>
              <td>{{ s.impact_scope }}</td><td>{{ s.recoverable }}</td>
              <td>
                <select v-model="s.approval" class="lm-input" @change="refreshPlan">
                  <option value="pending">{{ $t('待审批') }}</option>
                  <option value="approved">{{ $t('已批准') }}</option>
                  <option value="rejected">{{ $t('已拒绝') }}</option>
                </select>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div class="rh-row" style="margin-top:8px">
        <button class="lm-btn" :disabled="!steps.length" @click="approveAll">{{ $t('批准当前计划（绑定目标指纹）') }}</button>
        <span class="rh-sub">{{ $t('更换目标/动作/范围后原审批自动失效') }}</span>
      </div>
      <div v-if="planResult?.remaining?.length" class="rh-sub" style="margin-top:6px">
        {{ $t('取消后剩余任务') }}：{{ planResult.remaining.map((s) => `${s.target} ${s.action}`).join('；') }}
      </div>
    </div>

    <div class="rh-grid">
      <div class="rh-sec">
        <div class="rh-sec-h"><v-icon size="15">mdi-book-open-outline</v-icon>{{ $t('文档与本地知识库') }}</div>
        <div v-for="m in materials" :key="m.id" class="rh-kv">
          <span class="k"><input v-model="m.selected" type="checkbox"> {{ $t(m.title || '') }}
            <span class="rh-sub">（{{ $t(m.source || '') }}）</span></span>
          <span class="v"><button class="lm-btn danger" @click="removeMaterial(m.id)">{{ $t('移除材料') }}</button></span>
        </div>
        <div v-if="!materials.length" class="rh-empty">{{ $t('暂无材料；从结构/故障记录/巡检报告选定后生成') }}</div>
        <div class="rh-toolbar" style="margin-top:8px">
          <input v-model="docTitle" class="lm-input wide" :placeholder="$t('文档标题')">
          <button class="lm-btn primary" :disabled="!materials.some((m) => m.selected)" @click="generateDoc">{{ $t('生成文档') }}</button>
        </div>
        <pre v-if="doc" class="rh-pre rh-scroll" style="margin-top:8px">{{ doc }}</pre>
        <button v-if="doc" class="lm-btn" style="margin-top:6px"
          @click="downloadText('ai-doc.md', doc)">{{ $t('导出文档') }}</button>
      </div>

      <div class="rh-sec">
        <div class="rh-sec-h"><v-icon size="15">mdi-heart-pulse</v-icon>{{ $t('项目健康摘要') }}
          <span class="sp"></span>
          <span v-if="health" class="rh-tag" :class="health.summary.model_fallback ? 'warn' : 'ok'">
            {{ health.summary.model_fallback ? $t('模型不可用：原始巡检兜底') : $t('模型摘要') }}
          </span>
        </div>
        <button class="lm-btn primary" :disabled="healthBusy" @click="summarize">{{ healthBusy ? $t('模型生成中…') : $t('生成摘要') }}</button>
        <template v-if="health">
          <pre class="rh-pre" style="margin-top:8px">{{ health.summary.summary }}</pre>
          <div class="rh-sub" style="margin-top:6px">{{ $t('发送外部模型前的数据范围') }}：{{ health.summary.data_scope.join('；') }}</div>
          <button class="lm-btn" style="margin-top:6px" @click="showPreview = !showPreview">
            {{ showPreview ? $t('收起脱敏预览') : $t('查看脱敏预览') }}
          </button>
          <pre v-if="showPreview" class="rh-pre" style="margin-top:8px">{{ health.summary.redacted_preview }}</pre>
          <div class="rh-sub" style="margin-top:6px">{{ $t('原始巡检结果保留') }} {{ health.summary.raw_check_lines.length }} {{ $t('行') }}</div>
        </template>
      </div>
    </div>
  </div>
</template>

<script setup>
// AI01-05：SQL 诊断材料组装、时间关联、审批指纹、选定材料生成文档、
// 健康摘要兜底。模型调用经上层既有 AI 通道，本组件不自动执行任何动作。
import { ref, onMounted, watch } from 'vue'
import { aiSqlInsight, aiHealth, aiPlan, aiDoc, correlateTimeline, redactText } from '../../api/roadmap-d.js'
import { aiModelsList, aiDefaultModelId, createChatStream } from '../../api/ai.js'
import { t as $t } from '../../locales/index.js'
import './roadmap-d.css'

const props = defineProps({
  slowSamples: { type: Array, default: () => [] },
  existingIndexes: { type: Array, default: () => [] },
  // 证据 [{id,kind,ts_ms,title,detail,source_ref}]
  evidence: { type: Array, default: () => [] },
  // 审批步骤 [{id,target,action,impact_scope,recoverable,approval}]
  initialSteps: { type: Array, default: () => [] },
  completedIds: { type: Array, default: () => [] },
  // 知识库材料 [{id,kind,title,content,source,selected}]
  initialMaterials: { type: Array, default: () => [] },
  // 健康摘要输入 {project_name,check_lines,problem_count,unknown_count,trend_lines,todo_items}
  healthInput: { type: Object, default: () => ({ project_name: '', check_lines: [], problem_count: 0, unknown_count: 0, trend_lines: [], todo_items: [] }) },
  // 模型摘要文本（上层调模型后传入；为空走本地兜底）
  modelText: { type: String, default: '' },
})
const emit = defineEmits(['send-to-model', 'open-evidence', 'health-model-text'])

const sql = ref('')
const schema = ref('')
const plan = ref('')
const insight = ref(null)
const showPrompt = ref(false)
const correlations = ref([])
const steps = ref(props.initialSteps.map((s) => ({ approval: 'pending', ...s })))
const approvedFingerprint = ref('')
const planResult = ref(null)
const materials = ref(props.initialMaterials.map((m) => ({ selected: false, ...m })))
const docTitle = ref($t('数据库文档'))
const doc = ref('')
const health = ref(null)
const showPreview = ref(false)
const modelBusy = ref(false)
const modelResult = ref('')
const modelError = ref('')

function fmtTime(ms) { return ms ? new Date(ms).toLocaleString() : '' }

async function analyzeSql() {
  insight.value = await aiSqlInsight({
    sql: sql.value, schema: schema.value, plan: plan.value,
    slow_samples: props.slowSamples, existing_indexes: props.existingIndexes,
  })
}
async function refreshPlan() {
  planResult.value = await aiPlan(steps.value, approvedFingerprint.value || null, props.completedIds)
}
async function approveAll() {
  steps.value.forEach((s) => { s.approval = 'approved' })
  const r = await aiPlan(steps.value, null, props.completedIds)
  approvedFingerprint.value = r.plan.fingerprint
  await refreshPlan()
}
function removeMaterial(id) {
  materials.value = materials.value.filter((m) => m.id !== id)
  doc.value = ''
}
async function generateDoc() {
  const r = await aiDoc({ materials: materials.value }, docTitle.value)
  doc.value = r.markdown
}
function downloadText(name, text) {
  const blob = new Blob([text], { type: 'text/markdown' })
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob); a.download = name; a.click()
  URL.revokeObjectURL(a.href)
}
async function sendToModel() {
  emit('send-to-model', insight.value)
  modelBusy.value = true; modelError.value = ''; modelResult.value = ''
  try {
    const models = await aiModelsList().catch(() => [])
    const defaultId = await aiDefaultModelId().catch(() => '')
    const model = models.find((m) => m.id === defaultId) || models[0]
    if (!model) throw new Error($t('尚未配置 AI 模型，请先在设置中配置模型'))
    const handle = createChatStream({
      modelId: model.id, scene: 'general',
      messages: [
        { role: 'system', content: insight.value.system_prompt },
        { role: 'user', content: insight.value.user_prompt },
      ],
      onDelta: (chunk, full) => { modelResult.value = full },
    })
    const r = await handle.promise
    modelResult.value = r.text || modelResult.value
    if (r.mock) modelError.value = $t('浏览器预览为模拟回复，未真正调用模型')
  } catch (e) {
    modelError.value = String(e?.message || e)
  } finally { modelBusy.value = false }
}
const healthBusy = ref(false)
async function summarize() {
  if (!props.healthInput?.check_lines?.length && !props.evidence.length) {
    health.value = await aiHealth(props.healthInput, props.evidence, null)
    health.value.summary.summary = $t('暂无巡检/证据数据，未生成健康结论；先运行巡检或诊断采集')
    correlations.value = []
    return
  }
  // modelText 由枢纽缓存上次模型摘要；为空时本次点击才真调模型
  // （脱敏后发送），失败如实走原始巡检兜底并标注 model_fallback。
  let modelText = props.modelText || ''
  if (!modelText && !healthBusy.value) {
    healthBusy.value = true
    try {
      const models = await aiModelsList().catch(() => [])
      const defaultId = await aiDefaultModelId().catch(() => '')
      const model = models.find((m) => m.id === defaultId) || models[0]
      if (model) {
        const lines = redactText((props.healthInput.check_lines || []).join('\n'))
        const ev = redactText(props.evidence.map((e) => `${e.title} ${e.detail || ''}`).join('\n'))
        const handle = createChatStream({
          modelId: model.id, scene: 'general',
          messages: [
            { role: 'system', content: $t('你是项目健康摘要助手。只依据给定巡检结论与证据，区分问题与未知，不编造指标。') },
            { role: 'user', content: $t('项目 {0} 巡检结论：\n{1}\n异常证据：\n{2}\n请生成简洁健康摘要与待处理清单。',
              [props.healthInput.project_name || 'default', lines, ev]) },
          ],
        })
        const r = await handle.promise
        if (!r.mock && r.text?.trim()) {
          modelText = r.text.trim()
          emit('health-model-text', modelText)
        }
      }
    } catch { /* 模型不可用：下面走兜底，标签会明示 */ }
    finally { healthBusy.value = false }
  }
  health.value = await aiHealth(props.healthInput, props.evidence, modelText || null)
  correlations.value = health.value.correlations
}
// 枢纽异步采集完成后同步步骤/材料/证据（保留用户已改的审批与勾选）
watch(() => props.initialSteps, (next) => {
  const prev = new Map(steps.value.map((s) => [s.id, s.approval]))
  steps.value = (next || []).map((s) => ({ ...s,
    approval: prev.get(s.id) || s.approval || 'pending' }))
  if (steps.value.length) refreshPlan()
})
watch(() => props.initialMaterials, (next) => {
  const prev = new Map(materials.value.map((m) => [m.id, m.selected]))
  materials.value = (next || []).map((m) => ({ ...m,
    selected: prev.get(m.id) ?? m.selected ?? false }))
})
watch(() => props.evidence, (next) => {
  correlations.value = correlateTimeline(next || [], 300000)
})
onMounted(() => {
  correlations.value = correlateTimeline(props.evidence, 300000)
  if (steps.value.length) refreshPlan()
})
</script>
