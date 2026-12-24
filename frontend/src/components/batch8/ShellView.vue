<template>
  <div class="shell-view" :class="{'file-bottom':fileLayout==='bottom'}">
    <div class="shell-main">
      <div class="shell-center">
        <div class="term-wrap" :class="splitDir">
          <div class="term-pane" :class="{active:activePane===1}" @mousedown="activePane=1">
            <div v-if="splitDir" class="pane-chip"><v-icon size="13">mdi-chevron-right</v-icon>
              <v-icon size="13" class="chip-x" :title="$t('关闭分屏')" @click="splitDir=''">mdi-close</v-icon>
              <v-icon size="13">mdi-arrow-all</v-icon>{{ name }}</div>
            <SshTerminal ref="termRef" :asset="asset" @command="onCommand" @split="onSplit" @new-terminal="onNewTerminal" @ai-cmd="aiCmd=true" />
            <button class="pane-upload" :title="$t('上传文件到当前目录')" @click="uploadFile"><v-icon size="16">mdi-cloud-upload-outline</v-icon></button>
          </div>
          <div v-if="splitDir" class="term-pane split-pane" :class="{active:activePane===2}" @mousedown="activePane=2">
            <div class="pane-chip"><v-icon size="13">mdi-chevron-right</v-icon>
              <v-icon size="13" class="chip-x" :title="$t('关闭分屏')" @click="splitDir=''">mdi-close</v-icon>
              <v-icon size="13">mdi-arrow-all</v-icon>{{ name }} (2)</div>
            <SshTerminal ref="term2Ref" :asset="asset" @command="onCommand" @split="onSplit" @new-terminal="onNewTerminal" @ai-cmd="aiCmd=true" />
            <button class="pane-upload" :title="$t('上传文件到当前目录')" @click="uploadFile"><v-icon size="16">mdi-cloud-upload-outline</v-icon></button>
          </div>
        </div>
      </div>

      <!-- 右侧文件列表面板（参考实现默认展开） -->
      <aside v-if="showFiles && !splitDir" class="file-panel" tabindex="0" @keydown="onFileKeys" @contextmenu.prevent="openBlankCtx">
        <button class="panel-collapse" :title="$t('收起文件面板')" @click="showFiles=false"><v-icon size="14">mdi-chevron-right</v-icon></button>
        <div class="file-tools" @contextmenu.stop>
          <button class="lm-icon-btn" :title="$t('后退')" :disabled="!pathStack.length" @click="goBack"><v-icon size="15">mdi-chevron-left</v-icon></button>
          <button class="lm-icon-btn" :title="$t('刷新')" @click="loadFiles(filePath,false)"><v-icon size="15">mdi-refresh</v-icon></button>
          <input v-model="pathInput" class="lm-input path-input" @keyup.enter="loadFiles(pathInput)">
          <button class="lm-icon-btn" :title="$t('搜索文件')" @click="fileSearching=!fileSearching"><v-icon size="15">mdi-magnify</v-icon></button>
          <button class="lm-icon-btn" :title="$t('历史与收藏路径')" @click.stop="showPathHist=!showPathHist"><v-icon size="15">mdi-history</v-icon></button>
          <button class="lm-icon-btn" :title="$t('更多')" @click.stop="showFileMenu=!showFileMenu"><v-icon size="15">mdi-dots-vertical</v-icon></button>
        </div>
        <input v-if="fileSearching" v-model="fileKw" class="lm-input file-search" :placeholder="$t('搜索文件名')">
        <div v-if="readOnlyFiles" class="file-err">{{ $t('只读浏览（来自 Docker 卷）：写操作已禁用') }}
          <button class="lm-btn ghost" @click="readOnlyFiles=false">{{ $t('退出只读') }}</button></div>
        <div class="file-summary">{{ $t('共 {0} 个文件，{1} 个文件夹，{2}', [fileCount, dirCount, totalSize]) }}<span v-if="selFiles.size>1">{{ $t('，已选 {0} 项', [selFiles.size]) }}</span></div>
        <div v-if="fileErr" class="file-err">{{ fileErr }}</div>
        <div class="file-scroll">
        <CanvasGrid :columns="fileGridCols" :rows="displayFiles"
          :row-height="30" :header-height="30" :cell-pad="8" sort-icon-mode="always"
          :copy-shortcut="false" :selected-indexes="fileSelIdx" :empty-text="fileLoading ? $t('加载中…') : $t('暂无文件')"
          @sort="({key}) => sortFiles(key)" @selection="onFileGridSelection"
          @row-click="(f, i, e) => { if (!e?.ctrlKey && !e?.metaKey && !e?.shiftKey) selectFile(f, i, e || {}) }" @row-dblclick="f => openFile(f)"
          @row-contextmenu="(f, i, e) => openFileCtx(e, f)" />
        </div>
        <div v-if="showPathHist" class="pop path-hist" @click.stop @contextmenu.stop>
          <div class="pop-title">{{ $t('收藏路径') }}</div>
          <div v-for="p in favPaths" :key="'fav'+p" class="pop-row">
            <button class="pop-item fav-item" :title="p" @click="loadFiles(p);showPathHist=false"><v-icon size="13">mdi-star</v-icon>{{ p }}</button>
            <button class="lm-icon-btn mini-x" :title="$t('删除收藏')" @click="removeFav(p)"><v-icon size="13">mdi-close</v-icon></button>
          </div>
          <div v-if="!favPaths.length" class="muted empty-sm">{{ $t('暂无收藏路径') }}</div>
          <div class="pop-title">{{ $t('历史路径') }}</div>
          <button v-for="p in pathHistory" :key="p" class="pop-item" @click="loadFiles(p);showPathHist=false">{{ p }}</button>
          <div v-if="!pathHistory.length" class="muted empty-sm">{{ $t('暂无历史路径') }}</div>
        </div>
        <div v-if="showFileMenu" class="pop file-menu" @click.stop @contextmenu.stop>
          <label class="pop-check"><input type="checkbox" :checked="fileLayout==='bottom'" @change="setFileLayout(fileLayout==='bottom'?'right':'bottom')">{{ $t('上下布局') }}</label>
          <label class="pop-check"><input type="checkbox" v-model="showHidden" @change="setAppSetting('appearance-terminal/文件列表显示/显示隐藏文件',showHidden);loadFiles(filePath,false)">{{ $t('显示隐藏文件') }}</label>
          <label class="pop-check"><input type="checkbox" v-model="pathSync">{{ $t('路径联动') }}</label>
          <button class="pop-item" @click="toggleFav();showFileMenu=false">{{ isFav ? $t('取消收藏路径') : $t('收藏路径') }}</button>
          <template v-if="favPaths.length">
            <div class="pop-title">{{ $t('收藏路径') }}</div>
            <div v-for="p in favPaths" :key="'mfav'+p" class="pop-row">
              <button class="pop-item fav-item" :title="p" @click="loadFiles(p);showFileMenu=false">{{ p }}</button>
              <button class="lm-icon-btn mini-x" :title="$t('删除收藏')" @click="removeFav(p)"><v-icon size="13">mdi-close</v-icon></button>
            </div>
          </template>
          <div class="pop-title">{{ $t('远程显示列') }}</div>
          <label class="pop-check"><input type="checkbox" checked disabled>{{ $t('名称') }}</label>
          <label class="pop-check"><input type="checkbox" v-model="cols.mtime" @change="syncColsSetting">{{ $t('修改时间') }}</label>
          <label class="pop-check"><input type="checkbox" v-model="cols.type">{{ $t('类型') }}</label>
          <label class="pop-check"><input type="checkbox" v-model="cols.size" @change="syncColsSetting">{{ $t('大小') }}</label>
          <label class="pop-check"><input type="checkbox" v-model="cols.perm" @change="syncColsSetting">{{ $t('权限') }}</label>
        </div>
      </aside>
      <button v-else-if="!splitDir" class="panel-expand" :title="$t('显示文件面板')" @click="showFiles=true"><v-icon size="14">mdi-chevron-left</v-icon></button>
    </div>

    <!-- 服务器概览抽屉（参考实现顶栏图标打开） -->
    <aside v-if="showServer && serverMetricsOn" class="server-drawer">
      <div class="drawer-head"><b>{{ $t('服务器概览') }}</b><span class="sp"></span>
        <button class="lm-icon-btn" :title="$t('关闭')" @click="showServer=false"><v-icon size="16">mdi-close</v-icon></button></div>
      <ServerInfoSummary :asset="asset" />
      <div class="drawer-tabs"><button :class="{on:drawerTab==='admin'}" @click="drawerTab='admin'">{{ $t('服务器管理') }}</button><button :class="{on:drawerTab==='files'}" @click="drawerTab='files'">{{ $t('文件同步') }}</button></div>
      <ServerAdminPanel v-if="drawerTab==='admin'" :asset="asset" @terminal-command="runCmd" />
      <FileSyncPanel v-else :asset="asset" />
    </aside>

    <!-- 输入广播 / 历史命令弹层（参考实现顶栏图标） -->
    <div v-if="pop==='broadcast'" class="top-pop" @click.stop>
      <div class="pop-title">{{ $t('广播输入') }}</div>
      <div class="muted small">{{ $t('Alt + 鼠标中键选择终端') }}</div>
      <label class="pop-check"><input type="checkbox" v-model="broadcastOn">{{ name }}</label>
      <label v-if="splitDir" class="pop-check"><input type="checkbox" v-model="broadcastOn2">{{ name }} (2)</label>
      <div class="pop-foot"><button class="lm-btn ghost" @click="broadcastOn=broadcastOn2=true">{{ $t('全选') }}</button></div>
    </div>
    <div v-if="pop==='history'" class="top-pop wide" @click.stop>
      <div class="pop-head"><span class="pop-title">{{ $t('历史命令') }}</span><span class="sp"></span>
        <button class="lm-btn ghost" @click="history=[]">{{ $t('清理') }}</button></div>
      <input v-model="histKw" class="lm-input side-search" :placeholder="$t('搜索历史命令')">
      <div v-for="(h,i) in filteredHistory" :key="i" class="hist-item">
        <span class="mono h-cmd" :title="h.cmd">{{ h.cmd }}</span><span class="muted h-time">{{ h.time }}</span>
        <button class="lm-icon-btn" :title="$t('再次执行')" @click="runCmd(h.cmd);pop=''"><v-icon size="15">mdi-play</v-icon></button>
        <button class="lm-icon-btn" :title="$t('复制')" @click="copy(h.cmd)"><v-icon size="15">mdi-content-copy</v-icon></button>
      </div>
      <div v-if="!filteredHistory.length" class="muted empty">{{ $t('暂无数据') }}</div>
    </div>

    <!-- 文件右键菜单（参考实现宽 210、项高 27，标题行「操作」+ 4 图标） -->
    <div v-if="ctxMenu" class="lm-menu file-ctx" :style="{left:ctxMenu.x+'px',top:ctxMenu.y+'px'}" @click.stop @contextmenu.prevent.stop>
      <div class="ctx-head">
        <span class="ctx-title">{{ $t('操作') }}</span><span class="sp"></span>
        <button class="ctx-ic" :title="$t('终端切到当前目录')" @click="ctxHead('cd')"><v-icon size="14">mdi-console-line</v-icon></button>
        <button class="ctx-ic" :title="$t('粘贴 Ctrl+V')" :disabled="!clipboard" @click="ctxHead('paste')"><v-icon size="14">mdi-content-paste</v-icon></button>
        <button class="ctx-ic" :title="$t('剪切 Ctrl+X')" :disabled="!ctxSel.length" @click="ctxHead('cut')"><v-icon size="14">mdi-content-cut</v-icon></button>
        <button class="ctx-ic" :title="$t('复制 Ctrl+C')" :disabled="!ctxSel.length" @click="ctxHead('copy')"><v-icon size="14">mdi-content-copy</v-icon></button>
      </div>
      <template v-for="m in ctxItems" :key="m.action">
        <div v-if="m.sepBefore" class="sep"></div>
        <div class="mi-wrap" @mouseenter="submenu=m.sub?m.action:null">
          <div class="mi" :class="{disabled:m.disabled,subon:submenu===m.action}"
            :title="m.disabled && m.reason ? $t(m.reason) : undefined"
            @click="m.disabled||m.sub?null:fileCtxAction(m.action)">
            <v-icon size="15">{{ m.icon }}</v-icon>{{ m.label }}
            <span v-if="m.hotkey" class="mi-hotkey">{{ m.hotkey }}</span>
            <v-icon v-if="m.sub" size="14" class="mi-arrow">mdi-menu-right</v-icon>
          </div>
          <div v-if="m.sub && submenu===m.action" class="lm-menu ctx-sub">
            <div v-for="s in m.sub" :key="s.action" class="mi" :class="{disabled:s.disabled}" @click="s.disabled?null:fileCtxAction(s.action)">
              <v-icon size="15">{{ s.icon }}</v-icon>{{ s.label }}
              <span v-if="s.hotkey" class="mi-hotkey">{{ s.hotkey }}</span>
            </div>
          </div>
        </div>
      </template>
    </div>

    <!-- 文件操作弹窗：新建/重命名/压缩/解压单输入框，删除确认，权限矩阵 -->
    <LmDialog v-if="dlg" ref="fileDlg" :title="dlgTitle" :width="dlg.kind==='chmod'?460:350" preview hide-close @close="dlg=null">
      <template v-if="dlg.kind==='chmod'">
        <div v-for="(who,wi) in [$t('用户'),$t('组'),$t('任何人')]" :key="who" class="perm-sec">
          <div class="perm-who">{{ who }}</div>
          <div class="perm-row">
            <label class="perm-chk read"><input type="checkbox" v-model="permBits[wi*3]">{{ $t('读') }}</label>
            <label class="perm-chk write"><input type="checkbox" v-model="permBits[wi*3+1]">{{ $t('写') }}</label>
            <label class="perm-chk"><input type="checkbox" v-model="permBits[wi*3+2]">{{ $t('执行') }}</label>
          </div>
        </div>
        <div class="perm-sec">
          <div class="perm-who">{{ $t('操作') }}</div>
          <div class="perm-text mono">{{ $t('权限:{0}，文本:{1}', [permOctal, permText]) }}</div>
          <div class="perm-opts">
            <label class="perm-chk"><input type="checkbox" v-model="permSudo">{{ $t('sudo 提权') }}</label>
            <label class="perm-chk"><input type="checkbox" v-model="permQuick">{{ $t('快速执行') }}</label>
            <label class="perm-chk" :class="{dis:!dlg.items.some(f=>f.dir)}"><input type="checkbox" v-model="permRecursive" :disabled="!dlg.items.some(f=>f.dir)">{{ $t('递归修改子目录及文件') }}</label>
          </div>
        </div>
      </template>
      <template v-else-if="dlg.kind==='delete'">
        <p class="dlg-text">{{ $t('确定删除 {0}？', [dlg.items.map(f=>f.name).join('、')]) }}<template v-if="dlg.items.some(f=>f.dir)">{{ $t('文件夹将递归删除其全部内容，此操作不可恢复。') }}</template></p>
      </template>
      <template v-else>
        <div class="dlg-input-wrap">
          <input ref="dlgInputRef" v-model="dlgName" class="lm-input dlg-input" @keyup.enter="confirmDlg">
          <button v-if="dlgName" class="dlg-clear" :title="$t('清空')" @click="dlgName=''"><v-icon size="14">mdi-close-circle</v-icon></button>
        </div>
        <div v-if="dlg.kind==='compress' && !formatFromSaveName(dlgName)" class="dlg-hint">{{ $t('保存名称需带压缩扩展名（.tar.gz/.zip/.tar/.tar.bz2/.tar.xz/.gz/.bz2/.xz）') }}</div>
      </template>
      <template #footer>
        <button class="dlg-btn cancel" @click="$refs.fileDlg.close()">{{ dlg.kind==='chmod'?$t('关闭'):$t('取消') }}</button>
        <button class="dlg-btn ok" :disabled="dlgOkDisabled" @click="confirmDlg">{{ $t('确定') }}</button>
      </template>
    </LmDialog>

    <div v-if="notice" class="shell-notice">{{ notice }}</div>
    <AiCommandDialog v-if="aiCmd" :target-label="name + '（' + user + '@' + host + ':' + port + '）'"
      :context="$t('目标终端：') + name + '，' + user + '@' + host + ':' + port + '，Linux shell'"
      @close="aiCmd=false" @execute="runCmd" />
  </div>
