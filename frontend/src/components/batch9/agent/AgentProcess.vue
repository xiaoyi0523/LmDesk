<template>
  <!-- Agent 执行过程（参考实现实测）：
       运行中过程头「执行过程」默认展开、操作集展开、正在调用行主题蓝；
       完成后折叠为「用时 X」，展开见思考过程 + 操作集（N 条 SQL / N 个其他操作）；
       fileChanges / chart 独立卡与正文在折叠时仍可见。 -->
  <div class="agent-process">
    <button v-if="showHeader" class="process-head" @click="expanded = !expanded">
      <span v-if="state.status === 'running'" class="head-label">{{ $t('执行过程') }}</span>
      <span v-else class="head-label">{{ $t('用时 {0}', [durationText]) }}</span>
      <span v-if="state.status === 'running'" class="head-elapsed">{{ $t('用时 {0}', [durationText]) }}</span>
      <span v-else-if="state.status === 'cancelled'" class="head-elapsed">{{ $t('已停止') }}</span>
      <span v-else-if="state.status === 'step_limit'" class="head-elapsed err">{{ $t('已达步数上限，未完全完成') }}</span>
      <span v-else-if="state.status === 'partial'" class="head-elapsed err">{{ $t('部分完成（有工具结果未知）') }}</span>
      <span v-else-if="state.status === 'error'" class="head-elapsed err">{{ $t('执行失败') }}</span>
      <v-icon size="15" class="head-chev">{{ expanded ? 'mdi-chevron-up' : 'mdi-chevron-down' }}</v-icon>
    </button>
    <template v-for="g in groups" :key="g.id">
      <div v-if="g.kind === 'thinking' && expanded" class="thinking-block">
        <button class="thinking-head" @click="toggleThinking(g.id)">
          <v-icon size="14">mdi-lightbulb-outline</v-icon>
          <span>{{ $t('思考过程') }}</span>
          <span class="sp"></span>
          <v-icon size="15" class="chev">{{ thinkingOpen(g.id) ? 'mdi-chevron-down' : 'mdi-chevron-right' }}</v-icon>
        </button>
        <div v-if="thinkingOpen(g.id)" class="thinking-body">{{ g.block.text }}</div>
      </div>
      <div v-else-if="g.kind === 'ops' && expanded" class="ops-group">
        <button class="ops-head" @click="toggleOps(g.id)">
          <v-icon size="14">mdi-layers-outline</v-icon>
          <span>{{ $t('操作集') }}</span>
          <v-icon size="15" class="chev">{{ opsOpen(g.id) ? 'mdi-chevron-down' : 'mdi-chevron-right' }}</v-icon>
          <span class="ops-summary">{{ opsSummaryText(g.cards) }}</span>
        </button>
        <div v-if="opsOpen(g.id)" class="ops-body">
          <AgentToolCard v-for="card in g.cards" :key="card.id" :card="card" />
        </div>
      </div>
      <AgentFileChanges v-else-if="g.kind === 'fileChanges'" :block="g.block"
        @revert-file="(b, f) => $emit('revert-file', b, f)"
        @revert-all="(b) => $emit('revert-all', b)"
        @redo-file="(b, f) => $emit('redo-file', b, f)" />
      <AgentChart v-else-if="g.kind === 'chart'" :block="g.block" />
      <AgentSuggestion v-else-if="g.kind === 'suggestion'" :block="g.block" />
      <slot v-else-if="g.kind === 'text'" name="text" :block="g.block" />
    </template>
    <div v-if="state.status === 'running' && !state.blocks.length" class="muted running-tip">
      {{ $t('正在生成') }}<span class="dots">…</span>
    </div>
  </div>
</template>
<script setup>
import { ref, computed, watch, onMounted, onUnmounted } from 'vue'
import AgentToolCard from './AgentToolCard.vue'
import AgentFileChanges from './AgentFileChanges.vue'
import AgentChart from './AgentChart.vue'
import AgentSuggestion from './AgentSuggestion.vue'
import { groupBlocks, opSummary, formatDurationParts, hasProcess } from './agent-events.js'
import { t as $t } from '../../../locales/index.js'

const props = defineProps({ state: { type: Object, required: true } })
defineEmits(['revert-file', 'revert-all', 'redo-file'])

const expanded = ref(props.state.status === 'running')
const closedThinking = ref(new Set())
const closedOps = ref(new Set())
const now = ref(Date.now())
let timer = null

const groups = computed(() => groupBlocks(props.state.blocks))
const showHeader = computed(() => hasProcess(props.state) || props.state.status === 'running')
const durationText = computed(() => {
  const end = props.state.endedAt || now.value
  return formatDurationParts(end - props.state.startedAt)
    .map(p => `${p.v} ${$t(p.unit)}`).join(' ')
})

function opsSummaryText(cards) {
  const { sql, other } = opSummary(cards)
  if (sql && other) return $t('{0} 条 SQL，{1} 个其他操作', [sql, other])
  if (sql) return $t('{0} 条 SQL', [sql])
  return $t('{0} 个其他操作', [other])
}
const thinkingOpen = (id) => !closedThinking.value.has(id)
const opsOpen = (id) => !closedOps.value.has(id)
function toggleThinking(id) {
  const s = new Set(closedThinking.value)
  s.has(id) ? s.delete(id) : s.add(id)
  closedThinking.value = s
}
function toggleOps(id) {
  const s = new Set(closedOps.value)
  s.has(id) ? s.delete(id) : s.add(id)
  closedOps.value = s
}

// 完成后自动折叠为「用时 X」（参考实现行为）；运行中计时每秒刷新
watch(() => props.state.status, (status, prev) => {
  if (prev === 'running' && status !== 'running') expanded.value = false
})
onMounted(() => { timer = setInterval(() => { if (props.state.status === 'running') now.value = Date.now() }, 1000) })
onUnmounted(() => clearInterval(timer))
</script>
<style scoped>
.agent-process{min-width:0}
.process-head{display:flex;align-items:center;gap:8px;width:100%;padding:4px 2px 10px;
  margin-bottom:10px;border-bottom:1px solid var(--border-soft);text-align:left;
  font-size:12.5px;color:var(--muted)}
.process-head:hover{color:var(--text-2)}
.head-label{flex:none}
.head-elapsed{flex:none;font-size:11.5px}
.head-elapsed.err{color:var(--danger)}
.head-chev{flex:none}
.thinking-block{margin:2px 0 10px}
.thinking-head{display:flex;align-items:center;gap:6px;width:100%;padding:4px 2px;
  font-size:12.5px;color:var(--muted);text-align:left;border-radius:6px}
.thinking-head:hover{background:var(--hover)}
.thinking-head .sp{flex:1}
.thinking-body{padding:2px 2px 0 20px;font-size:12.5px;line-height:1.65;color:var(--text-2);
  white-space:pre-wrap;word-break:break-word}
.ops-group{margin:2px 0 10px}
.ops-head{display:flex;align-items:center;gap:6px;width:100%;padding:4px 2px;
  font-size:12.5px;color:var(--muted);text-align:left;border-radius:6px}
.ops-head:hover{background:var(--hover)}
.ops-summary{color:var(--primary)}
.chev{color:var(--muted);flex:none}
.ops-body{padding-left:20px}
.running-tip{padding-top:4px;font-size:12.5px}
</style>
