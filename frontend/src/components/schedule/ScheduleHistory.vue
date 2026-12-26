<template>
  <div class="sh">
    <div class="sh-tools">
      <select v-model="taskId" class="lm-input" style="width:auto" @change="load">
        <option value="">{{ $t('全部任务') }}</option>
        <option v-for="t in tasks" :key="t.id" :value="t.id">{{ t.name }}</option>
      </select>
      <button v-for="s in STATUS_FILTERS" :key="s.v" class="sc-chip" :class="{on:status===s.v}"
              @click="status = status===s.v ? '' : s.v">
        <span v-if="s.v" class="sc-dot" :style="{background:statusOf(s.v).color}"></span>{{ $t(s.label) }}
      </button>
      <span class="sp"></span>
      <button class="lm-icon-btn" :title="$t('刷新')" @click="load"><v-icon size="15">mdi-refresh</v-icon></button>
    </div>
    <div class="sh-stats">
      <div class="sh-stat sc-card sc-rise" :style="{'--i':0}">
        <div class="sh-stat-v">{{ successRate }}%</div><div class="sh-stat-l">{{ $t('成功率') }}</div>
        <div class="sc-bar"><i :style="{width:successRate+'%',background:'var(--success)'}"></i></div>
      </div>
      <div class="sh-stat sc-card sc-rise" :style="{'--i':1}">
        <div class="sh-stat-v">{{ fmtDuration(avgMs) }}</div><div class="sh-stat-l">{{ $t('平均耗时') }}</div>
        <Sparkline :data="durations" :w="150" :h="30" color="#3671E8" />
      </div>
      <div class="sh-stat sc-card sc-rise" :style="{'--i':2}">
        <div class="sh-stat-v">{{ filtered.length }}</div><div class="sh-stat-l">{{ $t('运行记录') }}</div>
        <div class="sh-stat-sub">{{ $t('失败 {0} · 等待审批 {1}', [failedCount, approvalCount]) }}</div>
      </div>
    </div>
    <div class="sh-list">
      <DataState v-if="state !== 'ready'" :state="state" :detail="loadError"
        :title="state==='empty' ? $t('暂无运行记录') : state==='no-result' ? $t('暂无符合条件的运行记录') : ''"
        @retry="load" />
      <div v-for="(run,i) in filtered" :key="run.id" class="sh-run sc-card sc-rise" :style="{'--i':Math.min(i,12)}">
        <div class="sh-run-head" @click="expanded = expanded===run.id ? '' : run.id; ensureVersions(run)">
          <v-icon size="17" :color="statusOf(run.status).color"
                  :class="{'mdi-spin':run.status==='running'}">{{ statusOf(run.status).icon }}</v-icon>
          <span class="sh-run-name">{{ run.task_name }}</span>
          <span class="sc-tag">{{ $t(TRIGGER_LABEL[run.trigger] || run.trigger) }}</span>
          <span class="sh-run-time mono">{{ fmtTime(run.started_at) }}</span>
          <span class="sh-run-dur mono">{{ fmtDuration(run.duration_ms) }}</span>
          <span :style="{color:statusOf(run.status).color}" class="sh-run-status">
            {{ $t(statusOf(run.status).label) }}</span>
          <span v-if="run.status==='running'" class="sh-prog" :title="progTitle(run)">
            <span class="sc-bar sh-prog-bar"><i :style="{width:progOf(run).pct+'%',background:'var(--primary)'}"></i></span>
            {{ progOf(run).done }}/{{ progOf(run).total }}</span>
          <v-icon size="16" class="sh-chev" :class="{open:expanded===run.id}">mdi-chevron-down</v-icon>
        </div>
        <div v-if="expanded===run.id" class="sh-run-body">
          <div v-if="run.status==='running'" class="sh-running">
            <v-icon size="15" class="mdi-spin" color="var(--primary)">mdi-loading</v-icon>
            <span>{{ $t('当前步骤：{0}', [progOf(run).current?.name || '—']) }}</span>
            <span class="muted">{{ $t('已耗时 {0} · 剩余 {1} 步',
              [fmtDuration(progOf(run).elapsedMs), progOf(run).remaining]) }}</span>
            <span v-if="progOf(run).derived" class="sc-tag warn">
              {{ $t('后端未上报步骤进度，按任务动作列表推导') }}</span>
          </div>
          <div class="sh-ver">
            <span class="sc-tag">{{ versionText(run) }}</span>
            <button v-if="versionOf(run).snapshot" class="lm-btn ghost"
              @click="showSnapshot(run)">{{ $t('查看当时配置') }}</button>
          </div>
          <pre v-if="snapshotRunId===run.id" class="sc-output">{{ snapshotText }}</pre>
          <div v-if="run.summary" class="sh-summary">{{ run.summary }}</div>
          <div v-if="run.error" class="lm-msg warn">{{ run.error }}</div>
          <div v-for="st in run.steps || []" :key="st.id" class="sh-step">
            <div class="sh-step-head">
              <v-icon size="15" :color="statusOf(st.status).color">{{ statusOf(st.status).icon }}</v-icon>
              <span class="sh-step-name">{{ st.name }}</span>
              <span class="sc-tag">{{ $t(actionOf(st.action).label) }}</span>
              <span v-if="st.target_label" class="muted">{{ st.target_label }}</span>
              <span class="sp"></span>
              <span class="mono muted">{{ fmtDuration(st.duration_ms) }}</span>
            </div>
            <div v-if="st.output" class="sc-output">{{ st.output }}</div>
            <div v-if="st.error" class="sh-step-err">{{ st.error }}</div>
          </div>
          <div class="sh-actions">
            <template v-if="run.status==='awaiting_approval'">
              <button class="lm-btn primary" @click="approve(run, true)">
                <v-icon size="15">mdi-check</v-icon>{{ $t('批准执行') }}</button>
              <button class="lm-btn danger" @click="approve(run, false)">
                <v-icon size="15">mdi-close</v-icon>{{ $t('拒绝') }}</button>
            </template>
            <FailureNextSteps v-if="['failed','timeout','partial'].includes(run.status)"
              :run="run" :recent-runs="recentOf(run)"
              @retry="retryIntent" @edit-task="emit('edit-task', run.task_id)" />
            <button class="lm-btn" @click="replay(run)">
              <v-icon size="15">mdi-history</v-icon>{{ $t('回放重跑') }}</button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
