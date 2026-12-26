<template>
  <div class="sv">
    <div class="sv-toolbar">
      <v-icon size="18" color="var(--primary)">mdi-clock-outline</v-icon>
      <span class="sv-title">{{ $t('自动化') }}</span>
      <span v-if="mock" class="sc-tag warn">{{ $t('浏览器模拟') }}</span>
      <span class="sp"></span>
      <button class="lm-btn" @click="dialog='global'"><v-icon size="15">mdi-code-tags</v-icon>{{ $t('全局变量') }}</button>
      <button class="lm-btn" @click="dialog='trash'"><v-icon size="15">mdi-trash-can-outline</v-icon>{{ $t('回收站') }}</button>
      <button class="lm-icon-btn" :title="$t('刷新')" @click="refreshAll"><v-icon size="16">mdi-refresh</v-icon></button>
      <button class="lm-btn primary" @click="openNew"><v-icon size="15">mdi-plus</v-icon>{{ $t('新建任务') }}</button>
    </div>
    <div class="sv-tabs">
      <button v-for="t in TABS" :key="t.v" :class="{on:tab===t.v}" @click="tab=t.v">
        <v-icon size="15">{{ t.icon }}</v-icon>{{ $t(t.label) }}
        <span v-if="t.v==='tasks'" class="sv-tab-n">{{ tasks.length }}</span>
      </button>
    </div>

    <div class="sv-body">
      <!-- 任务列表 -->
      <div v-if="tab==='tasks'" class="sv-tasks">
        <div class="sv-tools">
          <div class="sc-search" style="width:220px">
            <v-icon size="15">mdi-magnify</v-icon>
            <input v-model="query" class="lm-input" :placeholder="$t('搜索任务 / 分组 / 目标')">
          </div>
          <select v-model="groupFilter" class="lm-input" style="width:auto">
            <option value="">{{ $t('全部分组') }}</option>
            <option v-for="g in groups" :key="g" :value="g">{{ g || $t('未分组') }}</option>
          </select>
          <button v-for="s in [['','全部'],['enabled','启用中'],['disabled','已停用'],['failed','最近失败']]"
                  :key="s[0]" class="sc-chip" :class="{on:stateFilter===s[0]}"
                  @click="stateFilter=s[0]">{{ $t(s[1]) }}</button>
          <span class="sp"></span>
          <template v-if="checked.size">
            <span class="muted">{{ $t('已选 {0} 个', [checked.size]) }}</span>
            <button class="lm-btn" @click="batchToggle(true)">{{ $t('批量启用') }}</button>
            <button class="lm-btn" @click="batchToggle(false)">{{ $t('批量停用') }}</button>
            <button class="lm-btn" @click="batchExport">{{ $t('导出所选') }}</button>
            <button class="lm-btn danger" @click="batchDelete">{{ $t('批量删除') }}</button>
          </template>
        </div>
        <div v-if="depCheck.errors.length" class="sv-dep-err" role="alert">
          <v-icon size="15">mdi-graph-outline</v-icon>
          <span>{{ depCheck.errors.map(e => e.message).join('；') }}</span>
        </div>
        <div v-if="loading" class="sc-empty">{{ $t('正在加载…') }}</div>
        <div v-else-if="!filtered.length" class="sc-empty">
          {{ tasks.length ? $t('没有匹配的任务') : $t('暂无自动化，点击右上角新建或从模板创建') }}</div>
        <div v-else class="sv-grid">
          <div v-for="(task,i) in filtered" :key="task.id" class="sv-card sc-card hoverable sc-rise"
               :style="{'--i':Math.min(i,14)}">
            <div class="sv-card-head">
              <input type="checkbox" :checked="checked.has(task.id)" @change="toggleCheck(task.id, $event.target.checked)">
              <span class="sc-dot" :class="{pulse:task.last_status==='awaiting_approval'}"
                    :style="{background:statusOf(task.last_status).color}"
                    :title="$t(statusOf(task.last_status).label)"></span>
              <span class="sv-card-name" @click="openEdit(task)">{{ task.name }}</span>
              <v-icon v-if="task.payload.spec.important" size="14" color="var(--warning)">mdi-star</v-icon>
              <label class="sc-switch" :title="task.enabled ? $t('停用') : $t('启用')">
                <input type="checkbox" :checked="task.enabled" @change="toggle(task, $event.target.checked)"><i></i>
              </label>
            </div>
            <div class="sv-card-meta">
              <span class="sc-tag" :style="{color:groupColor(task.payload.spec.group),
                borderColor:groupColor(task.payload.spec.group)+'66',
                background:groupColor(task.payload.spec.group)+'1a'}">
                {{ task.payload.spec.group || $t('未分组') }}</span>
              <span class="sc-tag">{{ scheduleSummary(task) }}</span>
              <span v-if="task.payload.spec.danger_level==='high'" class="sc-tag danger">{{ $t('高危') }}</span>
              <span v-if="task.payload.spec.edges?.length" class="sc-tag"
                :title="$t('按 DAG 边依赖执行，不按步骤顺序')">{{ $t('DAG {0} 边', [task.payload.spec.edges.length]) }}</span>
              <span v-if="isExternalDraft(task)" class="sc-tag warn"
                :title="$t('外部草稿未审查：预授权已剥除，在编辑器确认后才能启用')">{{ $t('外部草稿待审查') }}</span>
            </div>
            <div class="sv-card-line">
              <span>{{ $t('目标') }}：{{ targetSummary(task) }}</span>
            </div>
            <div class="sv-card-line">
              <span>{{ $t('动作') }}：{{ stepSummary(task) }}</span>
            </div>
            <div class="sv-card-line">
              <span v-if="task.enabled && task.next_run_at" :title="dualTitle(task)">
                {{ $t('下次') }} {{ dualOf(task)?.taskText }}
                <span v-if="dualOf(task) && !dualOf(task).sameZone" class="muted">
                  {{ $t('本机 {0}', [dualOf(task).localText]) }}</span>
                <span class="sc-count">{{ fmtCountdownSec(task.next_run_at, now) }}</span></span>
              <span v-else class="muted">{{ task.enabled ? $t('无下次排期') : $t('已停用') }}</span>
              <span v-if="task.last_run_at" class="sv-last">
                {{ $t('上次') }} <span :style="{color:statusOf(task.last_status).color}">
                  {{ $t(statusOf(task.last_status).label) }}</span></span>
            </div>
            <div class="sv-card-actions">
              <button class="lm-btn ghost" @click="runNow(task)"><v-icon size="14">mdi-play</v-icon>{{ $t('立即执行') }}</button>
              <button class="lm-btn ghost" @click="dryRun(task)"><v-icon size="14">mdi-play-circle-outline</v-icon>{{ $t('模拟') }}</button>
              <button class="lm-btn ghost" @click="openEdit(task)"><v-icon size="14">mdi-pencil-outline</v-icon>{{ $t('编辑') }}</button>
              <span class="sp"></span>
              <button class="lm-icon-btn" :title="$t('执行历史')" @click="openHistory(task)"><v-icon size="15">mdi-history</v-icon></button>
              <button class="lm-icon-btn" :title="$t('版本历史')" @click="openVersions(task)"><v-icon size="15">mdi-restore</v-icon></button>
              <button class="lm-icon-btn" :title="$t('另存为模板')" @click="saveAsTemplate(task)"><v-icon size="15">mdi-clipboard-text-outline</v-icon></button>
              <button class="lm-icon-btn" :title="$t('删除（进回收站）')" @click="remove(task)"><v-icon size="15">mdi-delete-outline</v-icon></button>
            </div>
          </div>
        </div>
      </div>

      <!-- 编辑器 -->
      <ScheduleEditor v-else-if="tab==='editor' && draft" :key="editorKey" :draft="draft"
        :assets="assets" :tasks="tasks" @save="previewSave" @dry="dryRun(draft)" @cancel="tab='tasks'" />
      <div v-else-if="tab==='editor'" class="sc-empty">
        {{ $t('选择一个任务编辑，或新建任务') }}
        <div style="margin-top:12px"><button class="lm-btn primary" @click="openNew">
          <v-icon size="15">mdi-plus</v-icon>{{ $t('新建任务') }}</button></div>
      </div>

      <ScheduleHistory v-else-if="tab==='history'" ref="historyRef" :tasks="tasks"
        :initial-task-id="historyTaskId" :initial-run-id="historyRunId"
        @toast="emit('toast', $event)" @refresh="load" @edit-task="openTaskById" />
      <ScheduleCalendar v-else-if="tab==='calendar'" ref="calendarRef" :tasks="tasks"
        @toast="emit('toast', $event)" @refresh="load" @open-task="openTaskById" />
      <ScheduleTemplates v-else-if="tab==='templates'" ref="templatesRef" :tasks="tasks"
        @toast="emit('toast', $event)" @refresh="load" @use-template="useTemplate" />
      <ScheduleHealth v-else-if="tab==='health'" ref="healthRef"
        @toast="emit('toast', $event)" @open-task="openTaskById" />
      <AutomationCenter v-else-if="tab==='center'" ref="centerRef" :tasks="tasks"
        :assets="assets" @toast="emit('toast', $event)" @open-task="openTaskById"
        @retry-task="retryFailed" @adopt-suggestion="adoptSuggestion"
        @save-dag="saveDagAsTask" />
    </div>

    <ScheduleDialogs v-if="dialog" :mode="dialog" :task="dialogTask" :diff-rows="diffRows"
      :dry-result="dryResult" @close="dialog=''" @toast="emit('toast', $event)"
      @refresh="load" @confirm-save="confirmSave" />
  </div>
