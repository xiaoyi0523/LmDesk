<template>
  <div ref="rootEl" class="file-browser" :data-fb-side="local?'local':'remote'" :data-fb-path="path"
       :class="{ 'dnd-over': dndOver, 'dnd-source': fileDnd.active && fileDnd.side===(local?'local':'remote') }">
    <div class="fb-toolbar">
      <span v-if="title" class="fb-title"><span class="fb-tile"><v-icon size="15">{{ local?'mdi-laptop':'mdi-server-network' }}</v-icon></span>{{ title }}</span>
      <button class="lm-icon-btn" :title="$t('后退')" @click="goBack"><v-icon size="16">mdi-arrow-left</v-icon></button>
      <button class="lm-icon-btn" :title="$t('上级目录')" @click="goUp"><v-icon size="16">mdi-arrow-up</v-icon></button>
      <button class="lm-icon-btn" :title="$t('刷新')" :class="{spin:refreshing}" @click="refresh"><v-icon size="16">mdi-refresh</v-icon></button>
      <div class="path-box">
        <v-icon size="15">mdi-folder-outline</v-icon>
        <input v-model="path" class="path-input mono" @keyup.enter="navigate(path)">
        <button v-if="path" class="lm-icon-btn mini" :title="$t('清空')" @click="path=''"><v-icon size="13">mdi-close</v-icon></button>
      </div>
      <div class="search-box">
        <v-icon size="15">mdi-magnify</v-icon>
        <input v-model="keyword" class="path-input" :placeholder="$t('搜索当前目录')">
      </div>
      <button class="lm-icon-btn" :class="{on:showHidden}" :title="$t('显示隐藏文件')" @click="showHidden=!showHidden;setAppSetting('appearance-terminal/文件列表显示/显示隐藏文件',showHidden)"><v-icon size="16">{{ showHidden?'mdi-eye-outline':'mdi-eye-off-outline' }}</v-icon></button>
      <button class="lm-icon-btn" :title="grid?$t('列表视图'):$t('网格视图')" @click="grid=!grid"><v-icon size="16">{{ grid?'mdi-format-list-bulleted':'mdi-view-grid-outline' }}</v-icon></button>
      <button class="lm-icon-btn" :title="$t('新建文件夹')" @click="openDlg('mkdir')"><v-icon size="16">mdi-folder-plus-outline</v-icon></button>
      <button class="lm-icon-btn" :title="$t('新建文件')" @click="openDlg('newfile')"><v-icon size="16">mdi-file-plus-outline</v-icon></button>
    </div>
    <div class="fb-quick">
      <button v-for="q in quickDirs" :key="q.path" class="quick" :class="{on:path===q.path}" @click="navigate(q.path)"><v-icon size="14">{{ q.icon }}</v-icon>{{ $t(q.label || '') }}</button>
    </div>
    <div class="fb-body" :class="{ 'dnd-target': dndOver }"
         @contextmenu.prevent="openMenu($event,null)"
         @dragover.prevent="onOsDragOver"
         @dragleave="onOsDragLeave"
         @drop.prevent="onOsDrop">
      <DataState v-if="!visible.length" :state="fileState"
        :title="fileState==='no-result' ? $t('没有匹配的文件') : $t('此目录为空')"
        :detail="notice" @retry="refresh" />
      <CanvasGrid v-else-if="!grid" :columns="gridCols" :rows="visible" selectable row-drag
        :row-height="34" :header-height="32" :cell-pad="8" stripe-mode="none" :sortable="true"
        :copy-shortcut="false" :sort-key="sortKey" :sort-dir="sortAsc ? 1 : -1" :selected-indexes="selIdx"
        :empty-text="$t('此目录为空')"
        @sort="({key}) => sortBy(key)" @selection="onGridSelection"
        @row-click="onGridRowClick" @row-dblclick="f => open(f)"
        @row-contextmenu="(f, i, e) => openMenu(e, f)"
        @row-drag-start="onRowDragStart" />
      <div v-else class="fb-grid">
        <div v-for="f in visible" :key="f.name" class="grid-item"
             :class="{sel:selected.has(f.name), 'dnd-folder': dndOver && fileDnd.overDir?.name===f.name}"
             draggable="true"
             @dragstart="onGridItemDragStart($event,f)"
             @click="select(f,$event)" @dblclick="open(f)" @contextmenu.prevent.stop="openMenu($event,f)">
          <v-icon size="36" :color="iconColor(f)">{{ fileIcon(f) }}</v-icon><span class="grid-name" :title="f.name">{{ f.name }}</span><small class="muted">{{ f.dir?'':f.size }}</small>
        </div>
      </div>
      <div v-if="dndOver" class="fb-dnd-hint">{{ dndHint }}</div>
    </div>
    <Teleport to="body">
      <div v-if="fileDnd.active && fileDnd.side===(local?'local':'remote')" class="fb-dnd-ghost"
           :style="{ left: fileDnd.x + 12 + 'px', top: fileDnd.y + 12 + 'px' }">
        <v-icon size="16">{{ local?'mdi-laptop':'mdi-server-network' }}</v-icon>{{ $t(fileDnd.label || '') }}
      </div>
    </Teleport>
    <div class="fb-foot">
      <span class="foot-chip" :title="$t('共 {0} 项', [visible.length])">{{ visible.length }}</span>
      <span v-if="selected.size" class="foot-chip sel">{{ selected.size }}</span>
      <span v-if="notice" class="notice">· {{ notice }}</span>
      <span class="sp"></span><span class="muted mono">{{ path }}</span>
    </div>
    <div v-if="menu" class="lm-menu fb-ctx" :style="{left:menu.x+'px',top:menu.y+'px'}" @click.stop>
      <template v-if="menu.row">
        <div class="mi" @click="open(menu.row);menu=null"><v-icon size="15">mdi-folder-open-outline</v-icon>{{ $t('打开') }}<span class="mi-hotkey">Enter</span></div>
        <div v-if="!menu.row.dir" class="mi" @click="act('edit',menu.row)"><v-icon size="15">mdi-pencil-outline</v-icon>{{ $t('编辑（在线编辑）') }}</div>
        <div v-if="!local" class="mi" @click="act('fav',menu.row)"><v-icon size="15">{{ favLabel===$t('取消收藏路径')?'mdi-star':'mdi-star-outline' }}</v-icon>{{ favLabel }}</div>
        <div class="mi" @click="act(local?'upload':'download',menu.row)"><v-icon size="15">{{ local?'mdi-upload':'mdi-download' }}</v-icon>{{ local?$t('上传到远程'):(menu.row.dir?$t('下载文件夹到...'):$t('下载到...')) }}</div>
        <template v-if="!local">
          <div class="mi" @click="act('uploadFile',menu.row)"><v-icon size="15">mdi-upload-outline</v-icon>{{ $t('上传文件...') }}</div>
          <div class="mi" @click="act('uploadDir',menu.row)"><v-icon size="15">mdi-folder-upload-outline</v-icon>{{ $t('上传文件夹...') }}</div>
          <div class="mi" :class="{disabled:menu.row.dir}" @click="menu.row.dir?null:act('scpDownload',menu.row)"><v-icon size="15">mdi-download-outline</v-icon>{{ $t('SCP下载') }}</div>
          <div class="mi" @click="act('scpUpload',menu.row)"><v-icon size="15">mdi-upload-outline</v-icon>{{ $t('SCP文件上传') }}</div>
        </template>
        <div class="sep"></div>
        <div class="mi" @click="act('copy',menu.row)"><v-icon size="15">mdi-content-copy</v-icon>{{ $t('复制') }}<span class="mi-hotkey">Ctrl+C</span></div>
        <div class="mi" @click="act('cut',menu.row)"><v-icon size="15">mdi-content-cut</v-icon>{{ $t('剪切') }}<span class="mi-hotkey">Ctrl+X</span></div>
        <div class="mi" :class="{disabled:!canPaste}" @click="canPaste?act('paste',menu.row):null"><v-icon size="15">mdi-content-paste</v-icon>{{ $t('粘贴') }}<span class="mi-hotkey">Ctrl+V</span></div>
        <div class="mi" @click="act('copyPath',menu.row)"><v-icon size="15">mdi-content-copy</v-icon>{{ $t('复制路径') }}<span class="mi-hotkey">Ctrl+Alt+C</span></div>
        <div class="mi" @click="act('copyName',menu.row)"><v-icon size="15">mdi-form-textbox</v-icon>{{ $t('复制名称') }}</div>
        <div class="sep"></div>
        <div v-if="menu.row.dir" class="mi" @click="act('calcSize',menu.row)"><v-icon size="15">mdi-folder-information-outline</v-icon>{{ $t('计算文件夹大小') }}</div>
        <div class="mi" @click="aiFile(menu.row)"><v-icon size="15">mdi-creation-outline</v-icon>{{ $t('解读') }}</div>
        <div class="mi" @click="act('properties',menu.row)"><v-icon size="15">mdi-information-outline</v-icon>{{ $t('属性') }}</div>
        <div class="mi" @click="act('terminalCd',menu.row)"><v-icon size="15">mdi-console-line</v-icon>{{ $t('终端切到当前目录') }}</div>
        <div v-if="local" class="mi" @click="act('reveal',menu.row)"><v-icon size="15">mdi-folder-search-outline</v-icon>{{ $t('在文件管理器中显示') }}</div>
        <div class="sep"></div>
        <div class="mi" @click="openDlg('compress',menu.row);menu=null"><v-icon size="15">mdi-folder-zip-outline</v-icon>{{ $t('压缩') }}</div>
        <div class="mi" :class="{disabled:!isArchive(menu.row.name)||menu.row.dir}" @click="(!isArchive(menu.row.name)||menu.row.dir)?null:(openDlg('decompress',menu.row),menu=null)"><v-icon size="15">mdi-folder-open-outline</v-icon>{{ $t('解压') }}</div>
        <div class="mi" @click="openDlg('rename',menu.row);menu=null"><v-icon size="15">mdi-rename-outline</v-icon>{{ $t('重命名') }}<span class="mi-hotkey">F2</span></div>
        <div class="mi" @click="openDlg('chmod',menu.row);menu=null"><v-icon size="15">mdi-shield-key-outline</v-icon>{{ $t('权限') }}<span class="mi-hotkey">Ctrl+Alt+M</span></div>
        <div class="sep"></div>
        <div class="sep"></div>
        <div v-for="a in sceneItems(menu.row)" :key="a.key" class="mi"
          :class="{disabled:a.disabled}"
          :title="a.disabled && a.reason ? $t(a.reason || '') : undefined"
          @click="!a.disabled && act('scene:' + a.key, menu.row)">
          <v-icon size="15">{{ a.icon }}</v-icon>{{ $t(a.label || '') }}</div>
        <div class="mi danger" @click="openDlg('delete',menu.row);menu=null"><v-icon size="15">mdi-delete-outline</v-icon>{{ $t('删除') }}<span class="mi-hotkey">Backspace</span></div>
      </template>
      <template v-else>
        <div v-if="!local" class="mi" @click="act('fav',null)"><v-icon size="15">{{ favLabel===$t('取消收藏路径')?'mdi-star':'mdi-star-outline' }}</v-icon>{{ favLabel }}</div>
        <div v-if="!local" class="mi" @click="act('uploadFile',null)"><v-icon size="15">mdi-upload-outline</v-icon>{{ $t('上传文件...') }}</div>
        <div v-if="!local" class="mi" @click="act('uploadDir',null)"><v-icon size="15">mdi-folder-upload-outline</v-icon>{{ $t('上传文件夹...') }}</div>
        <div class="mi" @click="openDlg('mkdir');menu=null"><v-icon size="15">mdi-folder-plus-outline</v-icon>{{ $t('新建文件夹') }}</div>
        <div class="mi" @click="openDlg('newfile');menu=null"><v-icon size="15">mdi-file-plus-outline</v-icon>{{ $t('新建文件') }}<span class="mi-hotkey">Ctrl+Alt+N</span></div>
        <div class="mi" :class="{disabled:!canPaste}" @click="canPaste?act('paste',null):null"><v-icon size="15">mdi-content-paste</v-icon>{{ $t('粘贴') }}<span class="mi-hotkey">Ctrl+V</span></div>
        <div class="mi" @click="act('copyPath',null)"><v-icon size="15">mdi-content-copy</v-icon>{{ $t('复制路径') }}<span class="mi-hotkey">Ctrl+Alt+C</span></div>
        <div class="mi" @click="act('terminalCd',null)"><v-icon size="15">mdi-console-line</v-icon>{{ $t('终端切到当前目录') }}</div>
        <div v-if="local" class="mi" @click="act('reveal',null)"><v-icon size="15">mdi-folder-search-outline</v-icon>{{ $t('在文件管理器中显示') }}</div>
        <div class="sep"></div>
        <div class="mi" @click="refresh();menu=null"><v-icon size="15">mdi-refresh</v-icon>{{ $t('刷新') }}<span class="mi-hotkey">F5</span></div>
      </template>
    </div>
    <LmDialog v-if="dlg" ref="fileDlg" :title="dlgTitle" :width="dlg==='chmod'?460:400" preview @close="dlg=null">
      <template v-if="dlg==='delete'">
        <p>{{ $t('确定要删除') }} <b>{{ dlgRows.map(f=>f.name).join('、') }}</b> {{ $t('吗？') }}{{ dlgRows.some(f=>f.dir)?$t('文件夹将递归删除其全部内容，此操作不可恢复。'):'' }}</p>
        <label class="chk"><input type="checkbox" v-model="sudo">{{ $t('使用 sudo 执行') }}</label>
      </template>
      <template v-else-if="dlg==='chmod'">
        <div v-for="(who,i) in [$t('用户'),$t('组'),$t('任何人')]" :key="who" class="perm-sec">
          <div class="perm-who">{{ who }}</div>
          <div class="perm-row">
            <label class="perm-chk read"><input type="checkbox" v-model="perms[i*3]">{{ $t('读') }}</label>
            <label class="perm-chk write"><input type="checkbox" v-model="perms[i*3+1]">{{ $t('写') }}</label>
            <label class="perm-chk"><input type="checkbox" v-model="perms[i*3+2]">{{ $t('执行') }}</label>
          </div>
        </div>
        <div class="perm-sec"><div class="perm-who">{{ $t('操作') }}</div>
          <div class="perm-text mono">{{ $t('权限:{0}，文本:{1}', [octal, permText]) }}</div>
          <div class="perm-opts">
            <label class="perm-chk"><input type="checkbox" v-model="sudo">{{ $t('sudo 提权') }}</label>
            <label class="perm-chk"><input type="checkbox" v-model="quick">{{ $t('快速执行') }}</label>
            <label class="perm-chk" :class="{dis:!dlgRow?.dir}"><input type="checkbox" v-model="recursive" :disabled="!dlgRow?.dir">{{ $t('递归修改子目录及文件') }}</label>
          </div></div>
      </template>
      <LmField v-else :label="dlg==='rename'?$t('新名称'):dlg==='mkdir'?$t('文件夹名称'):dlg==='compress'?$t('保存名称'):dlg==='decompress'?$t('保存路径'):$t('文件名称')">
        <input v-model="dlgName" class="lm-input" @keyup.enter="confirmDlg">
      </LmField>
      <template #footer>
        <button class="lm-btn" @click="$refs.fileDlg.close()">{{ dlg==='chmod'?$t('关闭'):$t('取消') }}</button>
        <button class="lm-btn" :class="dlg==='delete'?'danger':'primary'" :disabled="dlgOkDisabled" @click="confirmDlg">{{ dlg==='delete'?$t('删除'):$t('确定') }}</button>
      </template>
    </LmDialog>
  </div>