</template>
<script setup>
import { ref, computed, onMounted, onUnmounted, watch, nextTick } from 'vue'
import SshTerminal from './SshTerminal.vue'
import ServerInfoSummary from './ServerInfoSummary.vue'
import ServerAdminPanel from './ServerAdminPanel.vue'
import FileSyncPanel from './FileSyncPanel.vue'
import AiCommandDialog from '../shared/AiCommandDialog.vue'
import LmDialog from '../shared/LmDialog.vue'
import CanvasGrid from '../shared/CanvasGrid.vue'
import { isReal, rawOf } from '../../api/real.js'
import { sshExec, sshSftpList, sftpUpload, sftpDownload, sftpUploadDir, sftpDownloadDir,
  sftpRename, sftpRemove, sftpMkdir, scpUpload, scpDownload, remoteFileOp, inTauriEnv } from '../../api/tauri.js'
import { startTransfer, transferPanelOpen } from '../../api/transfers.js'
import { loadTransferSettings } from '../../api/roadmap-c.js'
import { getAppSetting, settingBool, setAppSetting, onSettingsChange } from '../../api/app-settings.js'
import { formatFromSaveName, uniqueName, baseName, joinRemote, joinLocal,
  copyText, pickLocalFile, pickLocalDir, pickDownloadDir, loadFavPaths, loadFavPathsRemote,
  saveFavPaths, mockTransferRun } from '../../api/fileops.js'
