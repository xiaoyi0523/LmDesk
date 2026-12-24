<template>
  <div class="ftp">
    <!-- 参考实现无独立 FTP/SFTP 连接类型（2026-12-21 实测新建菜单无此项）；保留双栏真功能，形态靠 SSH 文件面板 -->
    <div class="ftp-head">
      <span class="muted mono">{{ user }}@{{ host }}:{{ port }}</span>
      <span v-if="real && (remoteLoading || remoteErr)" class="lm-tag">{{ remoteLoading ? $t('加载中…') : $t('加载失败') }}</span>
      <button v-if="real" class="lm-btn" :disabled="remoteLoading || !pathStack.length" @click="goBackRemote"><v-icon size="14">mdi-arrow-left</v-icon>{{ $t('后退') }}</button>
      <button v-if="real" class="lm-btn" :disabled="localLoading" @click="loadLocal(localPath)"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新本地') }}</button>
      <button v-if="real" class="lm-btn" :disabled="remoteLoading" @click="loadRemote(remotePath)"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新远程') }}</button>
      <span class="sp"></span>
      <button class="lm-btn" @click="addTransfer('upload')"><v-icon size="14">mdi-upload</v-icon>{{ $t('上传选中') }}</button>
      <button class="lm-btn" @click="addTransfer('download')"><v-icon size="14">mdi-download</v-icon>{{ $t('下载选中') }}</button>
      <button class="lm-btn" @click.stop="showFavs=!showFavs"><v-icon size="14">mdi-star-outline</v-icon>{{ $t('收藏路径 ({0})', [favPaths.length]) }}</button>
      <button class="lm-btn" @click="showQueue=!showQueue"><v-icon size="14">mdi-format-list-checks</v-icon>{{ $t('传输队列 ({0})', [queue.length]) }}</button>
    </div>
    <div v-if="showFavs" class="fav-pop" @click.stop>
      <div class="fav-title">{{ $t('收藏路径') }}</div>
      <div v-for="fp in favPaths" :key="fp" class="fav-row">
        <button class="fav-item" :title="fp" @click="loadRemote(fp);showFavs=false"><v-icon size="13">mdi-star</v-icon>{{ fp }}</button>
        <button class="lm-icon-btn" :title="$t('删除收藏')" @click="removeFav(fp)"><v-icon size="13">mdi-close</v-icon></button>
      </div>
      <div v-if="!favPaths.length" class="muted fav-empty">{{ $t('暂无收藏，在远程栏右键「收藏路径」添加') }}</div>
    </div>
    <div class="ftp-panes" :class="{stacked:fileLayoutStacked, 'hide-local':hideLocalPane}">
      <div v-if="!hideLocalPane" class="pane">
        <FileBrowser v-if="!real" :title="$t('本地')" local initial-path="/Users/yangxiaoyi/Downloads" :can-paste="!!fileClipboard" @selection="localSel=$event" @action="onAction" />
        <FileBrowser v-else-if="localReady" :key="localKey" :title="$t('本地')" local :initial-path="localPath" :files="localFiles" :can-paste="!!fileClipboard"
          @selection="localSel=$event" @action="onAction" @change-path="loadLocal" />
        <div v-else class="remote-state">
          <v-icon size="26" :color="localErr?'var(--danger)':'var(--muted)'">{{ localErr?'mdi-alert-circle-outline':'mdi-loading' }}</v-icon>
          <div :class="{err:localErr}">{{ localErr || $t('正在读取本地目录…') }}</div>
          <button v-if="localErr" class="lm-btn" @click="loadLocal(localPath)">{{ $t('重试') }}</button>
        </div>
      </div>
      <div v-if="!hideLocalPane" class="mid">
        <button class="lm-icon-btn mid-btn" :title="$t('上传到远程')" @click="addTransfer('upload')"><v-icon size="18">mdi-arrow-right</v-icon></button>
        <button class="lm-icon-btn mid-btn" :title="$t('下载到本地')" @click="addTransfer('download')"><v-icon size="18">mdi-arrow-left</v-icon></button>
      </div>
      <div class="pane">
        <FileBrowser v-if="!real" :title="$t('远程服务器')" initial-path="/home/deploy" :can-paste="!!fileClipboard" :fav-label="favLabel" @selection="remoteSel=$event" @action="onAction" />
        <FileBrowser v-else-if="remoteReady" :key="remoteKey" :title="$t('远程服务器')" :initial-path="remotePath" :files="remoteFiles" :can-paste="!!fileClipboard" :fav-label="favLabel"
          @selection="remoteSel=$event" @action="onAction" @change-path="loadRemote" />
        <div v-else class="remote-state">
          <v-icon size="26" :color="remoteErr?'var(--danger)':'var(--muted)'">{{ remoteErr?'mdi-alert-circle-outline':'mdi-loading' }}</v-icon>
          <div :class="{err:remoteErr}">{{ remoteErr || $t('正在读取远程目录…') }}</div>
          <button v-if="remoteErr" class="lm-btn" @click="loadRemote(remotePath)">{{ $t('重试') }}</button>
        </div>
      </div>
    </div>
    <div v-if="notice" class="ftp-notice">{{ notice }}</div>
    <div v-if="remoteErr && remoteReady" class="ftp-notice err">{{ remoteErr }}</div>
    <div v-if="localErr && localReady" class="ftp-notice err">{{ localErr }}</div>
    <div v-if="propInfo" class="fav-pop prop-pop" @click.stop>
      <div class="fav-title">{{ $t('属性 · {0}', [propInfo.name]) }} <button class="lm-icon-btn" @click="propInfo=null"><v-icon size="13">mdi-close</v-icon></button></div>
      <div v-for="(v,k) in propInfo.rows" :key="k" class="prop-row"><span class="muted">{{ k }}</span><span class="mono">{{ v }}</span></div>
    </div>
    <div v-if="editTarget" class="edit-mask" @click.self="editTarget=null">
      <div class="edit-box">
        <div class="fav-title">{{ $t('在线编辑 · {0}', [editTarget.name]) }}<span class="muted">{{ $t('（保存真回写') }}{{ editTarget.side==='remote'?$t('远程'):'' }}）</span></div>
        <textarea v-model="editText" class="lm-input mono edit-text" spellcheck="false"></textarea>
        <div class="edit-foot">
          <button class="lm-btn" @click="editTarget=null">{{ $t('取消') }}</button>
          <button class="lm-btn primary" :disabled="editSaving" @click="saveEdit">{{ editSaving?$t('保存中…'):$t('保存') }}</button>
        </div>
      </div>
    </div>
    <div v-if="showQueue" class="queue">
      <div class="queue-head"><b>{{ $t('传输队列') }}</b><span class="muted">{{ $t('{0} / {1} 已完成', [doneCount, queue.length]) }}</span>
        <span class="sp"></span>
        <button class="lm-btn ghost" @click="queue=queue.filter(t=>t.status!=='done')">{{ $t('清除已完成') }}</button>
        <button class="lm-icon-btn" :title="$t('关闭')" @click="showQueue=false"><v-icon size="16">mdi-close</v-icon></button>
      </div>
      <div v-for="t in queue" :key="t.id" class="q-row">
        <v-icon size="17" :color="t.dir==='upload'?'#3671E8':'#2E9E5B'">{{ t.dir==='upload'?'mdi-upload':'mdi-download' }}</v-icon>
        <div class="q-main">
          <div class="q-name">{{ t.name }}<span class="muted"> · {{ t.size }} · {{ t.from }} → {{ t.to }}</span></div>
          <div class="bar"><i :style="{width:t.progress+'%',background:t.status==='error'?'var(--danger)':'var(--primary)'}"></i></div>
        </div>
        <span class="q-state" :class="t.status" :title="t.error || ''">{{ stateText(t) }}</span>
        <button v-if="t.status==='running'||t.status==='waiting'" class="lm-icon-btn" :title="$t('取消传输')" @click="cancelQueueItem(t)"><v-icon size="16">mdi-close-circle-outline</v-icon></button>
        <button v-else class="lm-icon-btn" :title="$t('移除')" @click="queue=queue.filter(x=>x.id!==t.id)"><v-icon size="16">mdi-close</v-icon></button>
      </div>
      <div v-if="!queue.length" class="q-empty muted">{{ $t('暂无传输任务，选中文件后点上传 / 下载') }}</div>
    </div>
  </div>