</template>
<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import LmDialog from '../shared/LmDialog.vue'
import CanvasGrid from '../shared/CanvasGrid.vue'
import DataState from '../shared/DataState.vue'
import { classifyDataState } from '../../utils/data-state.js'
import LmField from '../shared/LmField.vue'
import { remoteFiles } from '../../mock/data.js'
import { isArchive, formatFromSaveName } from '../../api/fileops.js'
import { crossModuleMenuItems } from '../../scene-actions2.js'
import { getAppSetting, settingBool, setAppSetting, onSettingsChange } from '../../api/app-settings.js'
import { fileDnd, fbRegistry, beginFileDnd, moveFileDnd, setFileDndOver, endFileDnd, hitFolderInPane } from '../../api/file-dnd.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:Boolean, title:String, local:Boolean,
  initialPath:{type:String,default:''}, files:{type:Array,default:null},
  canPaste:{type:Boolean,default:false}, favLabel:{type:String,default:$t('收藏路径')} })
const emit = defineEmits(['action','selection','change-path','open'])
const dndOver = ref(false)
const rootEl = ref(null)
const side = () => props.local ? 'local' : 'remote'
const dndHint = computed(() => {
  if (!dndOver.value || !fileDnd.active) return ''
  if (fileDnd.overDir?.dir && fileDnd.overDir.name !== '..')
    return $t('放到「') + fileDnd.overDir.name + $t('」')
  if (fileDnd.side === side()) return $t('同栏拖放请放到文件夹上')
  return props.local ? $t('松开以下载到此处') : $t('松开以上传到此处')
})
const enrich = f => ({ type: f.dir?$t('文件夹'):(f.name.split('.').pop()||$t('文件')).toUpperCase()+$t(' 文件'),
  mode: f.dir?'drwxr-xr-x':'-rw-r--r--', userGroup:'deploy:deploy', ...f })