<script setup>
// 执行历史：任务/状态筛选、成功率与耗时 sparkline、步骤输出展开、
// 失败重试、执行回放、审批批准/拒绝。
import { computed, onMounted, ref, watch } from 'vue'
import './schedule.css'
import Sparkline from '../home/Sparkline.vue'
import FailureNextSteps from './FailureNextSteps.vue'
import DataState from '../shared/DataState.vue'
import { runProgress, runConfigVersion } from './schedule-insights.js'
import { classifyDataState } from '../../utils/data-state.js'
import { scheduleVersions } from '../../api/schedule.js'
import { scheduleRuns, scheduleRetryFailed, scheduleReplay, scheduleApprove,
  fmtTime, fmtDuration, runNowToast } from '../../api/schedule.js'
import { statusOf, actionOf, TRIGGER_LABEL } from './schedule-meta.js'
import { friendlyError } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ tasks: { type: Array, default: () => [] },
  initialTaskId: { type: String, default: '' },
  initialRunId: { type: String, default: '' } })
const emit = defineEmits(['toast', 'refresh', 'edit-task'])
const STATUS_FILTERS = [
  { v: '', label: '全部状态' }, { v: 'completed', label: '成功' }, { v: 'failed', label: '失败' },
  { v: 'partial', label: '部分失败' }, { v: 'awaiting_approval', label: '等待审批' },
  { v: 'cancelled', label: '已取消' },
]
const runs = ref([]), loading = ref(true), expanded = ref('')
const loadError = ref(''), loaded = ref(false)
const versionsByTask = ref({}), snapshotRunId = ref(''), snapshotText = ref('')
const state = computed(() => classifyDataState({ loading: loading.value,
  loaded: loaded.value, count: filtered.value.length,
  query: status.value || taskId.value, error: loadError.value }))
const taskOf = (run) => props.tasks.find(t => t.id === run.task_id)
const progOf = (run) => runProgress(run, taskOf(run))
const progTitle = (run) => { const p = progOf(run)
  return $t('当前步骤：{0} · 已耗时 {1} · 剩余 {2} 步',
    [p.current?.name || '—', fmtDuration(p.elapsedMs), p.remaining]) }
const versionOf = (run) => runConfigVersion(run,
  versionsByTask.value[run.task_id] || [])
const versionText = (run) => { const v = versionOf(run)
  if (v.version == null) return $t('配置版本未记录')
  return v.derived ? $t('配置 v{0}（按运行时间匹配版本历史）', [v.version])
    : $t('配置 v{0}', [v.version]) }
async function ensureVersions(run) {
  if (versionsByTask.value[run.task_id]) return
  try { versionsByTask.value = { ...versionsByTask.value,
    [run.task_id]: await scheduleVersions(run.task_id) || [] } }
  catch { versionsByTask.value = { ...versionsByTask.value, [run.task_id]: [] } }
}
async function showSnapshot(run) {
  await ensureVersions(run)
  const v = versionOf(run)
  snapshotRunId.value = snapshotRunId.value === run.id ? '' : run.id
  snapshotText.value = v.snapshot
    ? JSON.stringify(v.snapshot, null, 2) : '' }
