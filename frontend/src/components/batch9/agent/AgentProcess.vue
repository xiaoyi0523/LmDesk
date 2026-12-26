<template>
  <!-- Agent 过程展示：上下文注入 → 调用技能 → 思考 → 工具卡（表/日志/
       命令/文件/进度/审批/报错）→ 正文 → 引用来源。运行中展开，
       跑完收起为一行「已调用 N 个工具 · 用时」，点开展开；
       审批/报错/文件变更/图表/建议/来源折叠时仍可见。 -->
  <div class="agent-process">
    <button v-if="showHeader" class="process-head" @click="expanded = !expanded">
      <v-icon v-if="state.status === 'running'" size="14" class="mdi-spin head-spin">mdi-loading</v-icon>
      <span class="head-label">{{ headLabel }}</span>
      <span v-if="state.status === 'cancelled'" class="head-elapsed">{{ $t('已停止') }}</span>
      <span v-else-if="state.status === 'step_limit'" class="head-elapsed err">{{ $t('已达步数上限，未完全完成') }}</span>
      <span v-else-if="state.status === 'partial'" class="head-elapsed err">{{ $t('部分完成（有工具结果未知）') }}</span>
      <span v-else-if="state.status === 'error'" class="head-elapsed err">{{ $t('执行失败') }}</span>
      <span v-if="!expanded && state.status !== 'running'" class="head-hint">{{ $t('点开展开') }}</span>
      <v-icon size="15" class="head-chev">{{ expanded ? 'mdi-chevron-up' : 'mdi-chevron-down' }}</v-icon>
    </button>

    <template v-for="b in blocks" :key="b.id">
      <!-- 上下文注入 -->
      <div v-if="b.type === 'context' && expanded" class="step-row">
        <span class="step-ico" :class="b.status">
          <v-icon v-if="b.status === 'running'" size="13" class="mdi-spin">mdi-loading</v-icon>
          <v-icon v-else-if="b.status === 'error'" size="13">mdi-close</v-icon>
          <v-icon v-else size="13">mdi-check</v-icon>
        </span>
        <span>{{ b.status === 'running' ? $t('上下文注入中') : $t('上下文已注入') }}</span>
        <span class="step-detail" :title="contextDetail(b)">{{ contextDetail(b) }}</span>
      </div>
      <!-- 调用技能 -->
      <div v-else-if="b.type === 'skill' && expanded && b.skills?.length" class="step-row">
        <span class="step-ico done"><v-icon size="13">mdi-check</v-icon></span>
        <span>{{ $t('已调用技能') }}</span>
        <span v-for="s in b.skills" :key="s.id" class="skill-chip" :title="s.name">
          <v-icon size="12">mdi-lightning-bolt-outline</v-icon><span class="chip-text">{{ s.name }}<template v-if="s.level"> · {{ s.level }}</template></span>
        </span>
      </div>
      <!-- 思考中 -->
      <div v-else-if="b.type === 'thinking' && expanded" class="thinking-block">
        <button class="thinking-head" @click="toggleThinking(b.id)">
          <v-icon v-if="isThinking(b)" size="14" class="mdi-spin head-spin">mdi-loading</v-icon>
          <v-icon v-else size="14">mdi-lightbulb-outline</v-icon>
          <span>{{ isThinking(b) ? $t('思考中') : $t('思考过程') }}</span>
          <span class="meta">{{ thinkingDuration(b) }}</span>
          <span class="sp"></span>
          <v-icon size="15" class="chev">{{ thinkingOpen(b.id) ? 'mdi-chevron-down' : 'mdi-chevron-right' }}</v-icon>
        </button>
        <div v-if="thinkingOpen(b.id)" class="thinking-body">{{ b.text }}</div>
      </div>
      <!-- 工具卡：审批/报错折叠时仍可见，其余随过程展开 -->
      <AgentToolCard v-else-if="isTool(b) && (expanded || b.status === 'awaiting' || b.status === 'error' || b.status === 'unknown')"
        :card="b" :approval="approvalFor(b)" :approval-busy="approvalBusy"
        :approval-error="approvalError"
        @decide="$emit('decide', $event)" @retry="$emit('retry')" />
      <AgentFileChanges v-else-if="b.type === 'fileChanges'" :block="b"
        @revert-file="(blk, f) => $emit('revert-file', blk, f)"
        @revert-all="(blk) => $emit('revert-all', blk)"
        @redo-file="(blk, f) => $emit('redo-file', blk, f)" />
      <AgentChart v-else-if="b.type === 'chart'" :block="b" />
      <AgentSuggestion v-else-if="b.type === 'suggestion'" :block="b" />
      <slot v-else-if="b.type === 'text'" name="text" :block="b" />
    </template>

    <div v-if="state.status === 'running' && !blocks.length" class="step-row">
      <span class="step-ico running"><v-icon size="13" class="mdi-spin">mdi-loading</v-icon></span>
      <span>{{ $t('上下文注入中') }}</span>
    </div>

    <!-- 引用来源 -->
    <div v-if="sources.length && state.status !== 'running'" class="sources">
      <span v-for="s in sources" :key="s.kind + s.label" class="source-chip"
        :title="s.detail || s.label">{{ $t('来源') }} · {{ s.label }}</span>
    </div>
  </div>
</template>
<script setup>
import { ref, computed, watch, onMounted, onUnmounted } from 'vue'
import AgentToolCard from './AgentToolCard.vue'
import AgentFileChanges from './AgentFileChanges.vue'
import AgentChart from './AgentChart.vue'
import AgentSuggestion from './AgentSuggestion.vue'
import { TOOL_CARD_TYPES, formatDurationParts, hasProcess, deriveSources } from './agent-events.js'
import { t as $t } from '../../../locales/index.js'

