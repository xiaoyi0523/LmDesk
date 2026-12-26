<template>
  <!-- 过程卡：数据表文件卡 / 日志卡 / 命令终端框 / 文件差异卡 /
       进度条 / 审批卡 / 报错卡 / 通用行。点卡展开详情。 -->
  <div class="tool-card" :class="[kind, card.status]">
    <div v-if="card.status === 'awaiting'" class="approval-card">
      <div class="approval-head">
        <v-icon size="16" class="approval-ico">mdi-shield-alert-outline</v-icon>
        <span class="approval-title">{{ $t('等待审批') }}</span>
        <span class="sp"></span>
        <span v-if="approval?.timeoutSecs" class="meta">{{ approval.timeoutSecs }}s</span>
      </div>
      <div class="approval-summary" :title="approval?.summary || displaySummary">{{ approval?.summary || displaySummary }}</div>
      <pre v-if="approvalDetail" class="approval-detail mono">{{ approvalDetail }}</pre>
      <div v-if="approval?.reason" class="approval-reason">{{ $t(approval.reason) }}</div>
      <div v-if="approvalError" class="approval-error">{{ approvalError }}</div>
      <div class="approval-actions">
        <button class="lm-btn primary sm" :disabled="approvalBusy" @click="$emit('decide', 'allow')">{{ $t('批准') }}</button>
        <button class="lm-btn ghost sm" :disabled="approvalBusy" @click="$emit('decide', 'always_allow')">{{ $t('总是允许') }}</button>
        <button class="lm-btn ghost sm deny" :disabled="approvalBusy" @click="$emit('decide', 'deny')">{{ $t('拒绝') }}</button>
      </div>
    </div>

    <div v-else-if="card.status === 'error' || card.status === 'unknown'" class="error-card">
      <div class="error-head">
        <v-icon size="16">mdi-alert-circle-outline</v-icon>
        <span class="error-title">{{ $t('执行失败') }}</span>
        <span class="sp"></span>
        <button class="lm-btn ghost sm" @click="$emit('retry')">
          <v-icon size="13">mdi-refresh</v-icon>{{ $t('重试') }}</button>
      </div>
      <div class="error-summary" :title="displaySummary">{{ displaySummary }}</div>
      <div v-if="card.error" class="error-text">{{ card.error }}</div>
      <button v-if="hasDetail" class="detail-toggle" @click="open = !open">
        {{ open ? $t('收起详情') : $t('查看详情') }}</button>
      <div v-if="open && hasDetail" class="tool-detail">
        <pre v-if="card.input" class="detail-block mono">{{ card.input }}</pre>
        <pre v-if="card.output" class="detail-block mono">{{ card.output }}</pre>
      </div>
    </div>

    <div v-else-if="kind === 'command'" class="term-box" @click="hasDetail && (open = !open)">
      <div class="term-cmd mono">
        <span class="term-prompt">$</span>
        <span class="term-text" :title="commandText">{{ commandText }}</span>
        <v-icon v-if="card.status === 'running'" size="14" class="mdi-spin term-spin">mdi-loading</v-icon>
        <span v-else-if="card.exitCode != null" class="term-exit" :class="{ bad: card.exitCode !== 0 }">exit {{ card.exitCode }}</span>
      </div>
      <pre v-if="outputPreview" class="term-out mono">{{ outputPreview }}</pre>
      <pre v-if="open && card.output && card.output !== outputPreview" class="term-out mono">{{ card.output }}</pre>
    </div>

    <div v-else-if="kind === 'progress'" class="progress-card">
      <div class="progress-head">
        <span class="progress-title" :title="displaySummary">{{ displaySummary }}</span>
        <span class="progress-pct">{{ card.progress }}%</span>
      </div>
      <div class="lm-progress progress-track"><i :style="{ width: card.progress + '%' }"></i></div>
      <div v-if="card.output" class="meta progress-meta">{{ firstLine(card.output) }}</div>
    </div>

    <button v-else-if="kind === 'database' || kind === 'logs' || kind === 'file'"
            class="file-card" :class="{ expandable: hasDetail }" @click="hasDetail && (open = !open)">
      <span class="file-ico"><v-icon size="17">{{ fileIcon }}</v-icon></span>
      <span class="file-main">
        <span class="file-title" :title="fileTitle">{{ fileTitle }}</span>
        <span class="file-sub" :title="fileSub">{{ fileSub }}</span>
      </span>
      <span v-if="kind === 'logs' && logErrors" class="err-badge">{{ $t('{0} 错误', [logErrors]) }}</span>
      <span v-if="card.additions != null" class="add">+{{ card.additions }}</span>
      <span v-if="card.deletions != null" class="del">-{{ card.deletions }}</span>
      <v-icon v-if="card.status === 'running'" size="15" class="mdi-spin spin">mdi-loading</v-icon>
      <span v-else class="meta">{{ fileMeta }}</span>
      <v-icon v-if="hasDetail" size="15" class="chev">{{ open ? 'mdi-chevron-down' : 'mdi-chevron-right' }}</v-icon>
    </button>

    <button v-else class="tool-row" :class="{ expandable: hasDetail }" @click="hasDetail && (open = !open)">
      <v-icon v-if="card.status === 'running'" size="14" class="mdi-spin spin">mdi-loading</v-icon>
      <v-icon v-else-if="card.status === 'done'" size="14" class="ok-ico">mdi-check</v-icon>
      <span class="prefix">{{ $t(card.prefix || 'Tool') }}</span>
      <span class="summary" :title="displaySummary">{{ displaySummary }}</span>
      <span v-if="card.status === 'denied'" class="state">{{ $t('已拒绝') }}</span>
      <span v-else-if="card.status === 'cancelled'" class="state">{{ $t('已取消') }}</span>
      <span v-else-if="durationText" class="meta">{{ durationText }}</span>
      <v-icon v-if="hasDetail" size="15" class="chev">{{ open ? 'mdi-chevron-down' : 'mdi-chevron-right' }}</v-icon>
    </button>

    <div v-if="open && hasDetail && !['error','unknown','awaiting'].includes(card.status) && kind !== 'command'" class="tool-detail">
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
import { parseDiffLines, toolDisplayKind, parseTableName, parseRowCount,
  countLogErrors, countLogLines } from './agent-events.js'
