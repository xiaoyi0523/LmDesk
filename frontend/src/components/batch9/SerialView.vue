<template>
  <!-- 参考实现形态（2026-12-21 实测）：无顶栏/工具栏，条纹终端全区；功能全在右键菜单。
       串口真功能（HEX/行尾/快捷指令/端口枚举）参考实现菜单未见，收进菜单底部 -->
  <div class="sv" @contextmenu.prevent="openMenu" @keydown="onKey">
    <div class="term-wrap" :class="splitDir">
      <div ref="term" class="term mono" :class="{striped:stripedOn,bell:bellFlash}" :style="termStyle" @click="focusInput" @mouseup="onMouseUpCopy">
        <div v-for="(l,i) in lines" :key="i" class="line" :class="l.dir">{{ hexMode?toHex(l.text):l.text }}</div>
        <div v-if="connected" class="line input-line">
          <input ref="inp" v-model="draft" class="term-input mono" spellcheck="false" :disabled="busy"
            @keydown.enter="send()">
        </div>
        <div v-else class="line muted">{{ $t('按任意键重连...') }}</div>
      </div>
      <div v-if="splitDir && !embedded" class="split-pane"><SerialView :asset="asset" embedded /></div>
    </div>
    <div v-if="pasteAsk" class="paste-mask" @click.self="pasteAsk=null">
      <div class="paste-dialog"><div class="paste-title">{{ $t('粘贴多行文本（{0} 行）', [pasteAsk.split('\n').length]) }}</div>
        <pre class="paste-preview">{{ pasteAsk.slice(0,600) }}</pre>
        <div class="paste-foot"><button class="lm-btn" @click="pasteAsk=null">{{ $t('取消') }}</button>
          <button class="lm-btn" @click="confirmPaste('line')">{{ $t('逐行发送') }}</button>
          <button class="lm-btn primary" @click="confirmPaste('direct')">{{ $t('直接粘贴') }}</button></div></div>
    </div>
    <AiSelectionBar v-if="selBar.bar.text" class="ai-sel"
      :actions="[...actionsFor('terminal'), ...actionsFor('frame')]"
      :style="{ left: selBar.bar.x + 'px', top: selBar.bar.y + 'px' }" @action="aiSelAction" />
    <div v-if="note" class="term-notice">{{ note }}</div>
    <div v-if="ctxMenu" class="lm-menu" :style="{left:ctxMenu.x+'px',top:ctxMenu.y+'px'}" @click.stop>
      <div class="mi disabled">{{ $t('操作') }}</div><div class="sep"></div>
      <template v-for="(m,i) in menuItems" :key="i">
        <div v-if="m.sep" class="sep"></div>
        <div v-else class="mi" :class="{danger:m.danger}" @click="menuAct(m)">
          <v-icon size="15">{{ m.icon }}</v-icon><span>{{ $t(m.label || '') }}</span>
          <span v-if="m.key" class="sub">{{ m.key }}</span>
          <v-icon v-if="m.sub" size="14" class="sub-arrow">mdi-chevron-right</v-icon>
          <div v-if="m.sub" class="lm-submenu">
            <div v-for="s in m.sub" :key="s.label" class="mi" @click.stop="menuAct(s)">
              <v-icon size="14">{{ s.checked?'mdi-check':'mdi-blank' }}</v-icon><span>{{ $t(s.label || '') }}</span>
            </div>
          </div>
        </div>
      </template>
    </div>
  </div>