const props = defineProps({
  state: { type: Object, required: true },
  approval: { type: Object, default: null },
  approvalBusy: Boolean,
  approvalError: { type: String, default: '' },
})
defineEmits(['revert-file', 'revert-all', 'redo-file', 'decide', 'retry'])

const expanded = ref(props.state.status === 'running')
const closedThinking = ref(new Set())
const now = ref(Date.now())
let timer = null

const isTool = (b) => TOOL_CARD_TYPES.has(b.type)
// blocks 缺失/非数组（历史恢复旧形态）收成空，不让 state.blocks.filter 崩页
const blocks = computed(() => (Array.isArray(props.state?.blocks)
  ? props.state.blocks.filter(b => b && typeof b === 'object') : []))
const toolCount = computed(() => blocks.value.filter(isTool).length)
const showHeader = computed(() => hasProcess(props.state) || props.state.status === 'running'
  || blocks.value.some(b => b.type === 'context' || b.type === 'skill'))
const durationText = computed(() => {
  const end = props.state.endedAt || now.value
  return formatDurationParts(end - props.state.startedAt)
    .map(p => `${p.v} ${$t(p.unit)}`).join(' ')
})
const headLabel = computed(() => {
  const base = props.state.status === 'running'
    ? `${$t('执行过程')} · ${$t('用时 {0}', [durationText.value])}`
    : toolCount.value
      ? `${$t('已调用 {0} 个工具', [toolCount.value])} · ${durationText.value}`
      : $t('用时 {0}', [durationText.value])
  const saved = props.state.savedChars || 0
  return saved > 0 ? `${base} · ${$t('已省约 {0} 字', [saved.toLocaleString()])}` : base
})
const sources = computed(() => deriveSources(props.state, $t))

function contextDetail(b) {
  const items = (b.items || []).map(i => i.label).filter(Boolean)
  return items.join(' · ')
}
const approvalFor = (card) =>
  (props.state.approvals || []).find(a => a.id === card.approvalId) || props.approval
// 思考块后还没有正文/工具且整轮在跑 = 正在思考
function isThinking(b) {
  if (props.state.status !== 'running') return false
  const idx = blocks.value.indexOf(b)
  return !blocks.value.slice(idx + 1).some(x => x.type !== 'thinking')
}
function thinkingDuration(b) {
  if (!b.startedAt) return ''
  const end = isThinking(b) ? now.value : (b.endedAt || b.startedAt)
  const sec = Math.max(0, (end - b.startedAt) / 1000)
  return `${sec.toFixed(1)} ${$t('秒')}`
}
const thinkingOpen = (id) => !closedThinking.value.has(id)
function toggleThinking(id) {
  const s = new Set(closedThinking.value)
  s.has(id) ? s.delete(id) : s.add(id)
  closedThinking.value = s
}

// 跑完自动收起（审批等待中不收）；运行中计时刷新
watch(() => props.state.status, (status, prev) => {
  if (prev === 'running' && status !== 'running') expanded.value = false
})
onMounted(() => { timer = setInterval(() => { if (props.state.status === 'running') now.value = Date.now() }, 500) })
onUnmounted(() => clearInterval(timer))
</script>
<style scoped>
.agent-process{min-width:0}
.process-head{display:flex;align-items:center;gap:8px;width:100%;padding:4px 2px 10px;
  margin-bottom:8px;border-bottom:1px solid var(--border-soft);text-align:left;
  font-size:12.5px;color:var(--muted)}
.process-head:hover{color:var(--text-2)}
.head-spin{color:var(--primary)}
.head-label{flex:none}
.head-elapsed{flex:none;font-size:11.5px}
.head-elapsed.err{color:var(--danger)}
.head-hint{flex:none;font-size:11px;color:var(--muted)}
.head-chev{flex:none}
.step-row{display:flex;align-items:center;gap:8px;padding:5px 2px;font-size:13px;color:var(--text);flex-wrap:wrap}
.step-ico{width:18px;height:18px;flex:none;border-radius:50%;display:inline-flex;
  align-items:center;justify-content:center;color:#fff;background:var(--success)}
.step-ico.running{background:transparent;color:var(--primary);border:2px solid var(--primary);border-top-color:transparent}
.step-ico.error{background:var(--danger)}
.step-detail{font-size:11.5px;color:var(--muted);min-width:0;max-width:100%;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.skill-chip{display:inline-flex;align-items:center;gap:4px;background:var(--surface-2);
  border:1px solid var(--border-soft);border-radius:100px;padding:2px 10px;font-size:11.5px;font-weight:600;color:var(--text);max-width:260px}
.chip-text{min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.thinking-block{margin:2px 0 6px}
.thinking-head{display:flex;align-items:center;gap:6px;width:100%;padding:4px 2px;
  font-size:12.5px;color:var(--muted);text-align:left;border-radius:6px}
.thinking-head:hover{background:var(--hover)}
.thinking-head .sp{flex:1}
.meta{font-size:11px;color:var(--muted)}
.chev{color:var(--muted);flex:none}
.thinking-body{padding:2px 2px 0 20px;font-size:12.5px;line-height:1.65;color:var(--text-2);
  white-space:pre-wrap;word-break:break-word}
.sources{display:flex;gap:6px;flex-wrap:wrap;margin-top:10px}
.source-chip{background:var(--surface-2);border:1px solid var(--border-soft);border-radius:100px;
  padding:3px 11px;font-size:11px;color:var(--muted);max-width:min(340px,100%);
  white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
</style>