</template>
<script setup>
// 自动化右侧大页：任务/编辑器/历史/日历/模板/健康/自动化中心 七个子页。
// initialTaskId：任务 id 打开编辑器；'__new__' 新建；'__templates__' 模板子页。
import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import './schedule.css'
import ScheduleEditor from './ScheduleEditor.vue'
import ScheduleHistory from './ScheduleHistory.vue'
import ScheduleCalendar from './ScheduleCalendar.vue'
import ScheduleTemplates from './ScheduleTemplates.vue'
import ScheduleHealth from './ScheduleHealth.vue'
import ScheduleDialogs from './ScheduleDialogs.vue'
import AutomationCenter from './AutomationCenter.vue'
import { scheduleList, scheduleUpsert, scheduleDelete, scheduleRunNow, scheduleDryRun,
  scheduleExport, scheduleTemplateSave, scheduleMock, scheduleSummary, newSchedule,
  normalizeSchedule, draftToSchedule, fmtCountdownSec, runNowToast,
  validateScheduleDag, isExternalDraft, confirmExternalDraft } from '../../api/schedule.js'
import { takePendingDraft, sanitizeExternalDraft, takePendingIntent,
  markIntentConsumed } from '../../app-intent.js'
import { scheduleRetryFailed } from '../../api/schedule.js'
import { statusOf, groupColor, actionOf } from './schedule-meta.js'
import { detailedDiff, dualTimezone, checkDependencies } from './schedule-insights.js'
import { friendlyError } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ assets: { type: Array, default: () => [] },
  initialTaskId: { type: String, default: '' },
  initialDraft: { type: Object, default: null } })