const localFiles = [
  {name:'..',dir:true},{name:'Documents',dir:true,mtime:'2026-12-18 09:20'},{name:'Downloads',dir:true,mtime:'2026-12-20 10:04'},
  {name:'lmdesk-backup.zip',size:'86 MB',mtime:'2026-12-19 22:31'},{name:'deploy.sh',size:'1.8 KB',mtime:'2026-12-17 15:02'},
  {name:'notes.md',size:'6.2 KB',mtime:'2026-12-20 08:45'},{name:'.zshrc',size:'3.4 KB',mtime:'2026-11-30 20:11'}]
const base = () => (props.files || (props.local?localFiles:remoteFiles)).map(enrich)
const rows = ref(base())
const path = ref(props.initialPath || (props.local?'/Users/yangxiaoyi':'/home/deploy'))
const keyword = ref(''), showHidden = ref(settingBool('appearance-terminal/文件列表显示/显示隐藏文件')), grid = ref(false), refreshing = ref(false)
const selected = ref(new Set()), sortKey = ref('name'), sortAsc = ref(true), notice = ref('')
const menu = ref(null), dlg = ref(null), fileDlg = ref(null), dlgRow = ref(null), dlgName = ref(''), sudo = ref(false), recursive = ref(false), quick = ref(true)
const perms = ref([true,true,true,true,false,true,true,false,true])
const history = ref([])
const ALL_COLUMNS = [{key:'name',title:$t('名称')},{key:'mtime',title:$t('修改时间'),width:'128px'},
  {key:'type',title:$t('类型'),width:'86px'},{key:'size',title:$t('大小'),width:'72px'},
  {key:'mode',title:$t('权限'),width:'96px'},{key:'userGroup',title:$t('用户组'),width:'104px'}]
