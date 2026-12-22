<template>
  <div class="mp">
    <div class="mp-head">
      <span class="mp-title"><v-icon size="16">mdi-pulse</v-icon>{{ $t('资源监控') }}</span>
      <button class="lm-icon-btn" :title="$t('立即刷新全部')" @click="refreshAll"><v-icon size="15">mdi-refresh</v-icon></button>
    </div>
    <div class="mp-list">
      <button v-for="s in state.sources" :key="s.id" class="mp-row"
              :class="{on:state.selectedId===s.id}" @click="open(s)">
        <span class="mon-dot" :class="entry(s.id)?.status || 'idle'"></span>
        <span class="mp-main">
          <span class="mp-name">
            <v-icon size="15" :color="kindColor[s.kind]">{{ kindIcon[s.kind] }}</v-icon>
            <span class="mp-name-t">{{ s.name }}</span>
            <span v-if="s.host" class="mp-host">{{ s.host }}</span>
            <span class="mp-spark"><MetricChart
              :series="[{data:entry(s.id)?.series.cpu || [],color:metricColor('cpu')}]"
              :height="22" :max="100" :grid="false" :stale="entry(s.id)?.status==='stale'" /></span>
          </span>
          <span class="mp-bars">
            <span class="mp-metric"><i>CPU</i>
              <span class="mon-bar"><i class="c-cpu"
                :style="{width:(entry(s.id)?.sample?.cpu.usage ?? 0)+'%'}"></i></span>
              <b>{{ fmtPct(entry(s.id)?.sample?.cpu.usage) }}</b>
            </span>
            <span class="mp-metric"><i>{{ $t('内存') }}</i>
              <span class="mon-bar"><i class="c-mem"
                :style="{width:(entry(s.id)?.sample?.mem.usage ?? 0)+'%'}"></i></span>
              <b>{{ fmtPct(entry(s.id)?.sample?.mem.usage) }}</b>
            </span>
          </span>
          <span v-if="entry(s.id)?.status==='error'" class="mp-err">{{ $t('采集失败') }}：{{ entry(s.id).error }}</span>
          <span v-else-if="!entry(s.id)?.sample" class="mp-sub">{{ $t('正在采集…') }}</span>
          <span v-else class="mp-sub">
            ↓ {{ fmtRate(entry(s.id).sample.net.rxBps) }} · ↑ {{ fmtRate(entry(s.id).sample.net.txBps) }}
            <template v-if="fmtTemp(entry(s.id).sample.cpu.tempC)"> · {{ fmtTemp(entry(s.id).sample.cpu.tempC) }}</template>
            <template v-if="entry(s.id).status==='stale'"> · {{ $t('读数已过期') }}</template>
          </span>
        </span>
      </button>
      <div v-if="state.sources.length<2" class="mp-empty">
        {{ $t('暂无 SSH / Docker 连接，添加连接后可在此监控远程服务器') }}
      </div>
    </div>
    <div class="mp-tray">
      <div class="mp-tray-head">
        <span><v-icon size="14">mdi-tray-full</v-icon> {{ $t('托盘读数') }}</span>
        <label class="mp-tray-switch"><input type="checkbox" :checked="trayEnabled" @change="toggleTray($event.target.checked)"> {{ trayEnabled ? $t('已开启') : $t('已关闭') }}</label>
      </div>
      <div v-if="tray" class="mp-tray-body">
        <div class="mp-tray-text mono">{{ tray.text }}</div>
        <div class="mp-sub">{{ tray.tooltip }} · {{ $t('采样于 {0}', [new Date(tray.sampled_at_ms).toLocaleTimeString()]) }}</div>
      </div>
      <div v-else class="mp-sub">{{ mock ? $t('浏览器预览无托盘读数') : $t('尚未采样，开启后显示当前读数') }}</div>
      <div class="mp-tray-row">
        <span>{{ $t('刷新间隔') }}</span>
        <select v-model.number="trayInterval" class="lm-input" style="width:auto" @change="applyTrayInterval">
          <option :value="1000">1s</option><option :value="2000">2s</option>
          <option :value="5000">5s</option><option :value="10000">10s</option>
        </select>
        <button class="lm-btn" :disabled="mock" @click="loadTray">{{ $t('刷新读数') }}</button>
      </div>
    </div>
    <div class="mp-foot">
      <div v-if="avgCpu!=null" class="mp-avg">{{ $t('全部机器 CPU 均值') }} <b>{{ fmtPct(avgCpu) }}</b></div>
      <button class="lm-btn mp-open" @click="open(selected)">
        <v-icon size="15">mdi-monitor-dashboard</v-icon>{{ $t('打开监控详情') }}
      </button>
      <div class="mp-note">{{ mock ? $t('浏览器预览为模拟数据，桌面端走真采集') : $t('面板打开期间每 5 秒巡检全部数据源') }}</div>
    </div>
  </div>
</template>
<script setup>
// rail 监控面板：本机 + SSH + Docker 数据源列表，各带状态点、
// CPU/内存小读数与迷你曲线；点击切到该源并打开监控详情标签页。
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import MetricChart from './MetricChart.vue'
import './monitor.css'
import { monitorState as state, syncSources, selectSource, selectedSource,
  refreshSource, watchMonitor, bindMonitorEvents, entryOf } from '../../api/monitor-store.js'
