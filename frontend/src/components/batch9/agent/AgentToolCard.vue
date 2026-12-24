<template>
  <!-- 工具行（参考实现实测）：灰字前缀 + 摘要 + ›，点开浅灰代码块详情；
       运行中整行主题蓝显示正在查什么；错误红、已拒绝灰。 -->
  <div class="tool-card" :class="[card.type, card.status]">
    <button class="tool-row" :class="{ expandable: hasDetail }" @click="hasDetail && (open = !open)">
      <span class="prefix">{{ $t(card.prefix || 'Tool') }}</span>
      <span class="summary" :title="displaySummary">{{ displaySummary }}</span>
      <span v-if="card.additions != null" class="add">+{{ card.additions }}</span>
      <span v-if="card.deletions != null" class="del">-{{ card.deletions }}</span>
      <span v-if="card.status === 'awaiting'" class="state">{{ $t('等待审批') }}</span>
      <span v-else-if="card.status === 'denied'" class="state">{{ $t('已拒绝') }}</span>
      <span v-else-if="card.status === 'cancelled'" class="state" :title="card.endReason || ''">{{ $t('已取消') }}</span>
      <span v-else-if="card.status === 'unknown'" class="state err" :title="card.endReason || ''">{{ $t('结果未知') }}</span>
      <span v-else-if="card.status === 'error'" class="state err">{{ $t('失败') }}</span>
      <v-icon v-if="hasDetail" size="15" class="chev">{{ open ? 'mdi-chevron-down' : 'mdi-chevron-right' }}</v-icon>
    </button>
    <div v-if="open && hasDetail" class="tool-detail">
      <pre v-if="card.input" class="detail-block mono">{{ card.input }}</pre>
      <div v-if="card.diff" class="detail-block mono diff-block">
        <div v-for="(ln, i) in diffLines" :key="i" class="diff-line" :class="ln.kind">{{ ln.text || ' ' }}</div>
      </div>
      <pre v-if="card.output" class="detail-block mono">{{ card.output }}</pre>
      <pre v-if="card.detail && card.detail !== card.output" class="detail-block mono">{{ $t(card.detail || '') }}</pre>
      <div v-if="card.error" class="detail-error">{{ card.error }}</div>
    </div>
  </div>
</template>
<script setup>
import { ref, computed } from 'vue'
import { parseDiffLines } from './agent-events.js'
import { t as $t } from '../../../locales/index.js'

const props = defineProps({ card: { type: Object, required: true } })
const open = ref(false)
const displaySummary = computed(() => {
  const c = props.card
  if ((c.status === 'running' || c.status === 'awaiting') && c.runningSummary) return c.runningSummary
  return c.summary || c.tool || ''
})
const hasDetail = computed(() => !!(props.card.input || props.card.output || props.card.diff || props.card.detail || props.card.error))
const diffLines = computed(() => parseDiffLines(props.card.diff))
</script>
<style scoped>
.tool-card{margin:2px 0}
.tool-row{display:flex;align-items:baseline;gap:7px;width:100%;padding:5px 2px;text-align:left;
  font-size:12.5px;line-height:1.5;color:var(--muted);border-radius:6px;min-width:0}
.tool-row.expandable{cursor:pointer}
.tool-row.expandable:hover{background:var(--hover)}
.prefix{flex:none;color:var(--muted)}
.summary{flex:0 1 auto;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;
  color:var(--text-2);font-family:var(--mono);font-size:12px}
.tool-card.ssh-tunnel .summary{color:var(--primary)}
/* 运行中/等待审批：正在调用的行主题蓝（参考实现实测） */
.tool-card.running .summary,.tool-card.awaiting .summary{color:var(--primary)}
.tool-card.error .summary{color:var(--danger)}
.tool-card.denied .summary,.tool-card.cancelled .summary{color:var(--muted);text-decoration:line-through}
.tool-card.unknown .summary{color:var(--danger)}
.add{flex:none;color:var(--success);font-family:var(--mono);font-size:12px}
.del{flex:none;color:var(--danger);font-family:var(--mono);font-size:12px}
.state{flex:none;font-size:11px;color:var(--primary)}
.state.err{color:var(--danger)}
.tool-card.denied .state,.tool-card.cancelled .state{color:var(--muted)}
.chev{flex:none;align-self:center;color:var(--muted)}
.tool-detail{margin:2px 0 8px}
.detail-block{background:var(--surface-2);border-radius:8px;padding:10px 13px;margin:0 0 6px;
  font-size:12px;line-height:1.65;color:var(--text-2);overflow:auto;max-height:340px;
  white-space:pre-wrap;word-break:break-word}
.detail-block:last-child{margin-bottom:0}
.diff-block{white-space:pre;word-break:normal;padding:8px 0}
.diff-line{padding:0 13px;white-space:pre-wrap;word-break:break-word}
.diff-line.add{background:rgba(76,175,80,.13);color:var(--text)}
.diff-line.del{background:rgba(216,67,21,.10);color:var(--text)}
.diff-line.hunk{color:var(--primary)}
.diff-line.meta{color:var(--muted)}
.detail-error{font-size:12px;color:var(--danger);padding:2px 2px 0;white-space:pre-wrap;word-break:break-word}
</style>