import { t as $t } from '../../../locales/index.js'

const props = defineProps({
  card: { type: Object, required: true },
  approval: { type: Object, default: null },
  approvalBusy: Boolean,
  approvalError: { type: String, default: '' },
})
defineEmits(['decide', 'retry'])
const open = ref(false)
const kind = computed(() => toolDisplayKind(props.card))
const displaySummary = computed(() => {
  const c = props.card
  if ((c.status === 'running' || c.status === 'awaiting') && c.runningSummary) return c.runningSummary
  return c.summary || c.tool || ''
})
const hasDetail = computed(() => !!(props.card.input || props.card.output || props.card.diff || props.card.detail || props.card.error))
const diffLines = computed(() => parseDiffLines(props.card.diff))
const durationText = computed(() => {
  const ms = props.card.durationMs
    ?? (props.card.endedAt && props.card.startedAt ? props.card.endedAt - props.card.startedAt : null)
  if (ms == null) return ''
  return ms < 1000 ? `${Math.max(1, Math.round(ms))}ms` : `${(ms / 1000).toFixed(1)} ${$t('秒')}`
})
const commandText = computed(() =>
  String(props.card.input || props.card.args?.command || props.card.args?.cmd || displaySummary.value))
const outputPreview = computed(() =>
  String(props.card.output || '').trim().split('\n').filter(Boolean).slice(0, 4).join('\n'))
const firstLine = (t) => String(t || '').split('\n')[0]
const tableName = computed(() => parseTableName(props.card))
const fileIcon = computed(() => kind.value === 'database' ? 'mdi-table'
  : kind.value === 'logs' ? 'mdi-text-box-outline' : 'mdi-file-outline')
const fileTitle = computed(() => {
  const a = props.card.args || {}
  if (kind.value === 'database') return tableName.value || a.database || a.schema || displaySummary.value
  if (kind.value === 'logs') return `${a.container || a.container_id || a.name || ''} ${$t('日志')}`.trim()
  const path = String(a.path || a.file_path || a.remote_path || displaySummary.value)
  return path.split('/').filter(Boolean).pop() || path
})
const fileSub = computed(() => {
  const c = props.card, a = c.args || {}
  if (kind.value === 'database') {
    if (c.status === 'running') return displaySummary.value
    return [a.asset_name, a.database || a.schema,
      tableName.value ? $t('数据表') : $t('数据库')].filter(Boolean).join(' · ')
  }
  if (kind.value === 'logs') {
    if (c.status === 'running') return $t('正在读取日志')
    const n = countLogLines(c.output)
    return n ? $t('最近 {0} 行', [n]) : $t('日志')
  }
  if (c.status === 'running') return displaySummary.value
  const path = String(a.path || a.file_path || a.remote_path || '')
  return path && path !== fileTitle.value ? path : $t('已修改')
})
const fileMeta = computed(() => {
  const rows = kind.value === 'database' ? parseRowCount(props.card) : null
  const parts = []
  if (rows != null) parts.push($t('{0} 行', [rows]))
  if (durationText.value) parts.push(durationText.value)
  return parts.join(' · ')
})
const logErrors = computed(() => kind.value === 'logs' ? countLogErrors(props.card.output) : 0)
const approvalDetail = computed(() => {
  const d = String(props.approval?.detail || '')
  return d && d !== props.approval?.summary ? d.slice(0, 1200) : ''
})
</script>
<style scoped>
.tool-card{margin:4px 0;min-width:0}
.sp{flex:1}.meta{flex:none;font-size:11px;color:var(--muted)}
.spin{color:var(--primary);flex:none}.ok-ico{color:var(--success);flex:none}
.chev{flex:none;align-self:center;color:var(--muted)}
.add{flex:none;color:var(--success);font-family:var(--mono);font-size:12px}
.del{flex:none;color:var(--danger);font-family:var(--mono);font-size:12px}
.file-card{display:flex;align-items:center;gap:10px;width:100%;text-align:left;
  background:var(--surface-2);border:1px solid var(--border-soft);border-radius:12px;padding:9px 12px}
