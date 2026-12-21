<template>
  <div class="rd">
    <div class="mon-card">
      <div class="mon-card-h"><v-icon size="15">mdi-creation-outline</v-icon>{{ $t('AI SQL 诊断') }}
        <span class="sp"></span>
        <span class="mon-sub">{{ $t('事实与推断分开；生成的 SQL 只填入不自动执行') }}</span>
      </div>
      <textarea v-model="sql" class="rd-textarea" rows="3" style="width:100%"
                :placeholder="$t('粘贴要解释/优化的 SQL')"></textarea>
      <div class="rd-grid" style="margin-top:8px">
        <textarea v-model="schema" class="rd-textarea" rows="3" :placeholder="$t('表结构（选定后才发送）')"></textarea>
        <textarea v-model="plan" class="rd-textarea" rows="3" :placeholder="$t('执行计划 EXPLAIN 输出')"></textarea>
      </div>
      <div class="rd-row" style="margin-top:8px">
        <button class="rd-btn primary" :disabled="!sql.trim()" @click="analyzeSql">{{ $t('组装诊断材料') }}</button>
        <span v-if="insight" class="mon-sub">{{ $t('数据范围') }}：{{ insight.data_scope.join('；') }}</span>
      </div>
      <template v-if="insight">
        <div class="rd-grid" style="margin-top:8px">
          <div>
            <div class="mon-sub" style="font-weight:650;color:var(--text)">{{ $t('已观测事实') }}</div>
            <div v-for="(f, i) in insight.facts" :key="i" class="mon-kv"><span class="k">{{ f }}</span></div>
            <div v-if="!insight.facts.length" class="mon-sub">{{ $t('未提供结构/计划/样本材料') }}</div>
          </div>
          <div>
            <div class="mon-sub" style="font-weight:650;color:var(--text)">{{ $t('待验证推断') }}</div>
            <div v-for="(f, i) in insight.inferences" :key="i" class="mon-kv"><span class="k">{{ f }}</span></div>
            <div v-if="!insight.inferences.length" class="mon-sub">{{ $t('暂无启发式推断') }}</div>
          </div>
        </div>
        <div class="rd-row" style="margin-top:8px">
          <button class="rd-btn" @click="$emit('send-to-model', insight)">{{ $t('确认范围后发送给模型') }}</button>
          <button class="rd-btn" @click="showPrompt = !showPrompt">{{ showPrompt ? $t('收起提示词') : $t('查看提示词（已脱敏）') }}</button>
        </div>
        <pre v-if="showPrompt" class="rd-pre" style="margin-top:8px">{{ insight.system_prompt }}

