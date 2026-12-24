<template>
  <div class="mv">
    <div class="mv-head">
      <span class="mv-title"><v-icon size="17">mdi-pulse</v-icon>{{ $t('资源监控') }}</span>
      <span class="mv-cur"><span class="mon-dot" :class="entry?.status || 'idle'"></span>
        <v-icon size="14" :color="kindColor[source.kind]">{{ kindIcon[source.kind] }}</v-icon>
        <b>{{ source.name }}</b><span v-if="source.host" class="mon-sub">{{ source.host }}</span></span>
      <span style="flex:1"></span>
      <span v-if="entry?.lastAt" class="mon-sub mv-updated">{{ $t('更新于 {0}', [fmtClock(entry.lastAt)]) }}</span>
      <select :value="state.intervalMs" class="lm-input mv-interval" :title="$t('采样间隔')"
              @change="setMonitorInterval(Number(($event.target).value))">
        <option :value="500">0.5s</option><option :value="1000">1s</option>
        <option :value="2000">2s</option><option :value="5000">5s</option>
      </select>
      <button class="lm-icon-btn" :title="state.paused ? $t('继续采样') : $t('暂停采样')"
              @click="setMonitorPaused(!state.paused)">
        <v-icon size="16">{{ state.paused ? 'mdi-play' : 'mdi-pause' }}</v-icon></button>
      <button v-if="source.kind === 'ssh'" class="lm-btn"
        :title="$t('打开服务器管理')"
        @click="dispatchSceneIntent(monitorServerAdminIntent(source))">
        <v-icon size="14">mdi-server</v-icon>{{ $t('服务器管理') }}</button>
      <button class="lm-icon-btn" :title="$t('立即刷新')" @click="refreshSource(source,{force:true})">
        <v-icon size="16">mdi-refresh</v-icon></button>
    </div>
    <div class="mv-tabs">
      <button v-for="t in tabs" :key="t.key" class="mv-tab" :class="{on:tab===t.key}" @click="setTab(t.key)">
        <v-icon size="14">{{ t.icon }}</v-icon>{{ $t(t.label || '') }}</button>
      <span style="flex:1"></span>
      <span v-if="sample" class="mon-sub mv-sys">
        {{ sample.source.hostname }} · {{ sample.source.os }} · {{ $t('运行') }} {{ fmtUptime(sample.source.uptimeSecs) }}
      </span>
    </div>
    <div v-if="sourceIncidents.length" class="mv-alerts">
      <div v-for="inc in sourceIncidents" :key="inc.id" class="mv-alert">
        <v-icon size="16" color="var(--danger)">mdi-bell-alert-outline</v-icon>
        <span class="mv-alert-t">{{ inc.rule_name || $t('阈值告警') }}：
          {{ metricLabel(inc.metric) }} {{ Math.round(inc.value) }}%
          （{{ $t('阈值') }} {{ inc.threshold }}%，{{ $t('已触发 {0} 次', [inc.count]) }}）</span>
        <span style="flex:1"></span>
        <AlertNextSteps :incident="inc" manage />
      </div>
    </div>
    <div ref="bodyEl" class="mv-body">
      <div v-if="entry?.status==='error' && !sample" class="mon-card mv-error">
        <v-icon size="30" color="var(--danger)">mdi-alert-circle-outline</v-icon>
        <div class="mv-error-t">{{ $t('「{0}」采集失败', [source.name]) }}</div>
        <div class="mon-sub mv-error-m">{{ entry.error }}</div>
        <div class="mon-sub">{{ source.kind==='local'
          ? $t('后端监控命令未就绪或本机采集不可用，确认桌面端版本后重试')
          : $t('请确认该连接可达、账号有读取 /proc 的权限后重试') }}</div>
        <button class="lm-btn primary" @click="refreshSource(source,{force:true})">
          <v-icon size="14">mdi-refresh</v-icon>{{ $t('重试') }}</button>
      </div>
      <div v-else-if="!sample && tab!=='disk'" class="mon-empty mv-loading">
        <span class="mv-spinner"></span>{{ $t('正在采集「{0}」指标…', [source.name]) }}
      </div>
      <!-- KeepAlive 保活子页签：切走再回来保留各自状态（磁盘分析结果/
           进行中扫描、进程搜索排序、性能选中项、历史范围），不重置。
           按源+页签缓存，换源不串状态。 -->
      <KeepAlive v-else :max="18">
        <component :is="tabComponent" :key="source.id + ':' + tab"
                   :source="source" :sample="sample" :entry="entry" @goto="setTab" />
      </KeepAlive>
    </div>
    <div class="mv-status">
      <span>{{ $t('进程') }} {{ sample?.cpu.processes ?? sample?.processes.length ?? '—' }}
        · {{ $t('线程') }} {{ sample?.cpu.threads ?? '—' }}</span>
      <span>{{ $t('监听端口') }} {{ sample?.ports.filter(p=>p.state==='LISTEN').length ?? '—' }}</span>
      <span>{{ $t('已运行') }} {{ fmtUptime(sample?.source.uptimeSecs) }}</span>
      <span>{{ $t('采样间隔') }} {{ state.intervalMs / 1000 }}s{{ state.paused ? ' · ' + $t('已暂停') : '' }}</span>
      <span style="flex:1"></span>
      <span :class="{'mv-warn':sample?.mock || entry?.status==='stale'}">{{ sample?.mock
        ? $t('模拟数据') : entry?.status==='stale' ? $t('读数已过期') : $t('真采集') }}</span>
    </div>
  </div>