</template>
<script setup>
defineOptions({ name: 'FtpView' })
import { friendlyError } from '../../utils/errors.js'
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import FileBrowser from './FileBrowser.vue'
import { isReal, rawOf } from '../../api/real.js'
import { sshSftpList, localListDir, localMkdir, localRemove, localRename, sshExec,
  ftpUpload, ftpDownload, ftpUploadDir, ftpDownloadDir, ftpMkdir, ftpRename, ftpRemove,
  sftpUpload, sftpDownload, sftpUploadDir, sftpDownloadDir, sftpMkdir, sftpRemove, sftpRename, onEvent,
  scpUpload, scpDownload,
  localCopy, localCreateFile, localChmod, localDecompress, remoteFileOp,
  localPathInfo, localReveal, localReadFile, localWriteFile, inTauriEnv, assetList } from '../../api/tauri.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { crossModuleMenuItems } from '../../scene-actions2.js'
import { assetGroups } from '../../mock/data.js'
import { startTransfer, cancelTransfer, transferPanelOpen } from '../../api/transfers.js'
import { compressMulti, ftpListEntries, sftpChmod } from '../../api/remote-ext.js'
import { getAppSetting, onSettingsChange } from '../../api/app-settings.js'
import { formatFromSaveName, uniqueName, baseName, copyText, pickLocalFile, pickLocalDir, pickDownloadDir,
  loadFavPaths, loadFavPathsRemote, saveFavPaths, mockTransferRun } from '../../api/fileops.js'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:Boolean })