{{ insight.user_prompt }}</pre>
      </template>
    </div>

    <div class="mon-card">
      <div class="mon-card-h"><v-icon size="15">mdi-timeline-clock-outline</v-icon>{{ $t('故障时间关联') }}</div>
      <div v-if="!correlations.length" class="mon-empty">{{ $t('暂无带时间的证据（主机/数据库/容器/日志）') }}</div>
      <div v-for="(c, i) in correlations" :key="i" style="margin-bottom:8px">
        <div class="mon-kv">
          <span class="k">{{ fmtTime(c.window_from_ms) }} ~ {{ fmtTime(c.window_to_ms) }} · {{ c.kinds.join('/') }}</span>
          <span class="v">
            <button v-for="id in c.evidence_ids" :key="id" class="rd-btn" @click="$emit('open-evidence', id)">{{ id }}</button>
          </span>
        </div>
        <div class="mon-sub">{{ c.judgment }}</div>
        <div v-if="c.missing.length" class="mon-sub">{{ $t('还缺') }}：{{ c.missing.join('；') }}</div>
      </div>
    </div>

    <div class="mon-card">
      <div class="mon-card-h"><v-icon size="15">mdi-shield-check-outline</v-icon>{{ $t('执行计划审批') }}
        <span class="sp"></span>
        <span v-if="planResult" class="mon-chip" :class="planResult.approval_valid ? 'ok' : 'warn'">
          {{ planResult.approval_valid ? $t('审批有效') : $t('审批未生效/已失效') }}
        </span>
      </div>
      <div v-if="!steps.length" class="mon-empty">{{ $t('暂无待审批步骤') }}</div>
      <table v-else class="mon-table">
        <thead><tr><th>{{ $t('目标') }}</th><th>{{ $t('动作') }}</th><th>{{ $t('影响范围') }}</th>
          <th>{{ $t('可恢复性') }}</th><th>{{ $t('审批') }}</th></tr></thead>
        <tbody>
          <tr v-for="s in steps" :key="s.id">
            <td class="mon-mono">{{ s.target }}</td><td>{{ s.action }}</td>
            <td>{{ s.impact_scope }}</td><td>{{ s.recoverable }}</td>
            <td>
              <select v-model="s.approval" class="rd-select" @change="refreshPlan">
                <option value="pending">{{ $t('待审批') }}</option>
                <option value="approved">{{ $t('已批准') }}</option>
                <option value="rejected">{{ $t('已拒绝') }}</option>
              </select>
            </td>
          </tr>
        </tbody>
      </table>
      <div class="rd-row" style="margin-top:8px">
        <button class="rd-btn" :disabled="!steps.length" @click="approveAll">{{ $t('批准当前计划（绑定目标指纹）') }}</button>
        <span class="mon-sub">{{ $t('更换目标/动作/范围后原审批自动失效') }}</span>
      </div>
      <div v-if="planResult?.remaining?.length" class="mon-sub" style="margin-top:6px">
        {{ $t('取消后剩余任务') }}：{{ planResult.remaining.map((s) => `${s.target} ${s.action}`).join('；') }}
      </div>
    </div>

    <div class="rd-grid">
      <div class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-book-open-outline</v-icon>{{ $t('文档与本地知识库') }}</div>
        <div v-for="m in materials" :key="m.id" class="mon-kv">
          <span class="k"><input v-model="m.selected" type="checkbox"> {{ m.title }}
            <span class="mon-sub">（{{ m.source }}）</span></span>
          <span class="v"><button class="rd-btn danger" @click="removeMaterial(m.id)">{{ $t('移除材料') }}</button></span>
        </div>
        <div v-if="!materials.length" class="mon-empty">{{ $t('暂无材料；从结构/故障记录/巡检报告选定后生成') }}</div>
        <div class="rd-row" style="margin-top:8px">
          <input v-model="docTitle" class="rd-input" :placeholder="$t('文档标题')" style="flex:1">
          <button class="rd-btn primary" :disabled="!materials.some((m) => m.selected)" @click="generateDoc">{{ $t('生成文档') }}</button>
        </div>
        <pre v-if="doc" class="rd-pre rd-scroll" style="margin-top:8px">{{ doc }}</pre>
      </div>

      <div class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-heart-pulse</v-icon>{{ $t('项目健康摘要') }}
          <span class="sp"></span>
          <span v-if="health" class="mon-chip" :class="health.summary.model_fallback ? 'warn' : 'ok'">
            {{ health.summary.model_fallback ? $t('模型不可用：原始巡检兜底') : $t('模型摘要') }}
          </span>
        </div>
        <button class="rd-btn primary" @click="summarize">{{ $t('生成摘要') }}</button>
        <template v-if="health">
          <pre class="rd-pre" style="margin-top:8px">{{ health.summary.summary }}</pre>
          <div class="mon-sub" style="margin-top:6px">{{ $t('发送外部模型前的数据范围') }}：{{ health.summary.data_scope.join('；') }}</div>
          <button class="rd-btn" style="margin-top:6px" @click="showPreview = !showPreview">
            {{ showPreview ? $t('收起脱敏预览') : $t('查看脱敏预览') }}
          </button>
          <pre v-if="showPreview" class="rd-pre" style="margin-top:8px">{{ health.summary.redacted_preview }}</pre>
          <div class="mon-sub" style="margin-top:6px">{{ $t('原始巡检结果保留') }} {{ health.summary.raw_check_lines.length }} {{ $t('行') }}</div>
        </template>
      </div>
    </div>
  </div>
</template>

<script setup>
// AI01-05：SQL 诊断材料组装、时间关联、审批指纹、选定材料生成文档、
// 健康摘要兜底。模型调用经上层既有 AI 通道，本组件不自动执行任何动作。
import { ref, onMounted } from 'vue'
import { aiSqlInsight, aiHealth, aiPlan, aiDoc, correlateTimeline } from '../../api/roadmap-d.js'
import { t as $t } from '../../locales/index.js'
import '../monitor/monitor.css'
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
defineEmits(['send-to-model', 'open-evidence'])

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
async function summarize() {
  health.value = await aiHealth(props.healthInput, props.evidence, props.modelText || null)
  correlations.value = health.value.correlations
}
onMounted(() => {
  correlations.value = correlateTimeline(props.evidence, 300000)
  if (steps.value.length) refreshPlan()
})
</script>
