<template>
  <!-- TASK01-04 任务中心：详情/暂停/取消/重试（只展示真支持的操作）+ 定时任务 -->
  <div class="tc-panel">
    <div class="tc-head">
      <strong>{{ $t('任务中心') }}</strong>
      <input v-model="project" class="tc-input" :placeholder="$t('按项目过滤')">
      <select v-model="status" class="tc-input">
        <option value="">{{ $t('全部状态') }}</option>
        <option v-for="(label, k) in TASK_STATUS" :key="k" :value="k">{{ $t(label) }}</option>
      </select>
      <button class="hx-btn" @click="refresh">{{ $t('刷新') }}</button>
      <button class="hx-btn" @click="clearHistory">{{ $t('清理历史') }}</button>
    </div>
    <div v-if="unknownWrites.length" class="tc-warn">
      {{ $t('有 {0} 个写入任务结果未知，请先核对目标数据，禁止直接重试', [unknownWrites.length]) }}
    </div>
    <div v-if="error" class="tc-err">{{ error }}</div>
    <table class="tc-table">
      <thead><tr><th>{{ $t('任务') }}</th><th>{{ $t('来源/项目') }}</th><th>{{ $t('目标') }}</th>
        <th>{{ $t('状态') }}</th><th>{{ $t('进度') }}</th><th>{{ $t('开始/耗时') }}</th><th>{{ $t('操作') }}</th></tr></thead>
      <tbody>
        <tr v-for="task in rows" :key="task.id">
          <td>{{ task.title || task.kind }}<div class="tc-dim tc-mono">{{ task.id }}</div></td>
          <td>{{ task.source }}<template v-if="task.project"> / {{ task.project }}</template></td>
          <td>{{ task.target }}</td>
          <td :class="{ warn: task.status === 'unknown' }">{{ $t(TASK_STATUS[task.status] || task.status) }}
            <div v-if="task.error" class="tc-dim" :title="task.error">{{ task.error }}</div></td>
          <td><template v-if="task.progress >= 0">{{ Math.round(task.progress * 100) }}%</template>
            <template v-else>—</template></td>
          <td>{{ fmtTime(task.startedAt || task.started_at) }}<div class="tc-dim">{{ durationText(task) }}</div></td>
          <td class="tc-actions">
            <button v-if="acts(task).includes('pause')" class="hx-btn ghost" @click="doPause(task)">{{ $t('暂停') }}</button>
            <button v-if="acts(task).includes('cancel')" class="hx-btn ghost" @click="doCancel(task)">{{ $t('取消') }}</button>
            <button v-if="acts(task).includes('retry')" class="hx-btn ghost" @click="emit('retry', task)">{{ $t('重试') }}</button>
            <span v-else-if="retryBlockReason(task) && task.status === 'unknown'" class="tc-dim">
              {{ retryBlockReason(task) }}</span>
          </td>
        </tr>
        <tr v-if="!rows.length"><td colspan="7" class="tc-dim">{{ $t('暂无数据') }}</td></tr>
      </tbody>
    </table>
    <div class="tc-schedule">
      <strong>{{ $t('定时任务') }}</strong>
      <span class="tc-dim">{{ $t(SCHEDULE_EXIT_NOTE) }}</span>
      <div v-for="s in schedules" :key="s.id" class="tc-srow">
        <span>{{ s.name }} · {{ s.kind }} · {{ s.enabled ? $t('已启用') : $t('已停用') }}</span>
        <span class="tc-dim">{{ $t('下次执行') }}：{{ nextText(s) }}</span>
        <button class="hx-btn ghost" @click="removeSchedule(s)">{{ $t('删除') }}</button>
      </div>
      <div class="tc-sform">
        <input v-model="form.name" class="tc-input" :placeholder="$t('名称')">
        <select v-model="form.kind" class="tc-input">
          <option value="interval">{{ $t('每 N 分钟') }}</option>
          <option value="daily">{{ $t('每天') }}</option>
          <option value="weekly">{{ $t('每周') }}</option>
        </select>
        <input v-if="form.kind === 'interval'" v-model.number="form.interval_minutes"
          type="number" min="1" class="tc-input tc-num" :placeholder="$t('分钟')">
        <template v-else>
          <input v-if="form.kind === 'weekly'" v-model.number="form.weekday" type="number"
            min="0" max="6" class="tc-input tc-num" :title="$t('星期（0=周日）')">
          <input v-model.number="form.hour" type="number" min="0" max="23" class="tc-input tc-num">
          <input v-model.number="form.minute" type="number" min="0" max="59" class="tc-input tc-num">
        </template>
        <select v-model="form.missed" class="tc-input">
          <option value="skip">{{ $t('错过跳过') }}</option>
          <option value="run_once">{{ $t('错过补跑一次') }}</option>
          <option value="run_all">{{ $t('错过全部补跑') }}</option>
        </select>
        <select v-model="form.concurrency" class="tc-input">
          <option value="skip_if_running">{{ $t('运行中跳过') }}</option>
          <option value="queue">{{ $t('排队') }}</option>
          <option value="allow_parallel">{{ $t('允许并发') }}</option>
        </select>
        <label><input type="checkbox" v-model="form.notify_on_failure"> {{ $t('失败通知') }}</label>
        <button class="hx-btn primary" @click="addSchedule">{{ $t('添加') }}</button>
      </div>
    </div>
  </div>
