<template>
  <div class="pf">
    <aside class="pf-devices mon-card">
      <button v-for="d in devices" :key="d.key" class="pf-dev" :class="{on:active===d.key}"
              @click="go(d.key)">
        <v-icon size="17" :color="d.color">{{ d.icon }}</v-icon>
        <span class="pf-dev-main">
          <span class="pf-dev-name">{{ $t(d.label || '') }}</span>
          <span class="pf-dev-sub">{{ d.sub }}</span>
        </span>
        <span class="pf-dev-spark"><MetricChart :series="[{data:d.series,color:d.color}]"
          :height="28" :max="d.max" :grid="false" /></span>
        <span class="pf-dev-val">{{ d.value }}</span>
      </button>
    </aside>
    <div ref="wall" class="pf-wall">
      <section class="mon-card pf-wide pf-bigcard">
        <div class="mon-card-h"><span class="mon-mkdot" :style="{background:big.color}"></span>{{ $t(big.label || '') }}
          <span class="mon-sub">{{ big.sub }}</span><span class="sp"></span>
          <span class="pf-bigval">{{ big.value }}</span></div>
        <MetricChart :series="big.series" :height="220" :max="big.max" axis
                     :scale-label="big.scale" :format="big.format" :labels="bigLabels" :stale="stale" />
        <div class="pf-legend" style="margin-top:6px">
          <span v-for="sr in big.series" :key="sr.label"><i :style="{background:sr.color}"></i>{{ $t(sr.label || '') }}</span>
        </div>
        <div class="pf-params">
          <div v-for="r in big.params" :key="r[0]" class="pf-param">
            <span class="pf-param-k">{{ r[0] }}</span><span class="pf-param-v">{{ r[1] }}</span>
          </div>
        </div>
      </section>
      <!-- CPU 详情：每核小曲线墙 -->
      <section :ref="el=>secs.cpu=el" class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-cpu-64-bit</v-icon>CPU
          <span class="mon-sub">{{ sample?.cpu.model }}</span><span class="sp"></span>
          <span v-if="fmtTemp(sample?.cpu.tempC)" class="mon-chip" :class="tempCls(sample.cpu.tempC)">{{ fmtTemp(sample.cpu.tempC) }}</span>
          <span class="mon-big pf-big" :class="'mon-heat'+heat(sample?.cpu.usage)">{{ fmtPct(sample?.cpu.usage) }}</span>
        </div>
        <CoreWall v-if="sample?.cpu.cores.length" :cores="sample.cpu.cores" />
        <div v-else class="mon-note"><v-icon size="14">mdi-information-outline</v-icon>
          <span>{{ $t('每核占用未采集（远程扩展后可用），当前仅总占用') }}</span></div>
        <div class="pf-kvgrid">
          <div class="mon-kv"><span class="k">{{ $t('频率') }}</span><span class="v">{{ sample?.cpu.freqMhz ? (sample.cpu.freqMhz/1000).toFixed(2)+' GHz' : '—' }}</span></div>
          <div class="mon-kv"><span class="k">{{ $t('核心') }}</span><span class="v">{{ coreText }}</span></div>
          <div class="mon-kv"><span class="k">{{ $t('平均负载') }}</span><span class="v">{{ loadText }}</span></div>
          <div class="mon-kv"><span class="k">{{ $t('进程 / 线程') }}</span><span class="v">{{ sample?.cpu.processes ?? sample?.processes.length ?? '—' }} / {{ sample?.cpu.threads ?? '—' }}</span></div>
        </div>
      </section>
      <!-- 内存详情 -->
      <section :ref="el=>secs.mem=el" class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-memory</v-icon>{{ $t('内存') }}<span class="sp"></span>
          <span class="mon-big pf-big" :class="'mon-heat'+heat(sample?.mem.usage)">{{ fmtPct(sample?.mem.usage) }}</span></div>
        <MetricChart :series="[{data:entry?.series.mem || [],color:metricColor('mem'),label:$t('内存')}]" :height="56" :max="100" scale-label="100%"
                     :format="v=>fmtPct(v)" :stale="stale" />
        <div class="pf-membar" :title="memBarTitle">
          <i class="used" :style="{width:pctOf(sample?.mem.used,sample?.mem.total)+'%'}"></i>
          <i class="cached" :style="{width:pctOf(sample?.mem.cached,sample?.mem.total)+'%'}"></i>
          <i class="buffers" :style="{width:pctOf(sample?.mem.buffers,sample?.mem.total)+'%'}"></i>
        </div>
        <div class="pf-legend">
          <span><i class="used"></i>{{ $t('已用') }} {{ fmtBytes(sample?.mem.used) }}</span>
          <span><i class="cached"></i>{{ $t('缓存') }} {{ fmtBytes(sample?.mem.cached) }}</span>
          <span><i class="buffers"></i>{{ $t('缓冲') }} {{ fmtBytes(sample?.mem.buffers) }}</span>
          <span><i class="free"></i>{{ $t('可用') }} {{ fmtBytes(sample?.mem.available) }}</span>
        </div>
        <div class="pf-kvgrid">
          <div class="mon-kv"><span class="k">{{ $t('总量') }}</span><span class="v">{{ fmtBytes(sample?.mem.total) }}</span></div>
          <div class="mon-kv"><span class="k">{{ $t('空闲') }}</span><span class="v">{{ fmtBytes(sample?.mem.free) }}</span></div>
          <div class="mon-kv"><span class="k">Swap</span><span class="v">{{ fmtBytes(sample?.mem.swapUsed) }} / {{ fmtBytes(sample?.mem.swapTotal) }}</span></div>
          <div class="mon-kv"><span class="k">{{ $t('内存压力') }}</span>
            <span class="v" :class="'mon-heat'+heat(sample?.mem.usage)">{{ pressureText }}</span></div>
        </div>
        <div v-if="sample?.mem.swapTotal" class="mon-bar" style="margin-top:4px">
          <i :class="'heat'+heat(pctOf(sample.mem.swapUsed,sample.mem.swapTotal))"
             :style="{width:pctOf(sample.mem.swapUsed,sample.mem.swapTotal)+'%'}"></i></div>
      </section>
      <!-- 磁盘组 + SMART -->
      <section :ref="el=>secs.disk=el" class="mon-card pf-wide">
        <div class="mon-card-h"><v-icon size="15">mdi-harddisk</v-icon>{{ $t('磁盘') }}
          <span class="mon-sub">{{ $t('{0} 个挂载点', [sample?.disks.length || 0]) }}</span></div>
        <div class="pf-disks">
          <div v-for="d in sample?.disks || []" :key="d.mount+d.name" class="pf-disk">
            <div class="pf-disk-h"><b class="mon-mono">{{ d.mount || d.name }}</b>
              <span class="mon-chip">{{ d.fs || '—' }}</span><span class="sp" style="flex:1"></span>
              <span :class="'mon-heat'+heat(d.usage)"><b>{{ fmtPct(d.usage) }}</b></span></div>
            <div class="mon-bar"><i :class="d.usage>=88?'heat2':d.usage>=70?'heat1':'c-disk'" :style="{width:(d.usage ?? 0)+'%'}"></i></div>
            <div class="mon-sub">{{ fmtBytes(d.used) }} / {{ fmtBytes(d.total) }} · {{ $t('可用') }} {{ fmtBytes(d.avail) }}</div>
            <div class="pf-disk-io">
              <span>R <b>{{ fmtRate(d.readBps) }}</b></span>
              <span>W <b>{{ fmtRate(d.writeBps) }}</b></span>
              <span>{{ $t('活动时间') }} <b :class="'mon-heat'+heat(d.activePct)">{{ fmtPct(d.activePct) }}</b></span>
            </div>
            <div v-if="d.smart?.supported" class="pf-smart">
              <span class="mon-chip" :class="d.smart.healthy===false?'bad':'ok'">
                <v-icon size="12">{{ d.smart.healthy===false?'mdi-alert-circle-outline':'mdi-check-circle-outline' }}</v-icon>
                SMART {{ d.smart.healthy===false ? $t('异常') : $t('健康') }}</span>
              <span v-if="fmtTemp(d.smart.tempC)" class="mon-chip">{{ fmtTemp(d.smart.tempC) }}</span>
              <span v-if="d.smart.powerOnHours!=null" class="mon-chip">{{ $t('通电 {0} 小时', [d.smart.powerOnHours]) }}</span>
            </div>
            <div v-else class="mon-note pf-smart-note"><v-icon size="13">mdi-information-outline</v-icon>
              <span>SMART：{{ $t(d.smart?.note || sample?.unsupported?.smart || '当前平台不支持 SMART 读取') }}</span></div>
          </div>
          <div v-if="!sample?.disks.length" class="mon-empty">{{ $t('暂无磁盘数据') }}</div>
        </div>
      </section>
      <!-- 网络 -->
      <section :ref="el=>secs.net=el" class="mon-card pf-wide">
        <div class="mon-card-h"><v-icon size="15">mdi-lan-connect</v-icon>{{ $t('网络') }}<span class="sp"></span>
          <span class="mon-sub">↓ <b>{{ fmtRate(sample?.net.rxBps) }}</b> · ↑ <b>{{ fmtRate(sample?.net.txBps) }}</b></span></div>
        <MetricChart :series="[{data:entry?.series.netRx || [],label:$t('下载'),color:metricColor('net')},
                                {data:entry?.series.netTx || [],label:$t('上传'),color:metricColor('net')+'99'}]"
                     :height="64" :format="v=>fmtRate(v)" :stale="stale" />
        <table class="mon-table pf-ifaces">
          <thead><tr><th>{{ $t('网卡') }}</th><th>IP</th><th class="num">{{ $t('下载') }}</th>
            <th class="num">{{ $t('上传') }}</th><th class="num">{{ $t('累计接收') }}</th><th class="num">{{ $t('累计发送') }}</th></tr></thead>
          <tbody>
            <tr v-for="n in sample?.net.ifaces || []" :key="n.name">
              <td class="mon-mono">{{ n.name }}</td><td class="mon-mono">{{ n.ip || '—' }}</td>
              <td class="num">{{ fmtRate(n.rxBps) }}</td><td class="num">{{ fmtRate(n.txBps) }}</td>
              <td class="num">{{ fmtBytes(n.rxTotal) }}</td><td class="num">{{ fmtBytes(n.txTotal) }}</td>
            </tr>
            <tr v-if="!sample?.net.ifaces.length"><td colspan="6" class="mon-empty">{{ $t('暂无网卡数据') }}</td></tr>
          </tbody>
        </table>
      </section>
      <!-- GPU -->
      <section :ref="el=>secs.gpu=el" class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-expansion-card-variant</v-icon>GPU<span class="sp"></span>
          <span v-if="gpu0" class="mon-big pf-big" :class="'mon-heat'+heat(gpu0.usage)">{{ fmtPct(gpu0.usage) }}</span></div>
        <template v-if="sample?.gpu.devices.length">
          <div v-for="g in sample.gpu.devices" :key="g.name" class="pf-gpu">
            <div class="mon-sub" style="color:var(--text-2)">{{ g.name }}</div>
            <MetricChart :series="[{data:entry?.series.gpu || [],color:metricColor('gpu'),label:'GPU'}]" :height="52" :max="100" scale-label="100%"
                         :format="v=>fmtPct(v)" :stale="stale" />
            <div class="pf-kvgrid">
              <div class="mon-kv"><span class="k">{{ $t('显存') }}</span><span class="v">{{ fmtBytes(g.memUsed) }} / {{ fmtBytes(g.memTotal) }}</span></div>
              <div class="mon-kv"><span class="k">{{ $t('温度') }}</span><span class="v">{{ fmtTemp(g.tempC) || '—' }}</span></div>
              <div class="mon-kv"><span class="k">{{ $t('功耗') }}</span><span class="v">{{ g.powerW!=null ? g.powerW+' W' : '—' }}</span></div>
            </div>
            <div v-if="g.memTotal" class="mon-bar"><i class="c-gpu"
              :style="{width:pctOf(g.memUsed,g.memTotal)+'%'}"></i></div>
          </div>
        </template>
        <div v-else class="mon-note"><v-icon size="14">mdi-information-outline</v-icon>
          <span>{{ $t(sample?.gpu.note || sample?.unsupported?.gpu || '当前平台不支持 GPU 指标') }}</span></div>
      </section>
      <!-- 文件占用 -->
      <section :ref="el=>secs.file=el" class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-file-search-outline</v-icon>{{ $t('文件占用') }}</div>
        <div class="pf-file" :class="{drag:dragging}"
             @dragover.prevent="dragging=true" @dragleave="dragging=false" @drop.prevent="onDrop">
          <v-icon size="20">mdi-file-upload-outline</v-icon>
          <span>{{ $t('拖入文件，或输入路径查询占用进程') }}</span>
        </div>
        <div class="pf-file-row">
          <input v-model="filePath" class="lm-input" :placeholder="source.kind==='local' ? '/path/to/file' : '/var/log/app.log'"
                 @keyup.enter="queryFile">
          <button class="lm-btn primary" :disabled="fileBusy || !filePath.trim()" @click="queryFile">
            {{ fileBusy ? $t('查询中…') : $t('查询') }}</button>
        </div>
        <div v-if="fileErr" class="mon-note" style="margin-top:8px"><v-icon size="14">mdi-alert-circle-outline</v-icon>
          <span>{{ fileErr }}</span></div>
        <table v-else-if="holders" class="mon-table pf-holders">
          <thead><tr><th>{{ $t('进程') }}</th><th class="num">PID</th><th>{{ $t('用户') }}</th><th>{{ $t('模式') }}</th></tr></thead>
          <tbody>
            <tr v-for="h in holders" :key="h.pid+'-'+h.fd">
              <td>{{ h.process }}</td><td class="num mon-mono">{{ h.pid }}</td>
              <td>{{ h.user || '—' }}</td><td>{{ $t(h.mode || '') || '—' }}</td>
            </tr>
            <tr v-if="!holders.length"><td colspan="4" class="mon-empty">{{ $t('没有进程占用该文件') }}</td></tr>
          </tbody>
        </table>
      </section>
    </div>
  </div>
