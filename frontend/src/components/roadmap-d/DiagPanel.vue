<template>
  <div class="rh-panel">
    <div class="rh-sec">
      <div class="rh-sec-h">
        <v-icon size="15">mdi-stethoscope</v-icon>{{ $t('数据库性能诊断') }}
        <span class="sp"></span>
        <span v-if="asset" class="rh-tag">{{ asset.name }}（{{ asset.kind }}）</span>
        <span v-else class="rh-tag warn">{{ $t('未选择连接') }}</span>
      </div>
      <div class="rh-row">
        <div class="lm-seg">
          <button v-for="s in sections" :key="s.key" :class="{ on: section === s.key }"
                  @click="section = s.key">{{ $t(s.label || '') }}</button>
        </div>
        <button class="lm-btn primary" :disabled="!asset || loading" @click="collect">
          <v-icon size="14">mdi-play</v-icon>{{ loading ? $t('采集中…') : $t('采集') }}
        </button>
        <span v-if="sampledAt" class="rh-sub">{{ $t('采样时间') }} {{ fmtTime(sampledAt) }}</span>
        <span v-if="!inTauri()" class="rh-tag warn">{{ $t('浏览器预览：不采集真实数据') }}</span>
      </div>
      <div v-if="error" class="rh-note" style="margin-top:8px">{{ error }}</div>
    </div>

    <div v-for="q in queries" :key="q.name" class="rh-sec">
      <div class="rh-sec-h">
        {{ q.name }}
        <span class="rh-tag" :class="statusClass(q.status)">{{ statusLabel(q.status) }}</span>
        <span class="sp"></span>
        <span class="rh-sub">{{ $t('所需权限') }}：{{ q.required_privilege }}</span>
      </div>
      <div class="rh-sub" style="margin-bottom:6px">{{ $t(q.note || '') }}</div>
      <div v-if="q.error" class="rh-note">{{ q.error }}</div>
      <template v-for="(res, ri) in q.result || []" :key="ri">
        <div v-if="section === 'slow'" class="rh-row" style="margin-bottom:6px">
          <span class="rh-sub">{{ $t('排名口径') }}</span>
          <div class="lm-seg">
            <button v-for="s in slowSorts" :key="s.key" :class="{ on: slowSort === s.key }"
                    @click="slowSort = s.key">{{ $t(s.label || '') }}</button>
          </div>
        </div>
        <div class="lm-grid-wrap rh-scroll">
          <table class="lm-grid">
            <thead><tr><th v-for="c in res.columns" :key="c">{{ c }}</th><th v-if="isSessionTable(res) || isSlowTable(res)">{{ $t('下一步') }}</th></tr></thead>
            <tbody>
              <tr v-for="(row, i) in displayRows(res)" :key="i">
                <td v-for="(cell, j) in row" :key="j" :class="{ 'rh-mono': j === 0 }">{{ cellText(cell) }}</td>
                <td v-if="isSessionTable(res)" class="rh-row">
                  <button class="lm-btn" @click="kill(row, 'query')">{{ $t('终止查询') }}</button>
                  <button class="lm-btn danger" @click="kill(row, 'connection')">{{ $t('断开连接') }}</button>
                </td>
                <td v-else-if="isSlowTable(res)" class="rh-row">
                  <button v-for="a in slowActions(res, row)" :key="a.key" class="lm-btn"
                          @click="dispatchSceneIntent(a.intent)">{{ $t(a.label || '') }}</button>
                </td>
              </tr>
              <tr v-if="!res.rows.length"><td :colspan="res.columns.length + 1" class="rh-sub">{{ $t('无数据（空结果不等于故障，见上方口径说明）') }}</td></tr>
            </tbody>
          </table>
        </div>
      </template>
    </div>

    <div class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-chart-timeline-variant</v-icon>{{ $t('指标同屏对照（统一时间轴）') }}</div>
      <div v-if="!aligned.length" class="rh-empty">{{ $t('暂无指标采样；采集后由上层传入 metricPoints 对齐展示，缺失采样显示为空白') }}</div>
      <div v-else class="lm-grid-wrap rh-scroll">
        <table class="lm-grid">
          <thead><tr><th>{{ $t('时间') }}</th><th>{{ $t('QPS') }}</th><th>{{ $t('TPS') }}</th>
            <th>{{ $t('缓存命中率') }}</th><th>{{ $t('连接数') }}</th>
            <th>{{ $t('主机 CPU') }}</th><th>{{ $t('磁盘延迟') }}</th></tr></thead>
          <tbody>
            <tr v-for="p in aligned" :key="p.ts_ms">
              <td class="rh-mono">{{ fmtTime(p.ts_ms) }}</td>
              <td v-for="k in metricKeys" :key="k">
                <span v-if="p[k] == null" class="rh-gap">—</span><span v-else>{{ p[k].toFixed(1) }}</span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-heart-pulse</v-icon>{{ $t('健康报告') }}
        <span class="sp"></span>
        <span class="rh-tag" :class="gradeClass">{{ gradeLabel }}<template v-if="report.score != null"> · {{ report.score.toFixed(0) }}</template></span>
      </div>
      <div v-if="!findings.length" class="rh-empty">{{ $t('暂无健康结论；采集分区后由上层组装 findings，缺权限项标未知、不判健康') }}</div>
      <div v-else class="lm-grid-wrap">
        <table class="lm-grid">
          <thead><tr><th>{{ $t('问题') }}</th><th>{{ $t('证据') }}</th><th>{{ $t('影响') }}</th><th>{{ $t('建议') }}</th></tr></thead>
          <tbody>
            <tr v-for="(f, i) in findings" :key="i">
              <td><span class="rh-tag" :class="f.status === 'unknown' ? 'warn' : f.severity === 'critical' ? 'bad' : 'warn'">{{ f.status === 'unknown' ? $t('未知') : f.severity }}</span> {{ $t(f.title || '') }}</td>
              <td>{{ f.evidence }}</td><td>{{ $t(f.impact || '') }}</td><td>{{ f.suggestion }}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <button class="lm-btn" style="margin-top:8px" @click="showBasis = !showBasis">
        {{ showBasis ? $t('收起评分依据') : $t('展开评分依据') }}
      </button>
      <pre v-if="showBasis" class="rh-pre" style="margin-top:8px">{{ report.score_basis.join('\n') || $t('无扣分项') }}</pre>
    </div>
  </div>
