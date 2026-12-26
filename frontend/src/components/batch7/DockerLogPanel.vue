<template>
  <div class="log-view">
    <div class="log-tools">
      <div class="lm-seg range-seg">
        <button v-for="r in ranges" :key="r.key"
          :class="{ on: timeRange === r.key }"
          @click="emit('update:timeRange', r.key)">{{ $t(r.label) }}</button>
      </div>
      <input v-model="keyword" class="lm-input log-filter"
        :placeholder="$t('搜索定位日志')" @keyup.enter="locate(1)">
      <span v-if="keyword" class="muted">
        {{ matches.length ? (matchIdx + 1) + ' / ' + matches.length : $t('无匹配') }}</span>
      <button class="lm-icon-btn" :title="$t('上一个匹配')" :disabled="!matches.length"
        @click="locate(-1)"><v-icon size="15">mdi-chevron-up</v-icon></button>
      <button class="lm-icon-btn" :title="$t('下一个匹配')" :disabled="!matches.length"
        @click="locate(1)"><v-icon size="15">mdi-chevron-down</v-icon></button>
      <label><input type="checkbox" v-model="onlyMatches"> {{ $t('仅匹配') }}</label>
      <button class="lm-btn sm-btn" :title="paused ? $t('继续接收日志') : $t('暂停接收（缓冲不丢）')"
        @click="togglePause">
        <v-icon size="13">{{ paused ? 'mdi-play' : 'mdi-pause' }}</v-icon>
        {{ paused ? $t('继续') + (pendingCount ? ` (${pendingCount})` : '') : $t('暂停') }}
      </button>
      <label><input type="checkbox" v-model="wrap"> {{ $t('允许换行') }}</label>
      <label><input type="checkbox" v-model="follow" @change="reload"> {{ $t('实时跟随') }}</label>
      <label><input type="checkbox" v-model="stdout"> stdout</label>
      <label><input type="checkbox" v-model="stderr"> stderr</label>
      <input v-model.number="tail" type="number" class="lm-input mono"
        style="width:76px" :title="$t('tail 行数')">
      <label><input type="checkbox" v-model="showTime"> {{ $t('追加时间') }}</label>
      <label><input type="checkbox" v-model="lineNo"> {{ $t('显示行号') }}</label>
      <select v-model="compareId" class="lm-input compare-sel"
        :title="$t('并排对比的第二个容器')">
        <option value="">{{ $t('不对比') }}</option>
        <option v-for="c in otherContainers" :key="c.id" :value="c.id">
          {{ $t('对比') }} {{ c.name }}</option>
      </select>
      <button class="lm-btn sm-btn" @click="downloadLogs">
        <v-icon size="13">mdi-download</v-icon>{{ $t('下载日志') }}</button>
      <button class="lm-btn sm-btn" @click="emit('ask-ai', visibleLines.join('\n'))">
        <v-icon size="13">mdi-creation-outline</v-icon>{{ $t('问 AI 分析日志') }}</button>
      <button v-if="selection" class="lm-btn sm-btn"
        @click="emit('explain', selection)">
        <v-icon size="13">mdi-auto-fix</v-icon>{{ $t('解释选中日志') }}</button>
    </div>
    <div v-if="undated" class="log-note">
      {{ $t('{0} 行无时间戳，未按时间范围过滤', [undated]) }}</div>
    <div class="log-panes" :class="{ compare: !!compareId }">
      <div class="log-pane">
        <div v-if="compareId" class="log-pane-head">{{ container?.name }}</div>
        <div ref="bodyEl" class="log-body mono" :class="{ wrap }"
          @mouseup="selection = String(window.getSelection() || '').trim()">
          <div v-for="(l, i) in visibleLines" :key="i" class="log-row"
            :data-line="i"
            :class="{ hit: matches.includes(i), current: matches[matchIdx] === i }">
            <span v-if="lineNo" class="log-linenum">{{ i + 1 }}</span>
            <span :class="{ err: l.includes('ERROR') || l.includes('WARN') }">{{ l }}</span>
          </div>
          <div v-if="!visibleLines.length" class="muted">{{ $t('（无日志）') }}</div>
        </div>
      </div>
      <div v-if="compareId" class="log-pane">
        <div class="log-pane-head">{{ compareContainer?.name }}</div>
        <div class="log-body mono" :class="{ wrap }">
          <div v-for="(l, i) in compareVisible" :key="i" class="log-row">
            <span v-if="lineNo" class="log-linenum">{{ i + 1 }}</span>
            <span :class="{ err: l.includes('ERROR') || l.includes('WARN') }">{{ l }}</span>
          </div>
          <div v-if="!compareVisible.length" class="muted">{{ $t('（无日志）') }}</div>
        </div>
      </div>
    </div>
  </div>