import { t as $t } from '../../locales/index.js'
import { takePendingIntent, markIntentConsumed, dispatchSceneIntent } from '../../app-intent.js'
import { crossModuleMenuItems } from '../../scene-actions2.js'
import { MOCK_FILES, fmtSize, parentPath, quote, buildFileGridCols, buildCtxItems } from './shell-files.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:Boolean })
const isSsh = computed(()=>props.asset?.type==='SSH'||props.asset?.type==='SFTP')
const real = computed(()=>isReal(props.asset))
const name = computed(()=>isSsh.value?props.asset.name:$t('应用服务器 SSH'))
const host = computed(()=>isSsh.value?props.asset.host:'192.168.1.20')
const port = computed(()=>isSsh.value?(props.asset.port||22):22)
const user = computed(()=>isSsh.value&&props.asset.user?props.asset.user:'deploy')
const termRef = ref(null), term2Ref = ref(null), splitDir = ref(''), notice = ref('')
const aiCmd = ref(false), histKw = ref(''), activePane = ref(1)
const showFiles = ref(true), showServer = ref(false), pop = ref(''), drawerTab = ref('admin')
const broadcastOn = ref(true), broadcastOn2 = ref(true)
const history = ref(inTauriEnv() ? [] : [
  {cmd:'docker compose ps',time:'13:58'},{cmd:'tail -f logs/app.log',time:'13:52'},
  {cmd:'df -h',time:'13:47'},{cmd:'systemctl status nginx',time:'13:40'},{cmd:'ls -la',time:'13:36'}])
const filteredHistory = computed(()=>history.value.filter(h=>!histKw.value||h.cmd.includes(histKw.value)))

// ---- 文件面板 ----
const homePath = computed(()=> user.value==='root' ? '/root' : '/home/'+user.value)
const filePath = ref(''), pathInput = ref(''), pathStack = ref([]), pathHistory = ref([])
const files = ref([]), selFiles = ref(new Set()), lastSelIdx = ref(-1)
const fileLoading = ref(false), fileErr = ref('')
const fileSearching = ref(false), fileKw = ref(''), showHidden = ref(settingBool('appearance-terminal/文件列表显示/显示隐藏文件')), pathSync = ref(false)
const showPathHist = ref(false), showFileMenu = ref(false)
const fileLayout = ref(String(getAppSetting('appearance-terminal/文件列表显示/文件列表布局')||'').startsWith('bottom')?'bottom':'right')
function colsFromSetting(){
  const v=String(getAppSetting('appearance-terminal/文件列表显示/远程文件显示列')||'name,size')
  return { mtime:v.includes('modified'), type:v.includes('type'), size:v.includes('size'), perm:v.includes('permissions') }
}
const cols = ref(colsFromSetting())
const serverMetricsOn = ref(settingBool('general/基本/服务器指标'))
const clipboard = ref(null) // {mode:'copy'|'cut', fromDir, items:[{name,dir}]}
const favPaths = ref([])
const assetKey = computed(()=> String(props.asset?.id || `${user.value}@${host.value}:${port.value}`))
const isFav = computed(()=> favPaths.value.includes(filePath.value))
const mockFs = new Map() // 预览模拟文件系统：path -> entries（不含 ..）
const displayFiles = computed(()=>{
  let list = files.value.filter(f=>showHidden.value||!f.name.startsWith('.')||f.name==='..')
  if(fileKw.value) list = list.filter(f=>f.name.includes(fileKw.value))
  return list
})
const selItems = computed(()=> files.value.filter(f=>selFiles.value.has(f.name)&&f.name!=='..'))
const fileCount = computed(()=>files.value.filter(f=>!f.dir).length)
const dirCount = computed(()=>files.value.filter(f=>f.dir&&f.name!=='..').length)
const totalSize = computed(()=>{
  const n = files.value.reduce((a,f)=>a+(f.bytes||0),0)
  return n>=1048576 ? (n/1048576).toFixed(1)+'MB' : (n/1024).toFixed(1).replace(/\.0$/,'')+'KB'
})
const joinPath = joinRemote
async function loadFiles(path, push=true){
  path = path || homePath.value
  if(push && filePath.value && filePath.value!==path) pathStack.value.push(filePath.value)
  filePath.value = path; pathInput.value = path
  if(!pathHistory.value.includes(path)) pathHistory.value.unshift(path)
  selFiles.value = new Set(); lastSelIdx.value = -1
  fileErr.value=''
  if(!real.value){
    if(!mockFs.has(path)) mockFs.set(path, path===homePath.value ? MOCK_FILES.map(f=>({...f})) : [])
    files.value = [{name:'..',dir:true,perm:'755'},...mockFs.get(path).map(f=>({...f}))]
    return
  }
  fileLoading.value=true
  try{
    const entries = await sshSftpList(rawOf(props.asset), path) || []
    files.value = [{name:'..',dir:true,perm:'755'},...entries.filter(e=>e.name!=='.'&&e.name!=='..')
      .map(e=>({name:e.name,dir:!!e.is_dir,size:fmtSize(e.size),bytes:e.size||0,
        mtime:e.mtime?new Date(e.mtime*1000).toLocaleString('zh-CN',{hour12:false}):'—',
        perm:e.permissions!=null?Number(e.permissions).toString(8).slice(-3).padStart(3,'0'):'—'}))]
  }catch(e){ fileErr.value=$t('读取远程目录失败：')+e; files.value=[{name:'..',dir:true}] }
  finally{ fileLoading.value=false }
}
function mockSync(){ if(!real.value) mockFs.set(filePath.value, files.value.filter(f=>f.name!=='..').map(f=>({...f}))) }
function goBack(){ const p=pathStack.value.pop(); if(p) loadFiles(p,false) }
function selectFile(f,i,e){
  if(f.name==='..'){ selFiles.value=new Set(); return }
  if(e.shiftKey && lastSelIdx.value>=0){
    const [a,b]=[Math.min(lastSelIdx.value,i),Math.max(lastSelIdx.value,i)]
    selFiles.value=new Set(displayFiles.value.slice(a,b+1).map(x=>x.name).filter(n=>n!=='..'))
  }else if(e.metaKey||e.ctrlKey){
    const s=new Set(selFiles.value); s.has(f.name)?s.delete(f.name):s.add(f.name); selFiles.value=s; lastSelIdx.value=i
  }else{ selFiles.value=new Set([f.name]); lastSelIdx.value=i }
}
function openFile(f){
  if(f.dir){ loadFiles(f.name==='..'?parentPath(filePath.value):joinPath(filePath.value,f.name)); return }
  editFile(f)
}
function editFile(f){
  if(!f || f.dir) return
  runCmd('vi '+quote(joinPath(filePath.value,f.name)))
  if(!real.value) flash($t('编辑 ')+f.name+$t('（模拟终端）'))
}
function sortFiles(k){
  const dir = sortFiles._k===k ? -1 : 1; sortFiles._k = dir>0?k:''
  files.value = [...files.value].sort((a,b)=>{
    if(a.name==='..') return -1; if(b.name==='..') return 1
    if(a.dir!==b.dir) return a.dir?-1:1
    return String(k==='size'?(a.bytes||0):a[k]??'').localeCompare(String(k==='size'?(b.bytes||0):b[k]??''),'zh',{numeric:true})*dir
  })
}
// Canvas 文件列表（原 file-table 数值：行/表头 30、pad 8、斑马；选中走 tree-selected 语义由 Canvas 选中底呈现）
const fileGridCols = computed(() => buildFileGridCols(cols.value, isCut))
function isCut(f) {
  return clipboard.value?.mode === 'cut' && clipboard.value.fromDir === filePath.value
    && clipboard.value.items.some(x => x.name === f.name)
}
const fileSelIdx = computed(() => displayFiles.value
  .map((f, i) => selFiles.value.has(f.name) ? i : -1).filter(i => i >= 0))