// 显示列按设置顺序：本地默认 名称/修改时间/类型/大小，远程默认 名称/大小（参考实现口径）
const columns = computed(()=>{
  const v=String(getAppSetting(props.local
    ? 'appearance-terminal/文件列表显示/本地文件显示列'
    : 'appearance-terminal/文件列表显示/远程文件显示列')
    || (props.local ? 'name,modified,type,size' : 'name,size'))
  if(v==='all') return ALL_COLUMNS
  const idToKey = { name:'name', modified:'mtime', type:'type', size:'size', permissions:'mode', owner:'userGroup' }
  const cols=v.split(',').map(x=>idToKey[x.trim()]).filter(Boolean)
    .map(key=>ALL_COLUMNS.find(c=>c.key===key)).filter(Boolean)
  if(!cols.some(c=>c.key==='name')) cols.unshift(ALL_COLUMNS[0])
  return cols.length?cols:ALL_COLUMNS
})
function cellText(f,key){
  if(key==='size') return f.dir && !f.size ? '—' : (f.size||'—')
  if(key==='type') return f.type || (f.dir?$t('文件夹'):$t('文件'))
  if(key==='mtime') return f.mtime||'—'
  if(key==='mode') return f.mode || (f.dir?'drwxr-xr-x':'-rw-r--r--')
  if(key==='userGroup') return f.userGroup || 'deploy:deploy'
  return f[key]||'—'
}
const quickDirs = computed(()=>props.local
  ? [{label:$t('主目录'),path:'/Users/yangxiaoyi',icon:'mdi-home-outline'},{label:$t('桌面'),path:'/Users/yangxiaoyi/Desktop',icon:'mdi-monitor'},{label:$t('文档'),path:'/Users/yangxiaoyi/Documents',icon:'mdi-file-document-outline'},{label:$t('下载'),path:'/Users/yangxiaoyi/Downloads',icon:'mdi-download-outline'}]
  : [{label:$t('主目录'),path:'/home/deploy',icon:'mdi-home-outline'},{label:$t('根目录'),path:'/',icon:'mdi-harddisk'},{label:'/etc',path:'/etc',icon:'mdi-cog-outline'},{label:'/var/log',path:'/var/log',icon:'mdi-text-box-outline'},{label:'/opt',path:'/opt',icon:'mdi-package-variant-closed'}])
