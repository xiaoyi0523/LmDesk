<template>
  <!-- 参考实现形态（2026-12-21 实测）：无顶栏/工具栏，条纹终端全区；功能全在右键菜单 -->
  <div class="tv" @contextmenu.prevent="openMenu" @keydown="onKey">
    <div class="term-wrap" :class="splitDir">
      <div ref="term" class="term mono" :class="{striped:stripedOn,bell:bellFlash}" :style="termStyle" @click="focusInput" @mouseup="onMouseUpCopy">
        <div v-for="(l,i) in lines" :key="i" class="line" :class="l.cls">{{ l.text }}</div>
        <div v-if="connected" class="line input-line">
          <span class="prompt">{{ promptText }}</span>
          <input ref="inp" v-model="draft" class="term-input mono" spellcheck="false" :disabled="busy"
            @keydown.enter="run" @keydown.up.prevent="histMove(-1)" @keydown.down.prevent="histMove(1)">
        </div>
        <div v-else class="line muted">{{ $t('按任意键重连...') }}</div>
      </div>
      <div v-if="splitDir && !embedded" class="split-pane"><TelnetView :asset="asset" embedded /></div>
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
import { invoke, inTauriEnv, localWriteFile } from '../../api/tauri.js'
import { openWebSearch } from '../../api/search-engines.js'
import { getAppSetting, settingBool, settingNum, onSettingsChange } from '../../api/app-settings.js'
import TelnetView from './TelnetView.vue'
import { t as $t } from '../../locales/index.js'
import { confirmTerminalCommand, copyMasked } from '../safety/safety-runtime.js'
import AiSelectionBar from '../ai-inline/AiSelectionBar.vue'
import { actionsFor, runAiAction, createSelectionBar } from '../ai-inline/ai-inline.js'
import { takePendingIntent, markIntentConsumed } from '../../app-intent.js'
import { telnetOpen, telnetWrite, telnetResize, telnetClose, onTelnetData, onTelnetClosed } from '../../api/remote-ext.js'
const props = defineProps({ asset: Object, preview: Boolean, embedded: Boolean })
const splitDir = ref('')
const host = computed(()=>props.asset?.type==='Telnet' ? props.asset.host : '192.168.1.1')
const port = computed(()=>props.asset?.type==='Telnet' ? props.asset.port : 23)
const real = computed(()=>isReal(props.asset))
const promptText = computed(()=>real.value ? host.value+'>' : '<SW-Core>')
const CHARSETS = ['UTF-8','GBK','GB2312','GB18030','ISO-8859-1','ASCII']
const normCharset = (v)=>{ const n=String(v||'').trim().toUpperCase(); return n==='LATIN1'?'ISO-8859-1':(CHARSETS.includes(n)?n:'UTF-8') }
const connected = ref(true), recording = ref(false), busy = ref(false)
const charset = ref(normCharset(props.asset?.raw?.extra?.config?.encoding || props.asset?.raw?.extra?.encoding || getAppSetting('ssh/终端/字符编码')))
const draft = ref(''), note = ref(''), discTime = ref(''), term = ref(null), inp = ref(null)
const ctxMenu = ref(null)
const cmdHist = ref([]); let histIdx = -1
let noteTimer = null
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
  if(!logFile) logFile='telnet-'+new Date().toISOString().slice(0,19).replace(/[:T]/g,'-')+'.log'
  invoke('terminal_log_append',{fileName:logFile,content:texts.join('\n')+'\n'}).catch(()=>{})
}
const selBar = createSelectionBar()
function aiSelAction(id){
  const text = selBar.bar.text; selBar.hide()
  runAiAction(id, { text, charset: charset.value,
    title: id === 'terminal.frame' ? '编码/协议解读' : '分析原因',
    objectName: host.value + ':' + port.value, asset: props.asset, selection: text,
    evidence: [{ label: $t('字符编码'), value: charset.value }] })
}
function onMouseUpCopy(e){
  selBar.show(e, String(getSelection()||''))
  if(!settingBool('ssh/终端/选中即复制')) return
  const sel=String(getSelection()||'')
  if(sel) copyMasked(sel).catch(()=>{})
}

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
  {label:$t('发送 Ctrl-C'),icon:'mdi-stop-circle-outline',key:'Ctrl+C',act:sendCtrlC},
  {label:hexSend.value?$t('Hex 发送：开'):$t('Hex 发送：关'),icon:'mdi-hexadecimal',act:()=>{hexSend.value=!hexSend.value;flash(hexSend.value?$t('Hex 发送已开（输入如 03 FF）'):$t('Hex 发送已关'))}},
  {label:$t('断开连接'),icon:'mdi-lan-disconnect',key:'Ctrl+W',danger:true,act:disconnect},
  {label:$t('垂直分屏'),icon:'mdi-arrow-split-horizontal',key:'Ctrl+Shift+=',act:()=>split('vertical')},
  {label:$t('水平分屏'),icon:'mdi-arrow-split-vertical',key:'Ctrl+Shift+-',act:()=>split('horizontal')},
])
async function openMenu(e){
  if(settingBool('ssh/终端/右键粘贴') && !e.shiftKey && real.value){
    try{ const t=await navigator.clipboard.readText()
      if(t){ handlePasteText(t); return } }catch{}
  }
  ctxMenu.value={x:Math.min(e.clientX,innerWidth-240),y:Math.min(e.clientY,innerHeight-430)}
}
function handlePasteText(t){
  const policy=getAppSetting('ssh/终端/粘贴多行时')||'ask'
  if(/\n/.test(t.trim()) && policy==='询问'){ pasteAsk.value=t; return }
  if(/\n/.test(t.trim()) && policy==='line'){
    t.split(/\r?\n/).filter(x=>x.trim()).forEach(x=>{ draft.value=x.trim(); run() }); return }
  draft.value=t.trim(); focusInput()
}
function confirmPaste(mode){ const t=pasteAsk.value; pasteAsk.value=null
  if(!t) return
  if(mode==='line') t.split(/\r?\n/).filter(x=>x.trim()).forEach(x=>{ draft.value=x.trim(); run() })
  else { draft.value=t.trim(); focusInput() } }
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
  else if(e.ctrlKey && e.key.toLowerCase()==='c' && real.value && !String(getSelection()||'')){
    e.preventDefault(); sendCtrlC()
  }
}
function histMove(d){
  if(!cmdHist.value.length) return
  histIdx = histIdx<0 ? cmdHist.value.length-1 : Math.min(cmdHist.value.length, Math.max(0, histIdx+d))
  draft.value = cmdHist.value[histIdx] || ''
  if(histIdx>=cmdHist.value.length) histIdx=-1
}
async function saveLog(){
  const name = 'telnet-' + new Date().toISOString().slice(0,10).replace(/-/g,'') + '.log'
  const text = lines.value.map(l=>l.text).join('\n')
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
  if(!real.value){ draft.value='show version'; focusInput(); return }
  try{ handlePasteText(await navigator.clipboard.readText()) }
  catch{ flash($t('浏览器未授权读取剪贴板')) }
}
function pasteSel(){
  const sel = String(getSelection()||'').trim()
  if(sel){ draft.value=sel; focusInput() } else flash($t('没有选中文本'))
}
const lines = ref(isReal(props.asset) ? [
  { text:$t('Telnet 长连接：持续输出，IAC 协商（NAWS/TTYPE/ECHO/SGA/二进制）自动应答'), cls:'muted' },
] : [
  { text:'Trying 192.168.1.1...', cls:'muted' },
  { text:'Connected to 192.168.1.1. Escape character is \'^]\'.', cls:'muted' },
  { text:'' },
  { text:'******************************************************************************' },
  { text:$t('*  SW-Core  核心交换机  未经授权禁止登录，操作将被记录                        *') },
  { text:'******************************************************************************' },
  { text:'Username: admin' },
  { text:'Password: ********' },
  { text:'<SW-Core>show version' },
  { text:'Huawei Versatile Routing Platform Software' },
  { text:'VRP (R) software, Version 8.180 (S5735 V200R021C00SPC100)' },
  { text:'Uptime is 38 weeks, 4 days, 6 hours, 14 minutes', cls:'muted' },
  { text:'<SW-Core>display interface brief' },
  { text:'Interface          PHY   Protocol  InUti OutUti   inErrors  outErrors' },
  { text:'GE1/0/1            up    up        12%   9%       0         0' },
  { text:'GE1/0/2            up    up        31%   27%      0         0' },
  { text:'XGE1/0/49          up    up        48%   44%      2         0' },
  { text:'GE1/0/24           down  down      0%    0%       0         0', cls:'muted' },
])
function scroll(){ nextTick(()=>{ if(term.value) term.value.scrollTop = term.value.scrollHeight }) }
function focusInput(){ inp.value?.focus() }
const outputs = {
  help:[$t('show version            查看版本与运行时长'),$t('display interface brief 查看接口状态'),
        $t('display cpu-usage       查看 CPU 占用'),$t('ping <ip>               连通性测试'),$t('quit                    退出登录')],
  'show version':['VRP (R) software, Version 8.180 (S5735 V200R021C00SPC100)','Uptime is 38 weeks, 4 days, 6 hours, 16 minutes'],
  'display interface brief':['Interface          PHY   Protocol  InUti OutUti','GE1/0/1            up    up        12%   9%','XGE1/0/49          up    up        48%   44%'],
  'display cpu-usage':['CPU Usage Stat. Cycle: 60 (Second)','CPU utilization for five seconds: 23%: one minute: 21%: five minutes: 19%'],
}
let sessionId='', unlistenData=null, unlistenClosed=null, partialLine=''
const hexSend = ref(false)
function appendOutput(text){
  onBellCheck(text)
  const clean = String(text||'').replace(/\r\n/g,'\n').replace(/\r/g,'\n')
  const parts = (partialLine + clean).split('\n')
  partialLine = parts.pop() ?? ''
  for(const t of parts) lines.value.push({ text:t })
  if(partialLine) lines.value.push({ text:partialLine, cls:'muted' })
  trimLines(); scroll()
  logLines(parts.filter(Boolean))
}
async function openSession(){
  lines.value.push({ text:`Trying ${host.value}:${port.value}...`, cls:'muted' }); scroll()
  busy.value=true
  try{
    if(!unlistenData) unlistenData = await onTelnetData(p=>{
      if(p.session_id===sessionId || !sessionId) appendOutput(p.text)
    })
    if(!unlistenClosed) unlistenClosed = await onTelnetClosed(p=>{
      if(p.session_id!==sessionId) return
      connected.value=false; sessionId=''
      lines.value.push({ text:$t('连接已断开：')+(p.reason||''), cls:'err' }); scroll()
    })
    sessionId = await telnetOpen(rawOf(props.asset))
    connected.value=true
    lines.value.push({ text:$t('已连接（长连接会话，自动登录与会话日志按连接配置）'), cls:'ok' })
    const cols = Math.max(40, Math.floor((term.value?.clientWidth||800)/8))
    const rows = Math.max(10, Math.floor((term.value?.clientHeight||400)/18))
    telnetResize(sessionId, cols, rows).catch(()=>{})
  }catch(e){
    connected.value=false; discTime.value=new Date().toLocaleString()
    lines.value.push({ text:$t('连接失败：')+e, cls:'err' })
  }finally{ busy.value=false; scroll(); nextTick(focusInput) }
}
async function sendCtrlC(){
  if(!real.value || !sessionId){ flash($t('未连接')); return }
  try{ await telnetWrite(sessionId, '\x03') }catch(e){ flash($t('发送失败：')+e) }
}
async function runReal(cmd){
  if(!sessionId){ await openSession(); if(!sessionId) return }
  try{
    await telnetWrite(sessionId, cmd + '\r', hexSend.value)
  }catch(e){
    lines.value.push({ text:$t('发送失败：')+e, cls:'err' }); flash($t('发送失败'))
  }
  scroll(); nextTick(focusInput)
}
async function run(){
  const cmd = draft.value.trim(); histIdx=-1
  // 与 SSH 终端同一危险确认（真/模拟一致，取消不发送且保留草稿）
  if(cmd && !(await confirmTerminalCommand(rawOf(props.asset), cmd))){
    flash($t('已取消，未执行')); return
  }
  draft.value = ''
  if(cmd){ cmdHist.value.push(cmd) }
  lines.value.push({ text:promptText.value + cmd })
  if(real.value){
    if(cmd === 'quit' || cmd === 'exit'){ disconnect(); return }
    if(cmd) runReal(cmd); else scroll()
    return
  }
  if(!cmd){ scroll(); return }
  if(cmd === 'quit' || cmd === 'exit'){ disconnect(); return }
  let out = outputs[cmd]
  if(!out && cmd.startsWith('ping ')){
    const ip = cmd.slice(5)
    out = [`PING ${ip}: 56 data bytes, press CTRL_C to break`,
      `Reply from ${ip}: bytes=56 Sequence=1 ttl=64 time=2 ms`,
      `Reply from ${ip}: bytes=56 Sequence=2 ttl=64 time=1 ms`,
      `--- ${ip} ping statistics --- 2 transmitted, 2 received, 0% packet loss`]
  }
  if(!out) out = [$t('Error: Unrecognized command found at \'^\' position. 输入 help 查看可用命令')]
  out.forEach(t=>lines.value.push({ text:t }))
  scroll()
}
function disconnect(){
  if(real.value && sessionId){ telnetClose(sessionId).catch(()=>{}); sessionId='' }
  if(!connected.value) return
  connected.value = false; discTime.value = real.value ? new Date().toLocaleString() : '2026-12-20 12:06:40'
  lines.value.push({ text:'Connection closed by foreign host.', cls:'muted' }); scroll()
}
function reconnect(){
  if(real.value){ connected.value=true; openSession(); return }
  if(connected.value){ flash($t('已连接')); return }
  connected.value = true
  lines.value.push({ text:`Trying ${host.value}...`, cls:'muted' })
  lines.value.push({ text:'Username: admin' })
  lines.value.push({ text:$t('<SW-Core> 重新连接成功'), cls:'ok' })
  scroll(); nextTick(focusInput)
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
  if(real.value) openSession(); nextTick(focusInput) })
