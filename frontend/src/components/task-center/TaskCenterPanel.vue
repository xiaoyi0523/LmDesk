<template>
  <!-- 任务中心（29-32）：自动化真执行表单 + 详情 + 后端暂停/取消/重试 -->
  <div class="rh-panel">
    <div class="rh-stats">
      <div class="rh-stat"><div class="n">{{ all.length }}</div><div class="l">{{ $t('全部任务') }}</div></div>
      <div class="rh-stat"><div class="n">{{ countOf('running') }}</div><div class="l">{{ $t('运行中') }}</div></div>
      <div class="rh-stat"><div class="n" :class="{ bad: countOf('failed') }">{{ countOf('failed') }}</div><div class="l">{{ $t('失败') }}</div></div>
      <div class="rh-stat"><div class="n" :class="{ warn: countOf('unknown') }">{{ countOf('unknown') }}</div><div class="l">{{ $t('结果未知') }}</div></div>
    </div>
    <div class="rh-toolbar">
      <input v-model="project" class="lm-input mid" :placeholder="$t('按项目过滤')">
      <select v-model="status" class="lm-input">
        <option value="">{{ $t('全部状态') }}</option>
        <option v-for="(label, k) in TASK_STATUS" :key="k" :value="k">{{ $t(label) }}</option>
      </select>
      <span style="flex:1"></span>
      <button class="lm-icon-btn" :title="$t('刷新')" @click="refresh"><v-icon size="16">mdi-refresh</v-icon></button>
      <button class="lm-icon-btn" :title="$t('清理历史')" @click="clearHistory"><v-icon size="16">mdi-broom</v-icon></button>
    </div>
    <div v-if="unknownWrites.length" class="rh-warn">
      {{ $t('有 {0} 个写入任务结果未知，请先核对目标数据，禁止直接重试', [unknownWrites.length]) }}
    </div>
    <div v-if="error" class="rh-warn">{{ error }}</div>
    <div class="lm-grid-wrap rh-scroll">
      <table class="lm-grid">
        <thead><tr><th>{{ $t('任务') }}</th><th>{{ $t('来源/项目') }}</th><th>{{ $t('目标') }}</th>
          <th>{{ $t('状态') }}</th><th>{{ $t('进度') }}</th><th>{{ $t('开始/耗时') }}</th><th>{{ $t('操作') }}</th></tr></thead>
        <tbody>
          <tr v-for="task in rows" :key="task.id" :data-source-id="task.id"
            :class="{ 'lm-locate-hit': task.id === locateId }">
            <td>{{ task.title || task.kind }}<div class="rh-sub rh-mono">{{ task.id }}</div></td>
            <td>{{ $t(task.source || '') }}<template v-if="task.project"> / {{ task.project }}</template></td>
            <td>{{ task.target }}</td>
            <td>
              <span class="rh-tag" :class="{ warn: task.status === 'unknown', bad: task.status === 'failed' }">
                {{ $t(TASK_STATUS[task.status] || task.status) }}
              </span>
              <div v-if="task.error" class="rh-sub" :title="task.error">{{ task.error }}</div>
            </td>
            <td><template v-if="task.progress >= 0">{{ Math.round(task.progress * 100) }}%</template>
              <template v-else>—</template></td>
            <td>{{ fmtTime(task.startedAt || task.started_at) }}<div class="rh-sub">{{ durationText(task) }}</div></td>
            <td class="rh-row">
              <button v-if="['failed', 'unknown'].includes(task.status)" class="lm-icon-btn"
                :title="$t('失败诊断')" @click="aiDiagnose(task)">
                <v-icon size="15">mdi-creation-outline</v-icon>
              </button>
              <button class="lm-btn ghost" @click="showDetail(task)">{{ $t('详情') }}</button>
              <button v-if="task.status === 'running'" class="lm-btn ghost" @click="act(task, 'pause')">{{ $t('暂停') }}</button>
              <button v-if="task.status === 'paused'" class="lm-btn ghost" @click="act(task, 'resume')">{{ $t('继续') }}</button>
              <button v-if="['running', 'paused', 'queued'].includes(task.status)"
                class="lm-btn ghost" @click="act(task, 'cancel')">{{ $t('取消') }}</button>
              <button v-if="canRetry(task)" class="lm-btn ghost" @click="act(task, 'retry')">{{ $t('重试') }}</button>
              <span v-else-if="retryBlockReason(task) && task.status === 'unknown'" class="rh-sub">
                {{ retryBlockReason(task) }}</span>
            </td>
          </tr>
          <tr v-if="!rows.length"><td colspan="7" class="rh-sub">{{ $t('暂无数据') }}</td></tr>
        </tbody>
      </table>
    </div>
    <div v-if="detail" class="rh-sec">
      <div class="rh-sec-h">{{ $t('任务详情') }}：{{ detail.title || detail.kind }}
        <span class="sp"></span>
        <button class="lm-btn ghost" @click="detail = null">{{ $t('关闭') }}</button>
      </div>
      <div class="rh-kv"><span class="k">ID</span><span class="v rh-mono">{{ detail.id }}</span></div>
      <div class="rh-kv"><span class="k">{{ $t('状态/尝试') }}</span>
        <span class="v">{{ detail.status }} · #{{ detail.attempt ?? 1 }}
          <template v-if="detail.parent_id"> · {{ $t('重试自') }} {{ detail.parent_id }}</template>
          <template v-if="detail.schedule_id"> · {{ $t('定时') }} {{ detail.schedule_id }}</template>
        </span></div>
      <div v-if="detail.error" class="rh-warn">{{ detail.error }}</div>
      <pre class="rh-pre" :title="$t('载荷')" style="margin-top:10px">{{ JSON.stringify(detail.payload ?? null, null, 2) }}</pre>
      <pre class="rh-pre rh-scroll" :title="$t('日志')" style="margin-top:8px">{{ detail.log || $t('（无日志）') }}</pre>
    </div>
    <div class="rh-sec">
      <div class="rh-sec-h" :title="$t(SCHEDULE_EXIT_NOTE)">{{ $t('自动化') }}
        <span v-if="schedules.length" class="rh-tag">{{ schedules.length }}</span>
        <span class="sp"></span>
        <button class="rh-fold" :class="{ open: showForm }" @click="showForm = !showForm">
          <v-icon size="15">mdi-plus</v-icon>{{ $t('新建自动化') }}</button>
      </div>
      <div v-for="s in schedules" :key="s.id" class="rh-kv">
        <span class="k"><span class="tc-dot" :class="{ on: s.enabled }"></span>{{ s.name }}
          <span class="rh-tag">{{ s.payload?.action || s.kind }}</span></span>
        <span class="v">
          <span class="rh-sub">{{ $t('下次执行') }}：{{ nextText(s) }}
            <template v-if="s.last_run_at"> · {{ $t('上次') }} {{ fmtTime(s.last_run_at) }}</template></span>
          <button class="lm-btn ghost" @click="runNow(s)">{{ $t('立即执行') }}</button>
          <button class="lm-btn ghost" @click="toggleSchedule(s)">{{ s.enabled ? $t('停用') : $t('启用') }}</button>
          <button class="lm-btn ghost" @click="removeSchedule(s)">{{ $t('删除') }}</button>
        </span>
      </div>
      <template v-if="showForm">
      <div class="rh-toolbar" style="margin-top:12px">
        <input v-model="form.name" class="lm-input mid" :placeholder="$t('名称')">
        <select v-model="form.action" class="lm-input">
          <option value="remind">{{ $t('提醒') }}</option>
          <option value="sql">SQL</option>
          <option value="script">{{ $t('本机脚本') }}</option>
          <option value="transfer">{{ $t('文件传输') }}</option>
          <option value="check">{{ $t('巡检') }}</option>
          <option value="backup">{{ $t('备份连接库') }}</option>
          <option value="sync">{{ $t('数据同步') }}</option>
        </select>
        <select v-if="['sql', 'transfer', 'check', 'sync'].includes(form.action)"
          v-model="form.target_asset_id" class="lm-input">
          <option value="">{{ $t('目标连接') }}</option>
          <option v-for="a in assets" :key="a.id" :value="String(a.id)">{{ a.name }}</option>
        </select>
        <select v-model="form.kind" class="lm-input">
          <option value="interval">{{ $t('每 N 分钟') }}</option>
          <option value="daily">{{ $t('每天') }}</option>
          <option value="weekly">{{ $t('每周') }}</option>
        </select>
        <input v-if="form.kind === 'interval'" v-model.number="form.interval_minutes"
          type="number" min="1" class="lm-input narrow" :placeholder="$t('分钟')">
        <template v-else>
          <input v-if="form.kind === 'weekly'" v-model.number="form.weekday" type="number"
            min="0" max="6" class="lm-input narrow" :title="$t('星期（0=周日）')">
          <input v-model.number="form.hour" type="number" min="0" max="23" class="lm-input narrow">
          <input v-model.number="form.minute" type="number" min="0" max="59" class="lm-input narrow">
        </template>
        <input v-model="form.tz_name" class="lm-input mid" :placeholder="$t('时区（如 Asia/Shanghai，空=系统）')">
        <select v-model="form.missed" class="lm-input">
          <option value="skip">{{ $t('错过跳过') }}</option>
          <option value="run_once">{{ $t('错过补跑一次') }}</option>
          <option value="run_all">{{ $t('错过全部补跑') }}</option>
        </select>
        <select v-model="form.concurrency" class="lm-input">
          <option value="skip_if_running">{{ $t('运行中跳过') }}</option>
          <option value="queue">{{ $t('排队') }}</option>
          <option value="allow_parallel">{{ $t('允许并发') }}</option>
        </select>
        <label class="rh-label">{{ $t('超时秒') }}
          <input v-model.number="form.timeout_secs" type="number" min="1" class="lm-input narrow"></label>
        <select v-model="form.failure_policy" class="lm-input">
          <option value="stop">{{ $t('失败停止') }}</option>
          <option value="retry_once">{{ $t('失败重试一次') }}</option>
        </select>
        <label class="rh-label"><input type="checkbox" v-model="form.notify_on_failure"> {{ $t('失败通知') }}</label>
      </div>
      <textarea v-if="['sql', 'script'].includes(form.action)" v-model="form.body"
        class="lm-input" rows="3" style="width:100%;margin-top:8px"
        :placeholder="form.action === 'sql' ? $t('要执行的 SQL') : $t('本机脚本（sh/cmd）')"></textarea>
      <div v-if="form.action === 'transfer'" class="rh-toolbar" style="margin-top:8px">
        <select v-model="form.direction" class="lm-input">
          <option value="upload">{{ $t('上传') }}</option>
          <option value="download">{{ $t('下载') }}</option>
        </select>
        <input v-model="form.local_path" class="lm-input wide" :placeholder="$t('本机路径')">
        <input v-model="form.remote_path" class="lm-input wide" :placeholder="$t('远端路径')">
      </div>
      <div v-if="form.action === 'backup'" class="rh-toolbar" style="margin-top:8px">
        <input v-model="form.dir" class="lm-input wide" :placeholder="$t('备份目录')">
      </div>
      <div v-if="form.action === 'check'" class="rh-toolbar" style="margin-top:8px">
        <label class="rh-label">CPU% <input v-model.number="form.cpu" type="number" class="lm-input narrow"></label>
        <label class="rh-label">{{ $t('内存%') }} <input v-model.number="form.memory" type="number" class="lm-input narrow"></label>
        <label class="rh-label">{{ $t('磁盘%') }} <input v-model.number="form.disk" type="number" class="lm-input narrow"></label>
      </div>
      <label v-if="['sql', 'sync'].includes(form.action)" class="rh-label" style="margin-top:8px">
        <input type="checkbox" v-model="form.preauthorized">
        {{ $t('预授权生产/未标记环境写入（自动化执行时不再弹窗）') }}
      </label>
      <div class="rh-toolbar" style="margin-top:12px">
        <button class="lm-btn primary" @click="addSchedule">{{ $t('添加自动化') }}</button>
      </div>
      </template>
    </div>
  </div>