</template>
<script setup>
import { ref, computed, watch, onUnmounted, nextTick } from 'vue'
import { rawOf } from '../../api/real.js'
import { dockerLogsStream, dockerTaskCancel, onDockerLogLine }
  from '../../api/remote-ext.js'
import { t as $t } from '../../locales/index.js'
import { friendlyError } from '../../utils/errors.js'
import { useAsyncRequest } from '../../composables/use-async-request.js'
import { createLogBuffer, rangeSince, filterLogsByRange, findLogMatches }
  from './docker-features.js'

const props = defineProps({
  asset: { type: Object, default: null },
  container: { type: Object, default: null },
  containers: { type: Array, default: () => [] },
  real: Boolean,
  timeRange: { type: String, default: 'all' },
})
const emit = defineEmits(['update:timeRange', 'notice', 'error',
  'ask-ai', 'explain', 'lines'])
const ranges = [
  { key: '5m', label: '近5分钟' }, { key: '1h', label: '近1小时' },
  { key: 'today', label: '今天' }, { key: 'all', label: '全部' },
]
const keyword = ref(''), onlyMatches = ref(false), matchIdx = ref(0)
const wrap = ref(false), follow = ref(false)
const stdout = ref(true), stderr = ref(true)
const tail = ref(200), showTime = ref(false), lineNo = ref(true)
const selection = ref('')
const compareId = ref('')
const bodyEl = ref(null)
const buffer = createLogBuffer(5000)
const compareBuffer = createLogBuffer(5000)
const linesTick = ref(0)
const paused = ref(false), pendingCount = ref(0)
const otherContainers = computed(() =>
  props.containers.filter((c) => c.id !== props.container?.id))
const compareContainer = computed(() =>
  props.containers.find((c) => c.id === compareId.value) || null)

function mockLines(c) {
  if (!c) return []
  const now = Date.now()
  const fmt = (t) => new Date(t).toLocaleString('sv-SE',
    { hour12: false }).replace('T', ' ')
  return [
    `${fmt(now - 2 * 3600e3)} [notice] ${c.name} start worker processes`,
    `${fmt(now - 30 * 60e3)} INFO ${c.name} health check ok`,
    `${fmt(now - 4 * 60e3)} WARN ${c.name} upstream response time 1.24s`,
    `${fmt(now - 2 * 60e3)} ERROR ${c.name} connect() failed (111: Connection refused)`,
    `${fmt(now - 30e3)} INFO ${c.name} request completed 200`,
  ]
}
const ranged = computed(() => {
  void linesTick.value
  return filterLogsByRange(buffer.lines, props.timeRange)
})
const undated = computed(() => ranged.value.undated)
const matches = computed(() => findLogMatches(ranged.value.lines, keyword.value))
const visibleLines = computed(() => onlyMatches.value && keyword.value
  ? ranged.value.lines.filter((_, i) => matches.value.includes(i))
  : ranged.value.lines)
const compareVisible = computed(() => {
  void linesTick.value
  return filterLogsByRange(compareBuffer.lines, props.timeRange).lines
})
watch(matches, () => { matchIdx.value = 0 })
function locate(dir) {
  if (!matches.value.length) return
  matchIdx.value = (matchIdx.value + dir + matches.value.length)
    % matches.value.length
  nextTick(() => {
    bodyEl.value?.querySelector(
      `[data-line="${matches.value[matchIdx.value]}"]`)
      ?.scrollIntoView({ block: 'center' })
  })
}
function togglePause() {
  if (paused.value) {
    const flushed = buffer.resume()
    paused.value = false; pendingCount.value = 0; linesTick.value++
    if (flushed) emit('notice', $t('已续上暂停期间的 {0} 行日志', [flushed]))
  } else {
    buffer.pause(); paused.value = true
  }
}
function pushLine(line, target = buffer) {
  target.push(showTime.value
    ? new Date().toLocaleTimeString('zh-CN', { hour12: false }) + ' ' + line
    : line)
  pendingCount.value = buffer.pendingCount
  linesTick.value++
  emit('lines', buffer.lines)
}

