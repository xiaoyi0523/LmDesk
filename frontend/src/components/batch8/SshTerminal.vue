<template>
  <div class="ssh-terminal">
    <div v-if="showSearch" class="term-search">
      <v-icon size="15">mdi-magnify</v-icon>
      <input ref="searchRef" v-model="keyword" class="lm-input" :placeholder="$t('在终端输出中查找…')" @keyup.enter="findNext">
      <span class="muted">{{ keyword ? (hits.length ? (hitIdx+1)+' / '+hits.length : $t('无匹配')) : '' }}</span>
      <button class="lm-icon-btn" :title="$t('上一个')" @click="findPrev"><v-icon size="16">mdi-chevron-up</v-icon></button>
      <button class="lm-icon-btn" :title="$t('下一个')" @click="findNext"><v-icon size="16">mdi-chevron-down</v-icon></button>
      <button class="lm-icon-btn" :title="$t('关闭查找')" @click="showSearch=false"><v-icon size="16">mdi-close</v-icon></button>
    </div>
    <div v-if="selText" class="ai-term-bar" @mousedown.prevent>
      <AiSelectionBar :actions="actionsFor('terminal')" @action="aiAnalyzeSel" />
    </div>
    <div ref="hostRef" class="term-host" :class="{striped:stripedOn,bell:bellFlash}" :style="termHostStyle" @contextmenu.prevent="openMenu"></div>
    <div v-if="cmdInputOpen" class="cmd-mask" @click.self="cmdInputOpen=false">
      <div class="cmd-dialog">
        <div class="cmd-title">{{ $t('请输入命令') }}</div>
        <textarea ref="cmdRef" v-model="cmdText" class="lm-input cmd-text" rows="6"
          :placeholder="$t('支持多行命令，确定后发送到终端执行')" @keydown.ctrl.enter="sendCmdInput"></textarea>
        <div class="cmd-foot">
          <button class="lm-btn" @click="cmdInputOpen=false">{{ $t('取消') }}</button>
          <button class="lm-btn primary" @click="sendCmdInput">{{ $t('确定') }}</button>
        </div>
      </div>
    </div>
    <div v-if="menu" class="lm-menu" :style="{left:menu.x+'px',top:menu.y+'px'}" @click.stop>
      <div class="mi disabled">{{ $t('操作') }}</div><div class="sep"></div>
      <template v-for="m in MENU" :key="m.action">
        <div v-if="m.sep" class="sep"></div>
        <div v-else class="mi" :class="{disabled:m.disabled}"
          :title="m.disabled && m.reason ? $t(m.reason || '') : undefined"
          @mouseenter="submenu=m.sub?m.action:null"
          @click="!m.disabled && menuAction(m.action)">
          <v-icon size="15">{{ m.icon }}</v-icon>{{ $t(m.label || '') }}
          <span v-if="m.hotkey" class="mi-hotkey">{{ m.hotkey }}</span>
          <span v-if="m.sub" class="sub">›</span>
        </div>
      </template>
      <div v-if="submenu" class="lm-menu sub-menu">
        <div v-for="m in SUBMENUS[submenu]" :key="m.action" class="mi" @click="menuAction(m.action)">
          <v-icon size="15">{{ m.icon }}</v-icon>{{ $t(m.label || '') }}
        </div>
      </div>
    </div>
    <div v-if="pasteAsk" class="cmd-mask" @click.self="pasteAsk=null">
      <div class="cmd-dialog paste-dialog">
        <div class="cmd-title">{{ $t('粘贴多行文本（{0} 行）', [pasteAsk.split('\n').length]) }}</div>
        <pre class="paste-preview">{{ pasteAsk.slice(0,600) }}</pre>
        <div class="cmd-foot">
          <button class="lm-btn" @click="pasteAsk=null">{{ $t('取消') }}</button>
          <button class="lm-btn" @click="confirmPaste('line')">{{ $t('逐行发送') }}</button>
          <button class="lm-btn primary" @click="confirmPaste('direct')">{{ $t('直接粘贴') }}</button>
        </div>
      </div>
    </div>
    <Transition name="lm-pop"><div v-if="proxyInfo" class="cmd-mask" @click.self="proxyInfo=null">
      <div class="cmd-dialog proxy-dialog">
        <div class="cmd-title"><v-icon size="16">mdi-google-chrome</v-icon> {{ $t('通过服务器代理 Chrome') }}</div>
        <p class="proxy-note">{{ $t(proxyInfo.note || '') }}</p>
        <div class="proxy-row"><span class="muted">{{ $t('SOCKS5 代理') }}</span><code class="mono">{{ proxyInfo.socks }}</code>
          <button class="lm-btn ghost" @click="copyText(proxyInfo.socks)">{{ $t('复制') }}</button></div>
        <div class="proxy-row"><span class="muted">{{ $t('Chrome 启动参数') }}</span><code class="mono proxy-arg">{{ proxyInfo.chromeArg }}</code>
          <button class="lm-btn ghost" @click="copyText(proxyInfo.chromeArg)">{{ $t('复制') }}</button></div>
        <p class="proxy-note muted">{{ $t('用该参数启动 Chrome 后，浏览器流量经当前 SSH 服务器转发；在 SSH 隧道管理中可停止该动态转发。') }}</p>
        <div class="cmd-foot"><button class="lm-btn primary" @click="proxyInfo=null">{{ $t('知道了') }}</button></div>
      </div>
    </div></Transition>
    <div v-if="agentInfo" class="cmd-mask" @click.self="agentInfo=null">
      <div class="cmd-dialog">
        <div class="cmd-title">{{ $t('SSH Agent 身份') }}</div>
        <pre class="paste-preview">{{ agentInfo }}</pre>
        <div class="cmd-foot">
          <button class="lm-btn" @click="testAgentSign">{{ $t('测试签名') }}</button>
          <button class="lm-btn primary" @click="agentInfo=null">{{ $t('关闭') }}</button>
        </div>
      </div>
    </div>
    <div v-if="notice" class="term-notice">{{ notice }}</div>
  </div>
</template>
<script setup>
import { ref, computed, onMounted, onUnmounted, watch, nextTick } from 'vue'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import { createRendererManager } from '../../api/term-renderer.js'
import '@xterm/xterm/css/xterm.css'
import { isReal, rawOf } from '../../api/real.js'
import { invoke, sshTerminalWrite, sshTerminalResize, sshTerminalClose, onTerminalData, createOpenGuard, createPendingBuffer, newClientSessionId,
  inTauriEnv, tunnelList, tunnelCreate, tunnelStart, tunnelStatus, withMfaPrompt, clearMfaCache } from '../../api/tauri.js'
import { errText } from '../../utils/errors.js'
import { sshAgentIdentitiesDetailed, sshAgentTestSign, hostKeyList, hostKeyRevoke, hostKeyExport, hostKeyImport } from '../../api/remote-ext.js'
import { openWebSearch, customSearchEngine } from '../../api/search-engines.js'
import { getAppSetting, settingBool, settingNum, onSettingsChange, fontStack } from '../../api/app-settings.js'
import { t as $t } from '../../locales/index.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import AiSelectionBar from '../ai-inline/AiSelectionBar.vue'
import { actionsFor, runAiAction } from '../ai-inline/ai-inline.js'
import { suggestedCommand } from '../ai-inline/ai-rules.js'
import { assetReadonly } from '../../api/tauri.js'
import { pathFromSelection, terminalPathIntent } from '../../scene-actions2.js'
import { createLineTracker, confirmTerminalCommand, copyMasked, parseOsc133 }
  from '../safety/safety-runtime.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:Boolean })
