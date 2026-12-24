<template>
  <div class="rh-panel">
    <div class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-clipboard-check-outline</v-icon>{{ $t('一键巡检') }}
        <span class="sp"></span>
        <span class="rh-sub">{{ $t('只读采集；单台超时不影响整份报告') }}</span>
      </div>
      <div class="rh-toolbar">
        <label class="rh-label">{{ $t('项目') }}
          <select v-model="projectId" class="lm-input">
            <option v-for="p in projects" :key="p" :value="p">{{ p }}</option>
          </select>
        </label>
        <label class="rh-label">{{ $t('环境') }}
          <select v-model="env" class="lm-input">
            <option value="">{{ $t('全部') }}</option>
            <option v-for="e in envs" :key="e" :value="e">{{ e }}</option>
          </select>
        </label>
        <label class="rh-label">{{ $t('并发上限') }}
          <input v-model.number="concurrency" type="number" min="1" max="16" class="lm-input narrow">
        </label>
        <label class="rh-label">{{ $t('单项超时秒') }}
          <input v-model.number="timeoutSecs" type="number" min="1" max="120" class="lm-input narrow">
        </label>
        <button class="lm-btn primary" :disabled="running || !selectedItems.length" @click="run('manual')">
          {{ running ? $t('巡检中…') : `${$t('手动巡检')}（${selectedItems.length} ${$t('项')}）` }}
        </button>
        <label class="rh-label">
          <input v-model="schedule.enabled" type="checkbox"> {{ $t('计划巡检') }}
        </label>
        <label v-if="schedule.enabled" class="rh-label">{{ $t('间隔分钟') }}
          <input v-model.number="schedule.intervalMins" type="number" min="1" class="lm-input narrow">
        </label>
        <span v-if="schedule.enabled" class="rh-sub">{{ $t('下次') }} {{ nextDueText }}</span>
      </div>
      <div v-if="error" class="rh-note" style="margin-top:8px">{{ error }}</div>
    </div>

    <div v-if="result" class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-file-chart-outline</v-icon>
        {{ $t('巡检报告') }} {{ result.report.id }}
        <span class="rh-tag">{{ result.report.trigger === 'scheduled' ? $t('计划巡检') : $t('手动巡检') }}</span>
        <span class="sp"></span>
        <button class="lm-btn" @click="copyMarkdown">{{ $t('复制脱敏 Markdown') }}</button>
        <button class="lm-btn" @click="downloadMarkdown">{{ $t('导出 Markdown') }}</button>
      </div>
      <div class="rh-note" style="margin-bottom:8px">{{ result.summary }}</div>
      <div class="lm-grid-wrap rh-scroll">
        <table class="lm-grid">
          <thead><tr>
            <th>{{ $t('检查项') }}</th><th>{{ $t('目标') }}</th><th>{{ $t('采样时间') }}</th>
            <th>{{ $t('实际值') }}</th><th>{{ $t('阈值') }}</th>
            <th>{{ $t('状态') }}</th><th>{{ $t('与上次对比') }}</th><th>{{ $t('详情') }}</th>
          </tr></thead>
          <tbody>
            <tr v-for="c in result.report.conclusions" :key="c.item_id">
              <td>{{ c.name }}</td>
              <td>{{ c.target_name }}<div class="rh-sub">{{ c.env }}</div></td>
              <td class="rh-mono">{{ c.sampled_at_ms ? fmtTime(c.sampled_at_ms) : '—' }}</td>
              <td>{{ c.actual == null ? '—' : c.actual.toFixed(1) + c.unit }}</td>
              <td>{{ c.warn_threshold }}{{ c.unit }}</td>
              <td><span class="rh-tag" :class="statusClass(c.status)">{{ statusLabel(c.status) }}</span></td>
              <td>{{ changeLabel(c.item_id) }}</td>
              <td>
                <span class="rh-sub">{{ $t(c.detail || '') }}</span>
                <button v-if="c.detail_ref" class="lm-btn" @click="$emit('open-detail', c)">{{ $t('查看') }}</button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div v-if="history.length" class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-history</v-icon>{{ $t('历史报告') }}
        <span class="sp"></span><span class="rh-sub">{{ history.length }} {{ $t('份（保留最近 20 份）') }}</span>
      </div>
      <div v-for="h in [...history].reverse()" :key="h.id" class="rh-kv">
        <span class="k">{{ h.id }} · {{ h.project_id }} {{ h.env }} · {{ h.trigger === 'scheduled' ? $t('计划') : $t('手动') }}</span>
        <span class="v">{{ fmtTime(h.finished_at_ms) }} · {{ problemCount(h) }} {{ $t('个问题') }}</span>
      </div>
    </div>
  </div>
</template>

<script setup>
// CHECK01-04：按项目/环境选检查项、并发上限与单项超时隔离、结论
// 全字段与未知状态分列、与上次对比、脱敏 Markdown、历史保留、
// 计划巡检与手动共用同一套规则（同一 evaluate 路径）。
import { ref, computed, onMounted, watch } from 'vue'
import { checkEvaluate, runChecks } from '../../api/roadmap-d.js'
import { guardGet, guardSet } from '../../api/guard-state.js'
import { scheduleUpsert, scheduleDelete, scheduleList } from '../../api/safety-tasks.js'
import { t as $t } from '../../locales/index.js'
import './roadmap-d.css'