</template>
<script setup>
// 性能页：左侧设备列表 + 右侧详情卡片墙（CPU 每核/内存/磁盘+SMART/网络/GPU/文件占用）。
// 传感器缺失保留卡片结构并标注原因，不假装有数据。
import { ref, reactive, computed } from 'vue'
import MetricChart from './MetricChart.vue'
import CoreWall from './CoreWall.vue'
import { fmtBytes, fmtRate, fmtPct, fmtTemp, fmtUptime, heatLevel, metricColor, fetchFileHolders } from '../../api/monitor.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  source: { type: Object, required: true },
  sample: { type: Object, default: null },
  entry: { type: Object, default: null },
})
const stale = computed(() => props.entry?.status === 'stale')
const heat = (v, w, c) => Math.max(0, heatLevel(v, w, c))
const tempCls = (t) => t >= 85 ? 'bad' : t >= 72 ? 'warn' : 'ok'
const pctOf = (a, b) => (a != null && b ? Math.max(0, Math.min(100, a / b * 100)) : 0)
const gpu0 = computed(() => props.sample?.gpu.devices[0] || null)
const coreText = computed(() => {
  const c = props.sample?.cpu
  if (!c) return '—'
  return c.physicalCores ? $t('{0} 物理 / {1} 逻辑', [c.physicalCores, c.logicalCores ?? '—'])
    : String(c.logicalCores ?? '—')
})
const loadText = computed(() =>
  props.sample?.cpu.load.length ? props.sample.cpu.load.map(v => v.toFixed(2)).join(' / ') : '—')