const emit = defineEmits(['connected','disconnect','split','close','command','new-terminal','ai-cmd'])
const isSsh = computed(()=>props.asset?.type==='SSH' || props.asset?.type==='SFTP')
const host = computed(()=>isSsh.value ? props.asset.host : '192.168.1.20')
const port = computed(()=>isSsh.value ? (props.asset.port||22) : 22)
const user = computed(()=>isSsh.value && props.asset.user ? props.asset.user : 'deploy')
const hostRef = ref(null), searchRef = ref(null)
const real = computed(()=>isReal(props.asset))
const CHARSETS = ['UTF-8','GBK','GB2312','GB18030','ISO-8859-1','ASCII']
const normCharset = (v)=>{ const n=String(v||'').trim().toUpperCase(); return n==='LATIN1'?'ISO-8859-1':(CHARSETS.includes(n)?n:'UTF-8') }
const connected = ref(!isReal(props.asset)), connecting = ref(false)
// 字符编码：连接配置优先，其次设置页 ssh/终端/字符编码默认值
const assetCharset = props.asset?.raw?.extra?.config?.encoding || props.asset?.raw?.extra?.encoding
const charset = ref(normCharset(assetCharset || getAppSetting('ssh/终端/字符编码')))
const fontSize = ref(parseFloat(getAppSetting('appearance-terminal/终端显示/终端字号')) || 13)
const stripedOn = ref(settingBool('appearance-terminal/终端显示/条纹背景'))
const bellFlash = ref(false), pasteAsk = ref(null), agentInfo = ref(null)
const termHostStyle = computed(()=>({
  '--term-line-h': ((parseFloat(getAppSetting('appearance-terminal/终端显示/终端字号'))||12)
    * (settingNum('appearance-terminal/终端显示/终端行高',1)||1)) + 'px',
}))
const customEngine = ref(null)
customSearchEngine().then(e=>customEngine.value=e).catch(()=>{})
const showSearch = ref(false), keyword = ref(''), hits = ref([]), hitIdx = ref(0)
const cols = ref(80), rows = ref(24), menu = ref(null), notice = ref(''), selText = ref('')
let term=null, fit=null, ro=null, line='', hist=[], histIdx=-1, cwd='/home/deploy'
let sessionId='', unlisten=null
const openGuard = createOpenGuard(), pending = createPendingBuffer() // R02/R03 代号+有界缓冲
let clientSessionId = ''
const prompt = ()=>`\x1b[32m${user.value}@lmdesk\x1b[0m:\x1b[34m${cwd.replace('/home/deploy','~')}\x1b[0m$ `
function writePrompt(){ term?.write(prompt()) }
function banner(){
  term.writeln($t('\x1b[36mLmDesk SSH\x1b[0m  正在连接 {0}@{1}:{2} …', [user.value, host.value, port.value]))
  term.writeln($t('\x1b[32m✓\x1b[0m 主机密钥校验通过 (ED25519 SHA256:9f31ac…c204)'))
  term.writeln('Welcome to Ubuntu 24.04.1 LTS (GNU/Linux 6.8.0-45-generic x86_64)')
  term.writeln('')
  term.writeln($t(' * 系统负载: 1.24    进程数: 212    已用内存: 62%'))
  term.writeln($t(' * 磁盘使用: / 71% (28G / 40G)    运行时间: 38 天 6 小时'))
  term.writeln('')
  term.writeln('Last login: Sun Dec 20 11:15:02 2026 from 192.168.1.2')
  writePrompt()
}
function run(cmd){
  const [c,...args]=cmd.split(/\s+/); const arg=args.join(' ')
  switch(c){
    case '': break
    case 'help': term.writeln([$t('可用命令:'),$t('  help            显示本帮助'),$t('  ls [-la]        列出文件'),$t('  cd <目录>       切换目录'),$t('  pwd / whoami    当前目录 / 当前用户'),$t('  df -h           磁盘使用情况'),$t('  free -h         内存使用情况'),$t('  top             进程占用 (快照)'),$t('  ps aux          进程列表'),$t('  uname -a        系统信息'),$t('  date            当前时间'),$t('  echo <文本>     输出文本'),$t('  cat config.yaml 查看配置'),$t('  history         命令历史'),$t('  clear           清屏')].join('\r\n')); break
    case 'ls': term.writeln(args.includes('-la')||args.includes('-l')
      ? ['total 131072','drwxr-xr-x  6 deploy deploy     4096 Dec 20 11:15 .','drwxr-xr-x  3 root   root       4096 Nov 12 09:00 ..','drwxr-xr-x  8 deploy deploy     4096 Dec 19 21:04 \x1b[34mapp\x1b[0m','drwxr-xr-x  2 deploy deploy     4096 Dec 20 12:00 \x1b[34mlogs\x1b[0m','-rw-r--r--  1 deploy deploy     2458 Dec 18 10:22 config.yaml','-rw-r--r--  1 deploy deploy     3174 Dec 18 10:25 docker-compose.yml','-rw-r--r--  1 deploy deploy 134217728 Dec 19 03:00 backup-20261219.tar.gz','-rw-r--r--  1 deploy deploy     4915 Dec 15 16:40 README.md'].join('\r\n')
      : '\x1b[34mapp\x1b[0m  \x1b[34mlogs\x1b[0m  config.yaml  docker-compose.yml  backup-20261219.tar.gz  README.md'); break
    case 'cd': cwd = !arg||arg==='~' ? '/home/deploy' : arg.startsWith('/') ? arg : (arg==='..' ? cwd.split('/').slice(0,-1).join('/')||'/' : cwd+'/'+arg); break
    case 'pwd': term.writeln(cwd); break
    case 'whoami': term.writeln(user.value); break
    case 'date': term.writeln(new Date().toString()); break
    case 'echo': term.writeln(arg); break
    case 'uname': term.writeln('Linux lmdesk 6.8.0-45-generic #45-Ubuntu SMP x86_64 x86_64 x86_64 GNU/Linux'); break
    case 'df': term.writeln(['Filesystem      Size  Used Avail Use% Mounted on','/dev/vda1        40G   28G   12G  \x1b[33m71%\x1b[0m /','tmpfs           1.8G     0  1.8G   0% /dev/shm','/dev/vda2       100G   46G   54G  46% /data'].join('\r\n')); break
    case 'free': term.writeln(['               total        used        free      shared  buff/cache   available','Mem:           3.6Gi       2.2Gi       412Mi        18Mi       1.0Gi       1.2Gi','Swap:          2.0Gi       128Mi       1.9Gi'].join('\r\n')); break
    case 'top': term.writeln(['top - 14:02:11 up 38 days,  6:12,  1 user,  load average: 1.24, 0.98, 0.76','Tasks: 212 total,   1 running, 211 sleeping','%Cpu(s): 34.0 us,  4.2 sy,  0.0 ni, 61.5 id,  0.3 wa','MiB Mem :   3655.0 total,    412.0 free,   2266.0 used,    977.0 buff/cache','','  PID USER      PR  NI    VIRT    RES    SHR S  %CPU  %MEM     TIME+ COMMAND',' 1284 deploy    20   0 1823.4m 512.2m  18.4m S  18.6  14.0  42:17.03 order-api','  962 mysql     20   0 2410.8m   1.4g  22.1m S   9.1  39.2 128:44.51 mysqld',' 1107 deploy    20   0  812.5m 128.4m  12.0m S   2.4   3.5   8:02.19 nginx','  733 redis     20   0  402.1m  96.3m   8.2m S   1.2   2.6   3:51.77 redis-server'].join('\r\n')); break
    case 'ps': term.writeln(['USER         PID %CPU %MEM    VSZ   RSS TTY      STAT START   TIME COMMAND','root           1  0.1  0.4 168204 14208 ?        Ss   Nov12   4:12 /sbin/init','deploy      1284 18.6 14.0 1823400 512200 ?      Sl   Dec19  42:17 node order-api','mysql        962  9.1 39.2 2410800 1433600 ?     Sl   Dec10 128:44 mysqld','deploy      2048  0.0  0.2  12408  7312 pts/0    Ss   14:01   0:00 -bash'].join('\r\n')); break
    case 'cat': term.writeln(arg.includes('config') ? ['server:','  port: 8080','  env: production','database:','  host: 192.168.1.10','  name: order_db','redis:','  host: 192.168.1.12'].join('\r\n') : `\x1b[31mcat: ${arg||''}: No such file or directory\x1b[0m`); break
    case 'history': hist.forEach((h,i)=>term.writeln(`  ${i+1}  ${h}`)); break
    case 'clear': term.clear(); break
    case 'exit': disconnect(); return
    default: term.writeln(`\x1b[31m-bash: ${c}: command not found\x1b[0m`)
  }
  writePrompt()
}
// 场景意图 prefill：命令只填进当前行不回车，用户回车时仍走
// onRealData 的危险确认；多行压成一行防整段注入直接执行。
async function prefillCmd(cmd){
  const text=String(cmd||'').replace(/[\r\n]+/g,' ').trim()
  if(!text) return false
  if(!term||!connected.value){ flash($t('终端未连接，命令未预填')); return false }
  if(real.value){
    if(!sessionId){ flash($t('终端未连接，命令未预填')); return false }
    lineTracker.feed(text); line=lineTracker.line
    try{ await sshTerminalWrite(sessionId, text) }
    catch(e){ flash($t('发送失败：')+e); return false }
  } else { line+=text; term.write(text) }
  term.focus()
  flash($t('命令已预填，核对后回车执行'))
  return true
}
function aiAnalyzeSel() {
  const text = selText.value; if (!text) return
  const ro = assetReadonly(rawOf(props.asset))
  const cmd = suggestedCommand(text)
  runAiAction('terminal.analyze', { text, asset: props.asset,
    objectName: props.asset?.name || host.value, selection: text,
    evidence: [{ label: $t('选中输出'), value: text.slice(0, 300) },
      ...(ro ? [{ label: $t('只读连接'), value: $t('预填已禁用') }] : [])],
    prefillText: cmd, prefillLabel: $t('建议命令'),
    applyLabel: ro ? '' : $t('预填到终端'),
    onApply: ro || !cmd ? null : (v) => prefillCmd(v) })
}
async function execCmd(cmd){
  if(!term||!connected.value){ flash(real.value?$t('终端未连接，命令未发送'):$t('终端已断开')); return false }
  // SAFE03：整行发送前危险/写命令统一确认，取消不发送
  if(!(await confirmTerminalCommand(rawOf(props.asset), cmd))) { flash($t('已取消，未执行')); return false }
  hist.push(cmd); emit('command',cmd)
  if(real.value){ sshTerminalWrite(sessionId, cmd+'\r').catch(e=>flash($t('发送失败：')+e)); term.focus(); return true }
  term.writeln(cmd); run(cmd); return true
}
const lineTracker = createLineTracker()
let dangerPending = false
const inputBuffer = [] // 确认弹窗期间按键缓冲，确认/取消后顺序回放，不吞键
async function onRealData(d){
  if(!connected.value || !sessionId) return
  if(dangerPending){ inputBuffer.push(d); return }
  // SAFE03：逐键直发 PTY，命令回车才执行；回车时分类当前行，
  // 危险/写命令先确认，取消发 Ctrl-C 清行、命令不执行
  const submitted = lineTracker.feed(d)
  if(d==='\r' && submitted !== null){
    const cmd=submitted.trim()
    if(cmd){
      dangerPending = true
      const ok = await confirmTerminalCommand(rawOf(props.asset), cmd)
      dangerPending = false
      if(!ok){
        sshTerminalWrite(sessionId, '\x03').catch(()=>{})
        flash($t('已取消，未执行'))
        // 缓冲按键回放（新行输入不丢）
        const buffered = inputBuffer.splice(0)
        for(const b of buffered) await onRealData(b)
        return
      }
      hist.push(cmd); emit('command',cmd)
    }
  }
  line = lineTracker.line
  sshTerminalWrite(sessionId, d).catch(e=>flash($t('发送失败：')+e))
  const buffered = inputBuffer.splice(0)
  for(const b of buffered) await onRealData(b)
}
async function openReal(){
  if(connecting.value) return
  const gen = openGuard.begin(), myClientId = newClientSessionId('ssh')
  clientSessionId = myClientId; pending.clear(); connecting.value=true
  try{
    if(!unlisten){
      const off = await onTerminalData(p=>{
        // 只认本次 clientSessionId/已确认 sessionId，其他会话事件丢弃不缓冲
        if(p.client_session_id && p.client_session_id!==clientSessionId) return
        if(sessionId && p.session_id!==sessionId) return
        if(!sessionId){ if(p.client_session_id===clientSessionId) pending.push(p.data); return }
        for(const mark of parseOsc133(p.data))
          if(mark.kind==='A'||mark.kind==='B') lineTracker.promptStart()
        term?.write(p.data); logOutput(p.data)
        // B17: 仅识别读循环尾部结束标记，避免普通输出中的同名文字误清会话
        if(/(?:^|[\r\n])\[会话已结束\](?:[\r\n]|$)/.test(p.data) && p.data.trimEnd().endsWith('[会话已结束]')){
          connected.value=false; sessionId=''; clientSessionId=''; pending.clear()
          emit('disconnect'); flushLog(); scheduleReconnect()
        }
      })
      if(!openGuard.isCurrent(gen)){ off(); return } // 迟到 listener 立刻解除
      unlisten = off
    }
    term?.writeln($t('\x1b[36mLmDesk SSH\x1b[0m  正在连接 {0}@{1}:{2} …', [user.value, host.value, port.value]))
    const lateId = await invoke('ssh_terminal_open', { asset: withMfaPrompt(rawOf(props.asset)), cols: term?.cols||80, rows: term?.rows||24, charset: charset.value, clientSessionId: myClientId })
    if(!openGuard.isCurrent(gen)){ try{ await sshTerminalClose(lateId) }catch{} return } // 迟到会话主动关闭
    sessionId = lateId
    for(const data of pending.drain()){ term?.write(data); logOutput(data) }
    if(pending.truncated) term?.writeln($t('\r\n[连接初期输出过多，已截断部分缓冲]'))
    connected.value=true; reconnectAttempts=0; emit('connected'); term?.focus()
    runAutoCommands(gen)
  }catch(e){
    if(!openGuard.isCurrent(gen)) return // 已关闭：不报错、不重连
    clearMfaCache(rawOf(props.asset))
    sessionId=''; clientSessionId=''; pending.clear(); connected.value=false
    term?.writeln($t('\r\n\x1b[31m连接失败：{0}\x1b[0m', [e])); flash($t('连接失败：')+e); scheduleReconnect()
  }finally{ if(openGuard.isCurrent(gen)) connecting.value=false }
}
async function runAutoCommands(gen=openGuard.current()){
  const cfg = rawOf(props.asset)?.extra?.config || {}
  const raw = cfg.autoCommands ?? cfg.initCommands ?? ''
  const cmds = (Array.isArray(raw) ? raw : String(raw).split(/\r?\n/))
    .map(c=>String(c).trim()).filter(Boolean)
  for(const cmd of cmds){
    if(!sessionId || !openGuard.isCurrent(gen)) break
    // 自动命令同样过危险确认，取消只跳过该条
    if(!(await confirmTerminalCommand(rawOf(props.asset), cmd, 'terminal-auto'))){
      if(!openGuard.isCurrent(gen)) break
      flash($t('自动命令已取消：') + cmd); continue
    }
    try{ await sshTerminalWrite(sessionId, cmd + '\r') }
    catch(e){ flash($t('自动命令发送失败：') + cmd + ' ' + e); break }
    await new Promise(r=>setTimeout(r, 300))
  }
}
async function closeReal(){
  const id=sessionId; sessionId=''
  if(id){ try{ await sshTerminalClose(id) }catch{} }
}
function onData(d){
  if(real.value) return onRealData(d)
  if(!connected.value) return
  if(d==='\r'){ term.write('\r\n'); const cmd=line.trim(); if(cmd){hist.push(cmd); emit('command',cmd)} line=''; histIdx=-1; run(cmd) }
  else if(d==='\x7f'){ if(line){ line=line.slice(0,-1); term.write('\b \b') } }
  else if(d==='\x03'){ term.write('^C\r\n'); line=''; writePrompt() }
  else if(d==='\x0c'){ term.clear(); writePrompt(); term.write(line) }
  else if(d==='\x1b[A'){ if(hist.length){ histIdx=histIdx<0?hist.length-1:Math.max(0,histIdx-1); term.write('\r\x1b[K'+prompt()+hist[histIdx]); line=hist[histIdx] } }
  else if(d==='\x1b[B'){ if(histIdx>=0){ histIdx++; const v=hist[histIdx]||''; term.write('\r\x1b[K'+prompt()+v); line=v; if(histIdx>=hist.length)histIdx=-1 } }
  else if(d>=' '){ line+=d; term.write(d) }
}
function disconnect(){
  manualClose=true; clearTimeout(reconnectTimer); flushLog()
  openGuard.invalidate(); clientSessionId=''; pending.clear(); connecting.value=false
  if(real.value){ if(!connected.value && !sessionId) return; connected.value=false; closeReal(); term?.writeln($t('\r\n\x1b[33m连接已断开\x1b[0m')); emit('disconnect'); return }
  if(!connected.value)return; connected.value=false; term?.writeln($t('\r\n\x1b[33m连接已断开\x1b[0m')); emit('disconnect')
}
function reconnect(){
  manualClose=false; reconnectAttempts=0
  if(real.value){ term?.writeln(''); openReal(); return }
  connected.value=true; term?.writeln(''); banner(); emit('connected')
}
function clearTerm(){ term?.clear(); if(!real.value){ writePrompt(); term?.write(line) } }
async function copySel(){ const s=term?.getSelection(); if(s){ try{await copyMasked(s)}catch{} flash($t('已复制选中文本')) } else flash($t('没有选中文本')) }
async function sendPasteText(t, mode){
  // 粘贴含危险/写命令时整段确认，取消不发送
  if(!(await confirmTerminalCommand(rawOf(props.asset), t))) { flash($t('已取消，未执行')); return }
  if(real.value){
    if(!sessionId) return
    const payload = mode==='line'
      ? t.split(/\r?\n/).filter(x=>x.length).map(x=>x+'\r').join('')
      : t.replace(/\r?\n/g,'\r')
    sshTerminalWrite(sessionId,payload).catch(e=>flash($t('发送失败：')+e))
  } else if(mode==='line'){
    t.split(/\r?\n/).filter(x=>x.trim()).forEach(x=>execCmd(x.trim()))
  } else { line+=t.trim(); term.write(t.trim()) }
}
function confirmPaste(mode){ const t=pasteAsk.value; pasteAsk.value=null; if(t) sendPasteText(t,mode); term?.focus() }
async function paste(){
  try{
    const t=await navigator.clipboard.readText(); if(!t) return
    const multiline=/\n/.test(t.trim())
    const policy=getAppSetting('ssh/终端/粘贴多行时')||'ask'
    if(multiline && policy==='询问'){ pasteAsk.value=t; return }
    sendPasteText(t, multiline && policy==='line' ? 'line' : 'direct')
  }catch{ flash($t('浏览器未授权读取剪贴板')) }
}

