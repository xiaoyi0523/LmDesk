<template>
  <div class="problems">
    <div class="problems-head">
      <v-icon size="14">mdi-alert-circle-outline</v-icon>
      <b>{{ $t('问题') }}</b>
      <span class="muted">{{ $t('共 {0} 个', [problems.length]) }}</span>
      <span class="sp"></span>
      <button class="lm-icon-btn" :title="$t('关闭')" @click="$emit('close')">
        <v-icon size="14">mdi-close</v-icon></button>
    </div>
    <div v-if="!problems.length" class="empty muted">
      <v-icon size="14">mdi-check-circle-outline</v-icon>{{ $t('未发现问题') }}
    </div>
    <div v-else class="problems-list">
      <div v-for="(p, i) in problems" :key="i" class="problem-row"
        :class="severityOf(p)" @click="$emit('jump', p.start, p)">
        <v-icon size="14" class="sev-icon">{{ iconOf(p) }}</v-icon>
        <span class="msg">{{ p.message }}</span>
        <span v-if="p.code" class="lm-tag mono">{{ p.code }}</span>
        <span class="muted line">{{ $t('第 {0} 行', [p.line ?? lineOf(p.start)]) }}</span>
        <button v-if="p.fix" class="lm-btn ghost sm" @click.stop="$emit('apply-fix', p)">
          <v-icon size="12">mdi-auto-fix</v-icon>{{ $t('快速修复') }}</button>
        <button class="lm-btn ghost sm" :title="$t('修复草稿')" @click.stop="aiFix(p)">
          <v-icon size="12">mdi-creation-outline</v-icon>{{ $t('修复草稿') }}</button>
      </div>
    </div>
  </div>
</template>
<script setup>
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

const props = defineProps({
  problems: { type: Array, default: () => [] },
  sql: { type: String, default: '' },
})
const emit = defineEmits(['jump', 'apply-fix', 'close'])
// 原位 AI：草稿应用复用 apply-fix 通道只填回编辑器，不自动运行
function aiFix(p) {
  runAiAction('problem.fix', { title: $t('修复草稿'), objectName: p.code || '',
    sql: props.sql, problem: p,
    evidence: [{ label: $t('问题'), value: p.message || '' }],
    applyLabel: $t('应用草稿'),
    onApply: after => emit('apply-fix',
      { fix: { start: 0, end: props.sql.length, text: after } }) })
}

// severity 兼容 error/warning/info 与 1/2/3 数字口径
const severityOf = (p) => {
  const s = String(p?.severity ?? 'warning').toLowerCase()
  if (s === 'error' || s === '1') return 'error'
  if (s === 'info' || s === 'hint' || s === '3' || s === '4') return 'info'
  return 'warning'
}
const iconOf = (p) => ({
  error: 'mdi-alert-octagon-outline',
  warning: 'mdi-alert-outline',
  info: 'mdi-information-outline',
}[severityOf(p)])
const lineOf = (offset) =>
  String(props.sql || '').slice(0, Math.max(0, offset || 0)).split('\n').length
</script>
<style scoped>
.problems{border-top:1px solid var(--border-soft, rgba(128,128,128,.25));
  background:var(--surface);display:flex;flex-direction:column;max-height:180px;flex:none}
.problems-head{display:flex;align-items:center;gap:6px;padding:5px 12px;font-size:12px}
.sp{flex:1}
.empty{display:flex;align-items:center;gap:6px;padding:4px 12px 10px;font-size:12px}
.problems-list{overflow:auto;padding:0 6px 6px}
.problem-row{display:flex;align-items:center;gap:7px;padding:4px 6px;border-radius:5px;
  font-size:12px;cursor:pointer}
.problem-row:hover{background:var(--surface-muted, rgba(128,128,128,.12))}
.problem-row .msg{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.problem-row .line{flex:none;font-size:11.5px}
.problem-row.error .sev-icon{color:var(--danger, #c62828)}
.problem-row.warning .sev-icon{color:var(--warning, #e65100)}
.problem-row.info .sev-icon{color:var(--primary)}
.lm-btn.sm{padding:1px 7px;font-size:11.5px;flex:none}
</style>