</template>
<script setup>
import { ref, computed, nextTick, onMounted, onUnmounted, watch } from 'vue'
import { isReal, rawOf } from '../../api/real.js'
import { serialPorts, invoke, inTauriEnv, localWriteFile } from '../../api/tauri.js'
import { openWebSearch } from '../../api/search-engines.js'
import { getAppSetting, settingBool, settingNum, onSettingsChange } from '../../api/app-settings.js'
import SerialView from './SerialView.vue'
import { t as $t } from '../../locales/index.js'
import { confirmTerminalCommand, copyMasked } from '../safety/safety-runtime.js'
import AiSelectionBar from '../ai-inline/AiSelectionBar.vue'
import { actionsFor, runAiAction, createSelectionBar } from '../ai-inline/ai-inline.js'
import { takePendingIntent, markIntentConsumed } from '../../app-intent.js'
import { serialOpen, serialWrite, serialSetSignals, serialSignals, serialClose, onSerialData, onSerialClosed } from '../../api/remote-ext.js'
const props = defineProps({ asset: Object, preview: Boolean, embedded: Boolean })
const real = computed(()=>isReal(props.asset))
const ports = ref([]), selectedPort = ref(''), busy = ref(false)
// 串口参数从连接配置 extra 读取（与后端 SerialParams::from_extra 同口径），UI 显示真实参数
const serialCfg = computed(()=>{
  const extra = props.asset?.raw?.extra || {}, cfg = extra.config || {}
  const pick = (...ks)=>{ for(const src of [cfg,extra]) for(const k of ks) if(src[k]!==undefined && src[k]!=='' && src[k]!==null) return src[k]; return undefined }
  const parityRaw = String(pick('parity') ?? $t('无校验(None)'))
  const parity = /odd|奇/i.test(parityRaw) ? 'O' : /even|偶/i.test(parityRaw) ? 'E' : /mark|标记/i.test(parityRaw) ? 'M' : /space|空格/i.test(parityRaw) ? 'S' : 'N'
  return {
    baud: Number(pick('baudRate','baud_rate')) || 115200,
    dataBits: Number(pick('dataBits','data_bits')) || 8,
    stopBits: String(pick('stopBits','stop_bits') ?? '1'),
    parity,
  }
})
const serialSummary = computed(()=>`${serialCfg.value.baud} ${serialCfg.value.dataBits}${serialCfg.value.parity}${serialCfg.value.stopBits}`)
const connected = ref(true), recording = ref(false), hexMode = ref(false)
const CHARSETS = ['UTF-8','GBK','GB2312','GB18030','ISO-8859-1','ASCII']
const normCharset = (v)=>{ const n=String(v||'').trim().toUpperCase(); return n==='LATIN1'?'ISO-8859-1':(CHARSETS.includes(n)?n:'UTF-8') }
const charset = ref(normCharset(props.asset?.raw?.extra?.config?.encoding || props.asset?.raw?.extra?.encoding || getAppSetting('ssh/终端/字符编码'))), eol = ref('crlf'), draft = ref(''), note = ref('')
const discTime = ref(''), term = ref(null), inp = ref(null), ctxMenu = ref(null), splitDir = ref('')
const quickCmds = ['AT','AT+GMR','AT+CSQ','AT+CWMODE?','+++']
let sec = 8, noteTimer = null
const ts = ()=> real.value ? new Date().toTimeString().slice(0,8)
  : '12:0' + Math.floor(sec/60) + ':' + String(sec%60).padStart(2,'0')
function flash(m){ note.value=m; clearTimeout(noteTimer); noteTimer=setTimeout(()=>note.value='',2600) }
// ---- 全局设置消费 ----
const stripedOn = ref(settingBool('appearance-terminal/终端显示/条纹背景'))
const bellFlash = ref(false), pasteAsk = ref(null)
const termStyle = computed(()=>{
  const fs=parseFloat(getAppSetting('appearance-terminal/终端显示/终端字号'))||12
  const lh=settingNum('appearance-terminal/终端显示/终端行高',1)||1
  return { fontSize:fs+'px', lineHeight:(fs*lh)+'px',
    letterSpacing:(settingNum('appearance-terminal/终端显示/终端间距',0)||0)+'px',
    '--term-line-h':(fs*lh)+'px' }
})
function scrollbackCap(){
  const cap=settingNum('appearance-terminal/终端显示/最大缓存行数',1000)
  const back=settingNum('ssh/终端/回滚行数',10000)
  return Math.max(100, Math.min(cap||1000, back||10000))
}
function trimLines(){ const cap=scrollbackCap(); if(lines.value.length>cap) lines.value.splice(0, lines.value.length-cap) }
function onBellCheck(text){
  if(!String(text).includes('\x07') || !settingBool('ssh/终端/响铃提醒')) return
  bellFlash.value=true; setTimeout(()=>bellFlash.value=false,350)
  try{ const ctx=new (window.AudioContext||window.webkitAudioContext)()
    const o=ctx.createOscillator(), g=ctx.createGain()
    o.frequency.value=880; g.gain.value=0.04; o.connect(g); g.connect(ctx.destination)
    o.start(); o.stop(ctx.currentTime+0.12); setTimeout(()=>ctx.close(),300) }catch{}
}
let logFile=''
function logLines(texts){
  if(!settingBool('ssh/SSH/保存终端会话日志') || !texts.length) return
  if(!logFile) logFile='serial-'+new Date().toISOString().slice(0,19).replace(/[:T]/g,'-')+'.log'
  invoke('terminal_log_append',{fileName:logFile,content:texts.join('\n')+'\n'}).catch(()=>{})
}
const selBar = createSelectionBar()
function aiSelAction(id){
  const text = selBar.bar.text; selBar.hide()
  runAiAction(id, { text, charset: charset.value,
    title: id === 'terminal.frame' ? '编码/协议解读' : '分析原因',
    objectName: (selectedPort.value || props.asset?.host || '—') + ' · ' + serialSummary.value, asset: props.asset, selection: text,
    evidence: [{ label: $t('字符编码'), value: charset.value },
      { label: 'RX/TX', value: rxBytes.value + ' B / ' + txBytes.value + ' B' }] })
}
function onMouseUpCopy(e){
  selBar.show(e, String(getSelection()||''))
  if(!settingBool('ssh/终端/选中即复制')) return
  const sel=String(getSelection()||'')
  if(sel) copyMasked(sel).catch(()=>{})
}

