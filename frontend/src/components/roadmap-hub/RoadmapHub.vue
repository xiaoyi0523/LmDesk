<template>
  <!-- 路线图面板枢纽（22-28）：真实监控/巡检/空间/AI 数据流统一注入 -->
  <div class="rh">
    <div class="rh-tabs">
      <nav class="rh-seg">
        <button v-for="t in TABS" :key="t.key" class="rh-tab" :class="{ on: tab === t.key }"
          @click="tab = t.key">
          <v-icon size="14">{{ t.icon }}</v-icon>{{ $t(t.label) }}
        </button>
      </nav>
      <span style="flex:1"></span>
      <span v-if="collecting" class="rh-dot" :title="$t('采集中…')"></span>
      <span v-else-if="collectError" class="rh-err" :title="collectError">
        <v-icon size="14">mdi-alert-circle-outline</v-icon></span>
      <span v-if="tab === 'ai' && aiDataNote" class="rh-chip" :title="aiDataNote">
        <v-icon size="13">mdi-database-outline</v-icon></span>
      <button class="lm-icon-btn" :title="$t('刷新数据')" @click="collect">
        <v-icon size="16">mdi-refresh</v-icon></button>
    </div>
    <div class="rh-body">
      <TaskCenterPanel v-if="tab === 'tasks'" :assets="assets" />
      <AuditLogPanel v-else-if="tab === 'audit'" />
      <component v-if="panelComp" :is="panelComp" v-bind="panelProps"
        @evaluated="onEvaluated" @incident-changed="onIncident"
        @finished="onCheckFinished" @open-detail="onOpenDetail"
        @reconnect="onReconnect" @jump="onJump" @restored="onRestored"
        @collected="onCollected" @killed="onKilled"
        @send-to-model="onSendToModel" @open-evidence="onOpenEvidence"
        @health-model-text="onHealthModelText" />
    </div>
  </div>
</template>
<script setup>
import { computed, defineAsyncComponent, onMounted, ref, watch } from 'vue'
import { t as $t } from '../../locales/index.js'
import { asyncComponent } from '../../registry.js'
import { invoke, inTauriEnv } from '../../api/invoke.js'
import { guardGet } from '../../api/guard-state.js'
import { diagCollect } from '../../api/roadmap-d.js'
import { slowSamplesFromDiag, indexesFromResults,
  stepsFromCheckAndRuns, materialsFromData } from '../../api/roadmap-ai-data.js'
import { dbIndexes } from '../../api/tauri.js'
import { auditList } from '../../api/safety-tasks.js'
import { scheduleList } from '../../api/schedule.js'
import '../roadmap-d/roadmap-d.css'

const TaskCenterPanel = defineAsyncComponent(
  () => import('../task-center/TaskCenterPanel.vue'))
const AuditLogPanel = defineAsyncComponent(
  () => import('../safety/AuditLogPanel.vue'))

const props = defineProps({
  asset: { type: Object, default: null },
  assets: { type: Array, default: () => [] },
  tabs: { type: Array, default: () => [] },
  initialTab: { type: String, default: 'tasks' },
})
const emit = defineEmits(['open-asset', 'toast'])
const TABS = [
  { key: 'tasks', label: '任务中心', icon: 'mdi-format-list-checks' },
  { key: 'audit', label: '操作审计', icon: 'mdi-history' },
  { key: 'diag', label: '性能诊断', icon: 'mdi-pulse' },
  { key: 'alert', label: '告警', icon: 'mdi-alert-circle-outline' },
  { key: 'space', label: '项目空间', icon: 'mdi-folder-outline' },
  { key: 'check', label: '项目巡检', icon: 'mdi-clipboard-text-outline' },
  { key: 'ai', label: 'AI 诊断', icon: 'mdi-creation-outline' },
]
const tab = ref(TABS.some(t => t.key === props.initialTab) ? props.initialTab : 'tasks')
const PANELS = { diag: 'DiagPanel', alert: 'AlertPanel', space: 'SpacePanel',
  check: 'CheckPanel', ai: 'AiInsightPanel' }
const panelComp = computed(() => asyncComponent(PANELS[tab.value]))

const collecting = ref(false)
const collectError = ref('')
const overview = ref(null)
const historyPoints = ref([])
const checkHistory = ref([])
const diagFindings = ref([])
const aiSlowSamples = ref([])
const aiIndexes = ref([])
const aiAudit = ref([])
const aiSchedules = ref([])
const aiModelText = ref('')
const aiNotes = ref([])

const assetRaw = (a) => a?.raw || a
const envOf = (a) => a?.raw?.extra?.config?.env || a?.extra?.config?.env || ''