</template>
<script setup>
// 监控详情独立页（标签页/路由共用）：数据源切换、本机/SSH/Docker 同一套卡片，
// 子页签 总览｜性能｜进程｜连接与端口｜历史。
import { dispatchSceneIntent } from '../../app-intent.js'
import { monitorServerAdminIntent } from '../../scene-actions2.js'
import { ref, computed, watch, nextTick, onMounted, onUnmounted } from 'vue'
import MonitorOverview from './MonitorOverview.vue'
import MonitorPerformance from './MonitorPerformance.vue'
import MonitorProcesses from './MonitorProcesses.vue'
import MonitorPorts from './MonitorPorts.vue'
import MonitorHistory from './MonitorHistory.vue'
import MonitorDisk from './MonitorDisk.vue'
import AlertNextSteps from './AlertNextSteps.vue'
import { alertCenter, METRIC_LABEL } from '../../api/alert-engine.js'
import './monitor.css'
import { monitorState as state, selectedSource, selectSource, entryOf,
  refreshSource, watchMonitor, bindMonitorEvents,
  setMonitorPaused, setMonitorInterval } from '../../api/monitor-store.js'
import { fmtClock, fmtUptime } from '../../api/monitor.js'
import { parseAppHash, hashMonitor, setAppHash, MONITOR_TABS } from '../../app-route.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  asset: { type: Object, default: null },   // 伪连接：asset.monitorSource 指定数据源
  preview: Boolean,
})
function tabFromHash() {
  const p = parseAppHash()
  if (p.kind === 'monitor' && p.tab && MONITOR_TABS.includes(p.tab)) return p.tab
  return 'overview'
}
const tab = ref(tabFromHash())
const tabs = computed(() => [
  { key: 'overview', icon: 'mdi-view-dashboard-outline', label: $t('总览') },
  { key: 'performance', icon: 'mdi-gauge', label: $t('性能') },
  { key: 'processes', icon: 'mdi-format-list-bulleted-square', label: $t('进程') },
  { key: 'ports', icon: 'mdi-lan-connect', label: $t('连接与端口') },
  { key: 'disk', icon: 'mdi-harddisk', label: $t('磁盘分析') },
  { key: 'history', icon: 'mdi-chart-timeline-variant', label: $t('历史') },
])
const kindIcon = { local: 'mdi-laptop', ssh: 'mdi-server-network', docker: 'mdi-docker' }
const kindColor = { local: '#3671E8', ssh: '#2E9E5B', docker: '#2496ED' }
const TAB_COMPONENTS = {
  overview: MonitorOverview, performance: MonitorPerformance,
  processes: MonitorProcesses, ports: MonitorPorts,
  disk: MonitorDisk, history: MonitorHistory,
}
const tabComponent = computed(() => TAB_COMPONENTS[tab.value] || MonitorOverview)
const bodyEl = ref(null)
const scrollByTab = new Map() // 源:页签 -> 滚动位置，切回来恢复
const source = computed(() => selectedSource())
const sourceIncidents = computed(() => alertCenter.incidents
  .filter(i => i.state !== 'recovered' && i.source_id === source.value.id))
