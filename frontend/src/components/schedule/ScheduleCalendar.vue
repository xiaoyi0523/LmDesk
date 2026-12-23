<template>
  <div class="scal">
    <div class="scal-tools">
      <button class="lm-icon-btn" :title="$t('上个月')" @click="moveMonth(-1)"><v-icon size="16">mdi-chevron-left</v-icon></button>
      <span class="scal-title">{{ $t('{0} 年 {1} 月', [cursor.getFullYear(), cursor.getMonth()+1]) }}</span>
      <button class="lm-icon-btn" :title="$t('下个月')" @click="moveMonth(1)"><v-icon size="16">mdi-chevron-right</v-icon></button>
      <button class="lm-btn" @click="goToday">{{ $t('回到本月') }}</button>
      <span class="sp"></span>
      <span class="sc-hint">{{ $t('拖拽一次性任务色块可改期，点击日期看当天排期') }}</span>
    </div>
    <div class="scal-week">
      <span v-for="w in WEEK" :key="w">{{ $t(w) }}</span>
    </div>
    <div class="scal-grid">
      <div v-for="(cell,i) in cells" :key="i" class="scal-cell sc-rise" :style="{'--i':Math.min(i,20)}"
           :class="{other:!cell.inMonth, today:cell.isToday, sel:selectedDay===cell.key,
                    'sc-drag-over':overDay===cell.key && dragEntry}"
           @click="selectedDay=cell.key"
           @dragover.prevent="overDay=cell.key" @dragleave="overDay=''" @drop.prevent="dropOn(cell)">
        <div class="scal-day">{{ cell.date.getDate() }}
          <span v-if="cell.entries.length>3" class="sc-tag warn">{{ $t('扎堆 {0}', [cell.entries.length]) }}</span>
        </div>
        <div v-for="e in cell.entries.slice(0,3)" :key="e.task_id+e.at" class="scal-chip"
             :style="{background:groupColor(e.group)+'26',borderColor:groupColor(e.group)+'66',color:groupColor(e.group)}"
             :draggable="e.kind==='once'" :title="chipTitle(e)"
             @dragstart="dragEntry=e" @dragend="dragEntry=null;overDay=''">
          <span class="mono">{{ timeOf(e.at) }}</span> {{ e.name }}
        </div>
        <div v-if="cell.entries.length>3" class="scal-more">{{ $t('还有 {0} 个…', [cell.entries.length-3]) }}</div>
      </div>
    </div>
    <div class="scal-detail sc-card">
      <div class="sc-section" style="margin:0">
        <v-icon size="16">mdi-calendar</v-icon>{{ $t('{0} 排期', [selectedDay]) }}
        <span class="sc-tag">{{ $t('{0} 个', [dayEntries.length]) }}</span></div>
      <div v-if="!dayEntries.length" class="sc-empty" style="padding:14px">{{ $t('当天没有排期') }}</div>
      <div v-for="(e,i) in dayEntries" :key="e.task_id+e.at" class="scal-row sc-rise" :style="{'--i':i}"
           @click="emit('open-task', e.task_id)">
        <span class="sc-dot" :style="{background:groupColor(e.group)}"></span>
        <span class="mono scal-row-time">{{ timeOf(e.at) }}</span>
        <span class="scal-row-name">{{ e.name }}</span>
        <v-icon v-if="e.important" size="13" color="var(--warning)">mdi-star</v-icon>
        <span class="sc-tag">{{ e.group || $t('未分组') }}</span>
        <span class="sc-tag">{{ $t(kindLabel(e.kind)) }}</span>
        <span v-if="!e.enabled" class="sc-tag">{{ $t('已停用') }}</span>
      </div>
    </div>
  </div>
</template>
<script setup>
// 日历月视图：任务色块（按分组色）、点击看当天、拖拽改期一次性任务、扎堆提示。
import { computed, onMounted, ref, watch } from 'vue'
import './schedule.css'
import { scheduleCalendar, scheduleUpsert, normalizeSchedule, msToSec } from '../../api/schedule.js'
import { groupColor, KIND_OPTIONS } from './schedule-meta.js'
import { friendlyError } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ tasks: { type: Array, default: () => [] } })
const emit = defineEmits(['toast', 'refresh', 'open-task'])
const WEEK = ['周日', '周一', '周二', '周三', '周四', '周五', '周六']
const cursor = ref(new Date(new Date().getFullYear(), new Date().getMonth(), 1))
const entries = ref([])
const dragEntry = ref(null), overDay = ref('')
const dayKey = (d) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
const selectedDay = ref(dayKey(new Date()))
const timeOf = (at) => {
  const d = new Date(at)
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}
const kindLabel = (k) => KIND_OPTIONS.find(x => x.v === k)?.label || k
const chipTitle = (e) => `${e.name} · ${timeOf(e.at)}${e.kind === 'once' ? ' · ' + $t('可拖拽改期') : ''}`