async function collect() {
  collecting.value = true; collectError.value = ''
  try {
    if (inTauriEnv()) {
      const raws = props.assets.map(assetRaw).filter(Boolean)
      overview.value = await invoke('monitor_overview', { assets: raws })
      const to = Date.now()
      historyPoints.value = await invoke('monitor_history_query',
        { source: 'local', fromMs: to - 7 * 86400000, toMs: to, maxPoints: 600 })
        .catch(() => [])
    }
    const check = await guardGet('check_state', null).catch(() => null)
    checkHistory.value = check?.history || []
    if (tab.value === 'ai') await collectAiData()
  } catch (e) {
    collectError.value = String(e?.message || e)
  } finally { collecting.value = false }
}
onMounted(collect)
watch(tab, (t) => { if (['alert', 'check', 'ai', 'diag'].includes(t)) collect() })

// AI 面板真实数据链：慢查询/索引只对当前 MySQL/PostgreSQL 连接采集，
// 审计与待审批运行走既有本地数据；拿不到如实空态并在 aiNotes 说明。
async function collectAiData() {
  const notes = []
  const raw = assetRaw(props.asset)
  const kind = String(raw?.kind || props.asset?.type || '').toLowerCase()
  aiSlowSamples.value = []; aiIndexes.value = []
  if (!inTauriEnv()) {
    // 浏览器模拟慢查询/索引，标注模拟不冒充真实采集
    const diag = await diagCollect(raw, 'slow').catch(() => null)
    if (diag) aiSlowSamples.value = slowSamplesFromDiag(diag).samples
    aiIndexes.value = ['orders:user_id,status', 'orders:status',
      'users:username', 'payments:order_id']
    notes.push($t('浏览器模拟慢查询/索引，桌面端采集真实数据'))
  } else if (!raw) {
    notes.push($t('未选中连接，慢查询/索引无数据源'))
  } else if (!['mysql', 'mariadb', 'postgres', 'postgresql'].includes(kind)) {
    notes.push($t('当前连接类型 {0} 不支持慢查询/索引采集', [kind || $t('未知')]))
  } else {
    const diag = await diagCollect(raw, 'slow').catch((e) => {
      notes.push($t('慢查询采集失败：{0}', [String(e?.message || e)])); return null })
    if (diag) {
      const mapped = slowSamplesFromDiag(diag)
      aiSlowSamples.value = mapped.samples
      if (mapped.note) notes.push(mapped.note)
    }
    const schema = raw.database || null
    aiIndexes.value = await dbIndexes(raw, schema, null)
      .then(indexesFromResults)
      .catch((e) => { notes.push($t('索引清单采集失败：{0}',
        [String(e?.message || e)])); return [] })
    if (!aiIndexes.value.length && !notes.some((n) => n.includes($t('索引'))))
      notes.push($t('索引清单为空（该库暂无索引或无权限）'))
  }
  aiAudit.value = await auditList({ limit: 50 }).catch(() => [])
  // 浏览器预览的 scheduleList 是模拟数据，不冒充真实待审批
  aiSchedules.value = inTauriEnv()
    ? await scheduleList().catch(() => []) : []
  if (!checkHistory.value.length) notes.push($t('暂无巡检历史，步骤/健康摘要为空态'))
  aiNotes.value = notes
}
const entries = computed(() => overview.value?.entries || [])
const samples = computed(() => {
  const out = []
  for (const e of entries.value) {
    const ts = e.updated_at_ms || Date.now()
    for (const [metric, value] of [['cpu_percent', e.cpu_percent],
      ['memory_percent', e.memory_percent], ['disk_percent', e.disk_percent]]) {
      if (value != null) out.push({ target_id: String(e.source_id || e.name),
        metric, ts_ms: ts, value })
    }
  }
  for (const p of historyPoints.value) {
    out.push({ target_id: 'local', metric: 'cpu_percent', ts_ms: p.ts_ms, value: p.cpu_percent })
    out.push({ target_id: 'local', metric: 'memory_percent', ts_ms: p.ts_ms, value: p.memory_percent })
    if (p.disk_percent != null) out.push({ target_id: 'local', metric: 'disk_percent',
      ts_ms: p.ts_ms, value: p.disk_percent })
  }
  return out
})
const observations = computed(() => entries.value.map((e) => ({
  target_id: String(e.source_id || e.name), target_name: e.name || '',
  kind: e.kind === 'docker' ? 'container_exited' : 'server_offline',
  status: e.online ? 'ok' : (e.error ? 'collect_failed' : 'target_fault'),
  ts_ms: e.updated_at_ms || Date.now(), detail: e.error || '',
  value: null, threshold: null,
})))
const certs = computed(() => props.assets.flatMap((a) => {
  const exp = a?.raw?.extra?.config?.cert_not_after_ms || a?.extra?.config?.cert_not_after_ms
  return exp ? [{ name: a.name, not_after_ms: exp }] : []
}))
const diskHistory = computed(() => {
  const pts = historyPoints.value.filter((p) => p.disk_used_bytes != null)
  if (!pts.length) return null
  return { points: pts.map((p) => [p.ts_ms, p.disk_used_bytes]),
    total_bytes: pts[pts.length - 1].disk_total_bytes || 0 }
})
const checkItems = computed(() => {
  const items = []
  const push = (id, name, targetId, targetName, metric, warn, fail) => items.push({
    id, name, project_id: 'default', env: '', target_id: targetId,
    target_name: targetName, metric, warn_threshold: warn, fail_threshold: fail,
    unit: '%', detail_ref: targetId,
  })
  push('local-cpu', $t('本机 CPU'), 'local', $t('本机'), 'cpu_percent', 85, 95)
  push('local-mem', $t('本机内存'), 'local', $t('本机'), 'memory_percent', 85, 95)
  push('local-disk', $t('本机磁盘'), 'local', $t('本机'), 'disk_percent', 85, 95)
  for (const a of props.assets) {
    push(`${a.id}-cpu`, `${a.name} CPU`, String(a.id), a.name, 'cpu_percent', 85, 95)
    push(`${a.id}-mem`, `${a.name} ${$t('内存')}`, String(a.id), a.name, 'memory_percent', 85, 95)
    push(`${a.id}-disk`, `${a.name} ${$t('磁盘')}`, String(a.id), a.name, 'disk_percent', 85, 95)
  }
  return items
})
async function collector(item) {
  const entry = item.target_id === 'local'
    ? entries.value.find((e) => e.kind === 'local') || entries.value[0]
    : entries.value.find((e) => String(e.source_id) === item.target_id)
  if (!entry) return { item_id: item.id, sampled_at_ms: Date.now(), value: null,
    status: 'not_collected', detail: $t('总览中无此目标采样') }
  if (!entry.online) return { item_id: item.id, sampled_at_ms: entry.updated_at_ms || Date.now(),
    value: null, status: 'offline', detail: entry.error || $t('目标离线') }
  const value = { cpu_percent: entry.cpu_percent, memory_percent: entry.memory_percent,
    disk_percent: entry.disk_percent }[item.metric]
  return { item_id: item.id, sampled_at_ms: entry.updated_at_ms || Date.now(),
    value: value ?? null, status: value == null ? 'not_collected' : 'collected',
    detail: value == null ? $t('该指标未采集') : '' }
}
const healthInput = computed(() => {
  const last = checkHistory.value[checkHistory.value.length - 1]
  const lines = (last?.conclusions || []).map((c) =>
    `${c.name} ${c.target_name} ${c.status} ${c.actual ?? ''}${c.unit || ''}`)
  const problems = (last?.conclusions || []).filter((c) => ['warn', 'fail'].includes(c.status))
  const unknowns = (last?.conclusions || []).filter((c) => !['ok', 'warn', 'fail'].includes(c.status))
  return { project_name: last?.project_id || 'default', check_lines: lines,
    problem_count: problems.length, unknown_count: unknowns.length,
    trend_lines: [], todo_items: problems.map((c) => c.name) }
})
const evidence = computed(() => observations.value
  .filter((o) => o.status !== 'ok')
  .map((o) => ({ id: `${o.target_id}-${o.kind}`, kind: 'host', ts_ms: o.ts_ms,
    title: `${o.target_name} ${o.kind}`, detail: o.detail, source_ref: o.target_id })))