import { fmtPct, fmtRate, fmtTemp, metricColor } from '../../api/monitor.js'
import { inTauriEnv, invoke } from '../../api/tauri.js'
import { appSettings, setAppSetting } from '../../api/app-settings.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ assets: { type: Array, default: () => [] } })
const emit = defineEmits(['open'])
const mock = !inTauriEnv()
const kindIcon = { local: 'mdi-laptop', ssh: 'mdi-server-network', docker: 'mdi-docker' }
const kindColor = { local: '#3671E8', ssh: '#2E9E5B', docker: '#2496ED' }
const entry = (id) => entryOf(id)
const selected = computed(() => selectedSource())
const avgCpu = computed(() => {
  const vals = state.sources.map(s => entryOf(s.id)?.sample?.cpu.usage).filter(v => v != null)
  return vals.length ? vals.reduce((a, b) => a + b, 0) / vals.length : null
})
function open(source) { selectSource(source.id); emit('open', source) }
function refreshAll() { for (const s of state.sources) refreshSource(s, { force: true }) }
watch(() => props.assets, (a) => syncSources(a), { immediate: true, deep: false })
let unwatch = null
const tray = ref(null)
const trayEnabled = computed(() => !!appSettings['general/基本/托盘显示指标'])
const trayInterval = ref(Number(localStorage.getItem('lmdesk-tray-interval')) || 2000)
async function loadTray(){
  if (mock) return
  try { tray.value = await invoke('monitor_tray_metrics') } catch { tray.value = null }
}
async function toggleTray(enabled){
  setAppSetting('general/基本/托盘显示指标', enabled)
  if (!mock) {
    try { await invoke('monitor_tray_set_enabled', { enabled, intervalMs: trayInterval.value }) } catch {}
    if (enabled) loadTray()
  }
}
async function applyTrayInterval(){
  localStorage.setItem('lmdesk-tray-interval', String(trayInterval.value))
  if (!mock && trayEnabled.value) {
    try { await invoke('monitor_tray_set_enabled', { enabled: true, intervalMs: trayInterval.value }) } catch {}
  }
}
onMounted(() => { bindMonitorEvents(); unwatch = watchMonitor({ overview: true }); loadTray() })
onUnmounted(() => unwatch?.())
</script>
<style scoped>
.mp{display:flex;flex-direction:column;height:100%;min-height:0}
.mp-head{display:flex;align-items:center;height:36px;flex:none;padding:0 6px 0 10px}
.mp-title{display:flex;align-items:center;gap:6px;font-weight:700;font-size:13px;margin-right:auto}
.mp-title .v-icon{color:var(--primary)}
.mp-list{flex:1;overflow:auto;padding:2px 6px 8px;display:flex;flex-direction:column;gap:6px}
.mp-row{display:flex;gap:8px;align-items:flex-start;text-align:left;width:100%;
  padding:9px 10px;border-radius:6px;border:1px solid var(--border-soft);background:var(--surface);
  transition:background-color .15s,border-color .15s}
.mp-row:hover{background:var(--hover)}
.mp-row.on{border-color:var(--primary);background:var(--primary-soft)}
.mp-row .mon-dot{margin-top:5px}
.mp-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:4px}
.mp-name{display:flex;align-items:center;gap:5px;font-size:12.5px;font-weight:650;min-width:0}
.mp-name-t{white-space:nowrap;overflow:hidden;text-overflow:ellipsis;min-width:0}
.mp-host{color:var(--muted);font-size:11px;font-weight:400;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:64px;flex:none}
.mp-bars{display:flex;flex-direction:column;gap:3px}
.mp-metric{display:flex;align-items:center;gap:6px;font-size:10.5px;color:var(--muted)}
.mp-metric i{font-style:normal;width:30px;flex:none}
.mp-metric .mon-bar{flex:1;height:6px}
.mp-metric b{width:40px;font-size:13px;text-align:right;font-variant-numeric:tabular-nums;color:var(--text-2);font-weight:600}
.mp-sub{font-size:10.5px;color:var(--muted);font-variant-numeric:tabular-nums;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.mp-err{font-size:10.5px;color:var(--danger);line-height:1.45;word-break:break-all}
.mp-spark{width:56px;flex:none;margin-left:auto}
.mp-avg{font-size:11.5px;color:var(--muted);padding:2px 2px 8px}
.mp-avg b{color:var(--text);font-variant-numeric:tabular-nums}
.mp-empty{color:var(--muted);font-size:11.5px;line-height:1.7;text-align:center;padding:14px 10px}
.mp-tray{flex:none;padding:8px 10px;border-top:1px solid var(--border-soft);display:flex;flex-direction:column;gap:6px;font-size:12px}
.mp-tray-head{display:flex;align-items:center;justify-content:space-between;font-weight:650}
.mp-tray-switch{display:inline-flex;gap:5px;align-items:center;color:var(--muted);font-weight:400;cursor:pointer}
.mp-tray-text{font-size:13px;font-weight:600}
.mp-tray-row{display:flex;align-items:center;gap:8px;color:var(--muted)}
.mp-tray-row .lm-btn{margin-left:auto}
.mp-foot{flex:none;padding:8px 10px 10px;border-top:1px solid var(--border-soft)}
.mp-open{width:100%;height:32px}
.mp-note{font-size:10.5px;color:var(--muted);text-align:center;margin-top:7px;line-height:1.5}
</style>