const cells = computed(() => {
  const first = new Date(cursor.value.getFullYear(), cursor.value.getMonth(), 1)
  const start = new Date(first)
  start.setDate(1 - first.getDay())
  const todayKey = dayKey(new Date())
  return Array.from({ length: 42 }, (_, i) => {
    const date = new Date(start)
    date.setDate(start.getDate() + i)
    const key = dayKey(date)
    return { date, key, inMonth: date.getMonth() === cursor.value.getMonth(),
      isToday: key === todayKey,
      entries: entries.value.filter(e => dayKey(new Date(e.at)) === key) }
  })
})
const dayEntries = computed(() =>
  entries.value.filter(e => dayKey(new Date(e.at)) === selectedDay.value)
    .sort((a, b) => a.at - b.at))

async function load() {
  const from = cells.value[0].date.getTime()
  const to = cells.value[41].date.getTime() + 86400000
  try { entries.value = await scheduleCalendar(from, to) || [] }
  catch (e) { emit('toast', friendlyError(e)) }
}
function moveMonth(delta) {
  cursor.value = new Date(cursor.value.getFullYear(), cursor.value.getMonth() + delta, 1)
}
function goToday() {
  cursor.value = new Date(new Date().getFullYear(), new Date().getMonth(), 1)
  selectedDay.value = dayKey(new Date())
}
async function dropOn(cell) {
  const entry = dragEntry.value
  dragEntry.value = null; overDay.value = ''
  if (!entry || entry.kind !== 'once') return
  const task = props.tasks.find(t => t.id === entry.task_id)
  if (!task) { emit('toast', $t('任务不存在，无法改期')); return }
  const old = new Date(entry.at)
  const next = new Date(cell.date)
  next.setHours(old.getHours(), old.getMinutes(), 0, 0)
  if (dayKey(next) === dayKey(old)) return
  const draft = normalizeSchedule(task)
  // 日历 entry.at 为毫秒，任务 run_at/anchor_at 为秒（S02）
  draft.payload.spec.schedule.run_at = msToSec(next.getTime())
  draft.anchor_at = msToSec(next.getTime())
  try {
    await scheduleUpsert(draft)
    emit('toast', $t('「{0}」已改期到 {1}', [entry.name, dayKey(next)]))
    selectedDay.value = cell.key
    await load(); emit('refresh')
  } catch (e) { emit('toast', friendlyError(e)) }
}
watch(cursor, load)
onMounted(load)
defineExpose({ refresh: load })
</script>
<style scoped>
.scal{display:flex;flex-direction:column;height:100%;min-height:0;padding:12px;overflow:auto}
.scal-tools{display:flex;align-items:center;gap:6px;margin-bottom:10px}
.scal-title{font-size:14px;font-weight:650;min-width:110px;text-align:center}
.sp{flex:1}
.scal-week{display:grid;grid-template-columns:repeat(7,1fr);gap:6px;margin-bottom:6px;
  color:var(--muted);font-size:11.5px;text-align:center}
.scal-grid{display:grid;grid-template-columns:repeat(7,1fr);gap:6px}
.scal-cell{min-height:86px;border:1px solid var(--border-soft);border-radius:8px;padding:6px;
  background:var(--surface);cursor:pointer;transition:border-color .15s,transform .15s}
.scal-cell:hover{transform:translateY(-1px);border-color:var(--primary)}
.scal-cell.other{opacity:.45}
.scal-cell.today{border-color:var(--primary)}
.scal-cell.sel{box-shadow:0 0 0 1px var(--primary);background:var(--primary-soft)}
.scal-day{display:flex;align-items:center;gap:6px;font-weight:650;font-size:12px;margin-bottom:5px}
.scal-chip{font-size:11px;line-height:1.5;padding:1px 6px;border-radius:4px;border:1px solid;
  margin-bottom:3px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.scal-chip[draggable="true"]{cursor:grab}
.scal-more{color:var(--muted);font-size:11px}
.scal-detail{margin-top:12px;padding:12px 14px}
.scal-row{display:flex;align-items:center;gap:8px;padding:7px 6px;border-radius:6px;cursor:pointer;font-size:12.5px}
.scal-row:hover{background:var(--hover)}
.scal-row-time{color:var(--muted)}
.scal-row-name{flex:1;min-width:0;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
</style>