const lines = ref(isReal(props.asset) ? [] : [
  { dir:'rx', ts:'12:00:01', text:'[boot] ESP32-S3 ROM bootloader, chip rev v0.2' },
  { dir:'rx', ts:'12:00:02', text:'[boot] flash: 8MB QIO, psram: 8MB, cpu 240MHz' },
  { dir:'rx', ts:'12:00:03', text:'ready' },
  { dir:'tx', ts:'12:00:05', text:'AT' },
  { dir:'rx', ts:'12:00:05', text:'OK' },
  { dir:'tx', ts:'12:00:07', text:'AT+GMR' },
  { dir:'rx', ts:'12:00:07', text:'AT version:3.2.0.0  SDK version:v5.1  compile time:Dec 18 2026' },
  { dir:'rx', ts:'12:00:07', text:'OK' },
])
const rxBytes = computed(()=>lines.value.filter(l=>l.dir==='rx').reduce((n,l)=>n+l.text.length+2,0))
const txBytes = computed(()=>lines.value.filter(l=>l.dir==='tx').reduce((n,l)=>n+l.text.length+2,0))
function toHex(s){ return [...s].map(c=>c.charCodeAt(0).toString(16).toUpperCase().padStart(2,'0')).join(' ') }
function scroll(){ nextTick(()=>{ if(term.value) term.value.scrollTop = term.value.scrollHeight }) }
function focusInput(){ inp.value?.focus() }
const menuItems = computed(()=>[
  {label:$t('复制'),icon:'mdi-content-copy',key:'Ctrl+Shift+C',act:copySel},
  {label:$t('粘贴'),icon:'mdi-content-paste',key:'Ctrl+Shift+V',act:pasteDraft},
  {label:$t('粘贴选中文本'),icon:'mdi-clipboard-text-outline',act:pasteSel},
  {label:$t('新终端窗口'),icon:'mdi-console',key:'Ctrl+Shift+N',act:newTerminal},
  {label:$t('重新连接'),icon:'mdi-repeat',key:'Ctrl+Shift+R',act:reconnect},
  {label:$t('清屏'),icon:'mdi-eraser',key:'Ctrl+Shift+L',act:()=>{lines.value=[]}},
  {label:$t('字符编码 ({0})', [charset.value]),icon:'mdi-format-text',sub:CHARSETS.map(c=>({
    label:c,checked:charset.value===c,act:()=>{charset.value=c;flash($t('字符编码：')+c+$t('（新数据生效）'))}}))},
  {label:$t('用默认搜索引擎搜索选中文本'),icon:'mdi-search-web',act:searchSel},
  {label:recording.value?$t('停止记录日志'):$t('开始记录日志'),icon:'mdi-timer-play-outline',act:()=>{
    recording.value=!recording.value; flash(recording.value?$t('开始记录日志'):$t('已停止记录日志'))}},
  {label:$t('保存为日志'),icon:'mdi-file-export-outline',act:saveLog},
  {label:$t('信号状态 CTS/DSR/CD/RI'),icon:'mdi-sine-wave',act:refreshSignals},
  {label:'DTR '+(dtrOn.value?$t('开'):$t('关')),icon:'mdi-electric-switch',act:()=>toggleSignal('dtr')},
  {label:'RTS '+(rtsOn.value?$t('开'):$t('关')),icon:'mdi-electric-switch',act:()=>toggleSignal('rts')},
  {label:$t('断开连接'),icon:'mdi-lan-disconnect',key:'Ctrl+W',danger:true,act:disconnect},
  {label:$t('垂直分屏'),icon:'mdi-arrow-split-horizontal',key:'Ctrl+Shift+=',act:()=>split('vertical')},
  {label:$t('水平分屏'),icon:'mdi-arrow-split-vertical',key:'Ctrl+Shift+-',act:()=>split('horizontal')},
  {sep:true},
  {label:$t('串口 {0} · {1}', [real.value?(selectedPort.value||props.asset?.host||'—'):'COM3', serialSummary.value]),icon:'mdi-serial-port',
    sub: real.value ? [...ports.value.map(p=>({label:p.port_name,checked:selectedPort.value===p.port_name,
      act:()=>{selectedPort.value=p.port_name;flash($t('串口：')+p.port_name)}})),
      {label:$t('重新枚举串口'),act:loadPorts}] : [{label:'COM3 · '+serialSummary.value,checked:true,act:()=>{}}]},
  {label:$t('快捷指令'),icon:'mdi-lightning-bolt-outline',
    sub:quickCmds.map(q=>({label:q,act:()=>send(q)}))},
  {label:$t('HEX 显示/发送'),icon:'mdi-hexadecimal',sub:[
    {label:'HEX',checked:hexMode.value,act:()=>{hexMode.value=!hexMode.value;flash('HEX '+(hexMode.value?$t('开'):$t('关')))}}]},
  {label:$t('行尾 ({0})', [eol.value.toUpperCase()]),icon:'mdi-keyboard-return',
    sub:[['crlf','CRLF'],['lf','LF'],['cr','CR'],['none',$t('无行尾')]].map(([v,l])=>({
      label:l,checked:eol.value===v,act:()=>{eol.value=v;flash($t('行尾：')+l)}}))},
  {label:`RX ${rxBytes.value} B · TX ${txBytes.value} B`,icon:'mdi-swap-horizontal',act:()=>{}},
])
async function openMenu(e){
  if(settingBool('ssh/终端/右键粘贴') && !e.shiftKey && real.value){
    try{ const t=await navigator.clipboard.readText()
      if(t){ handlePasteText(t); return } }catch{}
  }
  ctxMenu.value={x:Math.min(e.clientX,innerWidth-280),y:Math.min(e.clientY,innerHeight-560)}
}
function handlePasteText(t){
  const policy=getAppSetting('ssh/终端/粘贴多行时')||'ask'
  if(/\n/.test(t.trim()) && policy==='询问'){ pasteAsk.value=t; return }
  if(/\n/.test(t.trim()) && policy==='line'){ t.split(/\r?\n/).filter(x=>x.trim()).forEach(x=>send(x.trim())); return }
  draft.value+=t.trim(); focusInput()
}
function confirmPaste(mode){ const t=pasteAsk.value; pasteAsk.value=null
  if(!t) return
  if(mode==='line') t.split(/\r?\n/).filter(x=>x.trim()).forEach(x=>send(x.trim()))
  else { draft.value+=t.trim(); focusInput() } }