</template>

<script setup>
// DIAG01-06：慢 SQL 排名 / 会话与终止（复核身份）/ 指标对齐 / 空间索引 /
// 复制配置（采集分区展示）/ 健康报告。采集走后端 roadmap_diag_collect，
// 逐条状态 ok/权限不足/不支持/错误各自标注。
import { ref, computed } from 'vue'
import { diagCollect, diagKill, rankSlow, alignMetrics, healthReport, inTauri } from '../../api/roadmap-d.js'
import { slowQueryActions } from '../../scene-actions.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { t as $t } from '../../locales/index.js'
import './roadmap-d.css'

const props = defineProps({
  // 当前数据库连接（Asset JSON）；MySQL/PostgreSQL 才支持诊断
  asset: { type: Object, default: null },
  // DIAG03 指标采样 [{ts_ms,qps,tps,cache_hit_percent,connections,host_cpu_percent,disk_latency_ms}]
  metricPoints: { type: Array, default: () => [] },
  // DIAG06 健康结论 [{title,severity,evidence,impact,suggestion,deduction,status}]
  findings: { type: Array, default: () => [] },
})
const emit = defineEmits(['collected', 'killed'])

const sections = [
  { key: 'slow', label: $t('慢 SQL') }, { key: 'sessions', label: $t('连接与阻塞') },
  { key: 'metrics', label: $t('指标') }, { key: 'space', label: $t('空间与索引') },
  { key: 'replication', label: $t('复制') }, { key: 'config', label: $t('配置参数') },
]
const slowSorts = [
  { key: 'total_ms', label: $t('累计耗时') }, { key: 'avg_ms', label: $t('平均耗时') },
  { key: 'exec_count', label: $t('执行次数') }, { key: 'rows_examined', label: $t('扫描量') },
]
const section = ref('slow')
const slowSort = ref('total_ms')
const loading = ref(false)
const error = ref('')
const queries = ref([])
const sampledAt = ref(null)
const showBasis = ref(false)

