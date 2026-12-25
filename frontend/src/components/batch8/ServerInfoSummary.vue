<template>
  <div class="summary lm-card">
    <div class="s-head">
      <span class="s-title"><v-icon size="16">mdi-server-network</v-icon>{{ name }}</span>
      <label class="realtime" :title="$t('实时刷新')"><input type="checkbox" v-model="realtime">{{ $t('实时') }}</label>
    </div>
    <div class="s-os muted">{{ osLine }}</div>
    <div v-if="err" class="s-err">{{ err }}</div>
    <div v-for="r in rows" :key="r.label" class="s-row">
      <span class="s-label"><v-icon size="15">{{ r.icon }}</v-icon>{{ $t(r.label || '') }}</span>
      <span class="bar"><i :style="{width:r.value+'%',background:r.value>85?'var(--danger)':r.value>65?'#D9930D':'var(--primary)'}"></i></span>
      <span class="s-val mono">{{ r.text }}</span>
    </div>
    <div class="s-grid">
      <div><div class="muted lb">{{ $t('负载') }}</div><div class="mono">{{ loadText }}</div></div>
      <div><div class="muted lb">{{ $t('运行时间') }}</div><div>{{ uptime }}</div></div>
      <div><div class="muted lb"><v-icon size="13">mdi-download</v-icon> {{ $t('下载') }}</div><div class="mono">{{ netIn }}</div></div>
      <div><div class="muted lb"><v-icon size="13">mdi-upload</v-icon> {{ $t('上传') }}</div><div class="mono">{{ netOut }}</div></div>
    </div>
    <button class="lm-btn s-more" @click="expanded=!expanded"><v-icon size="14">{{ expanded?'mdi-chevron-up':'mdi-chevron-down' }}</v-icon>{{ expanded?$t('收起详情'):$t('查看进程与磁盘详情') }}</button>
    <div v-if="expanded" class="s-detail">
      <div class="d-title">{{ $t('占用最高的进程') }}</div>
      <div v-for="p in procs" :key="p.pid" class="d-row"><span class="mono muted">{{ p.pid }}</span><span class="d-name">{{ p.name }}</span><span class="mono">{{ p.cpu }}%</span><span class="mono muted">{{ p.mem }}</span></div>
      <div v-if="real && !procs.length" class="muted d-empty">{{ procErr || $t('正在读取进程…') }}</div>
      <div class="d-title">{{ $t('磁盘') }}</div>
      <div v-for="d in disks" :key="d.mount" class="d-row"><span class="mono">{{ d.mount }}</span><span class="bar"><i :style="{width:d.value+'%'}"></i></span><span class="mono muted">{{ d.used }} / {{ d.total }}</span></div>
    </div>
  </div>
</template>
<script setup>
import { friendlyError } from '../../utils/errors.js'
import { ref, computed, onMounted, watch } from 'vue'
import { serverMetrics } from '../../mock/data.js'
import { isReal, rawOf } from '../../api/real.js'
import { sshMetrics, sshExec, inTauriEnv } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'
import { useActiveInterval } from '../shared/use-active-interval.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:Boolean })
const m = serverMetrics
const real = computed(()=>isReal(props.asset))
const name = computed(()=>props.asset?.name && (props.asset.type==='SSH'||props.asset.type==='SFTP') ? props.asset.name : $t('应用服务器 SSH'))
const cpu = ref(real.value||inTauriEnv()?0:(m.cpu||0)), mem = ref(real.value||inTauriEnv()?0:(m.mem||0)), disk = ref(real.value||inTauriEnv()?0:(m.disk||0))
const realtime = ref(true), expanded = ref(false), err = ref(''), procErr = ref('')
const netIn = ref(real.value?'—':m.netIn), netOut = ref(real.value?'—':m.netOut)
const met = ref(null) // 真 ssh_metrics 原始结果
const fmtKb = kb => !kb ? '—' : kb>=1048576 ? (kb/1048576).toFixed(1)+'G' : Math.round(kb/1024)+'M'
const osLine = computed(()=> real.value
  ? (met.value ? $t('{0} · {1} 核 · 内存 {2} · Swap {3}', [props.asset.host, met.value.cpu_cores, fmtKb(met.value.mem_total_kb), fmtKb(met.value.swap_total_kb)]) : $t('{0} · 正在读取指标…', [props.asset.host]))
  : $t('{0} · 内核 {1}', [m.os, m.kernel]))
