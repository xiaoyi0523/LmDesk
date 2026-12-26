<template>
  <div class="fns">
    <button v-for="a in actions" :key="a.key" class="lm-btn ghost"
            :disabled="busy && a.key === 'retry'" @click="go(a)">
      <v-icon size="14">{{ ICONS[a.key] }}</v-icon>{{ $t(a.label) }}</button>
    <button class="lm-btn ghost" :title="$t('修复草稿')" @click="fixDraft">
      <v-icon size="14">mdi-auto-fix</v-icon>{{ $t('修复草稿') }}</button>
    <span v-if="basis" class="fns-basis">{{ $t(basis) }}</span>
    <TraceLinks :trace="runTrace" />
  </div>
</template>
<script setup>
// 自动化失败四按钮（场景链阶段 1）：首页失败卡、运行中心失败行、
// 执行历史共用同一组意图——重试失败目标（confirm-execute，统一
// 确认后只重试失败目标）、看日志 open-run、问 AI 带失败上下文、
// 改任务。确认弹窗走壳层 confirmBox 通道（lmdesk:confirm 事件）。
import { computed, ref } from 'vue'
import { failureActions } from '../../scene-actions.js'
import { loadSceneUsage, recordSceneUsage, orderByUsage, usageBasisText }
  from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import TraceLinks from '../shared/TraceLinks.vue'
import { traceFromRun, mergeTrace } from '../../api/trace-chain.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'
import { retryPlan } from './schedule-insights.js'

const props = defineProps({
  run: { type: Object, required: true },
  recentRuns: { type: Array, default: () => [] },
})
const emit = defineEmits(['retry', 'open-run', 'edit-task'])
const ICONS = { retry: 'mdi-restart', log: 'mdi-text-box-outline',
  'ask-ai': 'mdi-creation-outline', edit: 'mdi-pencil-outline' }
const usage = ref(loadSceneUsage())
// 运行复盘可追溯：点回原始 run/任务 revision/资产，并保留上游告警引用
const runTrace = computed(() =>
  mergeTrace(props.run?.trace, traceFromRun(props.run)))
const rawActions = computed(() => failureActions(props.run, props.recentRuns))
// 阶段 3 动态学习：按钮按使用习惯排序，依据可展示
const actions = computed(() => orderByUsage(
  rawActions.value.map(a => ({ ...a, usageKey: 'failure:' + a.key })),
  usage.value, a => a.usageKey))
const basis = computed(() => usageBasisText(actions.value, usage.value, a => a.usageKey))
const busy = ref(false)

// 修复草稿：只读诊断 + 草稿清单；应用打开任务编辑，保存走现有差异预览确认
function fixDraft() {
  const run = props.run
  const log = [run.error, run.summary,
    ...(run.steps || []).map(st => st.error).filter(Boolean)]
    .filter(Boolean).join('\n')
  runAiAction('task.fix', { text: log, objectName: run.task_name || '',
    selection: log,
    evidence: [{ label: $t('状态'), value: run.status },
      ...(run.error ? [{ label: $t('报错'), value: run.error }] : [])],
    applyLabel: $t('打开任务草稿'),
    onApply: () => { const a = rawActions.value.find(x => x.key === 'edit')
      emit('edit-task', a?.intent); if (a) dispatchSceneIntent(a.intent) } })
}
function go(action) {
  recordSceneUsage('failure:' + action.key)
  usage.value = loadSceneUsage()
  const intent = action.intent
  if (action.key === 'retry') {
    // confirm-execute：统一确认展示影响面，确认后才派发重试意图
    const targets = intent.payload.failedTargets || []
    const plan = retryPlan(props.run)
    const doneText = plan.done.length
      ? $t('已完成（不重跑）：{0}。', [plan.done.map(s => s.name).join('、')]) : ''
    const repeatText = plan.repeat.length
      ? $t('将重新执行：{0}。', [plan.repeat.map(s =>
          s.name + (s.mayDuplicate ? $t('（可能重复生效）') : '')).join('、')]) : ''
    const unknownText = plan.hasUnknown
      ? $t('含结果未知的步骤，重试前请先核对是否已生效。') : ''
    dispatchEvent(new CustomEvent('lmdesk:confirm', { detail: {
      title: $t('重试失败目标'),
      msg: (targets.length
        ? $t('只重试失败目标：{0}。', [targets.join('、')])
        : $t('只重试这次运行的失败目标（后端按运行记录识别）。'))
        + doneText + repeatText + unknownText
        + (plan.derived ? $t('后端未上报步骤明细，无法列出已完成步骤。') : ''),
      // 只 emit：历史页直调重试命令，首页/运行中心派发 retry-run
      // 意图由 ScheduleView 消费，避免同一重试执行两次
      ok: () => { busy.value = true; emit('retry', intent); busy.value = false },
    } }))
    return
  }
  if (action.key === 'log') emit('open-run', intent)
  if (action.key === 'edit') emit('edit-task', intent)
  dispatchSceneIntent(intent)
}
</script>
<style scoped>
.fns{display:inline-flex;align-items:center;gap:2px;flex-wrap:wrap}
.fns .lm-btn.ghost{padding:4px 8px;gap:3px}
.fns-basis{font-size:11px;color:var(--muted)}
</style>