// ---- 全局设置消费（改设置即时生效）----
let offSettings=null
const renderer = createRendererManager(()=>term, (m)=>{ notice.value=m; setTimeout(()=>{ if(notice.value===m) notice.value='' }, 4000) })
let manualClose=false, reconnectTimer=null, reconnectAttempts=0
let logBuf='', logFile='', logTimer=null
function termTheme(){
  const dark=document.documentElement.dataset.theme==='dark'
  const hi=settingBool('appearance-terminal/终端显示/终端高亮增强')
  const base = dark
    ? {background:'rgba(0,0,0,0)',foreground:'#E0E0E0',cursor:'#919292',cursorAccent:'#FFFFFF',selectionBackground:'#6297E0',selectionInactiveBackground:'#7E7E7E',black:'#000000',red:'#8C1A10',green:'#4AA22F',yellow:'#99972F',blue:'#0037DA',magenta:'#A42AAD',cyan:'#48A3B0',white:'#C0BFBF',brightBlack:'#666566',brightRed:'#D32D1F',brightGreen:'#63D33F',brightYellow:'#E6E34B',brightBlue:'#5B75FF',brightMagenta:'#D239DE',brightCyan:'#67E2E3',brightWhite:'#E6E5E6'}
    : {background:'rgba(0,0,0,0)',foreground:'#000000',cursor:'#929291',cursorAccent:'#FFFFFF',selectionBackground:'#6297E0',selectionInactiveBackground:'#9F9F9F',black:'#000000',red:'#8C1A10',green:'#4AA22F',yellow:'#99972F',blue:'#0037DA',magenta:'#A42AAD',cyan:'#48A3B0',white:'#5A5A5A',brightBlack:'#666566',brightRed:'#ED1C24',brightGreen:'#63D33F',brightYellow:'#C3C003',brightBlue:'#0065FF',brightMagenta:'#D239DE',brightCyan:'#67E2E3',brightWhite:'#000000'}
  if(hi) return base
  // 高亮增强关：整体降饱和（亮色档压回普通档、前景变灰）
  return { ...base, foreground: dark?'#B8B8B8':'#444444',
    brightRed:base.red, brightGreen:base.green, brightYellow:base.yellow,
    brightBlue:base.blue, brightMagenta:base.magenta, brightCyan:base.cyan, brightWhite:base.white }
}
function scrollbackLines(){
  const cap=settingNum('appearance-terminal/终端显示/最大缓存行数',1000)
  const back=settingNum('ssh/终端/回滚行数',10000)
  return Math.max(100, Math.min(cap||1000, back||10000))
}
function applyRenderer(){
  // WebGL 开关真实生效（审计四-4）：设置变更经 applyTermSettings 即时切换
  renderer.apply(settingBool('appearance-terminal/终端显示/WebGL 渲染'))
}
function syncStripeLineH(){
  // 条纹行高跟 xterm 实际单元格对齐，避免 CSS 估算与 canvas 错位
  try{
    const h = term?._core?._renderService?.dimensions?.css?.cell?.height
    if(h && hostRef.value) hostRef.value.style.setProperty('--term-line-h', `${h}px`)
  }catch{}
}
function termFontFamily(){
  return fontStack(getAppSetting('appearance-terminal/终端显示/终端字体'))
}
function applyTermSettings(){
  stripedOn.value=settingBool('appearance-terminal/终端显示/条纹背景')
  fontSize.value=parseFloat(getAppSetting('appearance-terminal/终端显示/终端字号'))||13
  if(hostRef.value){
    hostRef.value.style.setProperty('--terminal-font', termFontFamily())
    hostRef.value.style.setProperty('--terminal-font-size', fontSize.value+'px')
  }
  if(!term) return
  const ff=termFontFamily()
  term.options.fontFamily=ff
  term.options.fontSize=fontSize.value
  if(term.element){ term.element.style.fontFamily=ff; term.element.style.letterSpacing='0' }
  term.options.lineHeight=settingNum('appearance-terminal/终端显示/终端行高',1)||1
  term.options.letterSpacing=Math.max(0, settingNum('appearance-terminal/终端显示/终端间距',0)||0)
  term.options.scrollback=scrollbackLines()
  term.options.theme=termTheme()
  term.options.drawBoldTextInBrightColors=settingBool('appearance-terminal/终端显示/终端高亮增强')
  applyRenderer()
  try{ fit?.fit() }catch{}
  syncStripeLineH()
  try{ term.refresh(0, term.rows-1) }catch{}
}
function onCliSend(e){
  // 外部 CLI 注入改走意图通道语义：默认 prefill 只填不执行，
  // 不再整段文本带换行直喂 PTY 绕过危险确认（阶段 0 审批收口）。
  // mode=confirm-execute 时走 execCmd 的统一危险确认后才发送。
  const d=e.detail||{}
  const myId=props.asset?.raw?.id ?? props.asset?.id
  if(String(d.id)!==String(myId) && d.name!==props.asset?.name) return
  if(!d.text) return
  if(d.mode==='confirm-execute') execCmd(String(d.text).trim())
  else prefillCmd(d.text)
}
function onBell(){
  // 标签活动生产者：后台标签响铃 -> 壳层闪烁提醒（死链修复）
  dispatchEvent(new CustomEvent('lmdesk:tab-activity',
    { detail: { assetId: props.asset?.id } }))
  if(!settingBool('ssh/终端/响铃提醒')) return
  bellFlash.value=true; setTimeout(()=>bellFlash.value=false,350)
  try{
    const ctx=new (window.AudioContext||window.webkitAudioContext)()
    const o=ctx.createOscillator(), g=ctx.createGain()
    o.frequency.value=880; g.gain.value=0.04; o.connect(g); g.connect(ctx.destination)
    o.start(); o.stop(ctx.currentTime+0.12); setTimeout(()=>ctx.close(),300)
  }catch{}
}
// 剥 ANSI CSI 转义（ESC [ 参数 字母），其余字符原样保留
function stripAnsi(text){
  return text.split('\x1b').map((seg, i) => {
    if (i === 0) return seg
    const m = seg.match(/^\[[0-9;?]*[a-zA-Z]/)
    return m ? seg.slice(m[0].length) : '\x1b' + seg
  }).join('')
}
// 会话日志：设置开启时输出真落盘 ~/.lmdesk/logs/（后端 terminal_log_append）
function logOutput(text){
  // SSH06 终端录制：面板开启时把输出事件喂给全局录制缓冲（输入不录，脱敏在后端落盘时做）
  const rec = window.__lmRecording
  if(rec?.active) rec.events.push([(Date.now()-rec.startedAt)/1000, 'o', text])
  if(!settingBool('ssh/SSH/保存终端会话日志')) return
  if(!logFile){
    const ts=new Date().toISOString().slice(0,19).replace(/[:T]/g,'-')
    logFile=`ssh-${user.value}-${host.value}-${ts}.log`
  }
  logBuf+=stripAnsi(text)
  if(logBuf.length>8192) flushLog()
  else { clearTimeout(logTimer); logTimer=setTimeout(flushLog,3000) }
}
async function flushLog(){
  if(!logBuf || !logFile) return
  const content=logBuf; logBuf=''
  try{ await invoke('terminal_log_append',{fileName:logFile,content}) }catch{}
}
function scheduleReconnect(){
  if(manualClose || !real.value) return
  if(!settingBool('ssh/SSH/连接时自动重连')) return
  if(reconnectAttempts>=10){ flash($t('自动重连已达上限（10 次），请手动重新连接')); return }
  reconnectAttempts++
  const delay=Math.min(3000*reconnectAttempts,15000)
  flash($t('连接已断开，{0} 秒后自动重连（第 {1} 次）', [delay/1000, reconnectAttempts]))
  clearTimeout(reconnectTimer)
  reconnectTimer=setTimeout(()=>{ if(!manualClose && !connected.value) openReal() },delay)
}
function flash(m){ notice.value=m; setTimeout(()=>notice.value='',2200) }
// 通过服务器代理 Chrome：为当前 SSH 连接建/复用动态 SOCKS5 隧道并启动，给出 Chrome 参数
const proxyInfo = ref(null)
async function copyText(t){ try{ await navigator.clipboard.writeText(t); flash($t('已复制')) }catch{ flash($t('复制失败')) } }
async function proxyChrome(){
  const name = props.asset?.name || 'SSH'
  if (!inTauriEnv() || !isReal(props.asset)) {
    proxyInfo.value = { socks: 'socks5://127.0.0.1:1080',
      chromeArg: '--proxy-server="socks5://127.0.0.1:1080"',
      note: $t('浏览器模拟：桌面端将为「') + name + $t('」创建动态 SOCKS5 隧道并启动。') }
    return
  }
  const raw = rawOf(props.asset)
  try {
    flash($t('正在启动动态转发…'))
    let list = await tunnelList() || []
    let tun = list.find(t => t.kind === 'dynamic' && String(t.ssh_asset_id) === String(raw.id))
    if (!tun) {
      const used = new Set(list.map(t => t.bind_port))
      let port = 1080; while (used.has(port)) port++
      await tunnelCreate({ id: '', name: $t('Chrome代理-') + name, kind: 'dynamic',
        ssh_asset_id: raw.id, bind_host: '127.0.0.1', bind_port: port, target_host: '', target_port: 0 })
      list = await tunnelList() || []
      tun = list.find(t => t.kind === 'dynamic' && String(t.ssh_asset_id) === String(raw.id))
      if (!tun) throw new Error($t('隧道创建后未找到，请到 SSH 隧道管理查看'))
    }
    const statuses = await tunnelStatus() || []
    if (!statuses.find(s => s.id === tun.id)?.running) await tunnelStart(tun.id)
    const addr = (tun.bind_host || '127.0.0.1') + ':' + tun.bind_port
    proxyInfo.value = { socks: 'socks5://' + addr,
      chromeArg: '--proxy-server="socks5://' + addr + '"',
      note: $t('动态 SOCKS5 隧道「') + tun.name + $t('」已启动，流量经「') + name + $t('」转发。') }
  } catch (e) { flash($t('代理 Chrome 启动失败：') + errText(e)) }
}
async function searchWeb(builtinId){
  const sel = term?.getSelection()?.trim()
  if(!sel){ flash($t('没有选中文本')); return }
  try{
    // builtinId 为空 = 默认搜索引擎（设置页自定义引擎设为默认时用自定义模板）
    const { label } = await openWebSearch(sel, builtinId || null)
    flash($t('已用') + label + $t('搜索选中文本'))
    customSearchEngine().then(e=>customEngine.value=e).catch(()=>{})
  }catch(e){ flash($t('打开搜索失败：')+e) }
}
async function setCharset(c){
  const prev = charset.value; charset.value = c
  if(real.value && sessionId){
    try{ await invoke('ssh_terminal_set_charset', { sessionId, charset: c }) }
    catch(e){ charset.value = prev; flash($t('编码切换失败：')+e); return }
  }
  flash($t('编码已切换为 ') + c + $t('（新数据生效）'))
}
function interrupt(){
  if(real.value){ if(sessionId) sshTerminalWrite(sessionId,'\x03').catch(e=>flash($t('发送失败：')+e)) }
  else onData('\x03')
}
function onSshHotkey(e){
  if(!hostRef.value?.contains(document.activeElement)) return
  switch(e.detail){
    case 'termCopy': if(term?.hasSelection()) copySel(); break
    case 'termPaste': paste(); break
    case 'termClear': clearTerm(); break
    case 'termInterrupt': interrupt(); break
    case 'splitScreen': emit('split','vertical'); break
    case 'newTerminal': emit('new-terminal'); break
  }
}
const selPath = ref('')
const MENU=computed(()=>[
  {label:$t('复制'),icon:'mdi-content-copy',hotkey:'Ctrl+Shift+C',action:'copy'},
  {label:$t('粘贴'),icon:'mdi-content-paste',hotkey:'Ctrl+Shift+V',action:'paste'},
  {label:$t('粘贴选中文本'),icon:'mdi-clipboard-text-outline',action:'pasteSel'},
  {label:$t('在文件浏览器打开选中路径'),icon:'mdi-folder-open-outline',action:'openSelPath',
   disabled:!selPath.value, reason:'选中文本里没有路径'},
  {label:$t('搜索'),icon:'mdi-magnify',action:'search',sub:true},
  {label:$t('通过服务器代理 Chrome'),icon:'mdi-google-chrome',action:'proxyChrome'},
  {label:$t('SSH Agent 身份'),icon:'mdi-key-outline',action:'agentIdentities'},
  {label:$t('主机密钥管理'),icon:'mdi-shield-key-outline',action:'hostKeys'},
  {sep:true},
  {label:$t('复用连接打开新标签'),icon:'mdi-tab-plus',action:'reuseTab'},
  {label:$t('新终端窗口'),icon:'mdi-console',hotkey:'Ctrl+Shift+N',action:'newTerminal'},
  {label:$t('重新连接'),icon:'mdi-repeat',hotkey:'Ctrl+Shift+R',action:'reconnect'},
  {label:$t('清屏'),icon:'mdi-eraser',hotkey:'Ctrl+Shift+L',action:'clear'},
  {label:$t('编码 (')+charset.value+')',icon:'mdi-format-text',action:'encoding',sub:true},
  {label:$t('断开连接'),icon:'mdi-lan-disconnect',hotkey:'Ctrl+W',action:'disconnect'},
  {sep:true},
  {label:$t('命令输入'),icon:'mdi-form-textbox',hotkey:'Ctrl+I',action:'cmdInput'},
  {label:$t('垂直分屏'),icon:'mdi-arrow-split-horizontal',hotkey:'Ctrl+Shift+=',action:'splitV'},
  {label:$t('水平分屏'),icon:'mdi-arrow-split-vertical',hotkey:'Ctrl+Shift+-',action:'splitH'},
  {label:$t('更多'),icon:'mdi-dots-horizontal',action:'more',sub:true},
])
const SUBMENUS=computed(()=>({
  search:[
    {label:$t('在终端中查找'),icon:'mdi-magnify',action:'find'},
    {label:$t('用')+(customEngine.value?customEngine.value.label:$t('默认搜索引擎'))+$t('搜索选中文本'),icon:'mdi-search-web',action:'searchDefault'},
    {label:$t('用 Google 搜索选中文本'),icon:'mdi-search-web',action:'searchGoogle'},
    {label:$t('用 Baidu 搜索选中文本'),icon:'mdi-magnify',action:'searchBaidu'},
    {label:$t('用 Github 搜索选中文本'),icon:'mdi-github',action:'searchGithub'},
    {label:$t('用 StackOverflow 搜索选中文本'),icon:'mdi-stack-overflow',action:'searchSO'},
  ],
  encoding:CHARSETS.map(c=>({label:c+(charset.value===c?' ✓':''),icon:'mdi-format-text',action:'enc:'+c})),
  more:[
    {label:$t('AI 命令'),icon:'mdi-creation-outline',action:'aiCmd'},
    {label:$t('保存日志'),icon:'mdi-content-save-outline',action:'saveLog'},
    {label:$t('增大字号'),icon:'mdi-format-font-size-increase',action:'fontUp'},
    {label:$t('减小字号'),icon:'mdi-format-font-size-decrease',action:'fontDown'},
  ],
}))
const submenu = ref(null), cmdInputOpen = ref(false), cmdText = ref(''), cmdRef = ref(null)
function sendCmdInput(){
  const text=cmdText.value.trim(); cmdInputOpen.value=false
  if(!text) return
  text.split('\n').forEach(line=>{ if(line.trim()) execCmd(line.trim()) })
  cmdText.value=''
}
function saveLog(){
  const buf=term?.buffer.active; if(!buf) return
  const lines=[]; for(let i=0;i<buf.length;i++) lines.push(buf.getLine(i)?.translateToString()||'')
  const blob=new Blob([lines.join('\n')],{type:'text/plain'})
  const a=document.createElement('a'); a.href=URL.createObjectURL(blob)
  a.download='terminal-'+new Date().toISOString().slice(0,19).replace(/[:T]/g,'-')+'.log'; a.click()
  URL.revokeObjectURL(a.href); flash($t('日志已保存'))
}
function menuAction(action){
  if(['search','encoding','more'].includes(action)) return
  menu.value=null; submenu.value=null
  switch(action){
    case 'copy': copySel(); break
    case 'openSelPath': { const intent = terminalPathIntent(
        { asset: props.asset, selection: term?.getSelection() || '' })
      if (intent) dispatchSceneIntent(intent)
      else flash($t('选中文本里没有路径')); break }
    case 'paste': paste(); break
    case 'pasteSel': { const s=term?.getSelection(); if(s){ if(real.value&&sessionId) sshTerminalWrite(sessionId,s).catch(()=>{}); else { line+=s; term.write(s) } } else flash($t('没有选中文本')); break }
    case 'find': showSearch.value=true; break
    case 'searchDefault': searchWeb(null); break
    case 'searchGoogle': searchWeb('google'); break
    case 'searchBaidu': searchWeb('baidu'); break
    case 'searchGithub': searchWeb('github'); break
    case 'searchSO': searchWeb('stackoverflow'); break
    case 'proxyChrome': proxyChrome(); break
    case 'agentIdentities': showAgent(); break
    case 'hostKeys': showHostKeys(); break
    case 'reuseTab': emit('new-terminal'); break
    case 'newTerminal': emit('new-terminal'); break
    case 'reconnect': reconnect(); break
    case 'clear': clearTerm(); break
    case 'disconnect': disconnect(); break
    case 'cmdInput': cmdInputOpen.value=true; nextTick(()=>cmdRef.value?.focus()); break
    case 'splitV': emit('split','horizontal'); break
    case 'splitH': emit('split','vertical'); break
    case 'aiCmd': emit('ai-cmd'); break
    case 'saveLog': saveLog(); break
    case 'fontUp': fontSize.value=Math.min(20,fontSize.value+1); break
    case 'fontDown': fontSize.value=Math.max(10,fontSize.value-1); break
    default: if(action.startsWith('enc:')) setCharset(action.slice(4))
  }
}
async function showAgent(){
  try{
    const list = await sshAgentIdentitiesDetailed()
    agentInfo.value = list.length
      ? list.map(i=>`${i.algorithm} ${i.fingerprint} ${i.comment||''} [${i.source||'agent'}]`).join('\n')
      : $t('Agent 中没有身份（或未运行 ssh-agent / Pageant）')
  }catch(e){ agentInfo.value = $t('读取 Agent 失败：') + e }
}
async function testAgentSign(){
  try{
    const fp = await sshAgentTestSign()
    flash($t('Agent 签名验证通过：') + fp)
  }catch(e){ flash($t('Agent 签名失败：') + e) }
}
async function showHostKeys(){
  try{
    const list = await hostKeyList()
    const text = list.length
      ? list.map(r=>`${r.host}:${r.port} ${r.algorithm} ${r.fingerprint}`).join('\n')
      : $t('信任库为空，首次连接时会弹窗确认指纹')
    const action = prompt(text + '\n\n' + $t('输入 export 导出 known_hosts，import 导入，revoke <host:port> 撤销，留空关闭'))
    if(!action) return
    if(action.trim()==='export'){
      const content = await hostKeyExport()
      await navigator.clipboard.writeText(content)
      flash($t('known_hosts 已复制到剪贴板'))
    } else if(action.trim()==='import'){
      const content = prompt($t('粘贴 known_hosts 内容'))
      if(content) flash($t('已导入 {0} 条', [await hostKeyImport(content)]))
    } else if(action.trim().startsWith('revoke ')){
      const hp = action.trim().slice(7)
      const idx = hp.lastIndexOf(':')
      await hostKeyRevoke(hp.slice(0,idx), Number(hp.slice(idx+1))||22)
      flash($t('已撤销信任 ') + hp)
    }
  }catch(e){ flash($t('主机密钥操作失败：') + e) }
}
function onTermKey(e){
  if(!hostRef.value?.contains(document.activeElement)) return
  if(e.ctrlKey&&!e.shiftKey&&e.key.toLowerCase()==='i'){ e.preventDefault(); cmdInputOpen.value=true; nextTick(()=>cmdRef.value?.focus()) }
  else if(e.ctrlKey&&e.shiftKey&&e.key==='='){ e.preventDefault(); emit('split','horizontal') }
  else if(e.ctrlKey&&e.shiftKey&&e.key==='_'){ e.preventDefault(); emit('split','vertical') }
}
async function openMenu(e){
  customSearchEngine().then(en=>customEngine.value=en).catch(()=>{})
  // 右键粘贴开启：右键直接粘贴（Shift+右键仍开菜单）；读不到剪贴板则回退菜单
  if(settingBool('ssh/终端/右键粘贴') && !e.shiftKey && connected.value){
    try{
      const t=await navigator.clipboard.readText()
      if(t){ const policy=getAppSetting('ssh/终端/粘贴多行时')||'ask'
        if(/\n/.test(t.trim()) && policy==='询问') pasteAsk.value=t
        else sendPasteText(t, /\n/.test(t.trim()) && policy==='line' ? 'line' : 'direct')
        return }
    }catch{ /* 无权限走菜单 */ }
  }
  selPath.value = pathFromSelection(term?.getSelection() || '') || ''
  menu.value={x:Math.min(e.clientX,innerWidth-280),y:Math.min(e.clientY,innerHeight-560)}; submenu.value=null
}
function scan(){ hits.value=[]; if(!term||!keyword.value) return; const buf=term.buffer.active; for(let i=0;i<buf.length;i++){ const s=buf.getLine(i)?.translateToString()||''; if(s.includes(keyword.value)) hits.value.push(i) } hitIdx.value=0 }
function findNext(){ scan(); if(hits.value.length){ term.scrollToLine(hits.value[hitIdx.value]); hitIdx.value=(hitIdx.value+1)%hits.value.length } }
function findPrev(){ scan(); if(hits.value.length){ hitIdx.value=(hitIdx.value-1+hits.value.length)%hits.value.length; term.scrollToLine(hits.value[hitIdx.value]) } } // 查找导航
watch(fontSize,v=>{ if(term){ term.options.fontSize=v; fit?.fit() } })
watch(showSearch,v=>{ if(v) nextTick(()=>searchRef.value?.focus()) })
onMounted(()=>{
  const ff=termFontFamily()
  if(hostRef.value){
    hostRef.value.style.setProperty('--terminal-font', ff)
    hostRef.value.style.setProperty('--terminal-font-size', fontSize.value+'px')
  }
  term=new Terminal({ cursorBlink:true, allowTransparency:true,
    fontSize:fontSize.value,
    fontFamily:ff,
    lineHeight:settingNum('appearance-terminal/终端显示/终端行高',1)||1,
    letterSpacing:Math.max(0, settingNum('appearance-terminal/终端显示/终端间距',0)||0),
    scrollback:scrollbackLines(),
    drawBoldTextInBrightColors:settingBool('appearance-terminal/终端显示/终端高亮增强'),
    theme:termTheme() })
  fit=new FitAddon(); term.loadAddon(fit); term.open(hostRef.value)
  // 强制写到 .xterm 节点：仅靠 CSS 时仍会继承 UI 比例字体，按 W 测宽把字距撑开
  if(term.element){
    term.element.style.fontFamily=ff
    term.element.style.letterSpacing='0'
  }
  applyRenderer(); fit.fit(); syncStripeLineH()
  cols.value=term.cols; rows.value=term.rows
  term.onData(onData); term.onResize(({cols:c,rows:r})=>{ cols.value=c; rows.value=r
    syncStripeLineH()
    if(real.value && sessionId) sshTerminalResize(sessionId,c,r).catch(()=>{}) })
  term.onBell(onBell)
  // 选中即复制（设置开启时）
  term.onSelectionChange(()=>{
    selText.value = (term.getSelection() || '').trim()
    if(!settingBool('ssh/终端/选中即复制')) return
    const sel=term.getSelection()
    if(sel) copyMasked(sel).catch(()=>{})
  })
  // 字体就绪后再 fit；并强制 options 字族，避免首帧按 UI 比例字体测宽
  const refit=()=>{
    try{
      const f=termFontFamily()
      term.options.fontFamily=f
      term.options.fontSize=fontSize.value
      if(term.element){ term.element.style.fontFamily=f; term.element.style.letterSpacing='0' }
      fit.fit(); syncStripeLineH(); term.refresh(0, term.rows-1)
    }catch{}
  }
  try{ document.fonts?.ready?.then(refit) }catch{}
  requestAnimationFrame(refit)
  ro=new ResizeObserver(()=>{ try{fit.fit(); syncStripeLineH()}catch{} }); ro.observe(hostRef.value)
  addEventListener('click',closeMenu); addEventListener('lmdesk:hotkey',onSshHotkey); addEventListener('keydown',onTermKey,true); addEventListener('lmdesk:cli-send',onCliSend)
  // 改设置即时生效：字体/字号/行高/间距/高亮/条纹/WebGL/scrollback/编码默认值
  offSettings=onSettingsChange((key)=>{
    applyTermSettings()
    if(key==='ssh/终端/字符编码' && !assetCharset) setCharset(normCharset(getAppSetting('ssh/终端/字符编码')))
  })
  addEventListener('lmdesk:theme', applyTermSettings)
  if(real.value) openReal(); else { banner(); term.focus(); emit('connected') }
})
function closeMenu(){ menu.value=null }
watch(()=>props.asset?.raw?.id, async (id, oldId)=>{
  if(id===oldId || !term) return
  openGuard.invalidate(); clientSessionId=''; pending.clear(); connecting.value=false
  await closeReal(); connected.value=false; line=''; hist=[]; term.clear()
  charset.value=normCharset(props.asset?.raw?.extra?.config?.encoding || props.asset?.raw?.extra?.encoding || getAppSetting('ssh/终端/字符编码'))
  if(real.value) openReal(); else { connected.value=true; banner(); emit('connected') }
})
onUnmounted(()=>{ manualClose=true; openGuard.invalidate(); clientSessionId=''; pending.clear(); clearTimeout(reconnectTimer); flushLog(); offSettings?.(); ro?.disconnect(); if(unlisten) unlisten(); closeReal(); renderer.dispose(); term?.dispose(); removeEventListener('click',closeMenu); removeEventListener('lmdesk:hotkey',onSshHotkey); removeEventListener('keydown',onTermKey,true); removeEventListener('lmdesk:theme', applyTermSettings); removeEventListener('lmdesk:cli-send',onCliSend) })
defineExpose({ execCmd, prefillCmd, clearTerm, disconnect, reconnect, connected, focus:()=>term?.focus() })
</script>
<style scoped>
.ssh-terminal{display:flex;flex-direction:column;height:100%;min-height:0;position:relative;background:var(--surface)}
.term-search{display:flex;align-items:center;gap:6px;height:35px;padding:0 10px;background:var(--surface-2);border-bottom:1px solid var(--border-soft)}
.term-search .lm-input{width:260px;height:24px}
/* 参考实现终端条纹：--terminal 令牌；行高由 syncStripeLineH 对齐 xterm 单元格 */
.term-host{flex:1;min-width:0;min-height:0;padding:2px 4px;overflow:hidden;position:relative;background-color:var(--surface)}
.term-host.striped{
  background-color:var(--surface);
  background-image:repeating-linear-gradient(to bottom,
    var(--surface) 0,var(--surface) var(--term-line-h,17.5px),
    var(--terminal) var(--term-line-h,17.5px),var(--terminal) calc(var(--term-line-h,17.5px)*2));
  background-position:0 2px}
.term-host.bell{box-shadow:inset 0 0 0 2px var(--warning,#E8912D)}
.paste-dialog{width:min(560px,90vw)}
.paste-preview{max-height:180px;overflow:auto;background:var(--surface-2);border-radius:4px;padding:10px;font-size:12px;white-space:pre-wrap;word-break:break-all;margin:0}
/* 勿设 width:100%——会把 canvas 横向拉伸；字族强制等宽，避免继承 UI 字体按 W 测宽 */
.term-host :deep(.xterm){
  height:100%;
  font-family:var(--terminal-font,Menlo,Monaco,ui-monospace,Consolas,monospace)!important;
  letter-spacing:0!important}
.term-host :deep(.xterm-viewport){background-color:transparent!important}
.term-host :deep(.xterm-screen){background-color:transparent}
.term-host :deep(.xterm-width-cache-measure-container),
.term-host :deep(.xterm-char-measure-element){
  font-family:var(--terminal-font,Menlo,Monaco,ui-monospace,Consolas,monospace)!important;
  letter-spacing:0!important;font-kerning:none!important}
.term-host :deep(.xterm-screen canvas){image-rendering:auto}
.term-host :deep(textarea.xterm-helper-textarea:focus),
.term-host :deep(textarea.xterm-helper-textarea:focus-visible){outline:none!important;box-shadow:none!important}
.cmd-mask{position:fixed;inset:0;background:rgba(0,0,0,.32);display:flex;align-items:center;justify-content:center;z-index:200}
.cmd-dialog{width:min(760px,90vw);background:var(--surface);border-radius:8px;box-shadow:var(--shadow);padding:16px;display:flex;flex-direction:column;gap:12px}
.cmd-title{font-size:14px;font-weight:600}
.cmd-text{height:auto;padding:10px;font-family:var(--mono);font-size:13px;line-height:1.6;resize:vertical}
.cmd-foot{display:flex;justify-content:flex-end;gap:8px}
.mi-hotkey{margin-left:auto;font-size:11px;opacity:.65;padding-left:24px}
.sub-menu{position:absolute;left:calc(100% - 6px);top:120px;min-width:220px}
.proxy-dialog{width:min(520px,92vw)}
.proxy-note{font-size:12px;line-height:1.6;margin:8px 0}
.proxy-row{display:flex;align-items:center;gap:10px;margin:8px 0;font-size:12px}
.proxy-row code{background:var(--surface-2);padding:4px 8px;border-radius:4px;flex:1;overflow:auto;white-space:nowrap}
.ai-term-bar{position:absolute;top:8px;right:12px;z-index:60}
.term-notice{position:absolute;left:50%;bottom:18px;transform:translateX(-50%);background:var(--text);color:var(--bg);
  padding:7px 14px;border-radius:4px;font-size:12px;box-shadow:var(--shadow);z-index:50;white-space:nowrap}
</style>