const taskId = ref(props.initialTaskId || ''), status = ref('')
watch(() => props.initialTaskId, v => { if (v) { taskId.value = v; load() } })
watch(() => props.initialRunId, v => { if (v) { expanded.value = v; load() } })

const filtered = computed(() => runs.value.filter(r => !status.value || r.status === status.value))
const finished = computed(() => filtered.value.filter(r => r.status !== 'awaiting_approval' && r.status !== 'running'))
const successRate = computed(() => finished.value.length
  ? Math.round(finished.value.filter(r => r.status === 'completed').length / finished.value.length * 100) : 100)
const avgMs = computed(() => finished.value.length
  ? finished.value.reduce((a, r) => a + (r.duration_ms || 0), 0) / finished.value.length : null)
const durations = computed(() => finished.value.slice(0, 30).reverse().map(r => r.duration_ms || 0))
const failedCount = computed(() => filtered.value.filter(r => r.status === 'failed').length)
const approvalCount = computed(() => runs.value.filter(r => r.status === 'awaiting_approval').length)

async function load() {
  loading.value = true; loadError.value = ''
  try { runs.value = await scheduleRuns(taskId.value || null, 100) || []
    loaded.value = true }
  catch (e) { loadError.value = friendlyError(e); emit('toast', loadError.value) }
  finally { loading.value = false }
}
async function act(fn, okMsg) {
  try { const r = await fn()
    emit('toast', typeof okMsg === 'function' ? okMsg(r) : okMsg)
    await load(); emit('refresh') }
  catch (e) { emit('toast', friendlyError(e)) }
}
// 只重试失败目标（确认已在 FailureNextSteps 统一弹窗完成）
const retryIntent = (intent) => act(
  () => scheduleRetryFailed(intent.target.runId),
  (r) => runNowToast(r, intent.payload.taskName || ''))
const recentOf = (run) => runs.value
  .filter(r => r.task_id === run.task_id && r.id !== run.id).slice(0, 3)
const replay = (run) => act(() => scheduleReplay(run.id), (r) => runNowToast(r, run.task_name))
const approve = (run, ok) => act(() => scheduleApprove(run.id, ok),
  ok ? $t('已批准「{0}」', [run.task_name]) : $t('已拒绝「{0}」', [run.task_name]))
onMounted(async () => { await load(); if (props.initialRunId) expanded.value = props.initialRunId })
defineExpose({ refresh: load })
</script>
<style scoped>
.sh{display:flex;flex-direction:column;height:100%;min-height:0;padding:12px}
.sh-tools{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin-bottom:12px;flex:none}
.sp{flex:1}
.sh-stats{display:grid;grid-template-columns:repeat(auto-fit,minmax(180px,1fr));gap:12px;margin-bottom:12px;flex:none}
.sh-stat{padding:12px 14px}
.sh-stat-v{font-size:24px;font-weight:650;font-variant-numeric:tabular-nums}
.sh-stat-l{color:var(--muted);font-size:11.5px;margin:2px 0 8px}
.sh-stat-sub{color:var(--muted);font-size:12px}
.sh-list{flex:1;min-height:0;overflow:auto;display:flex;flex-direction:column;gap:8px;padding-bottom:4px}
/* flex 列里 overflow:hidden 的子项 min-height 变 0，100 条会被压扁，必须禁止收缩 */
.sh-run{overflow:hidden;flex:none}
.sh-run-head{display:flex;align-items:center;gap:8px;padding:10px 12px;cursor:pointer;font-size:12.5px}
.sh-run-head:hover{background:var(--hover)}
.sh-run-name{font-weight:650;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;min-width:0}
.sh-run-time{color:var(--muted);font-size:11.5px;margin-left:auto}
.sh-run-dur{color:var(--muted);font-size:11.5px;width:64px;text-align:right}
.sh-run-status{font-weight:600;width:64px;text-align:right}
.sh-chev{color:var(--muted);transition:transform .2s ease}
.sh-chev.open{transform:rotate(180deg)}
.sh-run-body{padding:12px 14px;border-top:1px solid var(--border-soft);
  display:flex;flex-direction:column;gap:10px}
.sh-summary{color:var(--muted);font-size:12.5px}
.sh-step{display:flex;flex-direction:column;gap:6px}
.sh-step-head{display:flex;align-items:center;gap:7px;font-size:12.5px}
.sh-step-name{font-weight:600}
.sh-step-err{color:var(--danger);font-size:12px}
.sh-actions{display:flex;gap:8px}
.sh-prog{display:inline-flex;align-items:center;gap:6px;font-size:11px;color:var(--muted)}
.sh-prog-bar{width:72px}
.sh-running{display:flex;align-items:center;gap:8px;font-size:12.5px;flex-wrap:wrap}
.sh-ver{display:flex;align-items:center;gap:8px}
</style>
