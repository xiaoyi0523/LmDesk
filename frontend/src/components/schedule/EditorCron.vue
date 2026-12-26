<template>
  <div>
    <div class="sc-section"><v-icon size="16">mdi-clock-outline</v-icon>{{ $t('调度方式') }}</div>
    <div class="ec-kinds">
      <button v-for="k in KIND_OPTIONS" :key="k.v" class="sc-chip" :class="{on:draft.kind===k.v}"
              @click="draft.kind = k.v">{{ $t(k.label || '') }}</button>
    </div>

    <template v-if="draft.kind==='cron'">
      <div class="ec-presets">
        <button v-for="p in presets" :key="p.expr" class="sc-chip"
                :class="{on:spec.schedule.cron===p.expr}" @click="setCron(p.expr)">{{ $t(p.label || '') }}</button>
      </div>
      <div class="sc-grid3">
        <LmField :label="$t('秒')"><select v-model="parts[0]" class="lm-input mono" @change="joinParts">
          <option value="*">{{ $t('每') }}{{ $t('秒') }}</option>
          <option v-for="v in range(0,59)" :key="v" :value="String(v)">{{ v }}</option></select></LmField>
        <LmField :label="$t('分钟')"><select v-model="parts[1]" class="lm-input mono" @change="joinParts">
          <option value="*">{{ $t('每分钟') }}</option>
          <option v-for="v in range(0,59)" :key="v" :value="String(v)">{{ v }}</option></select></LmField>
        <LmField :label="$t('小时')"><select v-model="parts[2]" class="lm-input mono" @change="joinParts">
          <option value="*">{{ $t('每小时') }}</option>
          <option v-for="v in range(0,23)" :key="v" :value="String(v)">{{ v }}</option></select></LmField>
        <LmField :label="$t('每月第几天')"><select v-model="parts[3]" class="lm-input mono" @change="joinParts">
          <option value="*">{{ $t('每天') }}</option>
          <option v-for="v in range(1,31)" :key="v" :value="String(v)">{{ v }}</option></select></LmField>
        <LmField :label="$t('月份')"><select v-model="parts[4]" class="lm-input mono" @change="joinParts">
          <option value="*">{{ $t('每月') }}</option>
          <option v-for="v in range(1,12)" :key="v" :value="String(v)">{{ v }}</option></select></LmField>
        <LmField :label="$t('星期')"><select v-model="parts[5]" class="lm-input mono" @change="joinParts">
          <option value="*">{{ $t('每天') }}</option>
          <option v-for="(w,i) in WEEK" :key="i" :value="String(i)">{{ $t(w) }}</option></select></LmField>
      </div>
      <LmField :label="$t('Cron 表达式')" :hint="$t('5 段（分 时 日 月 周）或 6 段含秒，支持 */n、a-b、a,b、JAN/MON 名称、2/5 步长')">
        <input v-model="spec.schedule.cron" class="lm-input mono" placeholder="0 3 * * *" @input="splitParts">
      </LmField>
      <div v-if="cronError" class="lm-msg warn">{{ $t('表达式不合法，请检查段数与取值') }}</div>
      <div v-else class="ec-next">
        <div class="ec-next-h"><v-icon size="14">mdi-timeline-clock-outline</v-icon>{{ $t('下次 5 次执行') }}</div>
        <div v-for="(t,i) in nextRuns" :key="t" class="ec-next-row sc-rise" :style="{'--i':i}">
          <span class="mono">{{ dualOf(t)?.taskText }}
            <span class="muted">{{ dualOf(t)?.taskTz }}</span></span>
          <span v-if="dualOf(t) && !dualOf(t).sameZone" class="mono muted">
            {{ $t('本机 {0}', [dualOf(t).localText]) }}</span>
          <span class="sc-count">{{ fmtCountdown(t) }}</span>
        </div>
      </div>
    </template>

    <template v-else-if="draft.kind==='interval'">
      <div class="sc-grid2">
        <LmField :label="$t('间隔')"><div class="ec-inline">
          <input v-model.number="intervalValue" type="number" min="1" class="lm-input" @input="applyInterval">
          <select v-model="intervalUnit" class="lm-input" style="width:auto" @change="applyInterval">
            <option value="minute">{{ $t('分钟') }}</option><option value="hour">{{ $t('小时') }}</option>
          </select></div></LmField>
        <LmField :label="$t('锚点时间')" :hint="$t('从锚点起按间隔推算，留空为保存时刻')">
          <input v-model="anchorLocal" type="datetime-local" class="lm-input" @change="applyAnchor"></LmField>
      </div>
    </template>

    <template v-else-if="draft.kind==='daily' || draft.kind==='weekly'">
      <div class="sc-grid2">
        <LmField v-if="draft.kind==='weekly'" :label="$t('星期')">
          <select v-model.number="draft.weekday" class="lm-input">
            <option v-for="(w,i) in WEEK" :key="i" :value="i">{{ $t(w) }}</option></select></LmField>
        <LmField :label="$t('执行时间')">
          <input v-model="timeLocal" type="time" class="lm-input" @change="applyTime"></LmField>
      </div>
    </template>

    <template v-else-if="draft.kind==='once'">
      <LmField :label="$t('执行时刻')" :hint="$t('跑完后自动停用')">
        <input v-model="runAtLocal" type="datetime-local" class="lm-input" @change="applyRunAt"></LmField>
    </template>

    <div class="sc-section" style="margin-top:16px"><v-icon size="16">mdi-cog-outline</v-icon>{{ $t('生效窗口与时区') }}</div>
    <div class="sc-grid3">
      <LmField :label="$t('随机抖动（秒）')" :hint="$t('避免整点扎堆')">
        <input v-model.number="spec.schedule.jitter_sec" type="number" min="0" class="lm-input"></LmField>
      <LmField :label="$t('生效开始')"><input v-model="activeFromLocal" type="date" class="lm-input" @change="applyActive"></LmField>
      <LmField :label="$t('生效结束')"><input v-model="activeToLocal" type="date" class="lm-input" @change="applyActive"></LmField>
    </div>
    <LmField :label="$t('限定星期')" :hint="$t('不选为不限')">
      <div class="ec-kinds">
        <button v-for="(w,i) in WEEK" :key="i" class="sc-chip"
                :class="{on:spec.schedule.weekdays.includes(i)}" @click="toggleWeekday(i)">{{ $t(w) }}</button>
      </div>
    </LmField>
    <div class="sc-grid2">
      <LmField :label="$t('时区')">
        <select v-model="spec.schedule.timezone" class="lm-input" @change="applyTimezone">
          <option value="">{{ $t('本机时区') }}</option>
          <option v-for="tz in TIMEZONES" :key="tz" :value="tz">{{ tz }} (UTC{{ tzOffsetLabel(tz) }})</option>
        </select></LmField>
      <LmField :label="$t('安静时段')">
        <label class="ec-check"><input v-model="spec.schedule.quiet_exempt" type="checkbox">
          {{ $t('要紧任务豁免安静时段') }}</label></LmField>
    </div>
  </div>