const props = defineProps({
  // 检查项 [{id,name,project_id,env,target_id,target_name,metric,warn_threshold,fail_threshold,unit,detail_ref}]
  items: { type: Array, default: () => [] },
  // 采集器 (item) => Promise<observation>；缺省时全部标未采集，不编数据
  collector: { type: Function, default: null },
})
const emit = defineEmits(['finished', 'open-detail'])

const projectId = ref(props.items[0]?.project_id || '')
const env = ref('')
const concurrency = ref(4)
const timeoutSecs = ref(10)
const running = ref(false)
const error = ref('')
const result = ref(null)
const schedule = ref({ enabled: false, intervalMins: 60, lastRunMs: null })
const history = ref([])

const projects = computed(() => [...new Set(props.items.map((i) => i.project_id))])
const envs = computed(() => [...new Set(props.items.map((i) => i.env).filter(Boolean))])
const selectedItems = computed(() => props.items.filter(
  (i) => i.project_id === projectId.value && (!env.value || i.env === env.value)))
const nextDueText = computed(() => {
  if (!schedule.value.enabled) return ''
  const due = schedule.value.lastRunMs == null
    ? Date.now() : schedule.value.lastRunMs + schedule.value.intervalMins * 60000
  return new Date(due).toLocaleString()
})

onMounted(async () => {
  const saved = await guardGet('check_state', null).catch(() => null)
  history.value = saved?.history || []
  const schedules = await scheduleList().catch(() => [])
  const mine = (schedules || []).find((s) => s.id === 'check-scheduled')
  if (mine) schedule.value = { enabled: mine.enabled,
    intervalMins: mine.interval_minutes || 60, lastRunMs: mine.last_run_at ? mine.last_run_at * 1000 : null }
})
function fmtTime(ms) { return ms ? new Date(ms).toLocaleString() : '' }
function statusLabel(s) {
  return {
    ok: $t('正常'), warn: $t('警告'), fail: $t('异常'), not_collected: $t('未采集'),
    permission_denied: $t('权限不足'), offline: $t('离线'), unsupported: $t('不支持'), timeout: $t('超时'),
  }[s] || $t('未知')
}
function statusClass(s) {
  return s === 'ok' ? 'ok' : s === 'fail' ? 'bad' : 'warn'
}
function changeLabel(itemId) {
  const change = result.value?.diff.find((d) => d.item_id === itemId)?.change
  return { new: $t('新增'), persistent: $t('持续'), recovered: $t('已恢复'), unknown: $t('未知'), unchanged_ok: '-' }[change] || '-'
}
function problemCount(report) {
  return report.conclusions.filter((c) => c.status === 'warn' || c.status === 'fail').length
}

async function run(trigger) {
  if (running.value || !selectedItems.value.length) return
  running.value = true; error.value = ''
  try {
    const observations = props.collector
      ? await runChecks(selectedItems.value, concurrency.value, timeoutSecs.value * 1000, props.collector)
      : selectedItems.value.map((i) => ({
        item_id: i.id, sampled_at_ms: Date.now(), value: null,
        status: 'not_collected', detail: $t('未接入采集器'),
      }))
    const prev = [...history.value].reverse()
      .find((h) => h.project_id === projectId.value && h.env === (selectedItems.value[0]?.env || '')) || null
    result.value = await checkEvaluate(selectedItems.value, observations, prev, trigger)
    history.value = [...history.value, result.value.report].slice(-20)
    await guardSet('check_state', { history: history.value })
      .catch((e) => { error.value = String(e?.message || e) })
    schedule.value.lastRunMs = Date.now()
    emit('finished', result.value)
  } catch (e) {
    error.value = String(e?.message || e)
  } finally { running.value = false }
}

async function copyMarkdown() {
  try { await navigator.clipboard.writeText(result.value.markdown) } catch { /* 剪贴板不可用时静默 */ }
}
function downloadMarkdown() {
  const blob = new Blob([result.value.markdown], { type: 'text/markdown' })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url; a.download = `${result.value.report.id}.md`; a.click()
  URL.revokeObjectURL(url)
}

// 计划巡检（23）：后端自动化 check 动作真执行，前端只建/删计划
watch(() => [schedule.value.enabled, schedule.value.intervalMins], async () => {
  try {
    if (!schedule.value.enabled) { await scheduleDelete('check-scheduled').catch(() => {}); return }
    const targets = selectedItems.value
    await scheduleUpsert({
      id: 'check-scheduled', name: $t('计划巡检'), kind: 'interval',
      interval_minutes: Math.max(1, schedule.value.intervalMins || 60),
      hour: 0, minute: 0, weekday: 0, tz_offset_minutes: -new Date().getTimezoneOffset(),
      missed: 'run_once', concurrency: 'skip_if_running', notify_on_failure: true,
      enabled: true,
      payload: { action: 'check',
        target_asset_id: targets[0]?.target_id || null,
        thresholds: { cpu: 95, memory: 95, disk: 95 } },
    })
  } catch (e) { error.value = String(e?.message || e) }
})
</script>
