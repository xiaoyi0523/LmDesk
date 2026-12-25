<template>
  <div v-if="sel" class="ai-sql-bar" :style="pos" @mousedown.prevent>
    <AiSelectionBar :actions="actionsFor('sql')" @action="go" />
  </div>
</template>

<script setup>
// SQL 编辑器选中浮条：解释/修复/优化/比较执行计划。
// 修复与优化草稿应用只填回编辑器（applySql），不运行。
import { ref, onMounted, onUnmounted } from 'vue'
import AiSelectionBar from './AiSelectionBar.vue'
import { actionsFor, runAiAction, openInspector } from './ai-inline.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  getSql: { type: Function, required: true },
  getError: { type: Function, default: () => '' },
  getEditor: { type: Function, default: () => null },
  applySql: { type: Function, required: true },
  getPlanText: { type: Function, default: () => '' },
  asset: { type: Object, default: null },
  objectName: { type: String, default: '' },
})
const sel = ref('')
const pos = ref({})
let lastPlan = ''

function sync() {
  let el = props.getEditor()
  if (el && !(el instanceof Element) && el.value instanceof Element) el = el.value
  if (!(el instanceof Element) && document.activeElement?.tagName === 'TEXTAREA') el = document.activeElement
  if (!el || document.activeElement !== el) { sel.value = ''; return }
  const text = el.value.slice(el.selectionStart, el.selectionEnd).trim()
  sel.value = text
  if (text) {
    const r = el.getBoundingClientRect()
    pos.value = { left: Math.max(8, r.left + 12) + 'px', top: Math.max(8, r.top - 38) + 'px' }
  }
}
onMounted(() => { document.addEventListener('selectionchange', sync); document.addEventListener('keyup', sync); document.addEventListener('mouseup', sync) })
onUnmounted(() => { document.removeEventListener('selectionchange', sync); document.removeEventListener('keyup', sync); document.removeEventListener('mouseup', sync) })

function go(id) {
  const text = sel.value || props.getSql()
  const barTop = parseFloat(pos.value.top) || 80
  const base = { text, asset: props.asset, objectName: props.objectName,
    selection: text, error: props.getError(),
    anchor: { left: parseFloat(pos.value.left) || 8, top: barTop, bottom: barTop + 34 } }
  if (id === 'sql.plan-compare') return comparePlan(base)
  const draft = id === 'sql.fix' || id === 'sql.optimize'
  runAiAction(id, { ...base,
    evidence: base.error ? [{ label: $t('报错'), value: base.error }] : [],
    applyLabel: draft ? $t('填回编辑器') : '',
    onApply: draft ? (after) => { const full = props.getSql()
      props.applySql(full.includes(text) && text !== full.trim()
        ? full.replace(text, after) : after) } : null })
  sel.value = ''
}

function comparePlan(base) {
  const plan = props.getPlanText() || ''
  if (!plan) {
    openInspector({ title: '比较执行计划', objectName: props.objectName,
      asset: props.asset, selection: base.text, anchor: base.anchor,
      result: { findings: [{ level: 'info',
        text: $t('暂无执行计划：先运行执行计划，再回来比较') }] } })
  } else if (!lastPlan) {
    lastPlan = plan
    openInspector({ title: '比较执行计划', objectName: props.objectName,
      asset: props.asset, selection: base.text, anchor: base.anchor,
      evidence: [{ label: $t('执行计划'), value: plan.slice(0, 300) }],
      result: { findings: [{ level: 'info',
        text: $t('已记录当前执行计划；改完 SQL 再跑执行计划后点比较') }] } })
  } else {
    runAiAction('sql.plan-compare', { ...base, before: lastPlan, after: plan })
    lastPlan = plan
  }
  sel.value = ''
}
</script>

<style scoped>
.ai-sql-bar { position: fixed; z-index: 2050; }
</style>
