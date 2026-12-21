<template>
  <div class="ov">
    <TopStrip :sample="sample" :entry="entry" />
    <div class="ov-sec-h"><v-icon size="15">mdi-view-dashboard-outline</v-icon>{{ $t('全部数据源') }}
      <span class="mon-sub">{{ $t('点击卡片切换到该数据源') }}</span></div>
    <div class="ov-grid">
      <button v-for="s in state.sources" :key="s.id" class="mon-card ov-src"
              :class="{on:state.selectedId===s.id}" @click="pick(s)">
        <div class="mon-card-h">
          <span class="mon-dot" :class="entryOf(s.id)?.status || 'idle'"></span>
          <v-icon size="15" :color="kindColor[s.kind]">{{ kindIcon[s.kind] }}</v-icon>
          <span class="ov-src-name">{{ s.name }}</span><span class="sp"></span>
          <span class="mon-chip">{{ kindLabel[s.kind] }}</span>
        </div>
        <template v-if="entryOf(s.id)?.sample">
          <div class="ov-nums">
            <div><div class="ov-lb"><span class="mon-mkdot" :style="{background:metricColor('cpu')}"></span>CPU</div>
              <div class="ov-num">{{ fmtPct(entryOf(s.id).sample.cpu.usage) }}</div></div>
            <div><div class="ov-lb"><span class="mon-mkdot" :style="{background:metricColor('mem')}"></span>{{ $t('内存') }}</div>
              <div class="ov-num">{{ fmtPct(entryOf(s.id).sample.mem.usage) }}</div></div>
            <div><div class="ov-lb"><span class="mon-mkdot" :style="{background:metricColor('disk')}"></span>{{ $t('磁盘') }}</div>
              <div class="ov-num">{{ fmtPct(entryOf(s.id).sample.disks[0]?.usage) }}</div></div>
            <div><div class="ov-lb"><span class="mon-mkdot" :style="{background:metricColor('temp')}"></span>{{ $t('温度') }}</div>
              <div class="ov-num">{{ fmtTemp(entryOf(s.id).sample.cpu.tempC) || '—' }}</div></div>
          </div>
          <MetricChart :series="[{data:entryOf(s.id).series.cpu,label:'CPU',color:metricColor('cpu')},
                                 {data:entryOf(s.id).series.mem,label:$t('内存'),color:metricColor('mem')}]"
                       :height="44" :max="100" scale-label="100%" :format="v=>fmtPct(v)"
                       :stale="entryOf(s.id).status==='stale'" />
          <div class="ov-legend">
            <span><span class="mon-mkdot" :style="{background:metricColor('cpu')}"></span>CPU</span>
            <span><span class="mon-mkdot" :style="{background:metricColor('mem')}"></span>{{ $t('内存') }}</span>
          </div>
          <div class="mon-sub ov-src-sub">
            {{ entryOf(s.id).sample.source.hostname || s.host || '—' }} ·
            ↓ {{ fmtRate(entryOf(s.id).sample.net.rxBps) }} ↑ {{ fmtRate(entryOf(s.id).sample.net.txBps) }} ·
            {{ $t('运行') }} {{ fmtUptime(entryOf(s.id).sample.source.uptimeSecs) }}
          </div>
        </template>
        <div v-else-if="entryOf(s.id)?.status==='error'" class="mon-note">
          <v-icon size="14">mdi-alert-circle-outline</v-icon>
          <span>{{ $t('采集失败') }}：{{ entryOf(s.id).error }}</span>
        </div>
        <div v-else class="mon-sub ov-wait">{{ $t('正在采集…') }}</div>
      </button>
    </div>
    <div class="ov-cols">
      <div class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-information-outline</v-icon>{{ $t('系统信息') }}<span class="sp"></span>
          <span v-if="sample?.mock" class="mon-chip warn">{{ $t('模拟数据') }}</span></div>
        <div v-for="r in sysRows" :key="r[0]" class="mon-kv"><span class="k">{{ r[0] }}</span><span class="v">{{ r[1] }}</span></div>
      </div>
      <div class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-format-list-numbered</v-icon>{{ $t('占用最高的进程') }}
          <span class="sp"></span>
          <button class="hx-btn ghost ov-more" @click="$emit('goto','processes')">{{ $t('全部进程') }}<v-icon size="13">mdi-chevron-right</v-icon></button>
        </div>
        <table class="mon-table ov-top">
          <thead><tr><th>{{ $t('进程') }}</th><th class="num">PID</th><th class="num">CPU</th><th class="num">{{ $t('内存') }}</th></tr></thead>
          <tbody>
            <tr v-for="p in topProcs" :key="p.pid">
              <td class="ov-pname" :title="p.cmd || p.name">{{ p.name }}</td>
              <td class="num mon-mono">{{ p.pid }}</td>
              <td class="num"><span class="mon-cell-heat" :class="heatCellClass(p.cpu)">{{ fmtPct(p.cpu,1) }}</span></td>
              <td class="num">{{ fmtBytes(p.memBytes) }}</td>
            </tr>
            <tr v-if="!topProcs.length"><td colspan="4" class="mon-empty">{{ $t('暂无进程数据') }}</td></tr>
          </tbody>
        </table>
      </div>
      <div class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-thermometer</v-icon>{{ $t('温度传感器') }}</div>
        <template v-if="sample?.temps.length">
          <div v-for="t in sample.temps" :key="t.label" class="ov-temp">
            <span class="ov-temp-lb">{{ $t(t.label) }}</span>
            <span class="mon-bar"><i :class="t.tempC>=85?'heat2':t.tempC>=72?'heat1':'c-temp'" :style="{width:Math.min(100,t.tempC)+'%'}"></i></span>
            <b :class="'mon-heat'+heat(t.tempC,72,85)">{{ fmtTemp(t.tempC) }}</b>
          </div>
        </template>
        <div v-else class="mon-note"><v-icon size="14">mdi-information-outline</v-icon>
          <span>{{ $t(sample?.unsupported?.temp || '当前平台未提供温度传感器读数') }}</span></div>
        <div class="mon-card-h" style="margin-top:12px"><v-icon size="15">mdi-gauge</v-icon>{{ $t('负载与进程') }}</div>
        <div class="mon-kv"><span class="k">{{ $t('平均负载') }} 1/5/15</span>
          <span class="v">{{ sample?.cpu.load.length ? sample.cpu.load.map(v=>v.toFixed(2)).join(' / ') : '—' }}</span></div>
        <div class="mon-kv"><span class="k">{{ $t('进程 / 线程') }}</span>
          <span class="v">{{ sample?.cpu.processes ?? sample?.processes.length ?? '—' }} / {{ sample?.cpu.threads ?? '—' }}</span></div>
        <div class="mon-kv"><span class="k">{{ $t('监听端口') }}</span>
          <span class="v">{{ sample?.ports.filter(p=>p.state==='LISTEN').length ?? '—' }}</span></div>
      </div>
    </div>
  </div>