const pressureText = computed(() => {
  const u = props.sample?.mem.usage
  return u == null ? '—' : u >= 88 ? $t('严重') : u >= 70 ? $t('偏高') : $t('正常')
})
const memBarTitle = computed(() => {
  const m = props.sample?.mem
  return m ? `${$t('已用')} ${fmtBytes(m.used)} · ${$t('缓存')} ${fmtBytes(m.cached)} · ${$t('可用')} ${fmtBytes(m.available)}` : ''
})
const devices = computed(() => {
  const s = props.sample, ser = props.entry?.series || {}
  return [
    { key: 'cpu', icon: 'mdi-cpu-64-bit', color: metricColor('cpu'), label: 'CPU', max: 100,
      series: ser.cpu || [], sub: s?.cpu.model || '—', value: fmtPct(s?.cpu.usage), pct: s?.cpu.usage },
    { key: 'mem', icon: 'mdi-memory', color: metricColor('mem'), label: $t('内存'), max: 100,
      series: ser.mem || [], sub: `${fmtBytes(s?.mem.used)} / ${fmtBytes(s?.mem.total)}`, value: fmtPct(s?.mem.usage), pct: s?.mem.usage },
    { key: 'disk', icon: 'mdi-harddisk', color: metricColor('disk'), label: $t('磁盘'), max: null,
      series: ser.diskRead || [], sub: s?.disks[0] ? `${s.disks[0].mount} ${fmtBytes(s.disks[0].used)} / ${fmtBytes(s.disks[0].total)}` : '—',
      value: fmtPct(s?.disks[0]?.usage), pct: s?.disks[0]?.usage },
    { key: 'net', icon: 'mdi-lan-connect', color: metricColor('net'), label: $t('网络'), max: null,
      series: ser.netRx || [], sub: `↑ ${fmtRate(s?.net.txBps)}`, value: '↓ ' + fmtRate(s?.net.rxBps), pct: null },
    { key: 'gpu', icon: 'mdi-expansion-card-variant', color: metricColor('gpu'), label: 'GPU', max: 100,
      series: ser.gpu || [], sub: gpu0.value?.name || $t('不支持'), value: gpu0.value ? fmtPct(gpu0.value.usage) : '—', pct: gpu0.value?.usage },
    { key: 'file', icon: 'mdi-file-search-outline', color: '#546E7A', label: $t('文件占用'), max: null,
      series: [], sub: $t('查占用进程'), value: '', pct: null },
  ]
})
const bigLabels = computed(() => {
  const n = props.entry?.series.cpu?.length || 0
  const now = Date.now()
  return Array.from({ length: n }, (_, i) => {
    const d = new Date(now - (n - 1 - i) * 1000)
    return String(d.getMinutes()).padStart(2, '0') + ':' + String(d.getSeconds()).padStart(2, '0')
  })
})
const big = computed(() => {
  const s = props.sample, ser = props.entry?.series || {}, k = active.value
  const pct = v => fmtPct(v), rate = v => fmtRate(v)
  const map = {
    cpu: { label: 'CPU', color: metricColor('cpu'), sub: s?.cpu.model || '', value: fmtPct(s?.cpu.usage),
      max: 100, scale: '100%', format: pct,
      series: [{ data: ser.cpu || [], label: 'CPU', color: metricColor('cpu') }],
      params: [[$t('频率'), s?.cpu.freqMhz ? (s.cpu.freqMhz / 1000).toFixed(2) + ' GHz' : '—'],
        [$t('核心'), coreText.value], [$t('平均负载'), loadText.value],
        [$t('温度'), fmtTemp(s?.cpu.tempC) || '—'],
        [$t('进程 / 线程'), `${s?.cpu.processes ?? s?.processes.length ?? '—'} / ${s?.cpu.threads ?? '—'}`],
        [$t('运行'), fmtUptime(s?.source.uptimeSecs)]] },
    mem: { label: $t('内存'), color: metricColor('mem'), sub: fmtBytes(s?.mem.total), value: fmtPct(s?.mem.usage),
      max: 100, scale: fmtBytes(s?.mem.total), format: pct,
      series: [{ data: ser.mem || [], label: $t('内存'), color: metricColor('mem') }],
      params: [[$t('已用'), fmtBytes(s?.mem.used)], [$t('缓存'), fmtBytes(s?.mem.cached)],
        [$t('可用'), fmtBytes(s?.mem.available)], [$t('空闲'), fmtBytes(s?.mem.free)],
        ['Swap', `${fmtBytes(s?.mem.swapUsed)} / ${fmtBytes(s?.mem.swapTotal)}`],
        [$t('内存压力'), pressureText.value]] },
    disk: { label: $t('磁盘'), color: metricColor('disk'), sub: s?.disks[0]?.mount || '', value: fmtPct(s?.disks[0]?.usage),
      max: null, scale: '', format: rate,
      series: [{ data: ser.diskRead || [], label: $t('读'), color: metricColor('disk') },
               { data: ser.diskWrite || [], label: $t('写'), color: metricColor('disk') + '99' }],
      params: [[$t('已用'), fmtBytes(s?.disks[0]?.used)], [$t('可用'), fmtBytes(s?.disks[0]?.avail)],
        [$t('读'), fmtRate(s?.disks[0]?.readBps)], [$t('写'), fmtRate(s?.disks[0]?.writeBps)],
        [$t('活动时间'), fmtPct(s?.disks[0]?.activePct)], [$t('挂载点'), String(s?.disks.length || 0)]] },
    net: { label: $t('网络'), color: metricColor('net'), sub: s?.net.ifaces[0]?.name || '', value: '↓ ' + fmtRate(s?.net.rxBps),
      max: null, scale: '', format: rate,
      series: [{ data: ser.netRx || [], label: $t('下载'), color: metricColor('net') },
               { data: ser.netTx || [], label: $t('上传'), color: metricColor('net') + '99' }],
      params: [[$t('下载'), fmtRate(s?.net.rxBps)], [$t('上传'), fmtRate(s?.net.txBps)],
        [$t('累计接收'), fmtBytes(s?.net.rxTotal)], [$t('累计发送'), fmtBytes(s?.net.txTotal)],
        [$t('网卡'), String(s?.net.ifaces.length || 0)], ['IP', s?.net.ifaces[0]?.ip || '—']] },
    gpu: { label: 'GPU', color: metricColor('gpu'), sub: gpu0.value?.name || $t('当前平台不支持'),
      value: gpu0.value ? fmtPct(gpu0.value.usage) : '—', max: 100, scale: '100%', format: pct,
      series: [{ data: ser.gpu || [], label: 'GPU', color: metricColor('gpu') }],
      params: [[$t('显存'), gpu0.value ? `${fmtBytes(gpu0.value.memUsed)} / ${fmtBytes(gpu0.value.memTotal)}` : '—'],
        [$t('温度'), fmtTemp(gpu0.value?.tempC) || '—'],
        [$t('功耗'), gpu0.value?.powerW != null ? gpu0.value.powerW + ' W' : '—']] },
    file: null,
  }
  return map[k] || map.cpu
})
const active = ref('cpu'), wall = ref(null), secs = reactive({})
function go(key) {
  active.value = key
  if (key === 'file') secs[key]?.scrollIntoView({ behavior: 'smooth', block: 'start' })
  else wall.value?.scrollTo?.({ top: 0, behavior: 'smooth' })
}
// 文件占用查询
const filePath = ref(''), holders = ref(null), fileBusy = ref(false), fileErr = ref(''), dragging = ref(false)
function onDrop(e) {
  dragging.value = false
  const f = e.dataTransfer?.files?.[0]
  if (f) { filePath.value = f.path || f.name; queryFile() }
}
async function queryFile() {
  if (!filePath.value.trim()) return
  fileBusy.value = true; fileErr.value = ''; holders.value = null
  try { holders.value = await fetchFileHolders(props.source, filePath.value.trim()) }
  catch (e) {
    fileErr.value = $t('文件占用查询不可用：{0}', [String(e?.message || e)])
  } finally { fileBusy.value = false }
}
</script>
<style scoped>
.pf{display:grid;grid-template-columns:218px 1fr;gap:10px;align-items:start}
@media (max-width:900px){.pf{grid-template-columns:1fr}.pf-devices{display:flex;overflow-x:auto}}
.pf-devices{padding:6px;position:sticky;top:0}
.pf-dev{display:flex;align-items:center;gap:9px;width:100%;text-align:left;padding:8px 9px;
  border-radius:5px;transition:background-color .15s}