const emit = defineEmits(['toast'])
const mock = scheduleMock
const TABS = [
  { v: 'tasks', label: '任务', icon: 'mdi-format-list-checks' },
  { v: 'editor', label: '编辑器', icon: 'mdi-pencil-outline' },
  { v: 'history', label: '历史', icon: 'mdi-history' },
  { v: 'calendar', label: '日历', icon: 'mdi-calendar' },
  { v: 'templates', label: '模板', icon: 'mdi-clipboard-text-outline' },
  { v: 'health', label: '健康', icon: 'mdi-pulse' },
  { v: 'center', label: '自动化中心', icon: 'mdi-robot-outline' },
]
const tab = ref('tasks')
const tasks = ref([]), loading = ref(true)
const query = ref(''), groupFilter = ref(''), stateFilter = ref('')
const checked = ref(new Set())
const draft = ref(null), original = ref(null), editorKey = ref(0)
const dialog = ref(''), dialogTask = ref(null), diffRows = ref([]), dryResult = ref(null)
const historyTaskId = ref('')
const historyRunId = ref('')
const historyRef = ref(null), calendarRef = ref(null), templatesRef = ref(null), healthRef = ref(null), centerRef = ref(null)
const now = ref(Date.now())
let timer = null

const groups = computed(() => [...new Set(tasks.value.map(t => t.payload.spec.group || ''))])
const filtered = computed(() => {
  const q = query.value.trim().toLowerCase()
  return tasks.value.filter(task => {
    if (groupFilter.value && (task.payload.spec.group || '') !== groupFilter.value) return false
    if (stateFilter.value === 'enabled' && !task.enabled) return false
    if (stateFilter.value === 'disabled' && task.enabled) return false
    if (stateFilter.value === 'failed' && task.last_status !== 'failed') return false
    if (q && !`${task.name} ${task.payload.spec.group} ${targetSummary(task)}`.toLowerCase().includes(q)) return false
    return true
  }).sort((a, b) => (b.payload.spec.important - a.payload.spec.important) ||
    ((a.next_run_at || Infinity) - (b.next_run_at || Infinity)))
})
const depCheck = computed(() => checkDependencies(tasks.value))
const dualOf = (task) => dualTimezone(task.next_run_at,
  task.tz_name || task.payload.spec.schedule.timezone, now.value)