const visible = computed(()=>{
  let list = rows.value.filter(f=>showHidden.value || !f.name.startsWith('.') || f.name==='..')
  if(keyword.value) list = list.filter(f=>f.name.toLowerCase().includes(keyword.value.toLowerCase()))
  const dirFirst = list.filter(f=>f.name==='..')
  const rest = list.filter(f=>f.name!=='..').sort((a,b)=>{
    if(a.dir!==b.dir) return a.dir?-1:1
    const r = String(a[sortKey.value]||'').localeCompare(String(b[sortKey.value]||''),'zh')
    return sortAsc.value?r:-r })
  return [...dirFirst,...rest]
})
const fileState = computed(() => classifyDataState({
  loading: refreshing.value, count: visible.value.length,
  query: keyword.value }))
const octal = computed(()=>[0,1,2].map(i=>(perms.value[i*3]?4:0)+(perms.value[i*3+1]?2:0)+(perms.value[i*3+2]?1:0)).join(''))
const dlgTitle = computed(()=>({mkdir:$t('请输入文件夹名称'),newfile:$t('请输入文件名称'),rename:$t('请输入新名称'),compress:$t('请输入保存名称'),decompress:$t('请输入保存路径'),delete:$t('删除确认'),chmod:$t('权限')})[dlg.value]||'')
const dlgRows = computed(()=> dlgRow.value ? (selected.value.has(dlgRow.value.name)?rows.value.filter(f=>selected.value.has(f.name)&&f.name!=='..'):[dlgRow.value]) : [])
const permText = computed(()=> (dlgRow.value?.dir?'d':'-')+perms.value.map((b,i)=>b?'rwx'[i%3]:'-').join(''))
const dlgOkDisabled = computed(()=> dlg.value==='compress' ? !formatFromSaveName(dlgName.value)
  : ['mkdir','newfile','rename','decompress'].includes(dlg.value) ? !dlgName.value.trim() : false)
function fileIcon(f){
  if(f.dir) return f.name==='..'?'mdi-folder-arrow-up-outline':'mdi-folder'
  const ext=f.name.split('.').pop().toLowerCase()
  return {zip:'mdi-folder-zip-outline',gz:'mdi-folder-zip-outline',tar:'mdi-folder-zip-outline',md:'mdi-language-markdown',
    yml:'mdi-file-code-outline',yaml:'mdi-file-code-outline',json:'mdi-code-json',sh:'mdi-console-line',log:'mdi-text-box-outline',
    png:'mdi-file-image-outline',jpg:'mdi-file-image-outline',pdf:'mdi-file-pdf-box'}[ext]||'mdi-file-outline'
}
function iconColor(f){ return f.dir?'#E8B93C':(f.name.endsWith('.tar.gz')||f.name.endsWith('.zip')?'#B07D2B':'#7A8699') }
// Canvas 文件列表（原 fb-table 数值：行/表头 30、pad 6、斑马、选中蓝底）
const gridCols = computed(() => columns.value.map(c => ({
  key: c.key, title: c.title, width: c.width ? parseInt(c.width) : undefined,
  mono: c.key === 'mode',
  format: f => c.key === 'name'
    ? { text: f.name, color: f.dir ? 'var(--primary)' : undefined,
        icons: [{ name: fileIcon(f), color: iconColor(f), size: 17 },
          ...(f.link ? [{ name: 'mdi-link-variant', size: 13 }] : [])] }
    : { text: cellText(f, c.key), muted: true, mono: c.key === 'mode' },
})))
const selIdx = computed(() => visible.value.map((f, i) => selected.value.has(f.name) ? i : -1).filter(i => i >= 0))
function onGridSelection(idx) {
  selected.value = new Set(idx.map(i => visible.value[i]?.name).filter(Boolean)); emitSel()
}
function onGridRowClick(f, i, e) {
  if (e?._cgInCheck || e?.ctrlKey || e?.metaKey || e?.shiftKey) return // Canvas 已处理多选
  select(f, e || {})
}
function select(f,e){ if(e.metaKey||e.ctrlKey){ toggle(f) } else { selected.value=new Set([f.name]); emitSel() } }
function toggle(f){ const s=new Set(selected.value); s.has(f.name)?s.delete(f.name):s.add(f.name); selected.value=s; emitSel() }
function emitSel(){ emit('selection', rows.value.filter(f=>selected.value.has(f.name))) }
function sortBy(k){ if(sortKey.value===k) sortAsc.value=!sortAsc.value; else {sortKey.value=k;sortAsc.value=true} }
function navigate(p){ if(!p) return; history.value.push(path.value); path.value=p; selected.value=new Set(); emit('change-path',p); flash($t('已打开 ')+p) }
function goUp(){ const p=path.value.replace(/\/+$/,''); navigate(p.split('/').slice(0,-1).join('/')||'/') }
function goBack(){ const p=history.value.pop(); if(p){ path.value=p; emit('change-path',p) } }
function refresh(){ refreshing.value=true; rows.value=base(); setTimeout(()=>{refreshing.value=false; flash($t('已刷新'))},450) }
function open(f){
  if(f.name==='..') return goUp()
  if(f.dir) return navigate((path.value==='/'?'':path.value)+'/'+f.name)
  emit('open',f); emit('action',{type:'open',row:f,side:props.local?'local':'remote'}); flash($t('打开 ')+f.name)
}
function selRows(row){ return row && selected.value.has(row.name) ? rows.value.filter(f=>selected.value.has(f.name)&&f.name!=='..') : (row?[row]:[]) }
// 阶段 2 文件右键跨模块：建清理任务/问 AI/打开监控（本地侧无监控禁用说明）
function sceneItems(row){
  const full = (path.value || '/').replace(/\/$/, '') + '/' + (row?.name || '')
  return crossModuleMenuItems('file',
    { asset: props.local ? null : props.asset, path: full })
}
// 原位 AI：文件/目录行内解读只读，删除仍走原确认
function aiFile(row){ menu.value=null; if(!row) return
  runAiAction('file.explain', { title: $t('解读'), asset: props.local ? null : props.asset,
    objectName: row.name, file: row, dir: path.value,
    evidence: [{ label: $t('路径'), value: path.value }] }) }