</template>
<script setup>
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { TASK_STATUS, SCHEDULE_EXIT_NOTE, taskRegistry, filterTasks, clearFinished,
  retryBlockReason } from './task-center.js'
import { taskList, taskClearFinished, taskReconcile, taskGet, taskAction,
  scheduleList, scheduleUpsert, scheduleDelete, scheduleRunNow } from '../../api/safety-tasks.js'
import '../roadmap-d/roadmap-d.css'
import { runAiAction } from '../ai-inline/ai-inline.js'
import { consumeSourceLocate, SOURCE_LOCATE_EVENT } from '../../api/ai-fusion.js'
defineProps({ assets: { type: Array, default: () => [] } })
const emit = defineEmits(['retry'])
const project = ref(''); const status = ref(''); const error = ref('')
const persisted = ref([]); const schedules = ref([]); const detail = ref(null)
const locateId = ref('')
const showForm = ref(false)
const form = reactive({ name: '', action: 'remind', target_asset_id: '', body: '',
  direction: 'upload', local_path: '', remote_path: '', dir: '',
  cpu: 95, memory: 95, disk: 95, preauthorized: false,
  kind: 'daily', interval_minutes: 60, hour: 2, minute: 30, weekday: 1,
  tz_name: '', missed: 'run_once', concurrency: 'skip_if_running',
  timeout_secs: 600, failure_policy: 'stop', notify_on_failure: true })