const dualTitle = (task) => { const d = dualOf(task); return d
  ? $t('任务时区 {0} {1} · 本机时区 {2} {3}',
    [d.taskTz, d.taskText, d.localTz, d.localText]) : '' }
const targetSummary = (task) =>
  task.payload.spec.targets.map(t => t.label || t.host || t.type).join('、') || '—'
const stepSummary = (task) =>
  task.payload.spec.steps.map(s => s.name || $t(actionOf(s.action).label)).join(' → ') || '—'

async function load() {
  loading.value = true
  try { tasks.value = (await scheduleList() || []).map(normalizeSchedule) }
  catch (e) { emit('toast', friendlyError(e)) }
  finally { loading.value = false }
}
function refreshAll() {
  load()
  historyRef.value?.refresh(); calendarRef.value?.refresh()
  templatesRef.value?.refresh(); healthRef.value?.refresh(); centerRef.value?.refresh()
}
function openNew() {
  original.value = null
  draft.value = reactive(newSchedule())
  editorKey.value++
  tab.value = 'editor'
}
function openEdit(task) {
  original.value = normalizeSchedule(task)
  draft.value = reactive(normalizeSchedule(task))
  editorKey.value++
  tab.value = 'editor'
}
function openTaskById(id) {
  const task = tasks.value.find(t => t.id === id)
  if (task) openEdit(task)
}
function adoptSuggestion({ taskId }) {
  // 动态学习建议采纳：patch 已由自动化中心复制，这里只带入编辑器由用户确认保存
  openTaskById(taskId)
}
function openHistory(task) { historyTaskId.value = task.id; tab.value = 'history' }
function retryFailed(id) {
  // 运行中心失败行：进历史页用四按钮重试失败目标，不整任务重跑
  historyTaskId.value = id; tab.value = 'history'
  emit('toast', $t('已定位到该自动化的执行历史，请对失败目标重试'))
}
async function retryRunIntent(intent) {
  try {
    const r = await scheduleRetryFailed(intent.target.runId)
    emit('toast', runNowToast(r, intent.payload?.taskName || ''))
    historyTaskId.value = intent.target.taskId || ''
    historyRunId.value = intent.target.runId || ''
    tab.value = 'history'
    await load()
  } catch (e) { emit('toast', friendlyError(e)) }
}
function openVersions(task) { dialogTask.value = task; dialog.value = 'versions' }
function useTemplate(tpl) {
  original.value = null
  const s = normalizeSchedule(tpl.schedule)
  s.id = ''
  s.name = tpl.name
  draft.value = reactive(s)
  editorKey.value++
  tab.value = 'editor'
  emit('toast', $t('已套用模板「{0}」，选好目标后保存', [tpl.name]))
}
function previewSave() {
  // R01 保存前校验：DAG 不通过（环/悬空边/不可表达条件）不进保存确认
  const v = validateScheduleDag(draft.value)
  if (!v.ok) { emit('toast', $t('编排校验未通过，未保存：{0}', [v.errors[0]])); return }
  // R02 启用外部草稿须重新确认：预授权已被剥除，启用即按当前
  // 审查内容生效，用户自己勾选的预授权从这次保存起才算数。
  if (isExternalDraft(draft.value) && draft.value.enabled
      && !confirm($t('这是外部草稿（场景/AI/DAG），携带的预授权已被剥除。确认已审查目标与危险动作，并按当前设置启用？')))
    return
  diffRows.value = detailedDiff(original.value || {}, draft.value)
  if (original.value && !diffRows.value.length) { emit('toast', $t('没有变更')); return }
  dialog.value = 'diff'
}
async function confirmSave() {
  try {
    const v = validateScheduleDag(draft.value)
    if (!v.ok) { emit('toast', $t('编排校验未通过，未保存：{0}', [v.errors[0]])); return }
    // 审查确认启用后才清除外部草稿标记；停用保存保留标记与剥除
    if (isExternalDraft(draft.value) && draft.value.enabled)
      confirmExternalDraft(draft.value)
    const saved = await scheduleUpsert(JSON.parse(JSON.stringify(draft.value)))
    emit('toast', $t('已保存「{0}」', [draft.value.name]) + (mock ? $t('（浏览器模拟）') : ''))
    dialog.value = ''
    await load()
    const task = tasks.value.find(t => t.id === (saved?.id || draft.value.id))
    if (task) { original.value = normalizeSchedule(task); draft.value = reactive(normalizeSchedule(task)); editorKey.value++ }
    tab.value = 'tasks'
  } catch (e) { emit('toast', friendlyError(e)) }
}
async function dryRun(task) {
  dialog.value = 'dry'; dryResult.value = null
  try { dryResult.value = await scheduleDryRun(JSON.parse(JSON.stringify(task))) }
  catch (e) { emit('toast', friendlyError(e)); dialog.value = '' }
}
async function toggle(task, enabled) {
  // R02 外部草稿不能在列表页直接启用绕过审查，进编辑器确认
  if (enabled && isExternalDraft(task)) {
    emit('toast', $t('外部草稿须先在编辑器审查目标与危险动作，确认后才能启用'))
    openEdit(task)
    return
  }
  try {
    await scheduleUpsert({ ...task, enabled })
    emit('toast', enabled ? $t('已启用「{0}」', [task.name]) : $t('已停用「{0}」', [task.name]))
    load()
  } catch (e) { emit('toast', friendlyError(e)); load() }
}
async function runNow(task) {
  try {
    const run = await scheduleRunNow(task.id)
    emit('toast', runNowToast(run, task.name))
    load()
  } catch (e) { emit('toast', friendlyError(e)) }
}
async function remove(task) {
  try {
    await scheduleDelete(task.id)
    emit('toast', $t('「{0}」已移入回收站', [task.name]))
    load()
  } catch (e) { emit('toast', friendlyError(e)) }
}
async function saveAsTemplate(task) {
  try {
    await scheduleTemplateSave(task.id, '')
    emit('toast', $t('「{0}」已另存为模板', [task.name]))
  } catch (e) { emit('toast', friendlyError(e)) }
}
function toggleCheck(id, on) {
  const next = new Set(checked.value)
  if (on) next.add(id); else next.delete(id)
  checked.value = next
}
async function batchToggle(enabled) {
  try {
    const chosen = tasks.value.filter(t => checked.value.has(t.id))
    // R02 批量启用跳过未审查的外部草稿，不绕过逐个确认
    const blocked = enabled ? chosen.filter(t => isExternalDraft(t)) : []
    for (const task of chosen.filter(t => !blocked.includes(t)))
      await scheduleUpsert({ ...task, enabled })
    if (blocked.length)
      emit('toast', $t('{0} 个外部草稿未批量启用，须逐个在编辑器审查确认', [blocked.length]))
    if (!blocked.length)
      emit('toast', enabled ? $t('已批量启用') : $t('已批量停用'))
    checked.value = new Set(); load()
  } catch (e) { emit('toast', friendlyError(e)) }
}
async function batchDelete() {
  try {
    for (const id of checked.value) await scheduleDelete(id)
    emit('toast', $t('已移入回收站'))
    checked.value = new Set(); load()
  } catch (e) { emit('toast', friendlyError(e)) }
}
async function batchExport() {
  try {
    const json = await scheduleExport([...checked.value])
    await navigator.clipboard.writeText(typeof json === 'string' ? json : JSON.stringify(json, null, 2))
    emit('toast', $t('所选任务 JSON 已复制'))
  } catch (e) { emit('toast', friendlyError(e)) }
}
function applyInitial(id) {
  if (!id) return
  if (id === '__new__') openNew()
  else if (id === '__templates__') tab.value = 'templates'
  else openTaskById(id)
}
// 外部预填草稿通道：initialDraft prop / pending-draft / 意图事件。
// 草稿恒停用未授权，进编辑器由用户确认后才保存启用。
function applyDraft(raw) {
  const clean = sanitizeExternalDraft(raw)
  if (!clean) return false
  let task
  try {
    // draftToSchedule 是权威入口：递归剥预授权 + DAG 校验（R01/R02）
    task = draftToSchedule(clean)
  } catch (e) {
    emit('toast', $t('草稿编排校验未通过，未带入：{0}', [friendlyError(e)]))
    return false
  }
  takePendingDraft() // 同一份草稿已由 prop/意图带入，清 pending 防重挂载重复带入
  original.value = null
  draft.value = reactive(task)
  editorKey.value++
  tab.value = 'editor'
  emit('toast', $t('草稿已带入编辑器（停用未授权，确认目标与危险动作后保存）'))
  return true
}
async function saveDagAsTask(dagDraft) {
  try {
    const task = draftToSchedule(dagDraft)
    const saved = await scheduleUpsert(JSON.parse(JSON.stringify(task)))
    await load()
    const hit = tasks.value.find(t => t.id === (saved?.id || task.id))
      || tasks.value.find(t => t.name === task.name)
    emit('toast', $t('已保存为停用任务「{0}」，确认后在编辑器启用', [task.name]))
    if (hit) openEdit(hit)
    else { original.value = null; draft.value = reactive(task); editorKey.value++; tab.value = 'editor' }
  } catch (e) { emit('toast', friendlyError(e)) }
}
function applySceneIntent(intent) {
  if (!intent) return false
  if (intent.kind === 'open-automation-draft' && intent.payload?.draft)
    return applyDraft(intent.payload.draft)
  if (intent.kind === 'open-run') {
    if (intent.payload?.editTask) { openTaskById(intent.target.taskId); return true }
    historyTaskId.value = intent.target.taskId || ''
    historyRunId.value = intent.target.runId || ''
    tab.value = 'history'
    return true
  }
  if (intent.kind === 'retry-run' && intent.target.runId) {
    retryRunIntent(intent)
    return true
  }
  return false
}
function onIntent(e) {
  if (applySceneIntent(e.detail?.intent)) e.detail.ack?.()
}
watch(() => props.initialTaskId, applyInitial)
watch(() => props.initialDraft, (d) => { if (d) applyDraft(d) })
onMounted(async () => {
  addEventListener('lmdesk:intent', onIntent)
  await load()
  const pendingIntent = takePendingIntent(
    { kinds: ['open-run', 'retry-run'] })
  if (pendingIntent && markIntentConsumed(pendingIntent.id))
    applySceneIntent(pendingIntent)
  else if (props.initialDraft) applyDraft(props.initialDraft)
  else if (props.initialTaskId) applyInitial(props.initialTaskId)
  else {
    const pending = takePendingDraft()
    if (pending) applyDraft(pending)
  }
  timer = setInterval(() => { now.value = Date.now() }, 1000)
})
onUnmounted(() => { clearInterval(timer); removeEventListener('lmdesk:intent', onIntent) })
defineExpose({ refresh: refreshAll })
</script>
<style scoped>
.sv{display:flex;flex-direction:column;height:100%;min-height:0;font-size:12.5px}
.sv-toolbar{display:flex;align-items:center;gap:8px;padding:8px 12px;border-bottom:1px solid var(--border-soft);flex:none}
.sv-title{font-size:14px;font-weight:650}
.sp{flex:1}
.sv-tabs{display:flex;gap:2px;padding:0 12px;border-bottom:1px solid var(--border-soft);flex:none}
.sv-tabs button{display:inline-flex;align-items:center;gap:5px;padding:7px 12px;font-size:13px;
  color:var(--muted);border-bottom:2px solid transparent;transition:color .15s}