const metricKeys = ['qps', 'tps', 'cache_hit_percent', 'connections', 'host_cpu_percent', 'disk_latency_ms']
const aligned = computed(() => {
  if (!props.metricPoints.length) return []
  const times = props.metricPoints.map((p) => p.ts_ms)
  const from = Math.min(...times); const to = Math.max(...times)
  const bucket = Math.max(1000, Math.ceil((to - from) / 60 / 1000) * 1000)
  return alignMetrics(props.metricPoints, from, to, bucket)
})
const derivedFindings = computed(() => {
  if (props.findings.length) return props.findings
  return queries.value.filter((q) => q.status !== 'ok').map((q) => ({
    title: q.title || q.section || $t('采集项'), severity: 'warn',
    evidence: q.error || q.status, impact: '', suggestion: '',
    deduction: 0, status: 'unknown',
  }))
})
const report = computed(() => healthReport(derivedFindings.value))
const gradeLabel = computed(() => ({ healthy: $t('健康'), attention: $t('需关注'), critical: $t('严重'), unknown: $t('未知（有未采集/无权限项）'), not_diagnosed: $t('尚未诊断') }[report.value.grade]))
const gradeClass = computed(() => ({ healthy: 'ok', attention: 'warn', critical: 'bad', unknown: 'warn', not_diagnosed: 'warn' }[report.value.grade]))

function fmtTime(ms) { return ms ? new Date(ms).toLocaleString() : '' }
function statusLabel(s) {
  return { ok: $t('已采集'), permission_denied: $t('权限不足'), unsupported: $t('不支持'), error: $t('采集失败') }[s] || s
}
function statusClass(s) { return s === 'ok' ? 'ok' : s === 'error' ? 'bad' : 'warn' }
function cellText(cell) {
  if (cell == null) return '—'
  const text = typeof cell === 'object' ? JSON.stringify(cell) : String(cell)
  return text.length > 160 ? text.slice(0, 160) + '…' : text
}
function isSlowTable(res) {
  return section.value === 'slow' && res.columns.includes('digest')
}
function slowActions(res, row) {
  const obj = Object.fromEntries(res.columns.map((c, i) => [c, row[i]]))
  const sql = obj.digest_text || obj.query || obj.sql_text || obj.digest || ''
  const evidence = res.columns
    .filter(c => ['exec_count', 'avg_ms', 'total_ms', 'rows_examined'].includes(c))
    .map(c => `${c}=${obj[c]}`).join('，')
  return slowQueryActions({ asset: props.asset, sql: String(sql), evidence })
}
function isSessionTable(res) {
  return section.value === 'sessions' && res.columns.includes('session_id') && res.columns.includes('user_name')
}
function displayRows(res) {
  if (section.value !== 'slow' || !res.columns.includes('digest')) return res.rows
  const objs = res.rows.map((row) => Object.fromEntries(res.columns.map((c, i) => [c, row[i]])))
  return rankSlow(objs, slowSort.value).map((o) => res.columns.map((c) => o[c]))
}

async function collect() {
  if (!props.asset) return
  loading.value = true; error.value = ''
  try {
    const result = await diagCollect(props.asset, section.value)
    if (!result) { error.value = $t('浏览器预览不能采集真实数据库，请在桌面端打开'); return }
    queries.value = result.queries
    sampledAt.value = result.sampled_at_ms
    emit('collected', result)
  } catch (e) {
    error.value = String(e?.message || e)
  } finally { loading.value = false }
}

async function kill(row, mode) {
  // row 列序与后端会话查询一致：session_id, user_name, host, ...
  const [sessionId, user, host] = row
  const label = mode === 'query' ? $t('终止查询（连接保留）') : $t('断开连接（未提交事务回滚）')
  if (!window.confirm($t("{0}：会话 {1}（{2}@{3}）？执行前会复核会话身份。", [label, sessionId, user, host]))) return
  try {
    const message = await diagKill(props.asset, sessionId, mode, user, host)
    emit('killed', message)
    await collect()
  } catch (e) {
    error.value = String(e?.message || e)
  }
}
</script>