function act(type,row){ menu.value=null; emit('action',{type,row,rows:selRows(row),side:props.local?'local':'remote',path:path.value});
  flash({copy:$t('已复制'),cut:$t('已剪切'),paste:$t('已粘贴'),compress:$t('正在压缩…'),download:$t('开始下载 ')+row?.name,upload:$t('开始上传 ')+row?.name}[type]||type) }
function openMenu(e,row){ if(row && !selected.value.has(row.name)) select(row,{})
  menu.value={x:Math.min(e.clientX,innerWidth-230),y:Math.max(8,Math.min(e.clientY,innerHeight-(row?768:340))),row} }
function openDlg(kind,row){ dlg.value=kind; dlgRow.value=row||null
  if(kind==='rename') dlgName.value=row.name
  else if(kind==='compress'){ const rs=selRows(row); dlgName.value=(rs.length>1?(path.value.replace(/\/+$/,'').split('/').pop()||'archive'):row.name)+'.tar.gz' }
  else if(kind==='decompress') dlgName.value=path.value
  else dlgName.value=''
  if(kind==='chmod'){ sudo.value=false; quick.value=true; recursive.value=false
    const m=(row.mode||'').slice(-9); if(/^[rwx-]{9}$/.test(m)) perms.value=[...m].map(c=>c!=='-') } }
function confirmDlg(){
  if(dlgOkDisabled.value) return
  const rs=dlgRows.value
  if(dlg.value==='delete'){ const names=new Set(rs.map(f=>f.name)); rows.value=rows.value.filter(f=>!names.has(f.name)); flash($t('已删除 ')+rs.map(f=>f.name).join('、')) }
  else if(dlg.value==='chmod'){ rs.forEach(r0=>{ const r=rows.value.find(f=>f.name===r0.name); if(r) r.mode=(r.dir?'d':'-')+perms.value.map((p,i)=>p?'rwx'[i%3]:'-').join('') }); flash($t('权限已改为 ')+octal.value) }
  else if(dlg.value==='rename'){ const r=rows.value.find(f=>f.name===dlgRow.value.name); if(r&&dlgName.value) r.name=dlgName.value; flash($t('已重命名')) }
  else if(dlg.value==='compress'){ if(dlgName.value && !rows.value.some(f=>f.name===dlgName.value)) rows.value.push(enrich({name:dlgName.value,dir:false,size:'2 KB',mtime:'2026-12-20 14:05'})); flash($t('已压缩为 ')+dlgName.value) }
  else if(dlg.value==='decompress'){ const base=dlgRow.value.name.replace(/\.(tar\.gz|tgz|tar\.bz2|tar\.xz|tar|zip)$/i,'').replace(/\.(gz|bz2|xz)$/i,'')
    if(!rows.value.some(f=>f.name===base)) rows.value.push(enrich({name:base,dir:false,size:'1 KB',mtime:'2026-12-20 14:05'})); flash($t('已解压到 ')+dlgName.value) }
  else if(dlgName.value){ rows.value.push(enrich({name:dlgName.value,dir:dlg.value==='mkdir',size:dlg.value==='mkdir'?'':'0 B',mtime:'2026-12-20 14:05'})); flash($t('已创建 ')+dlgName.value) }
  emit('action',{type:dlg.value,row:dlgRow.value,rows:rs,name:dlgName.value,side:props.local?'local':'remote',octal:octal.value,recursive:recursive.value,sudo:sudo.value,quick:quick.value,path:path.value}); fileDlg.value?.close()
}
function flash(m){ notice.value=m; setTimeout(()=>notice.value='',2400) }
const closeMenu=()=>menu.value=null

