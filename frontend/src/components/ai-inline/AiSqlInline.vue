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
const selRect = ref(null)
let lastPlan = ''

// textarea 选区矩形：镜像 div 复刻字体/内边距量选区位置，弹窗锚定原文不遮挡
function selectionRect(el) {
  const cs = getComputedStyle(el)
  const mirror = document.createElement('div')
  for (const k of ['fontFamily','fontSize','fontWeight','fontStyle','lineHeight',
    'letterSpacing','textTransform','textIndent','tabSize','paddingTop',
    'paddingRight','paddingBottom','paddingLeft','borderTopWidth',
    'borderRightWidth','borderBottomWidth','borderLeftWidth'])
    mirror.style[k] = cs[k]
  Object.assign(mirror.style, { position: 'absolute', visibility: 'hidden',
    top: '0', left: '0', boxSizing: 'border-box', overflow: 'hidden',
    whiteSpace: 'pre-wrap', wordWrap: 'break-word',
    width: el.clientWidth + parseFloat(cs.borderLeftWidth) + parseFloat(cs.borderRightWidth) + 'px' })
  mirror.textContent = el.value.slice(0, el.selectionStart)
  const span = document.createElement('span')
  span.textContent = el.value.slice(el.selectionStart, el.selectionEnd) || ' '
  mirror.append(span, document.createTextNode(el.value.slice(el.selectionEnd)))
  document.body.append(mirror)
  const sr = span.getBoundingClientRect(), mr = mirror.getBoundingClientRect()
  const er = el.getBoundingClientRect()
  mirror.remove()
  const rect = {
    left: er.left + sr.left - mr.left - el.scrollLeft,
    top: er.top + sr.top - mr.top - el.scrollTop,
    right: er.left + sr.right - mr.left - el.scrollLeft,
    bottom: er.top + sr.bottom - mr.top - el.scrollTop,
  }
  // 选区滚出可视区时夹回编辑器范围
  rect.left = Math.max(er.left, Math.min(rect.left, er.right))
  rect.right = Math.max(rect.left, Math.min(rect.right, er.right))
  rect.top = Math.max(er.top, Math.min(rect.top, er.bottom))
  rect.bottom = Math.max(rect.top + 1, Math.min(rect.bottom, er.bottom))
  return rect
}

function sync() {
  let el = props.getEditor()
  if (el && !(el instanceof Element) && el.value instanceof Element) el = el.value
  if (!(el instanceof Element) && document.activeElement?.tagName === 'TEXTAREA') el = document.activeElement
  if (!el || document.activeElement !== el) { sel.value = ''; selRect.value = null; return }
  const text = el.value.slice(el.selectionStart, el.selectionEnd).trim()
  sel.value = text
  if (text) {
    const r = selectionRect(el)
    selRect.value = r
    // 浮条贴选区上方，上方不够放选区下方
    const top = r.top - 38 >= 8 ? r.top - 38 : r.bottom + 8
    pos.value = { left: Math.max(8, Math.min(r.left, innerWidth - 320)) + 'px',
      top: top + 'px' }
  } else selRect.value = null
}
onMounted(() => { document.addEventListener('selectionchange', sync); document.addEventListener('keyup', sync); document.addEventListener('mouseup', sync) })
onUnmounted(() => { document.removeEventListener('selectionchange', sync); document.removeEventListener('keyup', sync); document.removeEventListener('mouseup', sync) })

function go(id) {
  const text = sel.value || props.getSql()
  const base = { text, asset: props.asset, objectName: props.objectName,
    selection: text, error: props.getError(),
    anchor: selRect.value || undefined }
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