const loadText = computed(()=> real.value
  ? (met.value ? [met.value.load1,met.value.load5,met.value.load15].map(v=>Number(v).toFixed(2)).join(' / ') : '—') : m.load)
const uptime = computed(()=>{
  if(!real.value) return [...String(m.uptime)].map(ch => { const c = ch.codePointAt(0); return c <= 0x7f || (c >= 0x4e00 && c <= 0x9fff) ? ch : $t('时') }).join('')
  if(!met.value) return '—'
  const sec = Math.floor(met.value.uptime_secs||0), d = Math.floor(sec/86400), h = Math.floor(sec%86400/3600), min = Math.floor(sec%3600/60)
  return d ? $t('{0} 天 {1} 小时', [d, h]) : h ? $t('{0} 小时 {1} 分', [h, min]) : $t('{0} 分', [min])
})
const cpuReady = ref(false)
const rows = computed(()=>[
  {label:'CPU',icon:'mdi-cpu-64-bit',value:cpu.value,text:real.value&&!cpuReady.value?'—':cpu.value+'%'},
  {label:$t('内存'),icon:'mdi-memory',value:mem.value,text:real.value&&!met.value?'—':mem.value+'%'},
  {label:$t('磁盘'),icon:'mdi-harddisk',value:disk.value,text:real.value&&!met.value?'—':disk.value+'%'}])
const mockProcs = [{pid:1284,name:'order-api (node)',cpu:18.6,mem:'512 MB'},{pid:962,name:'mysqld',cpu:9.1,mem:'1.4 GB'},{pid:1107,name:'nginx',cpu:2.4,mem:'128 MB'},{pid:733,name:'redis-server',cpu:1.2,mem:'96 MB'}]
const realProcs = ref([])
const procs = computed(()=>real.value||inTauriEnv()?realProcs.value:mockProcs)
const disks = computed(()=> real.value
  ? (met.value ? [{mount:'/',used:fmtKb(met.value.disk_used_kb),total:fmtKb(met.value.disk_total_kb),value:disk.value}] : [])
  : [{mount:'/',used:'28G',total:'40G',value:71},{mount:'/data',used:'46G',total:'100G',value:46}])
let prevMet=null, prevMetAt=0, fetching=false
const fmtRate = bps => bps>=1048576 ? (bps/1048576).toFixed(1)+' MB/s'
  : bps>=1024 ? (bps/1024).toFixed(1)+' KB/s' : Math.round(bps)+' B/s'