.file-card.expandable{cursor:pointer}
.file-card.expandable:hover{border-color:var(--primary)}
.file-ico{width:34px;height:34px;flex:none;border-radius:8px;background:var(--surface);
  display:inline-flex;align-items:center;justify-content:center;color:var(--primary)}
.file-main{flex:1;min-width:0;display:flex;flex-direction:column}
.file-title{font-size:13px;font-weight:600;color:var(--text);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.file-sub{font-size:11px;color:var(--muted);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.err-badge{flex:none;background:var(--danger);color:#fff;border-radius:100px;padding:2px 10px;font-size:11px;font-weight:600}
.term-box{background:#17191c;border-radius:12px;padding:10px 13px;cursor:pointer}
.term-cmd{display:flex;align-items:center;gap:8px;font-size:12.5px;color:#e8eaed;min-width:0}
.term-prompt{color:#4cd964;flex:none;font-weight:700}
.term-text{flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.term-spin{color:#4cd964;flex:none}
.term-exit{flex:none;font-size:11px;color:#9aa0a6}
.term-exit.bad{color:#ff6b5e}
.term-out{margin:6px 0 0;font-size:12px;line-height:1.65;color:#c9ced6;
  white-space:pre-wrap;word-break:break-word;max-height:340px;overflow:auto}
.progress-card{background:var(--surface-2);border:1px solid var(--border-soft);border-radius:12px;padding:10px 13px}
.progress-head{display:flex;justify-content:space-between;gap:10px;font-size:13px;color:var(--text);margin-bottom:7px}
.progress-title{min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.progress-pct{flex:none;font-weight:700}
.progress-track{background:var(--surface)}
.progress-meta{margin-top:6px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.approval-card{background:rgba(217,147,13,.10);border:1px solid rgba(217,147,13,.45);border-radius:12px;padding:12px 14px}
.approval-head{display:flex;align-items:center;gap:7px}
.approval-ico{color:var(--warning)}
.approval-title{font-size:13px;font-weight:700;color:var(--text)}
.approval-summary{font-size:12.5px;color:var(--text-2);margin-top:6px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.approval-detail{background:var(--surface);border-radius:8px;padding:8px 11px;margin:8px 0 0;
  font-size:12px;line-height:1.6;color:var(--text);overflow:auto;max-height:200px;white-space:pre-wrap;word-break:break-word}
.approval-reason{font-size:12px;color:var(--danger);margin-top:8px;line-height:1.55}
.approval-error{font-size:12px;color:var(--danger);margin-top:8px}
.approval-actions{display:flex;gap:8px;margin-top:11px}
.approval-actions .deny{color:var(--danger)}
.error-card{background:rgba(214,69,69,.08);border:1px solid rgba(214,69,69,.4);border-radius:12px;padding:11px 14px}
.error-head{display:flex;align-items:center;gap:7px;color:var(--danger)}
.error-title{font-size:13px;font-weight:700}
.error-summary{font-size:12.5px;color:var(--text-2);margin-top:5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.error-text{font-size:12px;color:var(--muted);margin-top:3px;white-space:pre-wrap;word-break:break-word}
.detail-toggle{font-size:11.5px;color:var(--primary);margin-top:7px;padding:0}
.tool-row{display:flex;align-items:center;gap:7px;width:100%;padding:5px 2px;text-align:left;
  font-size:12.5px;line-height:1.5;color:var(--muted);border-radius:6px;min-width:0}
.tool-row.expandable{cursor:pointer}
.tool-row.expandable:hover{background:var(--hover)}
.prefix{flex:none}
.summary{flex:0 1 auto;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;
  color:var(--text-2);font-family:var(--mono);font-size:12px}
.tool-card.running .summary{color:var(--primary)}
.tool-card.denied .summary,.tool-card.cancelled .summary{color:var(--muted);text-decoration:line-through}
.state{flex:none;font-size:11px;color:var(--muted)}
.tool-detail{margin:6px 0 8px}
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