</template>
<script setup>
// 编辑器-调度：kind 五档、cron 可视化（预设+分段选择）+下次 5 次预览、
// 间隔锚点、生效窗口、星期限定、抖动、时区。直接改 draft（父级 reactive）。
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import './schedule.css'
import LmField from '../shared/LmField.vue'
import { scheduleNextRuns, nextCronRuns, parseCron, splitCronParts, joinCronParts,
  fmtCountdown, tzOffsetMinutes, tzOffsetLabel,
  secToMs, msToSec } from '../../api/schedule.js'
import { KIND_OPTIONS } from './schedule-meta.js'
import { dualTimezone } from './schedule-insights.js'
import { t as $t } from '../../locales/index.js'
import { useAsyncRequest } from '../../composables/use-async-request.js'

const props = defineProps({ draft: { type: Object, required: true } })
const draft = props.draft
const spec = computed(() => draft.payload.spec)
const WEEK = ['周日', '周一', '周二', '周三', '周四', '周五', '周六']
// 只存 IANA 名称：偏移随夏令时变，标签与缓存偏移都按当前日期算
// （tzOffsetLabel/tzOffsetMinutes）；后端按 tz_name 做 DST 墙钟求解。
const TIMEZONES = ['Asia/Shanghai', 'Asia/Tokyo', 'Europe/London',
  'Europe/Berlin', 'America/New_York', 'America/Los_Angeles', 'UTC']
const presets = [
  { label: '每分钟', expr: '* * * * *' }, { label: '每小时', expr: '0 * * * *' },
  { label: '每天凌晨 3 点', expr: '0 3 * * *' }, { label: '工作日 9 点', expr: '0 9 * * 1-5' },
  { label: '每周一 9 点', expr: '0 9 * * 1' }, { label: '每月 1 号', expr: '0 0 1 * *' },
]
const range = (a, b) => Array.from({ length: b - a + 1 }, (_, i) => a + i)
const parts = ref(['0', '0', '3', '*', '*', '*']) // [秒,分,时,日,月,周]
const hasSec = ref(false)
const nextRuns = ref([])
const dualOf = (ms) => dualTimezone(Math.floor(ms / 1000),
  spec.value.schedule.timezone || draft.tz_name)