const metricPoints = computed(() => historyPoints.value.map((p) => ({
  ts_ms: p.ts_ms, qps: null, tps: null, cache_hit_percent: null,
  connections: null, host_cpu_percent: p.cpu_percent, disk_latency_ms: null,
})))
const currentTabs = computed(() => props.tabs.map((t) => ({
  id: String(t.id), kind: t.asset?.type || t.kind || 'connection',
  title: t.asset?.name || t.title || String(t.id),
  asset_id: t.asset?.id ? String(t.asset.id) : '',
  sql_draft: t.sqlDraft || '', filter: '',
})))
const searchItems = computed(() => props.assets.map((a) => ({
  id: `asset-${a.id}`, kind: 'connection', title: a.name,
  project_id: 'default', project_name: 'default', env: envOf(a),
  asset_id: String(a.id), keywords: `${a.type || ''} ${a.host || ''}`,
})))

const aiSteps = computed(() =>
  stepsFromCheckAndRuns(checkHistory.value, aiSchedules.value))
const aiMaterials = computed(() => materialsFromData({
  checkHistory: checkHistory.value, slowSamples: aiSlowSamples.value,
  indexes: aiIndexes.value, evidence: evidence.value,
  auditEntries: aiAudit.value, assetName: props.asset?.name || '' }))