function onFileGridSelection(idx) {
  selFiles.value = new Set(idx.map(i => displayFiles.value[i]?.name).filter(n => n && n !== '..'))
}

// ---- 收藏路径（localStorage + 设置存储持久化）----
async function refreshFavs(){ favPaths.value = await loadFavPathsRemote(assetKey.value) }
function toggleFav(){
  if(isFav.value){ favPaths.value=favPaths.value.filter(p=>p!==filePath.value); flash($t('已取消收藏路径 ')+filePath.value) }
  else{ favPaths.value=[filePath.value,...favPaths.value.filter(p=>p!==filePath.value)]; flash($t('已收藏路径 ')+filePath.value) }
  saveFavPaths(assetKey.value, favPaths.value)
}
function removeFav(p){ favPaths.value=favPaths.value.filter(x=>x!==p); saveFavPaths(assetKey.value,favPaths.value); flash($t('已删除收藏 ')+p) }

// ---- 右键菜单 ----
const ctxMenu = ref(null), submenu = ref(null)
const ctxSel = computed(()=> ctxMenu.value?.items || selItems.value)
const readOnlyFiles = ref(false)
const ctxItems = computed(()=> {
  const items = buildCtxItems(ctxSel.value, isFav.value)
  const single = ctxSel.value.length === 1 ? ctxSel.value[0] : null
  if (single) {
    // 阶段 2 文件右键跨模块：建清理任务/问 AI/打开监控
    items.push({ sepBefore: true, label: $t('场景链'), icon: 'mdi-link-variant',
      action: 'scene-head', disabled: true })
    for (const a of crossModuleMenuItems('file',
        { asset: props.asset, path: joinPath(filePath.value, single.name) }))
      items.push({ label: $t(a.label), icon: a.icon,
        action: 'scene:' + a.key, disabled: a.disabled, reason: a.reason })
  }
  return items
})
function placeCtx(e, items){
  ctxMenu.value={x:Math.max(8,Math.min(e.clientX,innerWidth-218)),y:Math.max(8,Math.min(e.clientY,innerHeight-478)),items}
  submenu.value=null
}
function openFileCtx(e,f){
  if(f.name==='..'){ selFiles.value=new Set(); placeCtx(e,[]); return }
  if(!selFiles.value.has(f.name)) selFiles.value=new Set([f.name])
  placeCtx(e, selItems.value)
}
function openBlankCtx(e){ selFiles.value=new Set(); placeCtx(e,[]) }
function ctxHead(kind){
  const items=ctxSel.value; ctxMenu.value=null; submenu.value=null
  if(kind==='cd'){ runCmd('cd '+quote(filePath.value)); flash($t('终端已切到 ')+filePath.value) }
  else if(kind==='paste') pasteClipboard()
  else if(kind==='copy'||kind==='cut') setClipboard(kind, items)
}
function setClipboard(mode, items){
  if(!items.length) return
  clipboard.value={mode, fromDir:filePath.value, items:items.map(f=>({name:f.name,dir:!!f.dir}))}
  flash((mode==='copy'?$t('已复制 '):$t('已剪切 '))+items.map(f=>f.name).join('、')+$t('，到目标目录粘贴（Ctrl+V）'))
}
async function pasteClipboard(){
  const clip=clipboard.value
  if(!clip){ flash($t('剪贴板为空，先复制或剪切文件')); return }
  const existing=new Set(files.value.map(f=>f.name))
  try{
    for(const it of clip.items){
      const from=joinPath(clip.fromDir,it.name)
      let destName=it.name
      if(clip.mode==='copy' && existing.has(destName)) destName=uniqueName(destName,existing)
      else if(clip.mode==='cut' && clip.fromDir===filePath.value) continue // 同目录剪切粘贴无操作
      else if(existing.has(destName)) destName=uniqueName(destName,existing)
      const to=joinPath(filePath.value,destName)
      if(real.value){
        await remoteFileOp(rawOf(props.asset), clip.mode==='copy'?'copy':'move', from, to, null, false, it.dir)
      }else{
        // 模拟：源目录移除（剪切）/ 目标目录加入
        const srcList=mockFs.get(clip.fromDir)||[]
        const src=srcList.find(f=>f.name===it.name)||{name:it.name,dir:it.dir,perm:it.dir?'755':'644',size:'1KB',bytes:1024}
        if(clip.mode==='cut') mockFs.set(clip.fromDir, srcList.filter(f=>f.name!==it.name))
        const dst=mockFs.get(filePath.value)||files.value.filter(f=>f.name!=='..')
        dst.push({...src,name:destName}); mockFs.set(filePath.value,dst)
      }
      existing.add(destName)
    }
    if(clip.mode==='cut') clipboard.value=null
    flash($t('已粘贴到 ')+filePath.value+(real.value?'':$t('（模拟）')))
    loadFiles(filePath.value,false)
  }catch(e){ flash($t('粘贴失败：')+e); loadFiles(filePath.value,false) }
}

// ---- 弹窗 ----
const dlg = ref(null)
const fileDlg = ref(null), dlgName = ref(''), dlgInputRef = ref(null)
const permBits = ref([true,true,false,true,false,false,true,false,false])
const permSudo = ref(false), permQuick = ref(true), permRecursive = ref(false)
const dlgTitle = computed(()=>({mkdir:$t('请输入文件夹名称'),newfile:$t('请输入文件名称'),rename:$t('请输入新名称'),
  compress:$t('请输入保存名称'),decompress:$t('请输入保存路径'),delete:$t('删除确认'),chmod:$t('权限')})[dlg.value?.kind]||'')