const cronError = computed(() => draft.kind === 'cron' && !parseCron(spec.value.schedule.cron))

function splitParts() {
  const r = splitCronParts(spec.value.schedule.cron)
  if (r) { parts.value = r.parts; hasSec.value = r.hasSec }
}
function joinParts() {
  spec.value.schedule.cron = joinCronParts(parts.value, hasSec.value)
  // 秒位改成非 0 后表达式已升为 6 段，后续拼回保持 6 段
  hasSec.value = spec.value.schedule.cron.trim().split(/\s+/).length === 6
}
function setCron(expr) { spec.value.schedule.cron = expr; splitParts() }

// 异步预览走统一层防抖+序号：旧表达式的慢响应不得覆盖新预览
const previewReq = useAsyncRequest({ debounceMs: 300 })
watch(() => spec.value.schedule.cron, (expr) => {
  nextRuns.value = nextCronRuns(expr, 5)
  previewReq.debounced(async () => {
    const r = await scheduleNextRuns(expr, 5)
    if (Array.isArray(r) && r.length) nextRuns.value = r
  }).catch(() => { /* 本地预览已给出 */ })
}, { immediate: true })
onBeforeUnmount(() => previewReq.invalidate())

const intervalUnit = ref(draft.interval_minutes >= 60 && draft.interval_minutes % 60 === 0 ? 'hour' : 'minute')
const intervalValue = ref(intervalUnit.value === 'hour' ? draft.interval_minutes / 60 : draft.interval_minutes)
function applyInterval() {
  draft.interval_minutes = Math.max(1, intervalValue.value || 1) * (intervalUnit.value === 'hour' ? 60 : 1)
}
// 草稿时间字段为 Unix 秒，datetime-local 输入需毫秒换算（S02）
const toLocalInput = (sec) => {
  const ms = secToMs(sec)
  if (!ms) return ''
  const d = new Date(ms), p = (v) => String(v).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`
}
const anchorLocal = ref(toLocalInput(draft.anchor_at))
const runAtLocal = ref(toLocalInput(spec.value.schedule.run_at))
const activeFromLocal = ref(spec.value.schedule.active_from ? toLocalInput(spec.value.schedule.active_from).slice(0, 10) : '')
const activeToLocal = ref(spec.value.schedule.active_to ? toLocalInput(spec.value.schedule.active_to).slice(0, 10) : '')
const timeLocal = ref(`${String(draft.hour).padStart(2, '0')}:${String(draft.minute).padStart(2, '0')}`)
function applyAnchor() { draft.anchor_at = anchorLocal.value ? msToSec(new Date(anchorLocal.value).getTime()) : 0 }
function applyRunAt() { spec.value.schedule.run_at = runAtLocal.value ? msToSec(new Date(runAtLocal.value).getTime()) : 0 }
function applyActive() {
  spec.value.schedule.active_from = activeFromLocal.value ? msToSec(new Date(activeFromLocal.value + 'T00:00').getTime()) : 0
  spec.value.schedule.active_to = activeToLocal.value ? msToSec(new Date(activeToLocal.value + 'T23:59').getTime()) : 0
}
function applyTime() {
  const [h, m] = timeLocal.value.split(':').map(Number)
  draft.hour = h || 0; draft.minute = m || 0
}
function toggleWeekday(i) {
  const list = spec.value.schedule.weekdays
  const at = list.indexOf(i)
  if (at >= 0) list.splice(at, 1); else list.push(i)
}
function applyTimezone() {
  draft.tz_name = spec.value.schedule.timezone
  // 当前偏移缓存（含夏令时）；跨 DST 的执行时刻由后端按 tz_name 求解
  draft.tz_offset_minutes = tzOffsetMinutes(draft.tz_name)
    ?? -new Date().getTimezoneOffset()
}
onMounted(splitParts)
</script>
<style scoped>
.ec-kinds,.ec-presets{display:flex;flex-wrap:wrap;gap:6px;margin-bottom:12px}
.ec-inline{display:flex;gap:6px}
.ec-next{border:1px solid var(--border-soft);border-radius:8px;padding:10px 12px;background:var(--surface-2)}
.ec-next-h{display:flex;align-items:center;gap:5px;font-weight:600;font-size:12px;margin-bottom:6px}
.ec-next-h .v-icon{color:var(--primary)}
.ec-next-row{display:flex;justify-content:space-between;padding:3px 0;font-size:12.5px;
  border-top:1px dashed var(--border-soft)}
.ec-next-row:first-of-type{border-top:none}
.ec-check{display:flex;align-items:center;gap:6px;height:30px;cursor:pointer;font-size:12.5px}
</style>