async function refreshReal(){
  if(fetching) return; fetching=true
  try{
    const cur = await sshMetrics(rawOf(props.asset))
    const now = Date.now()
    if(prevMet && cur.cpu_total_jiffies>prevMet.cpu_total_jiffies){
      const total=cur.cpu_total_jiffies-prevMet.cpu_total_jiffies
      const idle=cur.cpu_idle_jiffies-prevMet.cpu_idle_jiffies
      cpu.value=Math.max(0,Math.min(100,Math.round((total-idle)*1000/total)/10)); cpuReady.value=true
    }
    // 网速：/proc/net/dev 累计字节差分（后端 net_rx/tx_bytes），首帧无差分如实 —
    if(prevMet && now>prevMetAt && cur.net_rx_bytes!=null && prevMet.net_rx_bytes!=null){
      const secs=(now-prevMetAt)/1000
      netIn.value=fmtRate(Math.max(0,cur.net_rx_bytes-prevMet.net_rx_bytes)/secs)
      netOut.value=fmtRate(Math.max(0,(cur.net_tx_bytes||0)-(prevMet.net_tx_bytes||0))/secs)
    }
    prevMet=cur; prevMetAt=now; met.value=cur
    mem.value=Math.round((cur.mem_used_percent||0)*10)/10
    disk.value=Math.round((cur.disk_used_percent||0)*10)/10
    err.value=''
  }catch(e){ err.value=$t('指标读取失败：')+friendlyError(e) }
  finally{ fetching=false }
}
async function loadProcs(){
  if(!real.value) return
  procErr.value=''
  try{
    const r = await sshExec(rawOf(props.asset), 'ps -eo pid,pcpu,pmem,comm --sort=-pcpu | head -n 6')
    realProcs.value = (r?.stdout||'').trim().split('\n').slice(1).map(l=>{
      const t=l.trim().split(/\s+/); return { pid:t[0], cpu:t[1], mem:t[2]+'%', name:t.slice(3).join(' ') }
    }).filter(x=>x.pid)
    if(!realProcs.value.length) procErr.value=(r?.stderr||$t('无进程数据')).trim()
  }catch(e){ procErr.value=$t('进程读取失败：')+e }
}
watch(expanded, v=>{ if(v) loadProcs() })
watch(()=>props.asset?.raw?.id, ()=>{ prevMet=null; prevMetAt=0; netIn.value=real.value?'—':m.netIn; netOut.value=real.value?'—':m.netOut; met.value=null; cpuReady.value=false; realProcs.value=[]; if(real.value){ refreshReal(); if(expanded.value) loadProcs() } })
onMounted(()=>{ if(real.value) refreshReal() })
/* P11：SSH 实时指标只在页签激活且应用可见时轮询（网速差分按时间戳算，暂停不失真） */
useActiveInterval(()=>{ if(!realtime.value) return
  if(real.value){ refreshReal(); return }
  cpu.value=Math.max(6,Math.min(92,cpu.value+Math.round(Math.random()*14-7)))
  mem.value=Math.max(40,Math.min(88,mem.value+Math.round(Math.random()*4-2)))
  netIn.value=(6+Math.random()*16).toFixed(1)+' MB/s'; netOut.value=(3+Math.random()*11).toFixed(1)+' MB/s' },
  () => real.value?3000:2000)
</script>
<style scoped>
.summary{padding:12px 14px}
.s-head{display:flex;align-items:center;justify-content:space-between}
.s-title{display:flex;align-items:center;gap:6px;font-weight:650}
.realtime{display:flex;align-items:center;gap:4px;font-size:12px;color:var(--muted);cursor:pointer}
.s-os{font-size:11px;margin:3px 0 10px}
.s-row{display:flex;align-items:center;gap:9px;padding:4px 0}
.s-label{width:62px;display:flex;align-items:center;gap:5px;color:var(--muted);font-size:12px}
.bar{flex:1;height:6px;border-radius:3px;background:var(--surface-2);overflow:hidden}
.bar i{display:block;height:100%;border-radius:3px;background:var(--primary);transition:width .8s}
.s-val{width:42px;text-align:right;font-size:12px}
.s-grid{display:grid;grid-template-columns:1fr 1fr;gap:9px 14px;margin-top:10px;padding-top:10px;border-top:1px solid var(--border-soft)}
.lb{font-size:11px;margin-bottom:2px}
.s-more{width:100%;justify-content:center;margin-top:12px}
.s-detail{margin-top:10px}
.d-title{font-size:12px;font-weight:600;margin:8px 0 4px}
.d-row{display:flex;align-items:center;gap:10px;padding:3px 0;font-size:12px}
.d-name{flex:1;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.s-err{color:var(--danger);font-size:11px;margin:-4px 0 8px;word-break:break-all}
.d-empty{font-size:11px;padding:4px 0}
</style>
