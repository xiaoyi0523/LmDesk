<template>
  <div class="agent-suggestion">
    <div class="as-head">
      <v-icon size="15">{{ ICONS[suggestion.kind] || 'mdi-lightbulb-outline' }}</v-icon>
      <b>{{ $t(SUGGESTION_LABEL[suggestion.kind] || '建议') }}</b>
      <span class="as-tag">{{ $t('只预填，未执行') }}</span>
    </div>
    <div v-if="suggestion.reason" class="as-reason">{{ $t(suggestion.reason || '') }}</div>
    <div class="as-detail">{{ detail }}</div>
    <button class="lm-btn primary" :disabled="done" @click="go">
      {{ done ? $t('已打开，请核对后确认') : $t(ACTION_LABEL[suggestion.kind] || '打开') }}
    </button>
  </div>
</template>
<script setup>
// Agent 结构化建议动作卡（场景链阶段 1）：设计器/自动化草稿/查询/
// 终端均 prefill——点卡才派发意图打开落点核对，AI 不直接执行。
import { computed, ref } from 'vue'
import { suggestionIntent, SUGGESTION_LABEL } from '../../../scene-actions.js'
import { dispatchSceneIntent } from '../../../app-intent.js'
import { BUILTIN_LOCAL_TERMINAL_ID } from '../../../builtin-assets.js'
import { t as $t } from '../../../locales/index.js'

const props = defineProps({ block: { type: Object, required: true } })
const suggestion = computed(() => props.block.suggestion || {})
const done = ref(false)
const ICONS = { designer: 'mdi-table-cog', automation: 'mdi-robot-outline',
  query: 'mdi-console-line', terminal: 'mdi-console' }
const ACTION_LABEL = { designer: '打开设计器核对', automation: '打开草稿确认',
  query: '打开查询页', terminal: '打开终端（预填命令）' }
const detail = computed(() => {
  const s = suggestion.value
  const where = [s.asset_name, s.schema, s.table].filter(Boolean).join(' · ')
  if (s.kind === 'designer') {
    const ix = (s.indexes || []).map(i =>
      `${i.name || 'idx'}(${(i.columns || []).join(', ')})`).join('、')
    return [where, ix && $t('建议索引：{0}', [ix])].filter(Boolean).join('\n')
  }
  if (s.kind === 'automation')
    return [s.draft?.name, where,
      $t('{0} 个步骤，停用未授权', [s.draft?.steps?.length || 0])]
      .filter(Boolean).join(' · ')
  if (s.kind === 'terminal') return [where, s.command].filter(Boolean).join('\n')
  if (s.kind === 'query') return [where, s.sql].filter(Boolean).join('\n')
  return where
})
function go() {
  const intent = suggestionIntent(suggestion.value, BUILTIN_LOCAL_TERMINAL_ID)
  if (intent && dispatchSceneIntent(intent)) done.value = true
}
</script>
<style scoped>
.agent-suggestion{border:1px solid var(--border-soft);border-radius:10px;
  padding:10px 12px;margin:6px 0;display:flex;flex-direction:column;gap:6px;
  background:var(--surface)}
.as-head{display:flex;align-items:center;gap:6px;font-size:13px}
.as-tag{font-size:11px;color:var(--muted);border:1px solid var(--border-soft);
  border-radius:8px;padding:1px 7px}
.as-reason{font-size:12.5px;color:var(--text-2)}
.as-detail{font-size:12px;color:var(--muted);white-space:pre-wrap;
  word-break:break-all;font-family:var(--mono, monospace)}
.agent-suggestion .lm-btn{align-self:flex-start}
</style>
