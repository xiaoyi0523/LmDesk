<template>
  <div class="sp">
    <div class="sp-head">
      <span class="sp-title"><v-icon size="16">mdi-clock-outline</v-icon>{{ $t('定时任务') }}</span>
      <span v-if="mock" class="sc-tag warn">{{ $t('模拟') }}</span>
      <button class="lm-icon-btn" :title="$t('刷新')" @click="load"><v-icon size="15">mdi-refresh</v-icon></button>
    </div>
    <div class="sp-search sc-search">
      <v-icon size="15">mdi-magnify</v-icon>
      <input v-model="query" class="lm-input" :placeholder="$t('搜索任务名称 / 分组')">
    </div>
    <div class="sp-summary">
      <span>{{ $t('共 {0} 个', [tasks.length]) }}</span>
      <span class="sc-dot" style="background:var(--success)"></span>
      <span>{{ $t('启用 {0}', [enabledCount]) }}</span>
      <span v-if="failedCount" class="sp-failed">
        <span class="sc-dot pulse" style="background:var(--danger)"></span>{{ $t('最近失败 {0}', [failedCount]) }}
      </span>
    </div>
    <div class="sp-list">
      <div v-if="loading" class="sc-empty">{{ $t('正在加载…') }}</div>
      <div v-else-if="!groups.length" class="sc-empty">
        {{ query ? $t('没有匹配的任务') : $t('暂无定时任务，点击下方新建') }}
      </div>
      <template v-for="g in groups" :key="g.name">
        <div class="sp-group">
          <span class="sc-dot" :style="{background:groupColor(g.name)}"></span>
          {{ g.name || $t('未分组') }}<span class="sp-group-n">{{ g.tasks.length }}</span>
        </div>
        <div v-for="(task, i) in g.tasks" :key="task.id" class="sp-card sc-card hoverable sc-rise"
             :style="{'--i':i}" @click="emit('open', task.id)">
          <div class="sp-row">
            <span class="sc-dot" :class="{pulse:task.last_status==='running' || task.last_status==='awaiting_approval'}"
                  :style="{background:statusOf(task.last_status).color}"
                  :title="$t(statusOf(task.last_status).label)"></span>
            <span class="sp-name">{{ task.name }}</span>
            <v-icon v-if="task.payload.spec.important" size="13" color="var(--warning)">mdi-star</v-icon>
            <label class="sc-switch" :title="task.enabled ? $t('停用') : $t('启用')" @click.stop>
              <input type="checkbox" :checked="task.enabled" @change="toggle(task, $event.target.checked)"><i></i>
            </label>
          </div>
          <div class="sp-meta">
            <span>{{ scheduleSummary(task) }}</span>
            <span v-if="task.enabled && task.next_run_at" class="sp-next">
              {{ $t('下次') }} <span class="sc-count">{{ fmtCountdownSec(task.next_run_at, now) }}</span>
            </span>
            <span v-else-if="!task.enabled" class="sp-off">{{ $t('已停用') }}</span>
          </div>
          <div v-if="task.last_run_at" class="sp-meta">
            <span>{{ $t('上次 {0}', [fmtTimeSec(task.last_run_at)]) }}</span>
            <span :style="{color:statusOf(task.last_status).color}">{{ $t(statusOf(task.last_status).label) }}</span>
          </div>
        </div>
      </template>
    </div>
    <div class="sp-foot">
      <button class="lm-btn primary sp-new" @click="emit('open', '__new__')">
        <v-icon size="15">mdi-plus</v-icon>{{ $t('新建任务') }}
      </button>
      <button class="lm-btn" @click="emit('open', '__templates__')">
        <v-icon size="15">mdi-clipboard-text-outline</v-icon>{{ $t('模板') }}
      </button>
    </div>
    <div class="sp-note">{{ mock ? $t('浏览器预览为模拟数据，桌面端走真调度') : $t('点击任务打开详情，开关即时启停') }}</div>
  </div>