function menuAct(m){ ctxMenu.value=null; m.act&&m.act() }
function split(dir){ if(props.embedded) return; splitDir.value = splitDir.value===dir?'':dir; nextTick(focusInput) }
function newTerminal(){ if(!splitDir.value) split('vertical'); else focusInput() }
function onKey(e){
  if(!connected.value && !e.metaKey && !e.ctrlKey){ reconnect(); return }
  if(e.ctrlKey && e.shiftKey){
    const k=e.key.toLowerCase()
    if(k==='c'){ e.preventDefault(); copySel() }
    else if(k==='v'){ e.preventDefault(); pasteDraft() }
    else if(k==='n'){ e.preventDefault(); newTerminal() }
    else if(k==='r'){ e.preventDefault(); reconnect() }
    else if(k==='l'){ e.preventDefault(); lines.value=[] }
    else if(e.key==='+'||e.key==='='){ e.preventDefault(); split('vertical') }
    else if(e.key==='_'){ e.preventDefault(); split('horizontal') }
  } else if(e.ctrlKey && e.key.toLowerCase()==='w'){ e.preventDefault(); disconnect() }
}
const replies = {
  'AT':'OK', 'AT+GMR':'AT version:3.2.0.0  SDK version:v5.1\nOK',
  'AT+CSQ':'+CSQ: 24,99\nOK', 'AT+CWMODE?':'+CWMODE:1\nOK', '+++':'OK',
}
async function loadPorts(){
  if(!real.value) return
  try{
    ports.value = await serialPorts() || []
    const names = ports.value.map(x=>x.port_name)
    if(!names.includes(selectedPort.value))
      selectedPort.value = names.includes(props.asset.host) ? props.asset.host : (names[0] || props.asset.host || '')
    lines.value.push({ dir:'rx', ts:ts(), text: ports.value.length
      ? $t('[serial] 枚举到 {0} 个串口：{1}', [ports.value.length, names.join('、')]) : $t('[serial] 未检测到串口') })
    note.value=''
  }catch(e){
    lines.value.push({ dir:'rx', ts:ts(), text:$t('[serial] 枚举串口失败：')+e }); flash($t('枚举串口失败'))
  }
  scroll()
}
async function saveLog(){
  const name = 'serial-' + new Date().toISOString().slice(0,10).replace(/-/g,'') + '.log'
  const text = lines.value.map(l=>`${l.ts} ${l.dir.toUpperCase()} ${l.text}`).join('\n')
  if(!inTauriEnv()){
    const a=document.createElement('a')
    a.href=URL.createObjectURL(new Blob([text],{type:'text/plain;charset=utf-8'}))
    a.download=name; a.click(); URL.revokeObjectURL(a.href)
    flash($t('日志已下载为 ')+name); return
  }
  try{
    const { save } = await import('@tauri-apps/plugin-dialog')
    const path = await save({ defaultPath: name, filters:[{name:'Log',extensions:['log']}] })
    if(!path) return
    await localWriteFile(path, text)
    flash($t('日志已保存为 ')+path)
  }catch(e){ flash($t('保存日志失败：')+e) }
}
async function searchSel(){
  const sel = String(getSelection()||'').trim()
  if(!sel){ flash($t('没有选中文本')); return }
  try{ const { label } = await openWebSearch(sel); flash($t('已用')+label+$t('搜索选中文本')) }
  catch(e){ flash($t('打开搜索失败：')+e) }
}
async function copySel(){
  const sel = String(getSelection()||'')
  try{ await navigator.clipboard.writeText(sel || lines.value.map(l=>l.text).join('\n')); flash(sel?$t('已复制选中文本'):$t('已复制终端内容')) }
  catch{ flash($t('浏览器未授权写入剪贴板')) }
}
async function pasteDraft(){
  if(!real.value){ draft.value+='AT+CSQ'; focusInput(); return }
  try{ handlePasteText(await navigator.clipboard.readText()) }
  catch{ flash($t('浏览器未授权读取剪贴板')) }
}
function pasteSel(){
  const sel = String(getSelection()||'').trim()
  if(sel){ draft.value=sel; focusInput() } else flash($t('没有选中文本'))
}
let sessionId='', unlistenData=null, unlistenClosed=null, partialLine=''
const dtrOn = ref(true), rtsOn = ref(true), signalState = ref(null)
function appendRx(text){
  const clean = String(text||'').replace(/\r\n/g,'\n').replace(/\r/g,'\n')
  const parts = (partialLine + clean).split('\n')
  partialLine = parts.pop() ?? ''
  for(const x of parts) if(x) lines.value.push({ dir:'rx', ts:ts(), text:x })
  if(partialLine) lines.value.push({ dir:'rx', ts:ts(), text:partialLine })
  onBellCheck(clean); logLines(parts.filter(Boolean)); trimLines(); scroll()
}
async function openSession(){
  busy.value=true
  try{
    if(!unlistenData) unlistenData = await onSerialData(p=>{
      if(p.session_id===sessionId || !sessionId) appendRx(p.text)
    })
    if(!unlistenClosed) unlistenClosed = await onSerialClosed(p=>{
      if(p.session_id!==sessionId) return
      connected.value=false; sessionId=''
      lines.value.push({ dir:'rx', ts:ts(), text:$t('[serial] 连接断开：')+(p.reason||'') }); scroll()
    })
    const raw = { ...rawOf(props.asset), host: selectedPort.value || props.asset.host }
    sessionId = await serialOpen(raw)
    connected.value=true
    lines.value.push({ dir:'rx', ts:ts(), text:$t('[serial] {0} · {1}（长连接，持续接收）', [selectedPort.value||props.asset.host, serialSummary.value]) })
    refreshSignals()
  }catch(e){
    connected.value=false
    lines.value.push({ dir:'rx', ts:ts(), text:$t('[serial] 打开失败：')+e })
  }finally{ busy.value=false; scroll(); nextTick(focusInput) }
}
async function refreshSignals(){
  if(!sessionId) return
  try{
    signalState.value = await serialSignals(sessionId)
    const st = signalState.value
    const fmt = v => v===null||v===undefined ? '?' : v ? '1' : '0'
    flash($t('信号 CTS={0} DSR={1} CD={2} RI={3}', [fmt(st.cts),fmt(st.dsr),fmt(st.cd),fmt(st.ri)]))
  }catch(e){ flash($t('读取信号失败：')+e) }
}
async function toggleSignal(kind){
  if(kind==='dtr') dtrOn.value=!dtrOn.value; else rtsOn.value=!rtsOn.value
  if(!sessionId){ flash($t('未连接')); return }
  try{
    await serialSetSignals(sessionId, dtrOn.value, rtsOn.value)
    flash(`${kind.toUpperCase()} = ${kind==='dtr'?dtrOn.value:rtsOn.value}`)
  }catch(e){ flash($t('设置信号失败：')+e) }
}
async function sendReal(t){
  const eolText = { crlf:'\r\n', lf:'\n', cr:'\r', none:'' }[eol.value]
  if(!sessionId){ await openSession(); if(!sessionId) return }
  try{
    await serialWrite(sessionId, hexMode.value ? t : t + eolText, hexMode.value)
  }catch(e){
    lines.value.push({ dir:'rx', ts:ts(), text:$t('[serial] 发送失败：')+e }); flash($t('发送失败'))
  }
  scroll(); nextTick(focusInput)
}
async function send(cmd){
  const t = (cmd ?? draft.value).trim(); if(!t || !connected.value || busy.value) return
  // 与 SSH 终端同一危险确认（真/模拟一致，取消不发送）
  if(!(await confirmTerminalCommand(rawOf(props.asset), t))){
    flash($t('已取消，未执行')); return
  }
  draft.value = ''; sec += 2
  lines.value.push({ dir:'tx', ts:ts(), text:t }); scroll()
  if(real.value){ sendReal(t); return }
  setTimeout(()=>{
    sec += 1
    const r = replies[t.toUpperCase()] || 'ERROR'
    r.split('\n').forEach(x=>lines.value.push({ dir:'rx', ts:ts(), text:x }))
    scroll()
  }, 350)
}
function disconnect(){
  if(real.value && sessionId){ serialClose(sessionId).catch(()=>{}); sessionId='' }
  if(!connected.value) return
  connected.value = false; discTime.value = real.value ? new Date().toLocaleString() : '2026-12-20 12:04:31'
  lines.value.push({ dir:'rx', ts:ts(), text:'[serial] disconnected' }); scroll()
}
function reconnect(){
  if(connected.value && !real.value){ flash($t('已连接')); return }
  connected.value = true; sec += 3
  if(real.value){ loadPorts(); openSession(); return }
  lines.value.push({ dir:'rx', ts:ts(), text:'[serial] COM3 reopened at '+serialSummary.value })
  lines.value.push({ dir:'rx', ts:ts(), text:'ready' }); scroll(); nextTick(focusInput)
}
function emitState(){
  if(props.embedded || !props.asset?.id) return
  dispatchEvent(new CustomEvent('lmdesk:db-state',{detail:{
    assetId:props.asset.id, dbs:[], db:'', cats:[], cat:'',
    breadcrumb:[], tabLabel:null, tabHidden:false,
  }}))
}
function onIntent(e){
  const intent=e.detail?.intent
  if(!intent || String(intent.target?.assetId)!==String(props.asset?.id)) return
  if(intent.kind==='open-terminal' && intent.payload?.command){
    // 意图预填只填输入框不发送；发送时走同一危险确认
    draft.value=String(intent.payload.command).replace(/[\r\n]+/g,' ')
    flash($t('命令已预填，核对后回车发送'))
    nextTick(focusInput)
    e.detail.ack?.()
  }
}
function takePendingTerminalIntent(){
  const pending=takePendingIntent({assetId:props.asset?.id,kinds:['open-terminal']})
  if(pending?.payload?.command && markIntentConsumed(pending.id))
    onIntent({detail:{intent:pending,ack:()=>{}}})
}
function onDocClick(){ ctxMenu.value=null }
let offSettings=null
onMounted(()=>{ emitState(); addEventListener('click',onDocClick); addEventListener('lmdesk:intent',onIntent); takePendingTerminalIntent()
  offSettings=onSettingsChange((key)=>{ stripedOn.value=settingBool('appearance-terminal/终端显示/条纹背景'); trimLines()
    if(key==='ssh/终端/字符编码' && !(props.asset?.raw?.extra?.config?.encoding)) charset.value=normCharset(getAppSetting('ssh/终端/字符编码')) })
  if(real.value){ selectedPort.value = props.asset.host || ''; loadPorts(); openSession() } nextTick(focusInput) })