const all = computed(() => {
  const ids = new Set(taskRegistry.map(t => t.id))
  return [...taskRegistry, ...persisted.value.filter(t => !ids.has(t.id))]
})
const rows = computed(() => filterTasks(all.value, { project: project.value, status: status.value }))
const countOf = (s) => all.value.filter(t => t.status === s).length
const unknownWrites = computed(() => all.value.filter(t => t.status === 'unknown' && (t.isWrite || t.is_write)))
const canRetry = (task) => ['failed', 'cancelled'].includes(task.status)
  && !!(task.payload?.action || task.supportsRetry || task.supports_retry)
const fmtTime = (v) => !v ? '' : new Date(v > 1e12 ? v : v * 1000).toLocaleString()
function durationText(task) {
  const start = task.startedAt || (task.started_at ? task.started_at * 1000 : 0)
  if (!start) return ''
  const end = task.finishedAt || (task.finished_at ? task.finished_at * 1000 : Date.now())
  return `${Math.max(0, Math.round((end - start) / 1000))}s`
}
const nextText = (s) => s.next_run_at ? fmtTime(s.next_run_at) : '—'
async function refresh() {
  error.value = ''
  try {
    await taskReconcile()
    persisted.value = await taskList(project.value, status.value, 200) || []
    schedules.value = await scheduleList() || []
  } catch (e) { error.value = String(e?.message || e) }
}
async function clearHistory() {
  clearFinished()
  try { await taskClearFinished() } catch (e) { error.value = String(e?.message || e) }
  refresh()
}
function aiDiagnose(task) {
  runAiAction('task-center.diagnose', { task, title: '失败诊断',
    objectName: task.title || task.kind || task.id,
    selection: task.error || '',
    evidence: [
      { label: 'ID', value: task.id },
      { label: $t('状态'), value: $t(TASK_STATUS[task.status] || task.status) },
      { label: $t('目标'), value: task.target || '—' },
      { label: $t('尝试'), value: '#' + (task.attempt ?? 1) },
      { label: $t('耗时'), value: durationText(task) || '—' },
    ] })
}
async function showDetail(task) {
  try { detail.value = await taskGet(task.id) || task }
  catch (e) { error.value = String(e?.message || e); detail.value = task }
}
async function act(task, action) {
  error.value = ''
  try {
    await taskAction(task.id, action)
    if (action === 'retry') emit('retry', task)
    refresh()
  } catch (e) { error.value = String(e?.message || e) }
}
function buildPayload() {
  const p = { action: form.action, timeout_secs: form.timeout_secs }
  if (form.target_asset_id) p.target_asset_id = form.target_asset_id
  if (['sql', 'script'].includes(form.action)) p.body = form.body
  if (form.action === 'transfer') {
    p.direction = form.direction; p.local_path = form.local_path; p.remote_path = form.remote_path
  }
  if (form.action === 'backup') p.dir = form.dir
  if (form.action === 'check') p.thresholds = { cpu: form.cpu, memory: form.memory, disk: form.disk }
  if (form.preauthorized) p.preauthorized = true
  return p
}
async function addSchedule() {
  error.value = ''
  try {
    await scheduleUpsert({
      id: `schedule-${Date.now().toString(36)}`, name: form.name || $t('自动化'),
      kind: form.kind, interval_minutes: form.interval_minutes, hour: form.hour,
      minute: form.minute, weekday: form.weekday,
      tz_offset_minutes: -new Date().getTimezoneOffset(), tz_name: form.tz_name || null,
      missed: form.missed, concurrency: form.concurrency,
      notify_on_failure: form.notify_on_failure, enabled: true,
      timeout_secs: form.timeout_secs, failure_policy: form.failure_policy,
      payload: buildPayload(),
    })
    refresh()
  } catch (e) { error.value = String(e?.message || e) }
}
async function runNow(s) {
  error.value = ''
  try { await scheduleRunNow(s.id); refresh() }
  catch (e) { error.value = String(e?.message || e) }
}
async function toggleSchedule(s) {
  try { await scheduleUpsert({ ...s, enabled: !s.enabled }); refresh() }
  catch (e) { error.value = String(e?.message || e) }
}
async function removeSchedule(s) {
  try { await scheduleDelete(s.id) } catch (e) { error.value = String(e?.message || e) }
  refresh()
}
// A04 证据跳转定位：按任务 ID 直查并高亮，查不到说明已过期/清理
async function locateTask(ref) {
  if (!ref?.id) return
  locateId.value = ref.id
  try {
    const found = await taskGet(ref.id)
    if (!found) {
      error.value = $t('源任务 {0} 已不存在（可能已被清理），无法定位', [ref.id])
      return
    }
    if (!persisted.value.some(t => t.id === found.id))
      persisted.value = [found, ...persisted.value]
    project.value = ''; status.value = ''
    detail.value = found
    requestAnimationFrame(() => document
      .querySelector(`[data-source-id="${CSS.escape(ref.id)}"]`)
      ?.scrollIntoView({ block: 'center' }))
  } catch (e) { error.value = String(e?.message || e) }
}
const onLocate = (e) => { if (e.detail?.source === 'task') locateTask(consumeSourceLocate('task') || e.detail) }
onMounted(() => {
  refresh()
  addEventListener(SOURCE_LOCATE_EVENT, onLocate)
  const pending = consumeSourceLocate('task')
  if (pending) locateTask(pending)
})
onUnmounted(() => removeEventListener(SOURCE_LOCATE_EVENT, onLocate))
</script>

<style scoped>
.lm-locate-hit{outline:2px solid var(--accent,#3671e8);outline-offset:-2px}
.tc-dot{display:inline-block;width:7px;height:7px;border-radius:50%;background:var(--muted);opacity:.45;margin-right:8px;vertical-align:1px}
.tc-dot.on{background:var(--success);opacity:1}
</style>