// 真模式单一订阅（主容器）+ 对比容器独立订阅，序号收敛防双订阅
const logReq = useAsyncRequest()
let taskId = null, unlisten = null, lastTs = ''
let compareTaskId = null, compareUnlisten = null
async function stopStream(which) {
  if (which === 'compare') {
    const id = compareTaskId; compareTaskId = null
    compareUnlisten?.(); compareUnlisten = null
    if (id) { try { await dockerTaskCancel(id) } catch { /* 已结束 */ } }
    return
  }
  const id = taskId; taskId = null
  unlisten?.(); unlisten = null
  if (id) { try { await dockerTaskCancel(id) } catch { /* 已结束 */ } }
}
async function streamInto(c, target, which, token) {
  const id = `docker-log-${which}-${Date.now()}-${token?.seq || 0}`
  if (which === 'compare') compareTaskId = id; else taskId = id
  const off = await onDockerLogLine((p) => {
    if (p.task_id !== id || token?.stale()) return
    pushLine((p.kind === 'stderr' ? '[stderr] ' : '') + p.line, target)
  })
  if (token?.stale()) { off?.(); return '' }
  if (which === 'compare') compareUnlisten = off; else unlisten = off
  return dockerLogsStream(rawOf(props.asset), id, c.id, {
    follow: which === 'main' && follow.value,
    stdout: stdout.value, stderr: stderr.value,
    // 后端支持 since（Unix 秒）：时间范围快捷选择直接下推
    since: rangeSince(props.timeRange), until: 0,
    tail: String(tail.value || 200), keyword: '',
  })
}
async function reload() {
  const c = props.container
  buffer.clear(); paused.value = false; pendingCount.value = 0
  linesTick.value++
  if (!c) return
  if (!props.real) {
    buffer.setAll(mockLines(c)); linesTick.value++
    emit('lines', buffer.lines)
    return
  }
  const token = logReq.begin()
  await stopStream('main')
  if (token.stale()) return
  try {
    const ts = await streamInto(c, buffer, 'main', token)
    if (token.stale()) return
    lastTs = ts
    if (!buffer.lines.length) { buffer.setAll([$t('（无日志）')]); linesTick.value++ }
  } catch (e) {
    if (token.stale()) return
    if (follow.value && lastTs) {
      emit('notice', $t('日志流中断，正在按最后时间戳续接…'))
      return reload()
    }
    emit('error', $t('错误：') + friendlyError(e))
  } finally {
    if (!token.stale() && !follow.value) stopStream('main')
  }
}
async function reloadCompare() {
  compareBuffer.clear(); linesTick.value++
  await stopStream('compare')
  const c = compareContainer.value
  if (!c) return
  if (!props.real) {
    compareBuffer.setAll(mockLines(c)); linesTick.value++
    return
  }
  try {
    await streamInto(c, compareBuffer, 'compare', null)
  } catch (e) {
    emit('error', $t('错误：') + friendlyError(e))
  } finally { stopStream('compare') }
}
watch(() => props.container?.id, reload, { immediate: true })
watch(() => props.timeRange, () => { reload(); reloadCompare() })
watch(compareId, reloadCompare)
function downloadLogs() {
  const blob = new Blob([visibleLines.value.join('\n')],
    { type: 'text/plain;charset=utf-8' })
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob)
  a.download = (props.container?.name || 'container') + '.log'
  a.click(); URL.revokeObjectURL(a.href)
  emit('notice', $t('日志已下载'))
}
onUnmounted(() => {
  logReq.invalidate(); stopStream('main'); stopStream('compare')
})
defineExpose({ reload, lines: () => buffer.lines })
</script>
<style scoped>
.log-tools{display:flex;flex-wrap:wrap;gap:8px;align-items:center;
  padding:8px 0;font-size:12px;color:var(--text-2)}
.log-filter{width:170px}
.compare-sel{width:150px}
.range-seg{flex:none}
.log-note{font-size:11px;color:var(--text-2);padding-bottom:4px}
.log-panes{display:flex;gap:10px;min-height:0}
.log-pane{flex:1;min-width:0;display:flex;flex-direction:column}
.log-pane-head{font-size:12px;font-weight:600;color:var(--text);
  padding:4px 2px}
.log-body{flex:1;overflow:auto;min-height:260px;padding:8px 10px;
  background:var(--terminal);border:1px solid var(--border-soft);
  border-radius:8px;font-size:12px;line-height:1.7;color:var(--text);
  white-space:pre}
.log-body.wrap{white-space:pre-wrap;word-break:break-all}
.log-row.hit{background:var(--hover)}
.log-row.current{background:var(--active)}
.log-linenum{display:inline-block;width:36px;color:var(--text-2);
  user-select:none}
.log-row .err{color:var(--danger)}
.muted{color:var(--text-2)}
</style>
