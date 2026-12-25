<template>
  <div class="ov">
    <TopStrip :sample="sample" :entry="entry" />
    <!-- 当前数据源趋势（替补原「全部数据源」卡片墙的空白） -->
    <div class="mon-card ov-trend">
      <div class="mon-sec">
        <span class="mon-legend">
          <span><i class="mon-mkdot" :style="{background:metricColor('cpu')}"></i>CPU</span>
          <span><i class="mon-mkdot" :style="{background:metricColor('mem')}"></i>{{ $t('内存') }}</span>
          <span><i class="mon-mkdot" :style="{background:metricColor('net')}"></i>{{ $t('网络') }}</span>
        </span>
        <span class="sp"></span>
        <span v-if="entry?.status==='stale'" class="mon-chip warn">{{ $t('数据陈旧') }}</span>
      </div>
      <MetricChart :series="trendSeries" :height="190" :max="100" scale-label="100%"
                   :format="v => fmtPct(v)" :stale="entry?.status==='stale'" />
    </div>
    <div class="ov-cols">
      <div class="mon-card ov-fill">
        <div class="mon-sec">{{ $t('系统信息') }}<span class="sp"></span>
          <span v-if="sample?.mock" class="mon-chip warn">{{ $t('模拟数据') }}</span></div>
        <div v-for="r in sysRows" :key="r[0]" class="mon-kv"><span class="k">{{ r[0] }}</span><span class="v">{{ r[1] }}</span></div>
        <template v-if="sample?.disks?.length">
          <div class="mon-sec ov-subh">{{ $t('磁盘分区') }}</div>
          <div v-for="d in sample.disks" :key="d.mount || d.name" class="ov-disk">
            <div class="ov-disk-h"><span>{{ d.mount || d.name }}</span>
              <span class="mon-sub">{{ fmtBytes(d.used) }} / {{ fmtBytes(d.total) }}</span></div>
            <span class="mon-bar"><i class="c-disk" :class="d.usage>=88?'heat2':d.usage>=70?'heat1':''"
              :style="{width:(d.usage||0)+'%'}"></i></span>
          </div>
        </template>
      </div>
      <div class="mon-card ov-fill">
        <div class="mon-sec">{{ $t('占用最高的进程') }}
          <span class="sp"></span>
          <button class="lm-btn ghost ov-more" @click="$emit('goto','processes')">{{ $t('全部进程') }}<v-icon size="13">mdi-chevron-right</v-icon></button>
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
      <div class="mon-card ov-fill">
        <div class="mon-sec">{{ $t('温度传感器') }}</div>
        <template v-if="sample?.temps?.length">
          <div v-for="t in sample.temps" :key="t.label" class="ov-temp">
            <span class="ov-temp-lb">{{ $t(t.label) }}</span>
            <span class="mon-bar"><i :class="t.tempC>=85?'heat2':t.tempC>=72?'heat1':'c-temp'" :style="{width:Math.min(100,t.tempC)+'%'}"></i></span>
            <b :class="'mon-heat'+heat(t.tempC,72,85)">{{ fmtTemp(t.tempC) }}</b>
          </div>
        </template>
        <div v-else class="mon-sub ov-none">{{ $t(sample?.unsupported?.temp || '当前平台未提供温度传感器读数') }}</div>
        <div class="mon-sec ov-subh">{{ $t('负载与进程') }}</div>
        <div class="mon-kv"><span class="k">{{ $t('平均负载') }} 1/5/15</span>
          <span class="v">{{ sample?.cpu.load?.length ? sample.cpu.load.map(v=>v.toFixed(2)).join(' / ') : '—' }}</span></div>
        <div class="mon-kv"><span class="k">{{ $t('进程 / 线程') }}</span>
          <span class="v">{{ sample?.cpu.processes ?? sample?.processes?.length ?? '—' }} / {{ sample?.cpu.threads ?? '—' }}</span></div>
        <div class="mon-kv"><span class="k">{{ $t('监听端口') }}</span>
          <span class="v">{{ sample?.ports?.filter(p=>p.state==='LISTEN').length ?? '—' }}</span></div>
        <div class="mon-kv"><span class="k">{{ $t('网络累计') }}</span>
          <span class="v">↓ {{ fmtBytes(sample?.net.rxTotal) }} · ↑ {{ fmtBytes(sample?.net.txTotal) }}</span></div>
        <template v-if="sample?.net?.ifaces?.length">
          <div class="mon-sec ov-subh">{{ $t('网卡') }}</div>
          <div v-for="ifc in sample.net.ifaces.slice(0,4)" :key="ifc.name" class="mon-kv">
            <span class="k">{{ ifc.name }}</span>
            <span class="v">{{ ifc.ip || '—' }}</span>
          </div>
        </template>
      </div>
    </div>
  </div>
</template>
<script setup>
// 总览：顶部指标条 + 当前源趋势 + 系统信息/Top 进程/温度（数据源切换在左侧面板）
import { computed } from 'vue'
import TopStrip from './TopStrip.vue'
import MetricChart from './MetricChart.vue'
import { fmtBytes, fmtPct, fmtTemp, fmtUptime, heatLevel, heatCellClass, metricColor } from '../../api/monitor.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  source: { type: Object, required: true },
  sample: { type: Object, default: null },
  entry: { type: Object, default: null },
})
defineEmits(['goto'])
const heat = (v, w, c) => Math.max(0, heatLevel(v, w, c))
const topProcs = computed(() =>
  [...(props.sample?.processes || [])].sort((a, b) => b.cpu - a.cpu).slice(0, 12))
const trendSeries = computed(() => {
  const ser = props.entry?.series || {}
  return [
    { data: ser.cpu || [], label: 'CPU', color: metricColor('cpu') },
    { data: ser.mem || [], label: $t('内存'), color: metricColor('mem') },
    // 网络按相对比例映射到 0–100，便于与 CPU/内存同轴
    { data: scaleRateSeries(ser.netRx), label: $t('网络'), color: metricColor('net') },
  ]
})
function scaleRateSeries(arr) {
  const list = arr || []
  const max = Math.max(1, ...list.filter(v => v != null))
  return list.map(v => (v == null ? null : +(v / max * 100).toFixed(1)))
}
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
.ov{display:flex;flex-direction:column;gap:14px;min-height:0}
.ov-trend{display:flex;flex-direction:column}
.ov-cols{display:grid;grid-template-columns:1fr 1.35fr 1fr;gap:14px;align-items:stretch;flex:1;min-height:280px}
@media (max-width:1180px){.ov-cols{grid-template-columns:1fr 1fr}}
@media (max-width:760px){.ov-cols{grid-template-columns:1fr}}
.ov-fill{display:flex;flex-direction:column;min-height:0}
.ov-subh{margin-top:18px;padding-top:14px;border-top:1px solid var(--border-soft)}
.ov-more{height:24px;padding:0 4px;color:var(--primary)}
.ov-top{flex:1}
.ov-pname{max-width:170px;overflow:hidden;text-overflow:ellipsis}
.ov-temp{display:flex;align-items:center;gap:10px;padding:7px 0;font-size:12px}
.ov-temp-lb{width:52px;color:var(--muted);white-space:nowrap}
.ov-temp .mon-bar{flex:1}
.ov-temp b{width:42px;text-align:right;font-variant-numeric:tabular-nums}
.ov-none{padding:4px 0 2px}
.ov-disk{display:flex;flex-direction:column;gap:6px;padding:8px 0 2px}
.ov-disk-h{display:flex;justify-content:space-between;gap:8px;font-size:12.5px}
.ov-disk-h span:first-child{font-weight:550;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
</style>