.sv-tabs button:hover{color:var(--text)}
.sv-tabs button.on{color:var(--text);font-weight:600;border-bottom-color:var(--text)}
.sv-tab-n{font-size:11px;background:var(--surface-2);border-radius:8px;padding:0 6px}
.sv-body{flex:1;min-height:0;display:flex;flex-direction:column}
.sv-tasks{flex:1;overflow:auto;padding:12px}
.sv-tools{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin-bottom:12px}
.sv-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(330px,1fr));gap:12px}
.sv-card{padding:12px 14px;display:flex;flex-direction:column;gap:7px}
.sv-card-head{display:flex;align-items:center;gap:8px}
.sv-card-name{flex:1;min-width:0;font-weight:650;font-size:13px;cursor:pointer;
  white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.sv-card-name:hover{color:var(--primary)}
.sv-card-meta{display:flex;gap:6px;flex-wrap:wrap}
.sv-card-line{color:var(--muted);font-size:12px;display:flex;gap:8px;
  white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.sv-last{margin-left:auto}
.sv-card-actions{display:flex;align-items:center;gap:2px;border-top:1px solid var(--border-soft);padding-top:8px}
.lm-btn.ghost{padding:4px 8px}
.sv-dep-err{display:flex;align-items:center;gap:8px;padding:8px 12px;
  margin-bottom:12px;border-radius:8px;font-size:12.5px;color:var(--danger);
  background:color-mix(in srgb,var(--danger) 9%,transparent)}
</style>
