<template>
  <div class="ans">
    <button v-for="a in actions" :key="a.key" class="lm-btn"
            :disabled="!a.intent" :title="$t(a.title || '')" @click="go(a)">
      <v-icon size="14">{{ a.icon }}</v-icon>{{ $t(a.label || '') }}</button>
    <button class="lm-btn" :title="$t('告警诊断')" @click="aiAlert">
      <v-icon size="14">mdi-creation-outline</v-icon>{{ $t('告警诊断') }}</button>
    <span v-if="basis" class="ans-basis">{{ $t(basis) }}</span>
    <template v-if="manage">
      <button v-if="incident.state === 'firing'" class="lm-btn ghost"
              @click="ackIncident(incident.id)">{{ $t('确认') }}</button>
      <button v-if="incident.state !== 'silenced'" class="lm-btn ghost"
              @click="silenceIncident(incident.id)">{{ $t('静默 1 小时') }}</button>
    </template>
  </div>
</template>
<script setup>
// 告警下一步按钮组（场景链阶段 1+3）：监控页告警横幅、AlertPanel
// 告警中心、首页告警卡共用同一组意图——终端预填排查命令、看进程
// 高亮 pid、建自动化巡检草稿、问 AI 带指标快照。按钮按使用习惯
// 排序并展示学习依据（阶段 3 动态学习）。
import { computed, ref } from 'vue'
import { alertTerminalIntent, alertMonitorIntent,
  alertAutomationDraftIntent, alertAskAiIntent,
  ackIncident, silenceIncident } from '../../api/alert-engine.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { loadSceneUsage, recordSceneUsage, orderByUsage, usageBasisText }
  from '../../scene-actions2.js'
import { BUILTIN_LOCAL_TERMINAL_ID } from '../../builtin-assets.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

const props = defineProps({
  incident: { type: Object, required: true },
  manage: { type: Boolean, default: false },
})
const terminalIntent = computed(() =>
  alertTerminalIntent(props.incident, BUILTIN_LOCAL_TERMINAL_ID))
const usage = ref(loadSceneUsage())
const rawActions = computed(() => [
  { key: 'terminal', usageKey: 'alert:terminal', label: '打开终端排查',
    icon: 'mdi-console', intent: terminalIntent.value,
    title: terminalIntent.value
      ? $t('打开终端并预填排查命令（不自动执行）')
      : $t('该数据源没有终端落点（Docker 源请到容器详情排查）') },
  { key: 'processes', usageKey: 'alert:processes', label: '看进程',
    icon: 'mdi-format-list-bulleted-square',
    intent: alertMonitorIntent(props.incident), title: $t('看进程') },
  { key: 'draft', usageKey: 'alert:draft', label: '建自动化巡检',
    icon: 'mdi-clock-plus-outline',
    intent: alertAutomationDraftIntent(props.incident),
    title: $t('建自动化巡检') },
  { key: 'ask-ai', usageKey: 'alert:ask-ai', label: '问 AI',
    icon: 'mdi-creation-outline', intent: alertAskAiIntent(props.incident),
    title: $t('问 AI') },
])
const actions = computed(() => orderByUsage(rawActions.value, usage.value, a => a.usageKey))
const basis = computed(() => usageBasisText(actions.value, usage.value, a => a.usageKey))
// 原位 AI：告警诊断只读，静默/确认/巡检走现有按钮
function aiAlert() {
  runAiAction('monitor.alert', { title: $t('告警诊断'),
    objectName: props.incident.metric || '', incident: props.incident,
    evidence: [{ label: $t('来源'), value: props.incident.source_name
      || props.incident.source_id || '—' }] })
}
function go(a) {
  if (!a.intent) return
  recordSceneUsage(a.usageKey)
  usage.value = loadSceneUsage()
  dispatchSceneIntent(a.intent)
}
</script>
<style scoped>
.ans{display:inline-flex;align-items:center;gap:6px;flex-wrap:wrap}
.ans .lm-btn{gap:3px}
.ans-basis{font-size:11px;color:var(--muted)}
</style>