const permOctal = computed(()=>[0,1,2].map(i=>(permBits.value[i*3]?4:0)+(permBits.value[i*3+1]?2:0)+(permBits.value[i*3+2]?1:0)).join(''))
const permText = computed(()=> (dlg.value?.items?.[0]?.dir?'d':'-')+permBits.value.map((b,i)=>b?'rwx'[i%3]:'-').join(''))
const dlgOkDisabled = computed(()=>{
  if(!dlg.value) return true
  if(['mkdir','newfile','rename','decompress'].includes(dlg.value.kind)) return !dlgName.value.trim()
  if(dlg.value.kind==='compress') return !formatFromSaveName(dlgName.value)
  return false
})
function openDlg(kind, items, preset=''){
  dlg.value={kind, items:items||[]}; dlgName.value=preset
  if(kind==='chmod'){
    const oct=(items[0]?.perm||'644').padStart(3,'0').slice(-3)
    permBits.value=[...oct].flatMap(d=>{const n=parseInt(d,8)||0;return [!!(n&4),!!(n&2),!!(n&1)]})
    permSudo.value=false; permQuick.value=true; permRecursive.value=false
  }
  nextTick(()=>{ dlgInputRef.value?.focus(); dlgInputRef.value?.select() })
}
async function confirmDlg(){
  const d=dlg.value; if(!d||dlgOkDisabled.value) return
  const val=dlgName.value.trim(); fileDlg.value?.close() // 退场后 @close 清 dlg
  try{
    if(d.kind==='mkdir'||d.kind==='newfile'){
      if(files.value.some(f=>f.name===val)){ flash($t('已存在同名')+(d.kind==='mkdir'?$t('文件夹'):$t('文件'))+'：'+val); return }
      if(real.value){
        if(d.kind==='mkdir') await sftpMkdir(rawOf(props.asset), joinPath(filePath.value,val))
        else await remoteFileOp(rawOf(props.asset),'newfile',joinPath(filePath.value,val))
      }else{
        files.value.push({name:val,dir:d.kind==='mkdir',perm:d.kind==='mkdir'?'755':'644',size:'0B',bytes:0}); mockSync()
      }
      flash($t('已新建')+(d.kind==='mkdir'?$t('文件夹 '):$t('文件 '))+val+(real.value?'':$t('（模拟）')))
      if(real.value) loadFiles(filePath.value,false)
    }else if(d.kind==='rename'){
      const f=d.items[0]; if(!f||val===f.name) return
      if(real.value){ await sftpRename(rawOf(props.asset),joinPath(filePath.value,f.name),joinPath(filePath.value,val)); loadFiles(filePath.value,false) }
      else{ const row=files.value.find(x=>x.name===f.name); if(row) row.name=val; mockSync(); flash($t('已重命名为 ')+val+$t('（模拟）')) }
    }else if(d.kind==='delete'){
      for(const f of d.items){
        if(real.value) await sftpRemove(rawOf(props.asset), joinPath(filePath.value,f.name)) // 后端目录递归删除
        else files.value=files.value.filter(x=>x.name!==f.name)
      }
      if(!real.value) mockSync()
      flash($t('已删除 ')+d.items.map(f=>f.name).join('、')+(real.value?'':$t('（模拟）')))
      if(real.value) loadFiles(filePath.value,false)
    }else if(d.kind==='compress'){
      await doCompress(d.items, val)
    }else if(d.kind==='decompress'){
      const f=d.items[0]
      if(real.value){
        flash($t('正在后台解压 ')+f.name+'…')
        const out=await remoteFileOp(rawOf(props.asset),'decompress',joinPath(filePath.value,f.name),val)
        flash($t('解压完成：')+out); loadFiles(filePath.value,false)
      }else{
        const base=f.name.replace(/\.(tar\.gz|tgz|tar\.bz2|tar\.xz|tar|zip)$/i,'').replace(/\.(gz|bz2|xz)$/i,'')
        if(!files.value.some(x=>x.name===base)) files.value.push({name:base,dir:false,perm:'644',size:'1KB',bytes:1024})
        mockSync(); flash($t('已解压到 ')+val+$t('（模拟）'))
      }
    }else if(d.kind==='chmod'){
      const mode=parseInt(permOctal.value,8)
      if(!permQuick.value){
        const cmd='chmod '+(permRecursive.value?'-R ':'')+permOctal.value+' '+d.items.map(f=>quote(joinPath(filePath.value,f.name))).join(' ')
        await copyText(cmd); flash($t('未快速执行，命令已复制：')+cmd); return
      }
      for(const f of d.items){
        const remote=joinPath(filePath.value,f.name)
        if(real.value){
          if(permSudo.value){
            const r=await sshExec(rawOf(props.asset),`sudo -n chmod ${permRecursive.value?'-R ':''}${permOctal.value} ${quote(remote)}`)
            if(r?.exit_code!==0) throw new Error((r?.stderr||$t('sudo 提权执行失败（可能需要密码）')).trim())
          }else await remoteFileOp(rawOf(props.asset),'chmod',remote,null,mode,permRecursive.value,!!f.dir)
        }else{ const row=files.value.find(x=>x.name===f.name); if(row) row.perm=permOctal.value }
      }
      if(!real.value) mockSync()
      flash($t('权限已改为 ')+permOctal.value+(permRecursive.value?$t('（递归）'):'')+(real.value?'':$t('（模拟）')))
      if(real.value) loadFiles(filePath.value,false)
    }
  }catch(e){ flash($t('操作失败：')+e) }
}
async function doCompress(items, saveName){
  const format=formatFromSaveName(saveName)
  if(!real.value){
    if(!files.value.some(f=>f.name===saveName)) files.value.push({name:saveName,dir:false,perm:'644',size:'2KB',bytes:2048})
    mockSync(); flash($t('已压缩为 ')+saveName+$t('（模拟）')); return
  }
  flash($t('正在后台压缩…'))
  if(items.length===1){
    const f=items[0]
    const out=await remoteFileOp(rawOf(props.asset),'compress',joinPath(filePath.value,f.name),null,null,false,!!f.dir,format)
    // 后端归档名为 原名.<ext>，保存名称不同则改名到保存名称
    const want=joinPath(filePath.value,saveName)
    if(out && out!==want) await remoteFileOp(rawOf(props.asset),'move',out,want,null,false,false)
    flash($t('压缩完成：')+saveName)
  }else{
    // 多选单归档：后端 remote_file_op 只收单源，走远程 shell 打包
    const names=items.map(f=>quote(f.name)).join(' ')
    const dest=quote(joinPath(filePath.value,saveName))
    const tarFlag={'tar.gz':'-czf','tar.bz2':'-cjf','tar.xz':'-cJf',tar:'-cf'}[format]
    let cmd
    if(tarFlag) cmd=`tar ${tarFlag} ${dest} -C ${quote(filePath.value)} ${names}`
    else if(format==='zip') cmd=`cd ${quote(filePath.value)} && zip -r -q ${quote(saveName)} ${names}`
    else throw new Error(format+$t(' 只能压缩单个文件，多选请用 tar.gz/zip 等打包格式'))
    const r=await sshExec(rawOf(props.asset),cmd)
    if(r?.exit_code!==0) throw new Error((r?.stderr||$t('压缩失败')).trim())
    flash($t('压缩完成：')+saveName)
  }
  loadFiles(filePath.value,false)
}