.pf-dev:hover{background:var(--hover)}
.pf-dev.on{background:var(--primary-soft)}
.pf-dev-main{flex:1;min-width:0;display:flex;flex-direction:column}
.pf-dev-name{font-size:12.5px;font-weight:650;white-space:nowrap}
.pf-dev-sub{font-size:10.5px;color:var(--muted);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.pf-dev-val{font-size:12.5px;font-weight:700;font-variant-numeric:tabular-nums;white-space:nowrap}
.pf-wall{display:grid;grid-template-columns:1fr 1fr;gap:10px;min-width:0}
@media (max-width:1180px){.pf-wall{grid-template-columns:1fr}}
.pf-wide{grid-column:1/-1}
.pf-big{font-size:18px}
.pf-cores{display:grid;grid-template-columns:repeat(auto-fill,minmax(76px,1fr));gap:6px}
.pf-core{height:40px;display:flex;align-items:center;justify-content:space-between;gap:6px;
  padding:0 9px;border-radius:5px;background:var(--surface-2);font-variant-numeric:tabular-nums}
.pf-core.h1{background:var(--mon-heat-bg1)}.pf-core.h2{background:var(--mon-heat-bg2)}
.pf-core.h3{background:var(--mon-heat-bg3)}
.pf-core-id{font-size:11px;color:var(--muted)}
.pf-core-id i{font-style:normal;margin-left:3px;padding:0 4px;border-radius:3px;background:var(--primary-soft);color:var(--primary)}
.pf-core b{font-size:13px;font-weight:650}
.pf-dev-spark{width:72px;flex:none}
.pf-bigval{font-size:24px;font-weight:300;font-variant-numeric:tabular-nums}
.pf-params{display:grid;grid-template-columns:repeat(3,1fr);gap:10px 22px;margin-top:12px;
  padding-top:11px;border-top:1px solid var(--border-soft)}
.pf-param{display:flex;flex-direction:column;gap:1px;min-width:0}
.pf-param-k{font-size:11px;color:var(--muted)}
.pf-param-v{font-size:16px;font-weight:550;font-variant-numeric:tabular-nums;
  white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.pf-kvgrid{display:grid;grid-template-columns:1fr 1fr;gap:0 18px;margin-top:8px}
.pf-membar{display:flex;height:10px;border-radius:5px;overflow:hidden;background:var(--surface-2);margin:8px 0 6px}
.pf-membar i{display:block;height:100%;transition:width .6s var(--ease)}
.pf-membar .used,.pf-legend .used{background:var(--mon-mem)}
.pf-membar .cached,.pf-legend .cached{background:var(--mon-mem);opacity:.45}
.pf-membar .buffers,.pf-legend .buffers{background:var(--mon-disk);opacity:.8}
.pf-legend{display:flex;gap:14px;flex-wrap:wrap;font-size:11px;color:var(--muted)}
.pf-legend i{display:inline-block;width:9px;height:9px;border-radius:2px;margin-right:4px}
.pf-legend .free{background:var(--surface-2);border:1px solid var(--border)}
.pf-disks{display:grid;grid-template-columns:repeat(auto-fill,minmax(300px,1fr));gap:12px}
.pf-disk{display:flex;flex-direction:column;gap:5px}
.pf-disk-h{display:flex;align-items:center;gap:7px;font-size:12.5px}
.pf-disk-io{display:flex;gap:16px;font-size:11.5px;color:var(--muted);font-variant-numeric:tabular-nums}
.pf-disk-io b{color:var(--text-2)}
.pf-smart{display:flex;gap:6px;flex-wrap:wrap}
.pf-smart-note{padding:5px 8px}
.pf-ifaces{margin-top:6px}
.pf-file{display:flex;align-items:center;justify-content:center;gap:8px;padding:16px 10px;
  border:1.5px dashed var(--border);border-radius:6px;color:var(--muted);font-size:12px;
  transition:border-color .15s,background-color .15s}
.pf-file.drag{border-color:var(--primary);background:var(--primary-soft);color:var(--primary)}
.pf-file-row{display:flex;gap:8px;margin-top:9px}
.pf-file-row .lm-input{flex:1}
.pf-holders{margin-top:8px}
</style>
