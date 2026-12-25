<template>
  <div class="ts" :style="{'--ts-cols': cards.length || 4}">
    <div v-for="c in cards" :key="c.key" class="ts-cell" :class="{'mon-stale':stale}">
      <div class="ts-h"><span class="mon-mkdot" :style="{background:c.color}"></span>{{ $t(c.label || '') }}</div>
      <div class="ts-big">{{ c.value }}<small v-if="c.unit">{{ c.unit }}</small></div>
      <div class="ts-sub" :title="c.sub">{{ c.sub }}</div>
      <div v-if="c.pct != null" class="mon-bar ts-bar"><i :style="{width:Math.min(100,c.pct)+'%',background:c.color}"></i></div>
      <MetricChart class="ts-chart" :series="c.series" :height="44" :max="c.max"
                   :scale-label="c.scale" :format="c.format" :stale="stale" :grid="false" />
    </div>
  </div>
</template>
<script setup>
// 顶部指标连体条（CPU/内存/磁盘/网络，有 GPU 才加一卡）：一框竖分隔、大数字、曲线贴底，
// 指标固定配色，副信息只放两项不截断。对标 Argus 顶部曲线条。
import { computed } from 'vue'
import MetricChart from './MetricChart.vue'
import { fmtBytes, fmtRate, fmtPct, fmtTemp, metricColor } from '../../api/monitor.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  sample: { type: Object, default: null },
  entry: { type: Object, default: null },
})
const stale = computed(() => props.entry?.status === 'stale')
const cards = computed(() => {
  const s = props.sample, ser = props.entry?.series || {}
  if (!s) return []
  const d0 = s.disks[0] || {}
  const gpu = s.gpu?.devices?.[0]
  const rateMax = (arrs) => {
    const m = Math.max(0, ...arrs.flatMap(a => (a || []).filter(v => v != null)))
    return m ? fmtRate(m * 1.15) : ''
  }
  const list = [
    { key: 'cpu', label: 'CPU', color: metricColor('cpu'), max: 100, scale: '100%',
      value: fmtPct(s.cpu.usage).replace('%', ''), unit: '%', pct: s.cpu.usage,
      series: [{ data: ser.cpu || [], color: metricColor('cpu') }], format: v => fmtPct(v),
      sub: [fmtTemp(s.cpu.tempC),
        s.cpu.freqMhz ? (s.cpu.freqMhz / 1000).toFixed(2) + ' GHz' : '']
        .filter(Boolean).join(' · ') || (s.cpu.logicalCores ? $t('{0} 核', [s.cpu.logicalCores]) : '—') },
    { key: 'mem', label: $t('内存'), color: metricColor('mem'), max: 100, scale: fmtBytes(s.mem.total),
      value: fmtPct(s.mem.usage).replace('%', ''), unit: '%', pct: s.mem.usage,
      series: [{ data: ser.mem || [], color: metricColor('mem') }], format: v => fmtPct(v),
      sub: `${fmtBytes(s.mem.used)} / ${fmtBytes(s.mem.total)}` },
    { key: 'disk', label: $t('磁盘'), color: metricColor('disk'), max: null,
      scale: rateMax([ser.diskRead, ser.diskWrite]),
      value: fmtPct(d0.usage).replace('%', ''), unit: '%', pct: d0.usage,
      series: [{ data: ser.diskRead || [], label: $t('读'), color: metricColor('disk') },
               { data: ser.diskWrite || [], label: $t('写'), color: metricColor('disk') + '99' }],
      format: v => fmtRate(v),
      sub: `${$t('读')} ${fmtRate(d0.readBps)} · ${$t('写')} ${fmtRate(d0.writeBps)}` },
    { key: 'net', label: $t('网络'), color: metricColor('net'), max: null,
      scale: rateMax([ser.netRx, ser.netTx]),
      value: fmtRate(s.net.rxBps).replace(/\/s$/, ''), unit: '/s',
      series: [{ data: ser.netRx || [], label: $t('下载'), color: metricColor('net') },
               { data: ser.netTx || [], label: $t('上传'), color: metricColor('net') + '99' }],
      format: v => fmtRate(v),
      sub: `↓ ${fmtRate(s.net.rxBps)} · ↑ ${fmtRate(s.net.txBps)}` },
  ]
  // 拿不到 GPU 设备时整卡隐藏，不展示「不支持」占位
  if (gpu) {
    list.push({ key: 'gpu', label: 'GPU', color: metricColor('gpu'), max: 100, scale: '100%',
      value: fmtPct(gpu.usage).replace('%', ''), unit: '%', pct: gpu.usage,
      series: [{ data: ser.gpu || [], color: metricColor('gpu') }], format: v => fmtPct(v),
      sub: [fmtTemp(gpu.tempC),
        gpu.memTotal ? `${$t('显存')} ${fmtBytes(gpu.memUsed)}` : ''].filter(Boolean).join(' · ') || gpu.name })
  }
  return list
})
</script>
<style scoped>
.ts{display:grid;grid-template-columns:repeat(var(--ts-cols,4),1fr);gap:14px}
@media (max-width:1180px){.ts{grid-template-columns:repeat(3,1fr)}}
@media (max-width:760px){.ts{grid-template-columns:repeat(2,1fr)}}
.ts-cell{padding:16px 16px 0;min-width:0;background:var(--surface);
  border:1px solid var(--border-soft);border-radius:12px;overflow:hidden}
.ts-h{display:flex;align-items:center;gap:6px;font-size:12px;color:var(--muted);font-weight:600}
.ts-big{font-size:34px;font-weight:300;line-height:1.15;font-variant-numeric:tabular-nums;margin-top:4px}
.ts-big small{font-size:14px;color:var(--muted);margin-left:2px}
.ts-sub{font-size:12px;color:var(--muted);line-height:1.5;min-height:18px;
  white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.ts-bar{margin-top:8px}
.ts-chart{margin:4px -16px 0}
</style>