const aiDataNote = computed(() => [
  $t('数据链：慢查询 {0} 条 · 索引 {1} 条 · 步骤 {2} 个 · 材料 {3} 份',
    [aiSlowSamples.value.length, aiIndexes.value.length,
      aiSteps.value.steps.length, aiMaterials.value.length]),
  ...aiNotes.value].join('；'))
const panelProps = computed(() => {
  if (tab.value === 'diag') return { asset: assetRaw(props.asset),
    metricPoints: metricPoints.value, findings: diagFindings.value }
  if (tab.value === 'alert') return { samples: samples.value,
    observations: observations.value, certs: certs.value,
    diskHistory: diskHistory.value, dashboards: [] }
  if (tab.value === 'check') return { items: checkItems.value, collector }
  if (tab.value === 'ai') return { slowSamples: aiSlowSamples.value,
    existingIndexes: aiIndexes.value, initialSteps: aiSteps.value.steps,
    initialMaterials: aiMaterials.value,
    completedIds: aiSteps.value.completedIds,
    healthInput: healthInput.value, evidence: evidence.value,
    modelText: aiModelText.value }
  if (tab.value === 'space') return {
    assets: props.assets.map(a => ({ id: String(a.id), name: a.name,
      kind: a.type, host: a.host, port: a.port,
      database: a.raw?.database || '' })),
    currentTabs: currentTabs.value, terminalLayout: '',
    searchItems: searchItems.value }
  return {}
})

function toast(text) {
  emit('toast', text)
  dispatchEvent(new CustomEvent('lmdesk:toast', { detail: text }))
}
const onEvaluated = (r) => toast($t('告警评估完成：{0} 个事件', [r?.incidents?.length || 0]))
const onIncident = (inc) => toast(`${inc.title}：${inc.state}`)
const onCheckFinished = (r) => { toast(r?.summary || $t('巡检完成')); collect() }
const onOpenDetail = (c) => {
  const asset = props.assets.find((a) => String(a.id) === String(c.target_id))
  if (asset) emit('open-asset', asset)
  else toast(c.detail || c.name)
}
const onReconnect = (tabInfo) => {
  const asset = props.assets.find((a) => String(a.id) === String(tabInfo.asset_id))
  if (asset) emit('open-asset', asset)
  else toast($t('连接已不存在，仅恢复草稿'))
}
const onJump = (r) => {
  const host = props.assets.find((a) => r.host_asset_ids?.includes(String(a.id)))
  if (host) emit('open-asset', host)
  else toast($t('无关联宿主机，请先添加显式关联'))
}
const onRestored = () => toast($t('会话已恢复（未自动重跑命令）'))
const onCollected = (r) => {
  diagFindings.value = (r?.queries || []).filter((q) => q.status !== 'ok').map((q) => ({
    title: q.title || q.section, severity: 'warn', evidence: q.error || q.status,
    impact: '', suggestion: '', deduction: 0, status: 'unknown',
  }))
}
const onKilled = (msg) => toast(String(msg || $t('会话已终止')))
const onSendToModel = () => {}
const onHealthModelText = (text) => { aiModelText.value = String(text || '') }
const onOpenEvidence = (id) => toast(String(id))
</script>
<style scoped>
.rh{display:flex;flex-direction:column;height:min(76vh,720px);font-size:12px;color:var(--text);margin:-2px 0}
.rh-tabs{display:flex;align-items:center;gap:8px;flex-wrap:wrap;padding:0 0 12px}
.rh-seg{display:flex;gap:2px;flex-wrap:wrap;padding:3px;border-radius:9px;background:var(--surface-2);border:1px solid var(--border-soft)}
.rh-tab{display:inline-flex;align-items:center;gap:5px;height:27px;padding:0 12px;border:0;border-radius:6px;background:transparent;color:var(--muted);font-size:12.5px;cursor:pointer;transition:background .15s,color .15s}
.rh-tab:hover{color:var(--text)}
.rh-tab.on{background:var(--surface);color:var(--text);font-weight:600;box-shadow:0 1px 4px rgba(20,30,50,.10)}
.rh-dot{width:7px;height:7px;border-radius:50%;background:var(--primary);animation:rh-pulse 1s ease-in-out infinite}
@keyframes rh-pulse{50%{opacity:.3}}
.rh-err{display:inline-flex;color:var(--danger)}
.rh-chip{display:inline-flex;align-items:center;height:24px;padding:0 7px;border-radius:100px;background:var(--surface-2);border:1px solid var(--border-soft);color:var(--muted)}
.rh-body{flex:1;min-height:0;overflow:auto;scrollbar-width:none}
.rh-body::-webkit-scrollbar{display:none}
</style>