function resolveDropTarget(clientX, clientY) {
  const el = document.elementFromPoint(clientX, clientY)?.closest?.('.file-browser')
  if (!el) return null
  const tSide = el.getAttribute('data-fb-side') || ''
  const tPath = el.getAttribute('data-fb-path') || ''
  const folder = hitFolderInPane(tSide, clientX, clientY)
  return { side: tSide, path: tPath, dir: folder }
}
function onRowDragStart({ indexes, event }) {
  const rows = indexes.map(i => visible.value[i]).filter(f => f && f.name !== '..')
  if (!beginFileDnd({ side: side(), path: path.value, rows, x: event.clientX, y: event.clientY })) return
  const move = (ev) => {
    moveFileDnd(ev.clientX, ev.clientY)
    const t = resolveDropTarget(ev.clientX, ev.clientY)
    if (t) {
      setFileDndOver(t)
      dndOver.value = t.side === side()
      // 通知对侧高亮：用自定义事件
      dispatchEvent(new CustomEvent('lmdesk:fb-dnd-over', { detail: t }))
    } else {
      setFileDndOver({})
      dndOver.value = false
      dispatchEvent(new CustomEvent('lmdesk:fb-dnd-over', { detail: null }))
    }
  }
  const up = (ev) => {
    removeEventListener('mousemove', move)
    removeEventListener('mouseup', up)
    const t = resolveDropTarget(ev.clientX, ev.clientY)
    const snap = endFileDnd()
    dndOver.value = false
    dispatchEvent(new CustomEvent('lmdesk:fb-dnd-over', { detail: null }))
    if (!t || !snap.rows.length) return
    // 放到自身且无目标文件夹：忽略
    if (t.side === snap.side && !t.dir) return
    emit('action', {
      type: 'drop',
      side: snap.side,
      path: snap.path,
      rows: snap.rows,
      targetSide: t.side,
      targetPath: t.path,
      targetDir: t.dir || null,
    })
  }
  addEventListener('mousemove', move)
  addEventListener('mouseup', up)
}
function onGridItemDragStart(e, f) {
  const rows = selected.value.has(f.name) ? selRows(f) : [f]
  if (!rows.length || (rows.length === 1 && rows[0].name === '..')) { e.preventDefault(); return }
  e.dataTransfer?.setData('text/plain', rows.map(r => r.name).join('\n'))
  e.dataTransfer.effectAllowed = 'copyMove'
  beginFileDnd({ side: side(), path: path.value, rows, x: e.clientX, y: e.clientY })
  const move = (ev) => {
    moveFileDnd(ev.clientX, ev.clientY)
    const t = resolveDropTarget(ev.clientX, ev.clientY)
    setFileDndOver(t || {})
    dndOver.value = !!(t && t.side === side())
    dispatchEvent(new CustomEvent('lmdesk:fb-dnd-over', { detail: t }))
  }
  const up = (ev) => {
    removeEventListener('drag', move)
    removeEventListener('dragend', up)
    const t = resolveDropTarget(ev.clientX, ev.clientY)
    const snap = endFileDnd()
    dndOver.value = false
    dispatchEvent(new CustomEvent('lmdesk:fb-dnd-over', { detail: null }))
    if (!t || !snap.rows.length) return
    if (t.side === snap.side && !t.dir) return
    emit('action', {
      type: 'drop', side: snap.side, path: snap.path, rows: snap.rows,
      targetSide: t.side, targetPath: t.path, targetDir: t.dir || null,
    })
  }
  addEventListener('drag', move)
  addEventListener('dragend', up)
}
function onOsDragOver(e) {
  if (!fileDnd.active && e.dataTransfer?.types?.includes('Files')) dndOver.value = true
  else if (fileDnd.active && fileDnd.side !== side()) dndOver.value = true
}
function onOsDragLeave() { if (!fileDnd.active) dndOver.value = false }
function onOsDrop(e) {
  dndOver.value = false
  const files = [...(e.dataTransfer?.files || [])]
  if (!files.length) return
  emit('action', {
    type: 'drop-os',
    side: side(),
    path: path.value,
    files: files.map(f => ({ name: f.name, size: f.size, file: f, path: f.path || '' })),
  })
}
function onDndOverEvent(e) {
  const t = e.detail
  dndOver.value = !!(t && t.side === side())
  if (t && t.side === side()) setFileDndOver(t)
}

let offSettings=null
onMounted(()=>{
  fbRegistry.set(side(), { getVisible: () => visible.value, getRoot: () => rootEl.value, isGrid: () => grid.value })
  addEventListener('click',closeMenu)
  addEventListener('lmdesk:fb-dnd-over', onDndOverEvent)
  offSettings=onSettingsChange(()=>{ showHidden.value=settingBool('appearance-terminal/文件列表显示/显示隐藏文件') })
})
onUnmounted(()=>{
  if (fbRegistry.get(side())?.getRoot?.() === rootEl.value) fbRegistry.delete(side())
  offSettings?.(); removeEventListener('click',closeMenu)
  removeEventListener('lmdesk:fb-dnd-over', onDndOverEvent)
})
defineExpose({ navigate, refresh })
</script>
<style scoped>
.file-browser{display:flex;flex-direction:column;height:100%;min-height:0;background:var(--surface);container-type:inline-size}
.fb-toolbar{display:flex;align-items:center;gap:4px;min-height:46px;padding:7px 10px}
.fb-title{display:flex;align-items:center;gap:7px;font-weight:650;font-size:12.5px;margin-right:2px;white-space:nowrap}
.fb-tile{width:28px;height:28px;border-radius:8px;display:flex;align-items:center;justify-content:center;background:var(--primary-soft);color:var(--primary)}
.lm-icon-btn.on{background:var(--primary-soft);color:var(--primary)}
.path-box,.search-box{display:flex;align-items:center;gap:5px;height:30px;padding:0 10px;border:1px solid var(--border-soft);border-radius:100px;background:var(--surface-2);color:var(--muted)}
.path-box:focus-within,.search-box:focus-within{border-color:var(--primary);box-shadow:0 0 0 2px var(--primary-soft);background:var(--surface)}
.path-box{flex:1;min-width:80px}.search-box{width:122px;flex:none}
.path-input{flex:1;min-width:0;border:none;outline:none;background:transparent;font-size:12px}
.mini{width:18px;height:18px}
.spin :deep(.v-icon){animation:sp .45s linear}@keyframes sp{to{transform:rotate(360deg)}}
.fb-quick{display:flex;gap:6px;min-height:34px;padding:2px 10px 8px;align-items:center;overflow-x:auto;scrollbar-width:none}
.fb-quick::-webkit-scrollbar{display:none}
.quick{display:inline-flex;align-items:center;gap:5px;height:26px;padding:0 11px;border-radius:100px;background:var(--surface-2);border:1px solid transparent;transition:background-color .2s var(--ease),color .2s var(--ease);font-size:12px;color:var(--muted);white-space:nowrap}
.quick:hover{background:var(--hover);color:var(--text)}.quick.on{background:var(--primary-soft);color:var(--primary);font-weight:650;border-color:color-mix(in srgb,var(--primary) 35%,transparent)}
.fb-body{flex:1;min-height:0;overflow:auto;display:flex;flex-direction:column;position:relative}
.fb-body>:first-child{flex:1;min-height:0}
.file-browser.dnd-over .fb-body,.fb-body.dnd-target{outline:2px solid var(--primary);outline-offset:-2px;background:color-mix(in srgb,var(--primary) 6%,transparent)}
.fb-dnd-hint{position:absolute;left:50%;top:50%;transform:translate(-50%,-50%);z-index:5;pointer-events:none;
  padding:8px 14px;border-radius:8px;background:var(--primary);color:#fff;font-size:12px;font-weight:600;
  box-shadow:0 6px 20px rgba(0,0,0,.18);white-space:nowrap}