const isSftp = computed(()=>props.asset?.type==='SFTP'||props.asset?.type==='SSH')
const host = computed(()=>isSftp.value?props.asset.host:'192.168.1.30')
const port = computed(()=>isSftp.value?(props.asset.port||(props.asset.raw?.kind==='ftp'?21:22)):22)
const user = computed(()=>isSftp.value&&props.asset.user?props.asset.user:'ftp')
const localSel = ref([]), remoteSel = ref([]), showQueue = ref(true), notice = ref('')
const fileLayout = ref(getAppSetting('appearance-terminal/文件列表显示/文件列表布局') || 'right')
const fileLayoutStacked = computed(()=>String(fileLayout.value).startsWith('bottom'))
const hideLocalPane = computed(()=>String(fileLayout.value)==='right-no-local')
let offSettings=null
const favPaths = ref([]), showFavs = ref(false)
const assetKey = computed(()=> String(props.asset?.id || `${user.value}@${host.value}:${port.value}`))
// 同主机 SSH 连接查找：本连接是 SSH 直接用自己；否则按 host 匹配
// SSH 连接（同端口/同用户优先），找不到返回 null 由调用方提示+复制。
async function findSameHostSsh(){
  if(props.asset?.type==='SSH') return props.asset
  const myHost=String(props.asset?.host||'').toLowerCase()
  if(!myHost) return null
  let candidates=[]
  if(inTauriEnv()){
    try{
      const list=await assetList(null)||[]
      candidates=list.filter(a=>a.kind==='ssh'
        && String(a.host||'').toLowerCase()===myHost)
        .map(a=>({id:a.id,name:a.name,type:'SSH',host:a.host,port:a.port,user:a.username,raw:a}))
    }catch{ return null }
  } else {
    candidates=assetGroups.flatMap(g=>g.assets)
      .filter(a=>a.type==='SSH' && String(a.host||'').toLowerCase()===myHost)
  }
  candidates.sort((x,y)=>
    ((y.port===port.value)-(x.port===port.value))
    || ((y.user===user.value)-(x.user===user.value)))
  return candidates[0]||null
}
const favLabel = computed(()=> favPaths.value.includes(remotePath.value) ? $t('取消收藏路径') : $t('收藏路径'))
function toggleFav(){
  if(favPaths.value.includes(remotePath.value)){ favPaths.value=favPaths.value.filter(x=>x!==remotePath.value); flash($t('已取消收藏路径 ')+remotePath.value) }
  else{ favPaths.value=[remotePath.value,...favPaths.value]; flash($t('已收藏路径 ')+remotePath.value) }
  saveFavPaths(assetKey.value, favPaths.value)
}
function removeFav(fp){ favPaths.value=favPaths.value.filter(x=>x!==fp); saveFavPaths(assetKey.value,favPaths.value); flash($t('已删除收藏 ')+fp) }
const real = computed(()=>isReal(props.asset))
const isFtpKind = computed(()=>props.asset?.raw?.kind==='ftp')
// 真远程目录：ftp kind 走 ftp_list，ssh kind 走 ssh_sftp_list
const remotePath = ref('/'), remoteFiles = ref([]), remoteReady = ref(false)
const remoteLoading = ref(false), remoteErr = ref(''), remoteKey = ref(0), pathStack = ref([])
function fmtSize(n){
  if(n==null || isNaN(n)) return '—'
  const u=['B','KB','MB','GB','TB']; let i=0, v=Number(n)
  while(v>=1024 && i<u.length-1){ v/=1024; i++ }
  return (i? v.toFixed(1) : v) + ' ' + u[i]
}
const sepOf = (path) => path && path.includes('\\') && !path.includes('/') ? '\\' : '/'
function joinPath(base, name){
  if(!base) return name
  const sep = sepOf(base)
  return base.replace(/[\\/]+$/, '') + sep + name
}
function parentPath(path){
  if(!path) return ''
  const p = path.replace(/[\\/]+$/, '')
  const i = Math.max(p.lastIndexOf('/'), p.lastIndexOf('\\'))
  if(i < 0) return ''
  if(i === 0) return '/'
  const parent = p.slice(0, i)
  return /^[A-Za-z]:$/.test(parent) ? parent + '\\' : parent
}
function fmtMtime(v){
  if(v == null || v === '') return '—'
  const d = typeof v === 'number' ? new Date(v < 1e12 ? v * 1000 : v) : new Date(v)
  return isNaN(d) ? String(v) : d.toLocaleString('zh-CN', { hour12: false }).slice(0, 16)
}
// 真本地目录：local_list_dir（空路径=家目录）
const localPath = ref(''), localFiles = ref([]), localReady = ref(false)
const localLoading = ref(false), localErr = ref(''), localKey = ref(0)
async function loadLocal(path){
  if(!real.value || localLoading.value) return
  localLoading.value = true
  try{
    const entries = await localListDir(path || '') || []
    // 目标目录：显式路径优先；家目录时从首个条目的完整路径反推
    const dir = path || (entries[0]?.path ? parentPath(entries[0].path) : '')
    const files = entries.filter(e => e.name !== '.' && e.name !== '..')
      .map(e => ({ name: e.name, dir: !!e.is_dir, size: e.is_dir ? '—' : fmtSize(e.size),
        mtime: fmtMtime(e.modified), fullPath: e.path || joinPath(dir, e.name), userGroup: '—' }))
    if(dir && parentPath(dir) && parentPath(dir) !== dir) files.unshift({ name: '..', dir: true, mtime: '—', userGroup: '—', fullPath: parentPath(dir) })
    localFiles.value = files; localPath.value = dir; localReady.value = true; localErr.value = ''
    localSel.value = []
  }catch(e){
    localErr.value = $t('读取本地目录失败：') + friendlyError(e)
  }finally{
    localLoading.value = false
    localKey.value++ // FileBrowser 只在挂载时读 files/initialPath，重挂载同步真数据（失败时回到旧目录）
  }
}
async function loadRemote(path, push=true){
  if(!real.value || remoteLoading.value) return
  const prevPath = remotePath.value
  remoteLoading.value=true
  try{
    let files
    if(isFtpKind.value){
      const entries = await ftpListEntries(rawOf(props.asset), path) || []
      files = entries.filter(e=>e.name!=='.' && e.name!=='..').map(e=>({
        name: e.parse_failed ? (e.raw || e.name) : e.name,
        dir: !!e.is_dir, link: !!e.is_symlink,
        size: e.is_dir ? '—' : fmtSize(e.size),
        mtime: e.mtime_unix ? fmtMtime(e.mtime_unix) : (e.mtime || '—'),
        mode: e.permissions != null ? e.permissions.toString(8) : (e.permissions_text || '—'),
        userGroup: e.owner || e.group ? `${e.owner||''}:${e.group||''}` : '—',
      }))
    }else{
      const entries = await sshSftpList(rawOf(props.asset), path) || []
      files = entries.filter(e=>e.name!=='.' && e.name!=='..')
        .map(e=>({ name:e.name, dir:!!e.is_dir, link:!!e.is_symlink,
          size:e.is_dir?'—':fmtSize(e.size),
          mtime: e.mtime_unix ? fmtMtime(e.mtime_unix) : '—',
          mode: e.permissions != null ? e.permissions.toString(8) : '—',
          userGroup: e.owner || e.group ? `${e.owner||''}:${e.group||''}`
            : (e.uid != null || e.gid != null ? `${e.uid ?? ''}:${e.gid ?? ''}` : '—') }))
    }
    files.forEach(f => { f.fullPath = joinPath(path, f.name) })
    if(path!=='/') files.unshift({ name:'..', dir:true, mtime:'—', userGroup:'—', fullPath: parentPath(path) || '/' })
    if(push && remoteReady.value && prevPath!==path) pathStack.value.push(prevPath)
    remoteFiles.value=files; remotePath.value=path; remoteReady.value=true; remoteErr.value=''
    remoteSel.value=[]
  }catch(e){
    remoteErr.value=$t('读取远程目录失败：')+e
  }finally{
    remoteLoading.value=false
    remoteKey.value++ // FileBrowser 只在挂载时读 files/initialPath，重挂载同步真数据（失败时回到旧目录）
  }
}
function goBackRemote(){ const p=pathStack.value.pop(); if(p) loadRemote(p,false) }
watch(()=>props.asset?.raw?.id, ()=>{ remoteReady.value=false; remotePath.value='/'; pathStack.value=[]; localReady.value=false; localPath.value=''; favPaths.value=loadFavPaths(assetKey.value); loadFavPathsRemote(assetKey.value).then(v=>favPaths.value=v); if(real.value){ loadRemote('/'); loadLocal('') } })
let tid = 0
const queue = ref(inTauriEnv() ? [] : [
  {id:++tid,dir:'download',name:'backup-20261219.tar.gz',size:'128 MB',from:'/home/deploy',to:'~/Downloads',progress:64,status:'running',speed:'18.2 MB/s'},
  {id:++tid,dir:'upload',name:'deploy.sh',size:'1.8 KB',from:'~/Downloads',to:'/home/deploy',progress:100,status:'done',speed:''},
  {id:++tid,dir:'download',name:'config.yaml',size:'2.4 KB',from:'/home/deploy',to:'~/Downloads',progress:100,status:'done',speed:''},
])
const doneCount = computed(()=>queue.value.filter(t=>t.status==='done').length)
function stateText(t){ return {running:t.progress+'%'+(t.speed?' · '+t.speed:''),paused:(t.error||$t('已暂停'))+' '+t.progress+'%',done:$t('已完成'),error:$t('失败')+(t.error?'：'+t.error:''),waiting:$t('等待中')}[t.status] }
function push(dir,row){
  queue.value.unshift({id:++tid,dir,name:row?.name||(dir==='upload'?'lmdesk-backup.zip':'README.md'),
    size:row?.size||'4.8 KB',from:dir==='upload'?'~/Downloads':'/home/deploy',to:dir==='upload'?'/home/deploy':'~/Downloads',
    progress:0,status:'running',speed:(8+Math.random()*14).toFixed(1)+' MB/s'})
  showQueue.value=true
}
function flash(m){ notice.value=m; setTimeout(()=>notice.value='',3200) }
// 真传输：串行执行，transfer-progress 事件（仅 transferred/total）归到当前任务
let activeTransfer = null, transferBusy = false
function enqueueTransfer(dir, row, destDir){
  if(!row || row.name === '..') return
  const item = { id: ++tid, dir, name: row.name, size: row.size || '—',
    from: dir === 'upload' ? localPath.value : remotePath.value,
    to: dir === 'upload' ? remotePath.value : localPath.value,
    progress: 0, status: 'waiting', speed: '', error: '', row, destDir: destDir || '' }
  queue.value.unshift(item); showQueue.value = true
  processQueue()
}
async function processQueue(){
  if(transferBusy) return
  const item = [...queue.value].reverse().find(t => t.status === 'waiting')
  if(!item) return
  transferBusy = true; activeTransfer = item; item.status = 'running'
  try{
    const raw = rawOf(props.asset)
    transferPanelOpen.open = true
    let task
    if(item.dir === 'upload'){
      const local = item.row.fullPath || joinPath(localPath.value, item.name)
      const remote = joinPath(item.destDir || remotePath.value, item.name)
      task = await startTransfer({name:item.name,assetName:props.asset.name,direction:'upload',asset:props.asset,protocol:(isFtpKind.value?'ftp':'sftp')+(item.row.dir?'-dir':''),localPath:local,remotePath:remote,
        onTask:t=>item._task=t,
        run:tid=> item.row.dir ? (isFtpKind.value?ftpUploadDir(raw,local,remote,tid):sftpUploadDir(raw,local,remote,tid))
                               : (isFtpKind.value?ftpUpload(raw,local,remote,tid):sftpUpload(raw,local,remote,tid))})
    }else{
      const destDir = item.destDir || localPath.value
      if(!destDir) throw new Error($t('本地目录未知，请先打开一个本地目录'))
      const remote = item.row.fullPath || joinPath(remotePath.value, item.name)
      const local = joinPath(destDir, item.name)
      task = await startTransfer({name:item.name,assetName:props.asset.name,direction:'download',asset:props.asset,protocol:(isFtpKind.value?'ftp':'sftp')+(item.row.dir?'-dir':''),localPath:local,remotePath:remote,
        onTask:t=>item._task=t,
        run:tid=> item.row.dir ? (isFtpKind.value?ftpDownloadDir(raw,remote,local,tid):sftpDownloadDir(raw,remote,local,tid))
                               : (isFtpKind.value?ftpDownload(raw,remote,local,tid):sftpDownload(raw,remote,local,tid))})
    }
    if(task.status === 'cancelled'){ item.status='paused'; item.error=$t('已取消'); flash($t('已取消传输：')+item.name) }
    else if(task.status === 'failed') throw new Error(task.error || $t('传输失败'))
    else{
      item.progress = 100; item.status = 'done'; item.speed = ''
      flash((item.dir === 'upload' ? $t('上传') : $t('下载')) + $t('完成：') + item.name)
      if(item.dir === 'upload') loadRemote(remotePath.value, false); else loadLocal(localPath.value)
    }
  }catch(e){
    item.status = 'error'; item.error = friendlyError(e); item.speed = ''
    flash((item.dir === 'upload' ? $t('上传') : $t('下载')) + $t('失败：') + item.name + '：' + item.error)
  }finally{
    activeTransfer = null; transferBusy = false
    processQueue()
  }
}
async function cancelQueueItem(t){
  if(t.status === 'waiting'){ t.status='paused'; t.error=$t('已取消'); flash($t('已取消排队传输：')+t.name); return }
  if(t._task) await cancelTransfer(t._task) // 后端 transfer_cancel 真中止
  t.status='paused'; t.error=$t('已取消'); t.speed=''
  flash($t('已取消传输：')+t.name)
}
function addTransfer(dir){
  if(real.value){
    const sel = (dir === 'upload' ? localSel.value : remoteSel.value).filter(f => f.name !== '..')
    if(!sel.length){ flash(dir === 'upload' ? $t('请先在本地栏选中要上传的文件') : $t('请先在远程栏选中要下载的文件')); return }
    sel.forEach(f => enqueueTransfer(dir, f))
    return
  }
  const sel = (dir==='upload'?localSel.value:remoteSel.value).filter(f=>f.name!=='..')
  if(sel.length) sel.forEach(f=>push(dir,f)); else push(dir,null)
}
const fileClipboard = ref(null) // {side,rows,mode:'copy'|'cut',fromDir}
const propInfo = ref(null), editTarget = ref(null), editText = ref(''), editSaving = ref(false)
async function saveEdit(){
  const t = editTarget.value; if(!t || editSaving.value) return
  editSaving.value = true
  try{
    await localWriteFile(t.localPath, editText.value)
    if(t.side === 'remote'){
      const raw = rawOf(props.asset)
      const task = await startTransfer({name:t.name, assetName:props.asset.name, direction:'upload', asset:props.asset, protocol:isFtpKind.value?'ftp':'sftp', localPath:t.localPath, remotePath:t.remotePath,
        run:tid=> isFtpKind.value ? ftpUpload(raw, t.localPath, t.remotePath, tid)
          : sftpUpload(raw, t.localPath, t.remotePath, tid)})
      if(task.status !== 'done') throw new Error(task.error || $t('回传失败'))
      loadRemote(remotePath.value, false)
    }
    flash($t('已保存 ') + t.name + (t.side==='remote' ? $t(' 并回传远程') : ''))
    editTarget.value = null
    loadLocal(localPath.value)
  }catch(e){ flash($t('保存失败：') + friendlyError(e)) }
  finally{ editSaving.value = false }
}
async function openLocalPath(path){
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('plugin:shell|open', { path })
}
const quote = (x)=>`'${String(x).replace(/'/g,`'\\''`)}'`
async function pickerUpload(kind){ // kind: uploadFile|uploadDir|scpUpload（远程栏）
  const raw=rawOf(props.asset)
  const picked = kind==='uploadDir' ? await pickLocalDir($t('选择要上传的文件夹')) : await pickLocalFile(kind==='scpUpload'?$t('选择要 SCP 上传的文件'):$t('选择要上传的文件'))
  if(picked.cancelled) return
  if(picked.preview){ flash($t('浏览器预览拿不到本地真实路径，未上传（桌面版走选择器真上传）')); return }
  const nm=baseName(picked.path), remote=joinPath(remotePath.value,nm)
  transferPanelOpen.open=true
  const task=await startTransfer({name:nm,assetName:props.asset.name,direction:'upload',asset:props.asset,protocol:kind==='scpUpload'?'scp':(isFtpKind.value?'ftp':'sftp')+(kind==='uploadDir'?'-dir':''),localPath:picked.path,remotePath:remote,
    run:tid=> kind==='scpUpload' ? scpUpload(raw,picked.path,remote,tid)
      : kind==='uploadDir' ? (isFtpKind.value?ftpUploadDir(raw,picked.path,remote,tid):sftpUploadDir(raw,picked.path,remote,tid))
      : (isFtpKind.value?ftpUpload(raw,picked.path,remote,tid):sftpUpload(raw,picked.path,remote,tid))})
  flash(task.status==='done'?$t('上传完成：')+nm:task.status==='cancelled'?$t('已取消上传 ')+nm:$t('上传失败：')+task.error)
  loadRemote(remotePath.value,false)
}
async function realFileOp(a){
  const raw = rawOf(props.asset)
  const isLocal = a.side === 'local'
  const basePath = isLocal ? localPath.value : remotePath.value
  const rows = (a.rows && a.rows.length ? a.rows : (a.row?[a.row]:[])).filter(r=>r.name!=='..')
  const rowPath = a.row ? (a.row.fullPath || joinPath(basePath, a.row.name)) : ''
  const pathOf = (r)=> r.fullPath || joinPath(basePath, r.name)
  const reload = () => { if(isLocal) loadLocal(localPath.value); else loadRemote(remotePath.value, false) }
  const reloadBoth = () => { loadLocal(localPath.value); loadRemote(remotePath.value, false) }
  try{
    if(a.type === 'fav'){ toggleFav(); return }
    else if(a.type === 'copyPath'){
      const text = rows.length ? rows.map(pathOf).join('\n') : basePath
      flash(await copyText(text) ? $t('已复制路径：')+text.split('\n')[0] : $t('复制失败，路径：')+text); return
    }
    else if(a.type === 'copyName'){
      const text = rows.length ? rows.map(r=>r.name).join('\n') : baseName(basePath)
      flash(await copyText(text) ? $t('已复制名称：')+text.split('\n')[0] : $t('复制失败，名称：')+text); return
    }
    else if(a.type === 'calcSize'){
      flash($t('正在计算大小…'))
      const bytes = isLocal ? (await localPathInfo(rowPath)).size
        : Number(await remoteFileOp(raw, 'size', rowPath, null, null, false, !!a.row?.dir))
      flash((a.row?.name || basePath) + $t(' 大小：') + fmtSize(bytes) + '（' + bytes + $t(' 字节）')); return
    }
    else if(a.type === 'properties'){
      if(isLocal){
        const info = await localPathInfo(rowPath)
        propInfo.value = { name: a.row?.name || baseName(rowPath), rows: {
          路径: rowPath, 类型: info.is_dir ? $t('文件夹') : $t('文件'),
          大小: fmtSize(info.size) + '（' + info.size + $t(' 字节）'),
          修改时间: info.modified_unix ? new Date(info.modified_unix*1000).toLocaleString('zh-CN',{hour12:false}) : '—',
          权限: info.mode != null ? info.mode.toString(8) : '—',
          只读: info.readonly ? $t('是') : $t('否') } }
      } else {
        const text = await remoteFileOp(raw, 'stat', rowPath, null, null, false, !!a.row?.dir)
        let statJson = null
        try { statJson = JSON.parse(String(text)) } catch {}
        if(statJson && !isFtpKind.value){
          propInfo.value = { name: a.row?.name || baseName(rowPath), rows: {
            路径: rowPath, 类型: statJson.is_dir ? $t('文件夹') : statJson.is_symlink ? $t('符号链接') : $t('文件'),
            大小: fmtSize(statJson.size) + '（' + (statJson.size ?? '—') + $t(' 字节）'),
            权限: statJson.permissions != null ? statJson.permissions.toString(8) : '—',
            用户组: statJson.owner || statJson.group ? `${statJson.owner||''}:${statJson.group||''}`
              : `${statJson.uid ?? '—'}:${statJson.gid ?? '—'}`,
            修改时间: statJson.mtime_unix ? new Date(statJson.mtime_unix*1000).toLocaleString('zh-CN',{hour12:false}) : '—' } }
          return
        }
        const parts = String(text).split('|')
        propInfo.value = { name: a.row?.name || baseName(rowPath), rows: isFtpKind.value
          ? { 路径: rowPath, 大小: fmtSize(Number(parts[1])) + '（' + parts[1] + $t(' 字节）'), 类型: parts[2] || '—', 列表行: parts.slice(3).join('|') || '—' }
          : { 路径: parts[0] || rowPath, 大小: fmtSize(Number(parts[1])) + '（' + parts[1] + $t(' 字节）'),
              类型: parts[2] || '—', 权限: parts[3] || '—', 用户组: parts[4] || '—', 修改时间: parts[5] || '—' } }
      }
      return
    }
    else if(a.type === 'terminalCd'){
      const dir = a.row?.dir ? rowPath : basePath
      if(isLocal){
        await copyText('cd ' + quote(dir))
        flash($t('已复制终端命令 cd ') + dir + $t('（本地终端粘贴执行）'))
      } else {
        // 同主机匹配 SSH 连接走场景意图（open-terminal 预填 cd）；
        // 本连接本身是 SFTP 时优先同 id 的 ShellView。找不到同主机
        // SSH 连接则如实提示并复制命令，不假装已发送。
        const cmd = 'cd ' + quote(dir)
        const sshAsset = await findSameHostSsh()
        if (sshAsset) {
          dispatchSceneIntent({ kind: 'open-terminal', mode: 'prefill',
            source: { module: 'files', label: $t('文件浏览器') },
            target: { assetId: sshAsset.id, path: dir },
            payload: { command: cmd } })
          flash($t('已在同主机 SSH 终端预填 ') + cmd + $t('，回车执行'))
        } else {
          await copyText(cmd)
          flash($t('未找到同主机 SSH 连接，命令已复制：') + cmd)
        }
      }
      return
    }
    else if(a.type === 'reveal'){
      await localReveal(a.row ? rowPath : basePath)
      flash($t('已在文件管理器中显示')); return
    }
    else if(a.type === 'edit'){
      if(!a.row || a.row.dir){ flash($t('在线编辑仅支持文件')); return }
      let local = rowPath
      if(!isLocal){
        if(!localPath.value){ flash($t('本地目录未知，请先打开本地目录再在线编辑远程文件')); return }
        local = joinPath(localPath.value, a.row.name)
        const task = await startTransfer({name:a.row.name, assetName:props.asset.name, direction:'download', asset:props.asset, protocol:isFtpKind.value?'ftp':'sftp', localPath:local, remotePath:rowPath,
          run:tid=> isFtpKind.value ? ftpDownload(raw, rowPath, local, tid) : sftpDownload(raw, rowPath, local, tid)})
        if(task.status !== 'done') throw new Error(task.error || $t('下载失败'))
      }
      editText.value = await localReadFile(local)
      editTarget.value = { name: a.row.name, side: a.side, localPath: local, remotePath: rowPath }
      return
    }
    else if(a.type === 'uploadFile' || a.type === 'uploadDir' || a.type === 'scpUpload'){ await pickerUpload(a.type); return }
    else if(a.type === 'scpDownload'){
      if(!a.row || a.row.dir){ flash($t('SCP下载仅支持单个文件')); return }
      const picked=await pickDownloadDir($t('选择 SCP 下载保存目录'))
      if(picked.cancelled) return
      if(picked.preview){ flash($t('浏览器预览无法选择本地保存目录，未下载（桌面版真执行）')); return }
      transferPanelOpen.open=true
      const task=await startTransfer({name:a.row.name,assetName:props.asset.name,direction:'download',asset:props.asset,protocol:'scp',localPath:joinPath(picked.path,a.row.name),remotePath:rowPath,
        run:tid=>scpDownload(raw,rowPath,joinPath(picked.path,a.row.name),false,tid)})
      flash(task.status==='done'?$t('SCP 下载完成：')+a.row.name:task.status==='cancelled'?$t('已取消 SCP 下载'):$t('SCP 下载失败：')+task.error)
      loadLocal(localPath.value); return
    }
    else if(a.type === 'mkdir'){
      if(isLocal) await localMkdir(joinPath(localPath.value, a.name))
      else if(isFtpKind.value) await ftpMkdir(raw, joinPath(remotePath.value, a.name))
      else await sftpMkdir(raw, joinPath(remotePath.value, a.name))
      flash($t('已新建文件夹 ') + a.name)
    }else if(a.type === 'newfile'){
      if(isLocal) await localCreateFile(joinPath(localPath.value, a.name))
      else await remoteFileOp(raw, 'newfile', joinPath(remotePath.value, a.name))
      flash($t('已新建文件 ') + a.name)
    }else if(a.type === 'rename'){
      if(isLocal) await localRename(rowPath, joinPath(localPath.value, a.name))
      else if(isFtpKind.value) await ftpRename(raw, rowPath, joinPath(remotePath.value, a.name))
      else await sftpRename(raw, rowPath, joinPath(remotePath.value, a.name))
      flash($t('已重命名为 ') + a.name)
    }else if(a.type === 'delete'){
      for(const r of rows){
        const rp=pathOf(r)
        if(isLocal) await localRemove(rp, !!r.dir)
        else if(isFtpKind.value) await ftpRemove(raw, rp, !!r.dir, !!r.dir)
        else await sftpRemove(raw, rp) // 后端目录递归删除
      }
      flash($t('已删除 ') + rows.map(r=>r.name).join('、'))
    }else if(a.type === 'chmod'){
      const mode = parseInt(a.octal || '755', 8)
      if(a.quick === false){
        const cmd='chmod '+(a.recursive?'-R ':'')+(a.octal||'755')+' '+rows.map(r=>quote(pathOf(r))).join(' ')
        await copyText(cmd); flash($t('未快速执行，命令已复制：')+cmd); return
      }
      for(const r of rows){
        const rp=pathOf(r)
        if(isLocal) await localChmod(rp, mode, !!a.recursive)
        else if(a.sudo && !isFtpKind.value){
          const res=await sshExec(raw,`sudo -n chmod ${a.recursive?'-R ':''}${a.octal} ${quote(rp)}`)
          if(res?.exit_code!==0) throw new Error((res?.stderr||$t('sudo 提权执行失败（可能需要密码）')).trim())
        }
        else if(!isFtpKind.value && !a.recursive) await sftpChmod(raw, rp, mode)
        else await remoteFileOp(raw, 'chmod', rp, null, mode, !!a.recursive, !!r.dir)
      }
      flash($t('权限已改为 ') + (a.octal || mode.toString(8)) + (a.recursive ? $t('（递归）') : ''))
    }else if(a.type === 'compress'){
      const saveName=(a.name||'').trim(), format=formatFromSaveName(saveName)
      if(!format) throw new Error($t('保存名称需带压缩扩展名（.tar.gz/.zip/.tar/.tar.bz2/.tar.xz/.gz/.bz2/.xz）'))
      flash($t('正在后台压缩…'))
      {
        const base = isLocal ? localPath.value : remotePath.value
        const dest = joinPath(base, saveName)
        await compressMulti(isLocal ? null : raw, rows.map(r=>pathOf(r)), dest, format, null,
          rows.map(r=>!!r.dir))
      }
      flash($t('已压缩为 ') + saveName)
    }else if(a.type === 'decompress'){
      flash($t('正在后台解压…'))
      const out = isLocal ? await localDecompress(rowPath, a.name || localPath.value)
        : await remoteFileOp(raw, 'decompress', rowPath, a.name || remotePath.value)
      flash($t('解压完成：') + out)
    }else if(a.type === 'copy' || a.type === 'cut'){
      fileClipboard.value = { side: a.side, rows, mode: a.type, fromDir: basePath }
      flash((a.type === 'copy' ? $t('已复制 ') : $t('已剪切 ')) + rows.map(r=>r.name).join('、') + $t('，到目标目录右键粘贴'))
      return
    }else if(a.type === 'paste'){
      const clip = fileClipboard.value
      if(!clip){ flash($t('剪贴板为空，先复制或剪切一个文件')); return }
      const destDir = a.path || basePath
      const existing = new Set((isLocal?localFiles.value:remoteFiles.value).map(f=>f.name))
      for(const r of clip.rows){
        const from = r.fullPath || joinPath(clip.fromDir, r.name)
        let destName = r.name
        if(clip.side===a.side && clip.mode==='cut' && destDir===clip.fromDir) continue
        if(existing.has(destName)) destName = uniqueName(destName, existing) // 同目录粘贴自动改名 -1
        const dest = joinPath(destDir, destName)
        existing.add(destName)
        if(clip.side === a.side){
          if(isLocal){
            if(clip.mode === 'cut') await localRename(from, dest)
            else await localCopy(from, dest)
          }else if(clip.mode === 'cut'){
            await remoteFileOp(raw,'move',from,dest,null,false,!!r.dir)
          }else{
            await remoteFileOp(raw, 'copy', from, dest, null, false, !!r.dir)
          }
        }else if(clip.side === 'local'){
          transferPanelOpen.open=true
          const task=await startTransfer({name:destName,assetName:props.asset.name,direction:'upload',asset:props.asset,protocol:(isFtpKind.value?'ftp':'sftp')+(r.dir?'-dir':''),localPath:from,remotePath:dest,
            run:tid=> r.dir ? (isFtpKind.value?ftpUploadDir(raw,from,dest,tid):sftpUploadDir(raw,from,dest,tid))
                             : (isFtpKind.value?ftpUpload(raw,from,dest,tid):sftpUpload(raw,from,dest,tid))})
          if(task.status!=='done') throw new Error(task.status==='cancelled'?$t('已取消粘贴上传'):$t('粘贴上传失败：')+task.error)
          if(clip.mode === 'cut') await localRemove(from, !!r.dir)
        }else{
          transferPanelOpen.open=true
          const task=await startTransfer({name:destName,assetName:props.asset.name,direction:'download',asset:props.asset,protocol:(isFtpKind.value?'ftp':'sftp')+(r.dir?'-dir':''),localPath:dest,remotePath:from,
            run:tid=> r.dir ? (isFtpKind.value?ftpDownloadDir(raw,from,dest,tid):sftpDownloadDir(raw,from,dest,tid))
                             : (isFtpKind.value?ftpDownload(raw,from,dest,tid):sftpDownload(raw,from,dest,tid))})
          if(task.status!=='done') throw new Error(task.status==='cancelled'?$t('已取消粘贴下载'):$t('粘贴下载失败：')+task.error)
          if(clip.mode === 'cut'){
            if(isFtpKind.value) await ftpRemove(raw, from, !!r.dir, !!r.dir)
            else await sftpRemove(raw, from)
          }
        }
      }
      flash((clip.mode === 'cut' ? $t('已移动 ') : $t('已粘贴 ')) + clip.rows.map(r=>r.name).join('、'))
      if(clip.mode === 'cut') fileClipboard.value = null
      reloadBoth(); return
    }else if(a.type === 'open'){
      if(isLocal){
        await openLocalPath(rowPath)
        flash($t('已用系统默认应用打开 ') + a.row.name)
      }else{
        if(!localPath.value){ flash($t('本地目录未知，请先打开一个本地目录再打开远程文件')); return }
        const local = joinPath(localPath.value, a.row.name)
        transferPanelOpen.open=true
        const task=await startTransfer({name:a.row.name,assetName:props.asset.name,direction:'download',asset:props.asset,protocol:isFtpKind.value?'ftp':'sftp',localPath:local,remotePath:rowPath,
          run:tid=> isFtpKind.value?ftpDownload(raw,rowPath,local,tid):sftpDownload(raw,rowPath,local,tid)})
        if(task.status!=='done') throw new Error(task.status==='cancelled'?$t('已取消下载'):$t('下载失败：')+task.error)
        await openLocalPath(local)
        flash($t('已下载到本地并打开 ') + a.row.name)
        loadLocal(localPath.value)
      }
      return
    }else if(a.type === 'refresh'){
      reload(); return
    }else{
      flash($t('未知文件操作：') + a.type + $t('，未执行')); return
    }
    reload()
  }catch(e){
    flash($t('操作失败：') + friendlyError(e)); reload()
  }
}
function dropDestDir(a){
  const base = a.targetPath || ''
  if (a.targetDir?.name && a.targetDir.name !== '..') return joinPath(base, a.targetDir.name)
  return base
}
async function handleDrop(a){
  const rows = (a.rows || []).filter(r => r && r.name && r.name !== '..')
  if (!rows.length) return
  const destDir = dropDestDir(a)
  if (!destDir) { flash($t('目标目录无效')); return }
  // 同栏：只能拖进文件夹
  if (a.side === a.targetSide) {
    if (!a.targetDir) return
    if (!real.value) {
      flash($t('已移动 ') + rows.map(r => r.name).join('、') + $t(' 到 ') + destDir + $t('（模拟）'))
      return
    }
    const raw = rawOf(props.asset)
    const isLocal = a.side === 'local'
    try {
      for (const r of rows) {
        const from = r.fullPath || joinPath(a.path || '', r.name)
        const dest = joinPath(destDir, r.name)
        if (from === dest || parentPath(from) === destDir) continue
        if (isLocal) await localRename(from, dest)
        else if (isFtpKind.value) await ftpRename(raw, from, dest)
        else await remoteFileOp(raw, 'move', from, dest, null, false, !!r.dir)
      }
      flash($t('已移动 ') + rows.map(r => r.name).join('、') + $t(' 到 ') + destDir)
      if (isLocal) loadLocal(localPath.value); else loadRemote(remotePath.value, false)
    } catch (e) {
      flash($t('移动失败：') + friendlyError(e))
      if (isLocal) loadLocal(localPath.value); else loadRemote(remotePath.value, false)
    }
    return
  }
  // 跨栏：本地→远程上传 / 远程→本地下载
  const dir = a.side === 'local' ? 'upload' : 'download'
  if (!real.value) {
    rows.forEach(f => push(dir, f))
    flash((dir === 'upload' ? $t('开始上传 ') : $t('开始下载 ')) + rows.map(r => r.name).join('、') + $t(' → ') + destDir + $t('（模拟）'))
    return
  }
  rows.forEach(f => {
    const row = f.fullPath ? f : { ...f, fullPath: joinPath(a.path || '', f.name) }
    enqueueTransfer(dir, row, destDir)
  })
  flash((dir === 'upload' ? $t('已加入上传队列：') : $t('已加入下载队列：')) + rows.map(r => r.name).join('、'))
}
async function handleDropOs(a){
  const files = (a.files || []).filter(f => f?.name)
  if (!files.length) return
  const destDir = a.path || (a.side === 'local' ? localPath.value : remotePath.value)
  if (!destDir) { flash($t('目标目录无效')); return }
  if (!real.value) {
    files.forEach(f => push(a.side === 'remote' ? 'upload' : 'download', { name: f.name, size: fmtSize(f.size) }))
    flash($t('已加入传输（模拟）：') + files.map(f => f.name).join('、') + $t(' → ') + destDir)
    return
  }
  if (a.side === 'local') {
    // 系统拖到本地栏：有真实路径才复制
    try {
      for (const f of files) {
        const src = f.path || f.file?.path
        if (!src) { flash($t('浏览器拖入拿不到本地路径，请用上传按钮（桌面版可拖文件）')); return }
        await localCopy(src, joinPath(destDir, f.name))
      }
      flash($t('已复制到本地：') + files.map(f => f.name).join('、'))
      loadLocal(localPath.value)
    } catch (e) { flash($t('复制失败：') + friendlyError(e)); loadLocal(localPath.value) }
    return
  }
  // 系统拖到远程栏：上传
  const raw = rawOf(props.asset)
  try {
    for (const f of files) {
      const src = f.path || f.file?.path
      if (!src) { flash($t('浏览器拖入拿不到本地路径，请用上传按钮（桌面版可拖文件）')); return }
      const nm = f.name
      const remote = joinPath(destDir, nm)
      transferPanelOpen.open = true
      const task = await startTransfer({
        name: nm, assetName: props.asset.name, direction: 'upload', asset: props.asset, protocol: isFtpKind.value ? 'ftp' : 'sftp', localPath: src, remotePath: remote,
        run: tid => isFtpKind.value ? ftpUpload(raw, src, remote, tid) : sftpUpload(raw, src, remote, tid),
      })
      if (task.status !== 'done') throw new Error(task.status === 'cancelled' ? $t('已取消上传') : (task.error || $t('上传失败')))
    }
    flash($t('上传完成：') + files.map(f => f.name).join('、'))
    loadRemote(remotePath.value, false)
  } catch (e) { flash($t('上传失败：') + friendlyError(e)); loadRemote(remotePath.value, false) }
}
function onAction(a){
  if(a.type?.startsWith('scene:')){
    const full = (a.path || '/').replace(/\/$/, '') + '/' + (a.row?.name || '')
    const found = crossModuleMenuItems('file',
      { asset: a.side === 'local' ? null : props.asset, path: full })
      .find(x => x.key === a.type.slice(6))
    if(found && !found.disabled && found.intent)
      dispatchSceneIntent(found.intent)
    else if(found?.reason) flash($t(found.reason))
    return
  }
  if(a.type === 'drop'){ handleDrop(a); return }
  if(a.type === 'drop-os'){ handleDropOs(a); return }
  if(real.value){
    if(a.type === 'upload' || a.type === 'download'){
      // 下载到...：远程栏选保存目录；上传选中走双栏对侧目录
      if(a.type==='download' && a.side==='remote'){
        ;(async()=>{
          const picked=await pickDownloadDir()
          if(picked.cancelled) return
          if(picked.preview){ flash($t('浏览器预览无法选择本地保存目录，未下载（桌面版可选目录真下载）')); return }
          ;(a.rows?.length?a.rows:[a.row]).forEach(f=>enqueueTransfer('download',f,picked.path))
        })()
        return
      }
      ;(a.rows?.length?a.rows:[a.row]).forEach(f=>enqueueTransfer(a.type, f))
      return
    }
    realFileOp(a); return
  }
  // 浏览器预览模拟：收藏/复制路径/粘贴状态真维护，传输进面板模拟
  if(a.type==='fav'){ toggleFav(); return }
  if(a.type==='copyPath'){
    const rows=(a.rows?.length?a.rows:(a.row?[a.row]:[]))
    const text=rows.length?rows.map(r=>joinPath(a.path||'',r.name)).join('\n'):(a.path||'')
    copyText(text).then(ok=>flash(ok?$t('已复制路径：')+text.split('\n')[0]:$t('复制失败，路径：')+text)); return
  }
  if(a.type==='copy'||a.type==='cut'){
    fileClipboard.value={side:a.side,rows:a.rows?.length?a.rows:[a.row],mode:a.type,fromDir:a.path}
    flash((a.type==='copy'?$t('已复制 '):$t('已剪切 '))+(a.rows||[a.row]).map(r=>r.name).join('、')+$t('（模拟）')); return
  }
  if(a.type==='paste'){
    if(!fileClipboard.value){ flash($t('剪贴板为空，先复制或剪切文件')); return }
    flash($t('已粘贴 ')+(fileClipboard.value.rows||[]).map(r=>r.name).join('、')+$t(' 到 ')+a.path+$t('（模拟）'))
    if(fileClipboard.value.mode==='cut') fileClipboard.value=null
    return
  }
  if(['uploadFile','uploadDir','scpUpload','scpDownload'].includes(a.type)){
    const dir=a.type==='scpDownload'?'download':'upload'
    const nm=a.row?.name||(a.type==='uploadDir'?$t('文件夹'):$t('文件'))
    transferPanelOpen.open=true
    startTransfer({name:nm,assetName:props.asset?.name||'',direction:dir,run:mockTransferRun()})
      .then(t=>flash(t.status==='done'?$t('模拟传输完成：')+nm:$t('已取消模拟传输：')+nm))
    flash($t('浏览器预览模拟传输（桌面版走选择器真执行）')); return
  }
  if(a.type==='copyName'){
    const rows=(a.rows?.length?a.rows:(a.row?[a.row]:[]))
    const text=rows.map(r=>r.name).join('\n')
    copyText(text).then(ok=>flash(ok?$t('已复制名称：')+text.split('\n')[0]:$t('复制失败，名称：')+text)); return
  }
  if(a.type==='calcSize'){ flash((a.row?.name||'')+$t(' 大小：')+(a.row?.size||'—')+$t('（模拟数据）')); return }
  if(a.type==='properties'){
    propInfo.value={name:a.row?.name||'',rows:{路径:joinPath(a.path||'',a.row?.name||''),
      类型:a.row?.dir?$t('文件夹'):$t('文件'),大小:a.row?.size||'—',修改时间:a.row?.mtime||'—',
      权限:a.row?.mode||'—',用户组:a.row?.userGroup||'—'}}; return
  }
  if(a.type==='terminalCd'){
    const dir=a.row?.dir?joinPath(a.path||'',a.row.name):(a.path||'')
    copyText("cd '"+dir+"'").then(()=>flash($t('已复制终端命令 cd ')+dir)); return
  }
  if(a.type==='reveal'){ flash($t('浏览器预览无法打开文件管理器（桌面版真定位）')); return }
  if(a.type==='edit'){
    editText.value='// '+a.row.name+$t('（模拟数据，桌面版下载后真编辑回传）\n')
    editTarget.value={name:a.row.name,side:a.side,localPath:'',remotePath:''}; return
  }
  if(a.type==='download'||a.type==='upload') push(a.type,a.row)
}
let timer=null, unlistenProgress=null
function emitState(){
  if(!props.asset?.id) return
  dispatchEvent(new CustomEvent('lmdesk:db-state',{detail:{
    assetId:props.asset.id, dbs:[], db:'', cats:[], cat:'',
    breadcrumb:[{icon:'mdi-folder-network',label:props.asset.name}],
    tabLabel:null, tabHidden:false,
  }}))
}
watch(()=>props.asset?.id, emitState)
onMounted(async ()=>{
  offSettings=onSettingsChange(()=>{ fileLayout.value=getAppSetting('appearance-terminal/文件列表显示/文件列表布局') || 'right' })
  emitState()
  favPaths.value=loadFavPaths(assetKey.value); loadFavPathsRemote(assetKey.value).then(v=>favPaths.value=v)
  addEventListener('click', closeFavs)
  if(real.value){
    loadRemote(remotePath.value); loadLocal('')
    unlistenProgress = await onEvent('transfer-progress', p => {
      if(!activeTransfer) return
      const tid=p?.transfer_id ?? p?.transferId
      if(tid && activeTransfer._task && tid!==activeTransfer._task.transferId) return
      const total = Number(p?.total), done = Number(p?.transferred)
      if(total > 0 && !isNaN(done)) activeTransfer.progress = Math.min(100, Math.round(done / total * 100))
      if(!isNaN(done)) activeTransfer.speed = fmtSize(done) + (total > 0 ? ' / ' + fmtSize(total) : '')
    })
  }
  timer=setInterval(()=>{ if(real.value) return; queue.value.forEach(t=>{ if(t.status==='running'){ t.progress=Math.min(100,t.progress+Math.ceil(Math.random()*7)); if(t.progress>=100)t.status='done' } }) },700)
})
onUnmounted(()=>{ offSettings?.(); clearInterval(timer); if(unlistenProgress) unlistenProgress(); removeEventListener('click', closeFavs) })
function closeFavs(){ showFavs.value=false }
</script>
<style scoped>
.ftp{position:relative;display:flex;flex-direction:column;height:100%;min-height:0;background:var(--surface)}
.ftp-head{display:flex;align-items:center;gap:10px;height:35px;padding:0 10px;border-bottom:1px solid var(--border-soft)}
.title{display:flex;align-items:center;gap:6px;font-weight:650;font-size:13px}
.dot{width:7px;height:7px;border-radius:50%;background:var(--success);margin-right:4px}
.sp{flex:1}
.ftp-panes{flex:1;min-height:0;display:flex}
.ftp-panes.stacked{flex-direction:column}
.ftp-panes.stacked .pane{min-height:0}
.ftp-panes.stacked .mid{width:auto;height:36px;flex-direction:row;border-right:none;border-top:1px solid var(--border-soft);border-bottom:1px solid var(--border-soft)}
.ftp-panes.stacked .mid-btn :deep(.v-icon){transform:rotate(90deg)}
.pane{flex:1;min-width:0}
.pane:first-child{border-right:1px solid var(--border-soft)}
.mid{width:40px;flex:none;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:10px;background:var(--surface-2);border-right:1px solid var(--border-soft)}
.mid-btn{width:28px;height:28px;border-radius:4px;border:1px solid var(--border-soft);background:var(--surface);color:var(--primary)}
.queue{flex:none;max-height:190px;overflow:auto;border-top:1px solid var(--border-soft);background:var(--surface-2);padding:8px 12px}
.queue-head{display:flex;align-items:center;gap:8px;margin-bottom:6px}
.q-row{display:flex;align-items:center;gap:10px;min-height:35px;padding:4px;border-bottom:1px solid var(--border-soft)}
.q-main{flex:1;min-width:0}.q-name{font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;margin-bottom:4px}
.bar{height:5px;border-radius:3px;background:var(--border-soft);overflow:hidden}.bar i{display:block;height:100%;transition:width .2s var(--ease)}
.q-state{font-size:11px;color:var(--muted);white-space:nowrap;min-width:110px;text-align:right}
.q-state.done{color:var(--success)}.q-state.error{color:var(--danger)}
.q-empty{padding:14px;text-align:center}
.remote-state{height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:10px;padding:20px;text-align:center;color:var(--muted);font-size:12px}
.remote-state .err,.ftp-notice.err{color:var(--danger)}
.prop-pop{left:50%;right:auto;transform:translateX(-50%);top:64px;width:420px;z-index:60}
.prop-row{display:flex;gap:12px;padding:5px 8px;font-size:12px}.prop-row .muted{flex:none;width:64px}
.edit-mask{position:fixed;inset:0;background:rgba(0,0,0,.32);display:flex;align-items:center;justify-content:center;z-index:220}
.edit-box{width:min(760px,92vw);background:var(--surface);border-radius:6px;box-shadow:var(--shadow);padding:14px 16px;display:flex;flex-direction:column;gap:10px}
.edit-text{min-height:320px;line-height:1.5;font-size:12.5px}
.edit-foot{display:flex;justify-content:flex-end;gap:8px}
.ftp-panes.hide-local .pane{flex:1}
.fav-pop{position:absolute;right:10px;top:38px;z-index:40;width:300px;background:var(--menu-bg);border:.5px solid var(--border-soft);border-radius:6px;box-shadow:var(--shadow-menu);padding:6px;font-size:12px}
.fav-title{font-size:11px;color:var(--muted);padding:4px 8px}
.fav-row{display:flex;align-items:center}
.fav-item{flex:1;min-width:0;display:flex;align-items:center;gap:5px;height:28px;padding:0 8px;border-radius:4px;text-align:left;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.fav-item:hover{background:var(--hover)}
.fav-empty{padding:6px 8px}
.ftp-notice{flex:none;padding:6px 12px;font-size:12px;color:var(--primary);background:var(--surface-2);border-top:1px solid var(--border-soft)}
</style>