const metricLabel = (m) => $t(METRIC_LABEL[m] || m)
const entry = computed(() => entryOf(source.value.id))
const sample = computed(() => entry.value?.sample || null)
function applyAssetSource() {
  const ms = props.asset?.monitorSource
  if (!ms) return
  // 只补缺失的源，不 syncSources([]) 清空其它源（MON-03：那会连带
  // 清掉其它连接的采样缓存，面板回来还要全量重采）
  if (!state.sources.some(s => s.id === ms.id))
    state.sources = [...state.sources, ms]
  selectSource(ms.id)
}
function setTab(key) {
  if (!MONITOR_TABS.includes(key) || key === tab.value) return
  if (bodyEl.value)
    scrollByTab.set(source.value.id + ':' + tab.value, bodyEl.value.scrollTop)
  tab.value = key
  nextTick(() => {
    if (bodyEl.value)
      bodyEl.value.scrollTop = scrollByTab.get(source.value.id + ':' + key) || 0
  })
}
function writeMonitorHash() {
  const sid = source.value?.id || props.asset?.monitorSource?.id
  if (!sid) return
  setAppHash(hashMonitor(sid, tab.value))
}
function onHashChange() {
  const p = parseAppHash()
  if (p.kind !== 'monitor') return
  if (p.tab && MONITOR_TABS.includes(p.tab) && p.tab !== tab.value) tab.value = p.tab
  if (p.sourceId && p.sourceId !== source.value?.id && state.sources.some(s => s.id === p.sourceId)) {
    selectSource(p.sourceId)
  }
}
watch(() => props.asset?.monitorSource?.id, applyAssetSource)
watch(tab, () => writeMonitorHash())
watch(() => source.value?.id, (id) => { if (id) writeMonitorHash() })
let unwatch = null
onMounted(() => {
  bindMonitorEvents()
  applyAssetSource()
  tab.value = tabFromHash()
  writeMonitorHash()
  unwatch = watchMonitor({ overview: true })
  refreshSource(source.value, { force: true })
  addEventListener('hashchange', onHashChange)
})
onUnmounted(() => {
  unwatch?.()
  removeEventListener('hashchange', onHashChange)
})
</script>
<style scoped>
.mv{display:flex;flex-direction:column;height:100%;min-height:0;background:var(--surface-2)}
.mv-head{display:flex;align-items:center;gap:10px;flex-wrap:wrap;padding:8px 12px 6px}
.mv-title{display:flex;align-items:center;gap:6px;font-size:14px;font-weight:700}
.mv-title .v-icon{color:var(--primary)}
.mv-cur{display:inline-flex;align-items:center;gap:6px;font-size:12.5px}
.mv-status{flex:none;height:28px;display:flex;align-items:center;gap:20px;padding:0 12px;
  border-top:1px solid var(--border-soft);background:var(--surface);
  font-size:11.5px;color:var(--muted);font-variant-numeric:tabular-nums;white-space:nowrap;overflow:hidden}
.mv-status .mv-warn{color:#B57A08;font-weight:600}
.mv-interval{width:74px;height:28px}
.mv-updated{font-variant-numeric:tabular-nums}
.mv-tabs{display:flex;align-items:center;gap:2px;padding:0 12px;border-bottom:1px solid var(--border-soft);overflow-x:auto;scrollbar-width:none}
.mv-tabs::-webkit-scrollbar{display:none}
.mv-tab{display:inline-flex;align-items:center;gap:5px;padding:7px 13px;font-size:12.5px;flex:none;white-space:nowrap;
  color:var(--muted);border-bottom:2px solid transparent;margin-bottom:-1px}
.mv-tab:hover{color:var(--text)}
.mv-tab.on{color:var(--text);font-weight:650;border-bottom-color:var(--primary)}
.mv-sys{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.mv-body{flex:1;min-height:0;overflow:auto;padding:12px}
.mv-alerts{display:flex;flex-direction:column;gap:6px;padding:8px 12px 0}
.mv-alert{display:flex;align-items:center;gap:8px;flex-wrap:wrap;padding:8px 12px;
  border-radius:10px;background:rgba(214,69,69,.08);
  border:1px solid rgba(214,69,69,.28);font-size:12.5px}
.mv-alert-t{font-weight:600}
.mv-error{display:flex;flex-direction:column;align-items:center;gap:9px;padding:44px 24px;text-align:center}
.mv-error-t{font-size:15px;font-weight:650}
.mv-error-m{max-width:640px;word-break:break-all}
.mv-loading{display:flex;flex-direction:column;align-items:center;gap:12px;padding-top:90px}
.mv-spinner{width:24px;height:24px;border-radius:50%;border:3px solid var(--border-soft);
  border-top-color:var(--primary);animation:mv-spin .8s linear infinite}
@keyframes mv-spin{to{transform:rotate(360deg)}}
</style>