.grid-item.dnd-folder{outline:2px solid var(--primary);background:var(--primary-soft)}
.sortable{cursor:pointer}.fname{display:flex;align-items:center;gap:7px;min-width:0}.fname span{overflow:hidden;text-overflow:ellipsis}.link{color:var(--primary)}
.empty{text-align:center;color:var(--muted);font-size:12px;padding:28px!important}
.fb-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(108px,1fr));gap:10px;padding:12px;align-content:start}
.grid-item{display:flex;flex-direction:column;align-items:center;gap:5px;padding:16px 8px 12px;border:1px solid var(--border-soft);border-radius:12px;background:var(--surface);transition:border-color .2s var(--ease),box-shadow .2s var(--ease),background-color .2s var(--ease);text-align:center;font-size:12px;cursor:pointer}
.grid-item:hover{border-color:color-mix(in srgb,var(--primary) 40%,transparent);box-shadow:0 2px 10px rgba(0,0,0,.07)}
.grid-name{display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden;word-break:break-all;line-height:1.35}
.grid-item.sel{border-color:var(--primary);background:var(--primary-soft);box-shadow:0 0 0 1px var(--primary)}
.fb-foot{display:flex;align-items:center;gap:6px;min-height:32px;padding:4px 10px;font-size:11px;color:var(--muted)}
.foot-chip{display:inline-flex;align-items:center;height:20px;padding:0 8px;border-radius:100px;background:var(--surface-2);border:1px solid var(--border-soft);font-weight:650;font-variant-numeric:tabular-nums}
.foot-chip.sel{background:var(--primary-soft);color:var(--primary);border-color:transparent}
.fb-foot .mono{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.sp{flex:1}.notice{color:var(--success)}
.chk{display:flex;align-items:center;gap:6px;font-size:12px;margin-top:10px;cursor:pointer}
.chmod-head,.chmod-row{display:grid;grid-template-columns:1fr 52px 52px 52px;align-items:center;text-align:center;padding:6px 0}
.chmod-head{color:var(--muted);font-size:12px;border-bottom:1px solid var(--border-soft)}
.chmod-row span{text-align:left}.chmod-row input{justify-self:center;width:16px;height:16px}
.chmod-octal{display:flex;align-items:center;gap:8px;margin-top:12px}.octal{font-size:16px;font-weight:700}
.chmod-octal .chk{margin:0 0 0 auto}
.mi.danger{color:var(--danger)}
.fb-ctx{width:222px;min-width:222px;border-radius:10px;padding:5px;max-height:min(760px,calc(100vh - 16px));overflow-y:auto}
.fb-ctx .mi.disabled{color:var(--muted)}
.mi-hotkey{margin-left:auto;font-size:11px;opacity:.65;padding-left:24px}
.perm-sec{margin-bottom:10px;background:var(--surface-2);border:1px solid var(--border-soft);border-radius:10px;padding:8px 12px}.perm-who{font-size:12px;font-weight:650;padding:2px}
.perm-row{display:flex;justify-content:space-around;padding:10px 0 4px}
.perm-chk{display:inline-flex;align-items:center;gap:6px;font-size:12px;cursor:pointer}
.perm-chk input{width:16px;height:16px}.perm-chk.read input{accent-color:#12A594}.perm-chk.read input:checked{background-color:#12A594;border-color:#12A594}.perm-chk.write input{accent-color:#E8912D}.perm-chk.write input:checked{background-color:#E8912D;border-color:#E8912D}
.perm-chk.dis{opacity:.45;cursor:not-allowed}.perm-text{padding:10px 2px 8px;font-size:12px}
.perm-opts{display:flex;gap:18px;flex-wrap:wrap;padding:2px}
</style>
<style>
.fb-dnd-ghost{
  position:fixed;z-index:10000;pointer-events:none;display:inline-flex;align-items:center;gap:6px;
  max-width:240px;padding:6px 10px;border-radius:6px;font-size:12px;font-weight:600;
  background:var(--menu-bg,var(--surface));color:var(--text);border:.5px solid var(--border-soft);
  box-shadow:var(--shadow-menu,0 8px 24px rgba(0,0,0,.18));white-space:nowrap;overflow:hidden;text-overflow:ellipsis;
}
html.fb-dnd-active{cursor:grabbing!important}
html.fb-dnd-active *{cursor:grabbing!important}
</style>