</template>
<script setup>
// 总览：顶部五卡 + 多数据源卡片墙 + 系统信息/Top 进程/温度。
import { computed } from 'vue'
import TopStrip from './TopStrip.vue'
import MetricChart from './MetricChart.vue'
import { monitorState as state, entryOf, selectSource } from '../../api/monitor-store.js'
import { fmtBytes, fmtRate, fmtPct, fmtTemp, fmtUptime, heatLevel, heatCellClass, metricColor } from '../../api/monitor.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  source: { type: Object, required: true },
  sample: { type: Object, default: null },
  entry: { type: Object, default: null },
})
defineEmits(['goto'])
const kindIcon = { local: 'mdi-laptop', ssh: 'mdi-server-network', docker: 'mdi-docker' }
const kindColor = { local: '#3671E8', ssh: '#2E9E5B', docker: '#2496ED' }
const kindLabel = computed(() => ({ local: $t('本机'), ssh: 'SSH', docker: 'Docker' }))
const heat = (v, w, c) => Math.max(0, heatLevel(v, w, c))
function pick(s) { selectSource(s.id) }
const topProcs = computed(() =>
  [...(props.sample?.processes || [])].sort((a, b) => b.cpu - a.cpu).slice(0, 8))
const sysRows = computed(() => {
  const s = props.sample
  if (!s) return []
  return [
    [$t('主机名'), s.source.hostname || '—'],
    [$t('操作系统'), [s.source.os, s.source.arch].filter(Boolean).join(' · ') || '—'],
    [$t('内核'), s.source.kernel || '—'],
    ['CPU', s.cpu.model || '—'],
    [$t('核心'), s.cpu.physicalCores
      ? $t('{0} 物理 / {1} 逻辑', [s.cpu.physicalCores, s.cpu.logicalCores ?? '—'])
      : (s.cpu.logicalCores ?? '—')],
    [$t('内存总量'), fmtBytes(s.mem.total)],
    [$t('运行时长'), fmtUptime(s.source.uptimeSecs)],
    [$t('数据源'), props.source.kind === 'local' ? $t('本机采集')
      : props.source.kind === 'ssh' ? 'SSH ' + (props.source.host || '') : 'Docker ' + (props.source.host || '')],
  ]
})
</script>
<style scoped>
.ov{display:flex;flex-direction:column;gap:12px}
.ov-sec-h{display:flex;align-items:center;gap:6px;font-size:12.5px;font-weight:650;margin-top:2px}
.ov-sec-h .v-icon{color:var(--muted)}
.ov-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(300px,1fr));gap:12px}
.ov-src{text-align:left;cursor:pointer;transition:border-color .15s,background-color .15s}
.ov-src:hover{background:var(--hover)}
.ov-src.on{border-color:var(--primary)}
.ov-src-name{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.ov-nums{display:grid;grid-template-columns:repeat(4,1fr);gap:8px;margin:2px 0 4px}
.ov-num{font-size:18px;font-weight:600;font-variant-numeric:tabular-nums}
.ov-lb{display:flex;align-items:center;gap:4px;font-size:11px;color:var(--muted)}
.ov-legend{display:flex;gap:14px;font-size:11px;color:var(--muted);margin-top:2px}
.ov-legend span{display:inline-flex;align-items:center;gap:4px}
.ov-src-sub{margin-top:4px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.ov-wait{padding:18px 0;text-align:center}
.ov-cols{display:grid;grid-template-columns:1fr 1.35fr 1fr;gap:12px;align-items:stretch}
@media (max-width:1180px){.ov-cols{grid-template-columns:1fr 1fr}}
@media (max-width:760px){.ov-cols{grid-template-columns:1fr}}
.ov-more{height:22px;padding:0 4px;color:var(--primary)}
.ov-top td,.ov-top th{padding:3.5px 6px}
.ov-pname{max-width:170px;overflow:hidden;text-overflow:ellipsis}
.ov-temp{display:flex;align-items:center;gap:8px;padding:3px 0;font-size:11.5px}
.ov-temp-lb{width:52px;color:var(--muted);white-space:nowrap}
.ov-temp .mon-bar{flex:1}
.ov-temp b{width:42px;text-align:right;font-variant-numeric:tabular-nums}
</style>