// ---- 传输（进传输面板，带 transferId 可真取消）----
async function runTransfer(name_, direction, realRun, mockTotal, meta={}){ // meta: protocol/localPath/remotePath，重启恢复执行器靠它
  transferPanelOpen.open=true
  const ts=loadTransferSettings()
  const task=await startTransfer({name:name_,assetName:props.asset?.name||name.value,direction,asset:props.asset,...meta,
    concurrency:ts.concurrency,maxAutoRetries:ts.maxAutoRetries,
    run:(tid,t)=> real.value ? realRun(tid) : mockTransferRun(mockTotal)(tid,t)})
  return task
}
async function downloadItems(items){
  if(!items.length) return
  const picked=await pickDownloadDir()
  if(picked.cancelled) return
  if(picked.preview){ // 浏览器预览无法选本地目录落盘
    for(const f of items) await runTransfer(f.name,'download',null,f.bytes||8*1024*1024)
    flash($t('浏览器预览无法选择本地保存目录，已模拟下载（桌面版可选目录真下载）'))
    return
  }
  for(const f of items){
    const remote=joinPath(filePath.value,f.name), local=joinLocal(picked.path,f.name)
    const task=await runTransfer(f.name,'download',
      tid=> f.dir ? sftpDownloadDir(rawOf(props.asset),remote,local,tid) : sftpDownload(rawOf(props.asset),remote,local,tid),
      f.bytes,{protocol:'sftp'+(f.dir?'-dir':''),localPath:local,remotePath:remote})
    flash(task.status==='done' ? $t('已下载 {0} 到 {1}', [f.name, picked.path]) : task.status==='cancelled' ? $t('已取消下载 {0}', [f.name]) : $t('下载失败 {0}：{1}', [f.name, task.error]))
  }
}
async function uploadFile(){
  const picked=await pickLocalFile()
  if(picked.cancelled) return
  if(picked.preview){
    await runTransfer(picked.name,'upload',null)
    if(picked.name && !files.value.some(f=>f.name===picked.name)){ files.value.push({name:picked.name,dir:false,perm:'644',size:'—',bytes:0}); mockSync() }
    flash($t('浏览器预览拿不到本地真实路径，已模拟上传 ')+picked.name+$t('（桌面版走文件选择器真上传）'))
    return
  }
  const nm=baseName(picked.path)
  const task=await runTransfer(nm,'upload',tid=>sftpUpload(rawOf(props.asset),picked.path,joinPath(filePath.value,nm),tid),0,{protocol:'sftp',localPath:picked.path,remotePath:joinPath(filePath.value,nm)})
  flash(task.status==='done'?$t('上传完成：')+nm:task.status==='cancelled'?$t('已取消上传 ')+nm:$t('上传失败：')+task.error)
  if(real.value) loadFiles(filePath.value,false)
}
async function uploadDir(){
  const picked=await pickLocalDir($t('选择要上传的文件夹'))
  if(picked.cancelled) return
  if(picked.preview){
    await runTransfer(picked.name,'upload',null)
    if(picked.name && !files.value.some(f=>f.name===picked.name)){ files.value.push({name:picked.name,dir:true,perm:'755'}); mockSync() }
    flash($t('浏览器预览拿不到本地真实路径，已模拟上传文件夹 ')+picked.name+$t('（桌面版走目录选择器真上传）'))
    return
  }
  const nm=baseName(picked.path)
  const task=await runTransfer(nm,'upload',tid=>sftpUploadDir(rawOf(props.asset),picked.path,joinPath(filePath.value,nm),tid),0,{protocol:'sftp-dir',localPath:picked.path,remotePath:joinPath(filePath.value,nm)})
  flash(task.status==='done'?$t('上传文件夹完成：{0}{1}', [nm, task.result?$t('（{0} 个文件）', [task.result.files]):'']):task.status==='cancelled'?$t('已取消上传 ')+nm:$t('上传失败：')+task.error)
  if(real.value) loadFiles(filePath.value,false)
}
async function scpDownloadItem(f){
  if(!f||f.dir) return
  const picked=await pickDownloadDir($t('选择 SCP 下载保存目录'))
  if(picked.cancelled) return
  if(picked.preview){
    await runTransfer(f.name,'download',null,f.bytes||8*1024*1024)
    flash($t('浏览器预览无法选择本地保存目录，已模拟 SCP 下载（桌面版真执行）'))
    return
  }
  const task=await runTransfer(f.name,'download',
    tid=>scpDownload(rawOf(props.asset),joinPath(filePath.value,f.name),joinLocal(picked.path,f.name),false,tid),f.bytes,{protocol:'scp',localPath:joinLocal(picked.path,f.name),remotePath:joinPath(filePath.value,f.name)})
  flash(task.status==='done'?$t('SCP 下载完成：{0} 到 {1}', [f.name, picked.path]):task.status==='cancelled'?$t('已取消 SCP 下载'):$t('SCP 下载失败：')+task.error)
}
async function scpUploadFile(){
  const picked=await pickLocalFile($t('选择要 SCP 上传的文件'))
  if(picked.cancelled) return
  if(picked.preview){
    await runTransfer(picked.name,'upload',null)
    flash($t('浏览器预览拿不到本地真实路径，已模拟 SCP 上传 ')+picked.name+$t('（桌面版真执行）'))
    return
  }
  const nm=baseName(picked.path)
  const task=await runTransfer(nm,'upload',tid=>scpUpload(rawOf(props.asset),picked.path,joinPath(filePath.value,nm),tid),0,{protocol:'scp',localPath:picked.path,remotePath:joinPath(filePath.value,nm)})
  flash(task.status==='done'?$t('SCP 上传完成：')+nm:task.status==='cancelled'?$t('已取消 SCP 上传'):$t('SCP 上传失败：')+task.error)
  if(real.value) loadFiles(filePath.value,false)
}

async function fileCtxAction(action){
  const items=ctxSel.value.slice(); ctxMenu.value=null; submenu.value=null
  if (action.startsWith('scene:')) {
    const single = items[0]
    const found = single && crossModuleMenuItems('file',
      { asset: props.asset, path: joinPath(filePath.value, single.name) })
      .find(a => a.key === action.slice(6))
    if (found && !found.disabled && found.intent)
      dispatchSceneIntent(found.intent)
    return
  }
  if (readOnlyFiles.value && ['edit','upload','uploadDir','scpUpload',
      'compress','decompress','rename','delete','mkdir','newfile','chmod']
      .includes(action)) {
    flash($t('只读浏览中，写操作已禁用（退出只读后可操作）')); return
  }
  const single=items.length===1?items[0]:null
  try{
    switch(action){
      case 'open': if(single) openFile(single); break
      case 'edit': if(single) editFile(single); break
      case 'refresh': loadFiles(filePath.value,false); break
      case 'fav': toggleFav(); break
      case 'download': await downloadItems(items); break
      case 'upload': await uploadFile(); break
      case 'uploadDir': await uploadDir(); break
      case 'scpDownload': await scpDownloadItem(single); break
      case 'scpUpload': await scpUploadFile(); break
      case 'compress': {
        const base=items.length===1?items[0].name:(baseName(filePath.value)||'archive')
        openDlg('compress',items,base+'.tar.gz'); break }
      case 'decompress': if(single) openDlg('decompress',items,filePath.value); break
      case 'rename': if(single) openDlg('rename',items,single.name); break
      case 'delete': if(items.length) openDlg('delete',items); break
      case 'copyPath': {
        const text=items.map(f=>joinPath(filePath.value,f.name)).join('\n')
        flash(await copyText(text) ? $t('已复制路径：')+text.split('\n')[0]+(items.length>1?$t(' 等 {0} 项', [items.length]):'') : $t('复制失败，路径：')+text)
        break }
      case 'mkdir': openDlg('mkdir',[]); break
      case 'newfile': openDlg('newfile',[]); break
      case 'chmod': if(items.length) openDlg('chmod',items); break
    }
  }catch(e){ flash($t('操作失败：')+e) }
}
function onFileKeys(e){
  if(/INPUT|TEXTAREA/.test(e.target.tagName)) return
  const items=selItems.value, single=items.length===1?items[0]:null
  const ctrl=e.ctrlKey||e.metaKey
  if(ctrl&&e.altKey&&e.key.toLowerCase()==='e'&&single&&!single.dir){ e.preventDefault(); editFile(single) }
  else if(ctrl&&e.altKey&&e.key.toLowerCase()==='c'&&items.length){ e.preventDefault(); fileCtxAction('copyPath') }
  else if(ctrl&&e.altKey&&e.key.toLowerCase()==='n'){ e.preventDefault(); openDlg('newfile',[]) }
  else if(ctrl&&e.altKey&&e.key.toLowerCase()==='m'&&items.length){ e.preventDefault(); openDlg('chmod',items) }
  else if(ctrl&&e.key.toLowerCase()==='c'&&items.length){ e.preventDefault(); setClipboard('copy',items) }
  else if(ctrl&&e.key.toLowerCase()==='x'&&items.length){ e.preventDefault(); setClipboard('cut',items) }
  else if(ctrl&&e.key.toLowerCase()==='v'){ e.preventDefault(); pasteClipboard() }
  else if(e.key==='Enter'&&single){ e.preventDefault(); openFile(single) }
  else if(e.key==='F5'){ e.preventDefault(); loadFiles(filePath.value,false) }
  else if(e.key==='F2'&&single){ e.preventDefault(); openDlg('rename',items,single.name) }
  else if(e.key==='Backspace'&&items.length){ e.preventDefault(); openDlg('delete',items) }
}