</template>
<script setup>
import { computed, onMounted, reactive, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { TASK_STATUS, SCHEDULE_EXIT_NOTE, taskRegistry, filterTasks, clearFinished,
  cancelTask, pauseTask, availableActions, retryBlockReason, nextRun } from './task-center.js'
import { taskList, taskClearFinished, taskReconcile, scheduleList, scheduleUpsert,
  scheduleDelete } from '../../api/safety-tasks.js'
const emit = defineEmits(['retry'])
const project = ref(''); const status = ref(''); const error = ref('')
const persisted = ref([]); const schedules = ref([])
const form = reactive({ name: '', kind: 'daily', interval_minutes: 60, hour: 2, minute: 30,
  weekday: 1, tz_offset_minutes: 480, missed: 'run_once',
  concurrency: 'skip_if_running', notify_on_failure: true, enabled: true, payload: null })
const all = computed(() => {
  const ids = new Set(taskRegistry.map(t => t.id))
  return [...taskRegistry, ...persisted.value.filter(t => !ids.has(t.id))]
})
const rows = computed(() => filterTasks(all.value, { project: project.value, status: status.value }))
const unknownWrites = computed(() => all.value.filter(t => t.status === 'unknown' && (t.isWrite || t.is_write)))
const acts = (task) => availableActions({ ...task,
  supportsPause: task.supportsPause ?? task.supports_pause,
  supportsCancel: task.supportsCancel ?? task.supports_cancel,
  supportsRetry: task.supportsRetry ?? task.supports_retry,
  isWrite: task.isWrite ?? task.is_write })
const fmtTime = (v) => !v ? '' : new Date(v > 1e12 ? v : v * 1000).toLocaleString()
function durationText(task) {
  const start = task.startedAt || (task.started_at ? task.started_at * 1000 : 0)
  if (!start) return ''
  const end = task.finishedAt || (task.finished_at ? task.finished_at * 1000 : Date.now())
  return `${Math.max(0, Math.round((end - start) / 1000))}s`
}
const nextText = (s) => {
  const t = nextRun({ ...s, intervalMinutes: s.interval_minutes, tzOffsetMinutes: s.tz_offset_minutes },
    Math.floor(Date.now() / 1000))
  return t ? new Date(t * 1000).toLocaleString() : '—'
}
async function refresh() {
  error.value = ''
  try {
    await taskReconcile() // TASK03 启动/打开时先核对未完成任务
    persisted.value = await taskList(project.value, status.value, 200) || []
    schedules.value = await scheduleList() || []
  } catch (e) { error.value = String(e?.message || e) }
}
async function clearHistory() {
  clearFinished(); await taskClearFinished().catch(() => {}); refresh()
}
function doPause(task) { pauseTask(task) }
function doCancel(task) { cancelTask(task) }
async function addSchedule() {
  try { await scheduleUpsert({ ...form }); refresh() }
  catch (e) { error.value = String(e?.message || e) }
}
async function removeSchedule(s) { await scheduleDelete(s.id).catch(() => {}); refresh() }
onMounted(refresh)
</script>
<style scoped>
.tc-panel{font-size:12px;color:var(--text);padding:12px}
.tc-head{display:flex;flex-wrap:wrap;gap:8px;align-items:center;margin-bottom:10px}
.tc-input{height:28px;border:1px solid var(--border);border-radius:6px;padding:0 8px;
  background:var(--surface,#fff);color:var(--text)} .tc-num{width:64px}
.tc-warn{color:var(--danger,#d64545);margin-bottom:8px} .tc-err{color:var(--danger,#d64545)}
.tc-table{width:100%;border-collapse:collapse}
.tc-table th,.tc-table td{border-bottom:1px solid var(--border);padding:6px;text-align:left;vertical-align:top}
.tc-dim{color:var(--text-2)} .tc-mono{font-family:monospace;font-size:11px}
.warn{color:var(--danger,#d64545)} .tc-actions{white-space:nowrap}
.tc-schedule{margin-top:16px;display:flex;flex-direction:column;gap:8px}
.tc-srow,.tc-sform{display:flex;flex-wrap:wrap;gap:8px;align-items:center}
</style>