onUnmounted(()=>{ offSettings?.(); removeEventListener('click',onDocClick); removeEventListener('lmdesk:intent',onIntent); if(sessionId) telnetClose(sessionId).catch(()=>{}); unlistenData?.(); unlistenClosed?.() })
watch(()=>props.asset?.id, async ()=>{ emitState(); if(real.value){ if(sessionId) await telnetClose(sessionId).catch(()=>{}); sessionId=''; lines.value=[]; connected.value=true; openSession() } })
</script>
<style scoped>
.tv{display:flex;flex-direction:column;height:100%;min-height:0;position:relative;background:var(--surface)}
.term-wrap{flex:1;min-height:0;display:flex}
.term-wrap.vertical{flex-direction:column}
.term-wrap .term{flex:1;min-width:0;min-height:0}
.split-pane{flex:1;min-width:0;min-height:0;display:flex}
.term-wrap.horizontal .split-pane{border-left:1px solid var(--border-soft)}
.term-wrap.vertical .split-pane{border-top:1px solid var(--border-soft)}
.split-pane .tv{flex:1;min-width:0}
.term{overflow:auto;padding:2px 4px;font-family:var(--terminal-font,var(--mono));font-size:13px;line-height:17.5px;cursor:text;background:var(--surface);color:var(--text)}
.term.striped{background:repeating-linear-gradient(to bottom,var(--surface) 0,var(--surface) var(--term-line-h,17.5px),var(--terminal) var(--term-line-h,17.5px),var(--terminal) calc(var(--term-line-h,17.5px)*2))}
.term.bell{box-shadow:inset 0 0 0 2px var(--warning,#E8912D)}
.paste-mask{position:fixed;inset:0;background:rgba(0,0,0,.32);display:flex;align-items:center;justify-content:center;z-index:200}
.paste-dialog{width:min(560px,90vw);background:var(--surface);color:var(--text);border-radius:8px;box-shadow:var(--shadow);padding:16px;display:flex;flex-direction:column;gap:12px}
.paste-title{font-size:14px;font-weight:600}
.paste-preview{max-height:180px;overflow:auto;background:var(--surface-2);border-radius:4px;padding:10px;font-size:12px;white-space:pre-wrap;word-break:break-all;margin:0;color:var(--text-2)}
.paste-foot{display:flex;justify-content:flex-end;gap:8px}
.line{white-space:pre-wrap;word-break:break-all;min-height:var(--term-line-h,17.5px);color:inherit}
.line.muted{color:var(--muted)} .line.ok{color:var(--success)} .line.err{color:var(--danger)}
.input-line{display:flex;align-items:center;gap:2px}
.prompt{color:var(--success);font-weight:600;flex:none}
.term-input{flex:1;border:none;outline:none;background:none;font-size:13px;padding:0;font-family:var(--mono);color:var(--text);caret-color:var(--text)}
.ai-sel{position:fixed;z-index:60}
.term-notice{position:absolute;left:50%;bottom:18px;transform:translateX(-50%);background:var(--text);color:var(--bg);
  padding:7px 14px;border-radius:4px;font-size:12px;box-shadow:var(--shadow);z-index:50}
.sub-arrow{color:var(--muted)}
.lm-menu .mi{position:relative;overflow:visible}
.lm-menu .mi.danger{color:var(--danger)}
.lm-submenu{display:none;position:absolute;left:100%;top:-5px;min-width:130px;background:var(--menu-bg);
  border:.5px solid var(--border-soft);border-radius:6px;box-shadow:var(--shadow-menu);padding:5px 4px;z-index:1}
.lm-menu .mi:hover .lm-submenu{display:block}
</style>