</template>
<script setup>
// rail 定时任务面板：搜索/分组/启停/最近结果/下次倒计时，底部新建与模板。
// emit open(taskId) 打开右侧页；open('__new__') 新建；open('__templates__') 模板子页。
import { computed, onMounted, onUnmounted, ref } from 'vue'
import './schedule.css'
import { scheduleList, scheduleUpsert, scheduleMock, scheduleSummary,
  fmtCountdownSec, fmtTimeSec, normalizeSchedule } from '../../api/schedule.js'
import { statusOf, groupColor } from './schedule-meta.js'
import { friendlyError } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

defineProps({ assets: { type: Array, default: () => [] } })
const emit = defineEmits(['open', 'toast'])
const mock = scheduleMock
const tasks = ref([])
const query = ref('')
const loading = ref(true)
const now = ref(Date.now())
let timer = null

const enabledCount = computed(() => tasks.value.filter(t => t.enabled).length)
const failedCount = computed(() => tasks.value.filter(t => t.last_status === 'failed').length)
const groups = computed(() => {
  const q = query.value.trim().toLowerCase()
  const map = new Map()
  for (const raw of tasks.value) {
    const task = normalizeSchedule(raw)
    const group = task.payload.spec.group || ''
    if (q && !`${task.name} ${group}`.toLowerCase().includes(q)) continue
    if (!map.has(group)) map.set(group, [])
    map.get(group).push(task)
  }
  return [...map.entries()]
    .map(([name, list]) => ({ name, tasks: list.sort((a, b) =>
      (b.payload.spec.important - a.payload.spec.important) ||
      ((a.next_run_at || Infinity) - (b.next_run_at || Infinity))) }))
    .sort((a, b) => a.name.localeCompare(b.name))
})

async function load() {
  loading.value = true
  try { tasks.value = await scheduleList() || [] }
  catch (e) { emit('toast', friendlyError(e)) }
  finally { loading.value = false }
}
async function toggle(task, enabled) {
  const prev = task.enabled
  task.enabled = enabled
  try {
    await scheduleUpsert({ ...task, enabled })
    emit('toast', enabled ? $t('已启用「{0}」', [task.name]) : $t('已停用「{0}」', [task.name]))
    load()
  } catch (e) { task.enabled = prev; emit('toast', friendlyError(e)) }
}
onMounted(() => { load(); timer = setInterval(() => { now.value = Date.now() }, 1000) })
onUnmounted(() => clearInterval(timer))
defineExpose({ refresh: load })
</script>
<style scoped>
.sp{display:flex;flex-direction:column;height:100%;min-height:0;font-size:12.5px}
.sp-head{display:flex;align-items:center;gap:6px;height:36px;flex:none;padding:0 6px 0 10px}
.sp-title{display:flex;align-items:center;gap:6px;font-weight:700;font-size:13px;margin-right:auto}
.sp-title .v-icon{color:var(--primary)}
.sp-search{flex:none;margin:0 8px 6px}
.sp-summary{flex:none;display:flex;align-items:center;gap:6px;padding:0 10px 8px;
  color:var(--muted);font-size:11.5px}
.sp-failed{display:inline-flex;align-items:center;gap:5px;color:var(--danger)}
.sp-list{flex:1;overflow:auto;padding:0 6px 8px;display:flex;flex-direction:column;gap:6px}
.sp-group{display:flex;align-items:center;gap:6px;padding:8px 4px 0;
  font-size:11.5px;font-weight:600;color:var(--muted)}
.sp-group-n{margin-left:auto;font-weight:400}
.sp-card{padding:9px 10px;cursor:pointer}
.sp-row{display:flex;align-items:center;gap:7px}
.sp-name{flex:1;min-width:0;font-weight:650;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.sp-meta{display:flex;align-items:center;gap:8px;margin-top:5px;color:var(--muted);
  font-size:11px;font-variant-numeric:tabular-nums;white-space:nowrap;overflow:hidden}
.sp-next{margin-left:auto}
.sp-off{margin-left:auto}
.sp-foot{flex:none;display:flex;gap:6px;padding:8px;border-top:1px solid var(--border-soft)}
.sp-new{flex:1;height:32px;justify-content:center}
.sp-note{flex:none;padding:0 8px 9px;color:var(--muted);font-size:10.5px;text-align:center}
</style>