// ---- 终端联动 ----
async function runCmd(cmd){
  const targets=[]
  if(broadcastOn.value) targets.push(termRef.value)
  if(splitDir.value && broadcastOn2.value) targets.push(term2Ref.value)
  if(!targets.length) targets.push(activePane.value===2?term2Ref.value:termRef.value)
  let sent=false
  for(const t of targets) if(t?.execCmd(cmd)) sent=true
  if(sent) return
  if(!real.value) return
  flash($t('终端未连接，改用 ssh_exec 执行：')+cmd)
  try{
    const r = await sshExec(rawOf(props.asset), cmd)
    onCommand(cmd)
    const out = (r?.stdout || r?.stderr || '').trim().split('\n').filter(Boolean)
    flash(out.length ? out.slice(0,2).join(' · ').slice(0,140) : $t('已执行（退出码 {0}，无输出）', [r?.exit_code ?? '—']))
  }catch(e){ flash($t('执行失败：')+e) }
}
function onCommand(cmd){
  history.value.unshift({cmd,time:new Date().toTimeString().slice(0,5)})
  if(pathSync.value && cmd.startsWith('cd ')){
    const p=cmd.slice(3).trim().replace(/^'|'$/g,'')
    loadFiles(p.startsWith('/')?p:joinPath(filePath.value,p))
  }
}
function onSplit(dir){
  splitDir.value = splitDir.value===dir ? '' : dir
  if(splitDir.value) setTimeout(()=>term2Ref.value?.focus(), 350)
  emitState()
}
function onNewTerminal(){
  if(!splitDir.value){ splitDir.value='vertical'; setTimeout(()=>term2Ref.value?.focus(), 350); emitState() }
  else term2Ref.value?.focus()
}
async function copy(t){ await copyText(t); flash($t('已复制：')+t) }
let noticeTimer=null
function flash(m){ notice.value=m; clearTimeout(noticeTimer); noticeTimer=setTimeout(()=>notice.value='',3600) }
function emitState(){
  if(!props.asset?.id) return
  dispatchEvent(new CustomEvent('lmdesk:db-state',{detail:{
    assetId:props.asset.id, dbs:[], db:'', cats:[], cat:'',
    breadcrumb:[{icon:'mdi-console',label:name.value+(splitDir.value?' (2)':'')}],
    tabLabel:null, tabHidden:false, ssh:true,
  }}))
}
const quotePath=(x)=>`'${String(x).replace(/'/g,`'\\''`)}'`
function prefillTerminal(cmd){
  const t=activePane.value===2?term2Ref.value:termRef.value
  return !!t?.prefillCmd?.(cmd)
}
function onSshAction(e){
  if(String(e.detail?.assetId)!==String(props.asset?.id)) return
  const a=e.detail.action
  if(a==='broadcast') pop.value = pop.value==='broadcast'?'':'broadcast'
  else if(a==='history') pop.value = pop.value==='history'?'':'history'
  else if(a==='server'){ if(!serverMetricsOn.value) flash($t('服务器指标已在设置中关闭（通用/基本/服务器指标）')); else showServer.value=!showServer.value }
  else if(a==='quick') dispatchEvent(new CustomEvent('lmdesk:open-quick-panel'))
  else if(a==='cd' && e.detail.path){
    // SFTP->SSH cd 断链修复：同连接终端预填 cd（只填不执行，
    // 用户回车确认）；终端未就绪则复制命令并如实提示。
    const cmd='cd '+quotePath(e.detail.path)
    if(prefillTerminal(cmd)) flash($t('已在终端预填 ')+cmd+$t('，回车执行'))
    else copyText(cmd).then(ok=>flash(ok
      ? $t('终端未就绪，命令已复制：')+cmd
      : $t('终端未就绪，命令：')+cmd))
  }
}
// 场景意图消费：open-terminal 预填命令 / open-files 定位路径。
// 回执 ack 防多视图重复消费；未挂载时挂载后取 pending。
function applyIntent(intent){
  const cmd=intent.payload?.command
  if(intent.kind==='open-terminal' && cmd){
    if(intent.mode==='confirm-execute') runCmd(cmd)
    else if(!prefillTerminal(cmd)) copyText(cmd).then(()=>flash($t('终端未就绪，命令已复制：')+cmd))
    return true
  }
  if(intent.kind==='open-files' && (intent.target?.path || intent.payload?.path)){
    showFiles.value=true
    readOnlyFiles.value = !!intent.payload?.readOnly
    const hl = intent.payload?.highlightPath
    loadFiles(intent.target?.path || intent.payload.path, false)
      .then(() => { if (hl) selFiles.value = new Set([hl.split('/').pop()]) })
    return true
  }
  if(intent.kind==='open-conn' && intent.payload?.openServerAdmin){
    showServer.value=true; drawerTab.value='admin'
    return true
  }
  return false
}
function onIntent(e){
  const intent=e.detail?.intent
  if(!intent || String(intent.target?.assetId)!==String(props.asset?.id)) return
  if(applyIntent(intent)) e.detail.ack?.()
}
function setFileLayout(v){ fileLayout.value=v
  setAppSetting('appearance-terminal/文件列表显示/文件列表布局', v==='bottom'?'bottom':'right') }
function syncColsSetting(){
  const parts=['name']; if(cols.value.size)parts.push('size'); if(cols.value.mtime)parts.push('modified'); if(cols.value.perm)parts.push('permissions')
  setAppSetting('appearance-terminal/文件列表显示/远程文件显示列', parts.join(','))
}
let offSettings=null
function applyFileSettings(){
  fileLayout.value=String(getAppSetting('appearance-terminal/文件列表显示/文件列表布局')||'').startsWith('bottom')?'bottom':'right'
  showHidden.value=settingBool('appearance-terminal/文件列表显示/显示隐藏文件')
  cols.value=colsFromSetting()
  serverMetricsOn.value=settingBool('general/基本/服务器指标')
  if(!serverMetricsOn.value) showServer.value=false
}
function onDocClick(){ pop.value=''; showPathHist.value=false; showFileMenu.value=false; ctxMenu.value=null; submenu.value=null }
onMounted(()=>{ applyFileSettings(); offSettings=onSettingsChange(applyFileSettings); favPaths.value=loadFavPaths(assetKey.value); refreshFavs(); loadFiles(homePath.value,false); emitState()
  addEventListener('lmdesk:ssh-action',onSshAction); addEventListener('lmdesk:intent',onIntent); addEventListener('click',onDocClick)
  const pending=takePendingIntent({assetId:props.asset?.id,kinds:['open-terminal','open-files','open-conn']})
  if(pending && markIntentConsumed(pending.id)) nextTick(()=>applyIntent(pending)) })
onUnmounted(()=>{ offSettings?.(); removeEventListener('lmdesk:ssh-action',onSshAction); removeEventListener('lmdesk:intent',onIntent); removeEventListener('click',onDocClick) })
watch(()=>props.asset?.id,()=>{ favPaths.value=loadFavPaths(assetKey.value); refreshFavs(); loadFiles(homePath.value,false); emitState() })
</script>
<style scoped>
.shell-view{display:flex;flex-direction:column;height:100%;min-height:0;position:relative;background:var(--surface)}
.shell-main{flex:1;min-height:0;display:flex}
.shell-view.file-bottom .shell-main{flex-direction:column}
.shell-view.file-bottom .file-panel{width:auto;height:280px;border-left:none;border-top:1px solid var(--border-soft)}
.shell-center{flex:1;min-width:0;display:flex;flex-direction:column}
.term-wrap{flex:1;min-height:0;display:flex;gap:6px;padding:0}
.term-wrap.horizontal{flex-direction:column}
.term-pane{flex:1;min-width:0;min-height:0;position:relative;border:1px solid transparent;border-radius:6px;overflow:hidden}
.term-wrap.vertical .term-pane,.term-wrap.horizontal .term-pane{border-color:var(--border-soft)}
.term-wrap .term-pane.active{border-color:var(--primary)}
.pane-chip{position:absolute;right:8px;top:6px;z-index:6;display:flex;align-items:center;gap:5px;height:24px;padding:0 10px;
  background:var(--surface-2);border-radius:4px;font-size:12px;color:var(--text-2)}
.chip-x{color:var(--danger);cursor:pointer}
.pane-upload{position:absolute;right:10px;bottom:10px;z-index:6;width:30px;height:30px;border:1px solid var(--border-soft);
  border-radius:6px;background:var(--surface);display:flex;align-items:center;justify-content:center;color:var(--text-2)}
.pane-upload:hover{background:var(--hover)}
.file-panel{width:251px;flex:none;border-left:1px solid var(--border-soft);background:var(--surface);
  display:flex;flex-direction:column;position:relative;overflow:hidden}
.panel-collapse{position:absolute;left:-1px;top:50%;z-index:5;width:14px;height:36px;border:1px solid var(--border-soft);
  border-left:none;border-radius:0 4px 4px 0;background:var(--surface-2);display:flex;align-items:center;justify-content:center;color:var(--muted)}
.panel-expand{flex:none;width:16px;border-left:1px solid var(--border-soft);background:var(--surface-2);
  display:flex;align-items:center;justify-content:center;color:var(--muted)}
.file-tools{display:flex;align-items:center;gap:1px;height:40px;padding:0 6px;flex:none}
.path-input{flex:1;min-width:0;height:26px;font-size:12px;background:var(--input-light-bg)}
.file-search{margin:0 8px 6px;height:26px;font-size:12px}
.file-summary{padding:6px 12px;font-size:12px;color:var(--text);flex:none}
.file-err{padding:4px 12px;font-size:11px;color:var(--danger)}
.file-scroll{flex:1;min-height:0;overflow:hidden;display:flex;flex-direction:column}
.file-scroll>:first-child{flex:1;min-height:0}
.empty{padding:24px;text-align:center;color:var(--muted)}
.pop{position:absolute;right:8px;top:42px;z-index:20;width:210px;background:var(--menu-bg);border:.5px solid var(--border-soft);
  border-radius:6px;box-shadow:var(--shadow-menu);padding:6px;font-size:12px}
.pop-title{font-size:11px;color:var(--muted);padding:6px 8px 4px}
.pop-item{display:block;width:100%;text-align:left;height:28px;padding:0 8px;border-radius:4px;font-size:12px;color:var(--text)}
.pop-item:hover{background:var(--hover)}
.pop-check{display:flex;align-items:center;gap:8px;height:32px;padding:0 8px;cursor:pointer;border-radius:4px}
.pop-check:hover{background:var(--hover)}
.pop-head{display:flex;align-items:center}
.pop-foot{display:flex;justify-content:flex-end;padding-top:4px}
.server-drawer{position:absolute;right:0;top:0;bottom:0;width:380px;z-index:30;background:var(--surface);
  border-left:1px solid var(--border-soft);box-shadow:var(--shadow);padding:10px;overflow:auto}
.drawer-head{display:flex;align-items:center;height:34px;font-size:15px}
.drawer-tabs{display:flex;gap:4px;margin:10px 0}.drawer-tabs button{flex:1;padding:5px;border:1px solid var(--border-soft);border-radius:6px;background:var(--surface);color:var(--muted);cursor:pointer}.drawer-tabs button.on{background:var(--primary);color:#fff;border-color:var(--primary)}
.sp{flex:1}
.top-pop{position:fixed;right:120px;top:44px;z-index:60;width:300px;background:var(--menu-bg);
  border:.5px solid var(--border-soft);border-radius:8px;box-shadow:var(--shadow-menu);padding:10px;font-size:12px}
.top-pop.wide{width:380px;max-height:70vh;overflow:auto}
.small{font-size:11px;padding:0 8px 6px}
.side-search{margin-bottom:8px;height:28px}
.hist-item{display:flex;align-items:center;gap:2px;min-height:30px;padding:2px 4px;border-bottom:1px solid var(--border-soft)}
.h-cmd{flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;font-size:12px}
.h-time{font-size:11px}
.mi-hotkey{margin-left:auto;font-size:11px;opacity:.65;padding-left:24px}
.shell-notice{position:absolute;left:50%;bottom:44px;transform:translateX(-50%);background:var(--text);color:var(--bg);padding:7px 14px;border-radius:4px;font-size:12px;box-shadow:var(--shadow);z-index:50}

/* 文件右键菜单：参考实现宽 210、项高 27（.lm-menu .mi），标题行 + 32×20 tonal 图标 */
.file-ctx{width:210px;min-width:210px}
.ctx-head{display:flex;align-items:center;gap:4px;height:27px;padding:0 6px 0 10px}
.ctx-title{font-size:12px;color:var(--text)}
.ctx-ic{width:32px;height:20px;flex:none;border:none;border-radius:4px;background:var(--surface-2);
  display:flex;align-items:center;justify-content:center;color:var(--text-2);cursor:pointer}
.ctx-ic:hover:not(:disabled){background:var(--hover);color:var(--text)}
.ctx-ic:disabled{opacity:.35;cursor:not-allowed}
.mi-wrap{position:relative}
.file-ctx .mi.disabled{color:var(--muted)}
.file-ctx .mi.disabled:hover{background:transparent;color:var(--muted)}
.file-ctx .mi.subon{background:var(--selected-list);color:var(--selected-font)}
.mi-arrow{margin-left:auto}
.ctx-sub{position:absolute;right:calc(100% - 2px);top:-5px;width:220px;min-width:220px;z-index:3001}
.pop-row{display:flex;align-items:center}
.fav-item{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;display:flex;align-items:center;gap:5px}
.mini-x{width:20px;height:20px;flex:none}
.empty-sm{padding:2px 8px 6px;font-size:11px}
.file-panel{outline:none}
/* 单输入框弹窗（参考实现：取消橙、确定蓝） */
.dlg-input-wrap{position:relative;background:var(--surface-2);border-radius:6px;padding:14px}
.dlg-input{width:100%;height:34px;font-size:13px;padding-right:28px}
.dlg-clear{position:absolute;right:22px;top:50%;transform:translateY(-50%);border:none;background:transparent;color:var(--muted);cursor:pointer;display:flex}
.dlg-hint{margin-top:8px;font-size:11px;color:var(--danger)}
.dlg-text{font-size:13px;line-height:1.6;margin:4px 0}
.dlg-btn{border:none;background:transparent;font-size:13px;padding:6px 14px;cursor:pointer;border-radius:4px}
.dlg-btn.cancel{color:#E8912D}
.dlg-btn.ok{color:var(--primary)}
.dlg-btn:disabled{opacity:.4;cursor:not-allowed}
.dlg-btn:hover:not(:disabled){background:var(--hover)}
/* 权限弹窗：用户/组/任何人 × 读绿/写橙/执行 */
.perm-sec{margin-bottom:10px}
.perm-who{font-size:12px;padding:6px 2px;border-bottom:1px solid var(--border-soft)}
.perm-row{display:flex;justify-content:space-around;padding:12px 0 4px}
.perm-chk{display:inline-flex;align-items:center;gap:6px;font-size:12px;cursor:pointer}
.perm-chk input{width:16px;height:16px}
.perm-chk.read input{accent-color:#12A594}.perm-chk.read input:checked{background-color:#12A594;border-color:#12A594}
.perm-chk.write input{accent-color:#E8912D}.perm-chk.write input:checked{background-color:#E8912D;border-color:#E8912D}
.perm-chk.dis{opacity:.45;cursor:not-allowed}
.perm-text{padding:10px 2px 8px;font-size:12px}
.perm-opts{display:flex;gap:18px;flex-wrap:wrap;padding:2px}
</style>