onUnmounted(()=>{ offSettings?.(); removeEventListener('click',onDocClick); removeEventListener('lmdesk:intent',onIntent); if(sessionId) serialClose(sessionId).catch(()=>{}); unlistenData?.(); unlistenClosed?.() })
watch(()=>props.asset?.id, ()=>{ emitState()
  if(real.value){ lines.value=[]; selectedPort.value=props.asset.host||''; loadPorts() } })
</script>
<style scoped>
.sv{display:flex;flex-direction:column;height:100%;min-height:0;position:relative;background:var(--surface)}
.term-wrap{flex:1;min-height:0;display:flex}
.term-wrap.vertical{flex-direction:column}
.term-wrap .term{flex:1;min-width:0;min-height:0}
.split-pane{flex:1;min-width:0;min-height:0;display:flex}
.term-wrap.horizontal .split-pane{border-left:1px solid var(--border-soft)}
.term-wrap.vertical .split-pane{border-top:1px solid var(--border-soft)}
.split-pane .sv{flex:1;min-width:0}
.term{overflow:auto;padding:2px 4px;font-family:var(--terminal-font,var(--mono));font-size:13px;line-height:17.5px;cursor:text;background:var(--surface)}
.term.striped{background:repeating-linear-gradient(to bottom,var(--surface) 0,var(--surface) var(--term-line-h,17.5px),var(--terminal) var(--term-line-h,17.5px),var(--terminal) calc(var(--term-line-h,17.5px)*2))}
.term.bell{box-shadow:inset 0 0 0 2px var(--warning,#E8912D)}
.paste-mask{position:fixed;inset:0;background:rgba(0,0,0,.32);display:flex;align-items:center;justify-content:center;z-index:200}
.paste-dialog{width:min(560px,90vw);background:var(--surface);border-radius:8px;box-shadow:var(--shadow);padding:16px;display:flex;flex-direction:column;gap:12px}
.paste-title{font-size:14px;font-weight:600}
.paste-preview{max-height:180px;overflow:auto;background:var(--surface-2);border-radius:4px;padding:10px;font-size:12px;white-space:pre-wrap;word-break:break-all;margin:0}
.paste-foot{display:flex;justify-content:flex-end;gap:8px}
.line{white-space:pre-wrap;word-break:break-all;min-height:var(--term-line-h,17.5px)}
.line.tx{color:var(--primary)}
.line.muted{color:var(--muted)}
.input-line{display:flex;align-items:center}
.term-input{flex:1;border:none;outline:none;background:none;font-size:13px;padding:0;font-family:var(--mono)}
.ai-sel{position:fixed;z-index:60}
.term-notice{position:absolute;left:50%;bottom:18px;transform:translateX(-50%);background:var(--text);color:var(--bg);
  padding:7px 14px;border-radius:4px;font-size:12px;box-shadow:var(--shadow);z-index:50}
.sub-arrow{color:var(--muted)}
.lm-menu .mi{position:relative;overflow:visible}
.lm-menu .mi.danger{color:var(--danger)}
.lm-submenu{display:none;position:absolute;left:100%;top:-5px;min-width:150px;background:var(--menu-bg);
  border:.5px solid var(--border-soft);border-radius:6px;box-shadow:var(--shadow-menu);padding:5px 4px;z-index:1}
.lm-menu .mi:hover .lm-submenu{display:block}
</style>
