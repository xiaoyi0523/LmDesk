<template>
  <div class="file-browser">
    <div class="fb-toolbar">
      <span v-if="title" class="fb-title"><v-icon size="16">{{ local?'mdi-laptop':'mdi-server-network' }}</v-icon>{{ title }}</span>
      <button class="hx-icon-btn" :title="$t('后退')" @click="goBack"><v-icon size="16">mdi-arrow-left</v-icon></button>
      <button class="hx-icon-btn" :title="$t('上级目录')" @click="goUp"><v-icon size="16">mdi-arrow-up</v-icon></button>
      <button class="hx-icon-btn" :title="$t('刷新')" :class="{spin:refreshing}" @click="refresh"><v-icon size="16">mdi-refresh</v-icon></button>
      <div class="path-box">
        <v-icon size="15">mdi-folder-outline</v-icon>
        <input v-model="path" class="path-input mono" @keyup.enter="navigate(path)">
        <button v-if="path" class="hx-icon-btn mini" :title="$t('清空')" @click="path=''"><v-icon size="13">mdi-close</v-icon></button>
      </div>
      <div class="search-box">
        <v-icon size="15">mdi-magnify</v-icon>
        <input v-model="keyword" class="path-input" :placeholder="$t('搜索当前目录')">
      </div>
      <label class="hide-toggle" :title="$t('显示隐藏文件')"><input type="checkbox" v-model="showHidden" @change="setAppSetting('appearance-terminal/文件列表显示/显示隐藏文件',showHidden)">{{ $t('隐藏文件') }}</label>
      <button class="hx-icon-btn" :title="grid?$t('列表视图'):$t('网格视图')" @click="grid=!grid"><v-icon size="16">{{ grid?'mdi-format-list-bulleted':'mdi-view-grid-outline' }}</v-icon></button>
      <button class="hx-icon-btn" :title="$t('新建文件夹')" @click="openDlg('mkdir')"><v-icon size="16">mdi-folder-plus-outline</v-icon></button>
      <button class="hx-icon-btn" :title="$t('新建文件')" @click="openDlg('newfile')"><v-icon size="16">mdi-file-plus-outline</v-icon></button>
    </div>
    <div class="fb-quick">
      <button v-for="q in quickDirs" :key="q.path" class="quick" :class="{on:path===q.path}" @click="navigate(q.path)"><v-icon size="14">{{ q.icon }}</v-icon>{{ q.label }}</button>
    </div>
    <div class="fb-body" @contextmenu.prevent="openMenu($event,null)">
      <CanvasGrid v-if="!grid" :columns="gridCols" :rows="visible" selectable
        :row-height="30" :header-height="30" :cell-pad="6" :sortable="true"
        :copy-shortcut="false" :sort-key="sortKey" :sort-dir="sortAsc ? 1 : -1" :selected-indexes="selIdx"
        :empty-text="$t('此目录为空')"
        @sort="({key}) => sortBy(key)" @selection="onGridSelection"
        @row-click="onGridRowClick" @row-dblclick="f => open(f)"
        @row-contextmenu="(f, i, e) => openMenu(e, f)" />
      <div v-else class="fb-grid">
        <div v-for="f in visible" :key="f.name" class="grid-item" :class="{sel:selected.has(f.name)}" @click="select(f,$event)" @dblclick="open(f)" @contextmenu.prevent.stop="openMenu($event,f)">
          <v-icon size="38" :color="iconColor(f)">{{ fileIcon(f) }}</v-icon><span>{{ f.name }}</span><small class="muted">{{ f.dir?$t('文件夹'):f.size }}</small>
        </div>
      </div>
    </div>
    <div class="fb-foot">
      <span>{{ $t('共 {0} 项', [visible.length]) }}</span>
      <span v-if="selected.size">{{ $t('· 已选 {0} 项', [selected.size]) }}</span>
      <span v-if="notice" class="notice">· {{ notice }}</span>
      <span class="sp"></span><span class="muted mono">{{ path }}</span>
    </div>
    <div v-if="menu" class="hx-menu fb-ctx" :style="{left:menu.x+'px',top:menu.y+'px'}" @click.stop>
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
        <div class="mi" @click="act('properties',menu.row)"><v-icon size="15">mdi-information-outline</v-icon>{{ $t('属性') }}</div>
        <div class="mi" @click="act('terminalCd',menu.row)"><v-icon size="15">mdi-console-line</v-icon>{{ $t('终端切到当前目录') }}</div>
        <div v-if="local" class="mi" @click="act('reveal',menu.row)"><v-icon size="15">mdi-folder-search-outline</v-icon>{{ $t('在文件管理器中显示') }}</div>
        <div class="sep"></div>
        <div class="mi" @click="openDlg('compress',menu.row);menu=null"><v-icon size="15">mdi-folder-zip-outline</v-icon>{{ $t('压缩') }}</div>
        <div class="mi" :class="{disabled:!isArchive(menu.row.name)||menu.row.dir}" @click="(!isArchive(menu.row.name)||menu.row.dir)?null:(openDlg('decompress',menu.row),menu=null)"><v-icon size="15">mdi-folder-open-outline</v-icon>{{ $t('解压') }}</div>
        <div class="mi" @click="openDlg('rename',menu.row);menu=null"><v-icon size="15">mdi-rename-outline</v-icon>{{ $t('重命名') }}<span class="mi-hotkey">F2</span></div>
        <div class="mi" @click="openDlg('chmod',menu.row);menu=null"><v-icon size="15">mdi-shield-key-outline</v-icon>{{ $t('权限') }}<span class="mi-hotkey">Ctrl+Alt+M</span></div>
        <div class="sep"></div>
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
    <HxDialog v-if="dlg" ref="fileDlg" :title="dlgTitle" :width="dlg==='chmod'?460:400" preview @close="dlg=null">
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
      <HxField v-else :label="dlg==='rename'?$t('新名称'):dlg==='mkdir'?$t('文件夹名称'):dlg==='compress'?$t('保存名称'):dlg==='decompress'?$t('保存路径'):$t('文件名称')">
        <input v-model="dlgName" class="hx-input" @keyup.enter="confirmDlg">
      </HxField>
      <template #footer>
        <button class="hx-btn" @click="$refs.fileDlg.close()">{{ dlg==='chmod'?$t('关闭'):$t('取消') }}</button>
        <button class="hx-btn" :class="dlg==='delete'?'danger':'primary'" :disabled="dlgOkDisabled" @click="confirmDlg">{{ dlg==='delete'?$t('删除'):$t('确定') }}</button>
      </template>
    </HxDialog>
  </div>
</template>
<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import HxDialog from '../shared/HxDialog.vue'
import CanvasGrid from '../shared/CanvasGrid.vue'
import HxField from '../shared/HxField.vue'
import { remoteFiles } from '../../mock/data.js'
import { isArchive, formatFromSaveName } from '../../api/fileops.js'
import { getAppSetting, settingBool, setAppSetting, onSettingsChange } from '../../api/app-settings.js'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:Boolean, title:String, local:Boolean,
  initialPath:{type:String,default:''}, files:{type:Array,default:null},
  canPaste:{type:Boolean,default:false}, favLabel:{type:String,default:$t('收藏路径')} })
const emit = defineEmits(['action','selection','change-path','open'])
const enrich = f => ({ type: f.dir?$t('文件夹'):(f.name.split('.').pop()||$t('文件')).toUpperCase()+$t(' 文件'),
  mode: f.dir?'drwxr-xr-x':'-rw-r--r--', userGroup:'deploy:deploy', ...f })
const localFiles = [
  {name:'..',dir:true},{name:'Documents',dir:true,mtime:'2026-12-18 09:20'},{name:'Downloads',dir:true,mtime:'2026-12-20 10:04'},
  {name:'lmdesk-backup.zip',size:'86 MB',mtime:'2026-12-19 22:31'},{name:'deploy.sh',size:'1.8 KB',mtime:'2026-12-17 15:02'},
  {name:'notes.md',size:'6.2 KB',mtime:'2026-12-20 08:45'},{name:'.zshrc',size:'3.4 KB',mtime:'2026-11-30 20:11'}]
const base = () => (props.files || (props.local?localFiles:remoteFiles)).map(enrich)
const rows = ref(base())
const path = ref(props.initialPath || (props.local?'/Users/user':'/home/deploy'))
const keyword = ref(''), showHidden = ref(settingBool('appearance-terminal/文件列表显示/显示隐藏文件')), grid = ref(false), refreshing = ref(false)
const selected = ref(new Set()), sortKey = ref('name'), sortAsc = ref(true), notice = ref('')
const menu = ref(null), dlg = ref(null), fileDlg = ref(null), dlgRow = ref(null), dlgName = ref(''), sudo = ref(false), recursive = ref(false), quick = ref(true)
const perms = ref([true,true,true,true,false,true,true,false,true])
const history = ref([])
const ALL_COLUMNS = [{key:'name',title:$t('名称')},{key:'mtime',title:$t('修改时间'),width:'128px'},
  {key:'type',title:$t('类型'),width:'86px'},{key:'size',title:$t('大小'),width:'72px'},
  {key:'mode',title:$t('权限'),width:'96px'},{key:'userGroup',title:$t('用户组'),width:'104px'}]
// 显示列按设置顺序：本地默认 名称/修改时间/类型/大小，远程默认 名称/大小（原版口径）
const columns = computed(()=>{
  const v=String(getAppSetting(props.local
    ? 'appearance-terminal/文件列表显示/本地文件显示列'
    : 'appearance-terminal/文件列表显示/远程文件显示列')
    || (props.local ? $t('名称,修改时间,类型,大小') : $t('名称,大小')))
  if(v==='全部') return ALL_COLUMNS
  const titles=v.split(/[,，]/).map(x=>x.trim()).filter(Boolean)
  const byTitle=Object.fromEntries(ALL_COLUMNS.map(c=>[c.title,c]))
  byTitle['所有者']=byTitle['用户组']; byTitle['时间']=byTitle['修改时间']
  const cols=titles.map(t=>byTitle[t]).filter(Boolean)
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
  ? [{label:$t('主目录'),path:'/Users/user',icon:'mdi-home-outline'},{label:$t('桌面'),path:'/Users/user/Desktop',icon:'mdi-monitor'},{label:$t('文档'),path:'/Users/user/Documents',icon:'mdi-file-document-outline'},{label:$t('下载'),path:'/Users/user/Downloads',icon:'mdi-download-outline'}]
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
const allChecked = computed(()=>visible.value.length>0 && visible.value.every(f=>selected.value.has(f.name)))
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
function toggleAll(e){ selected.value=e.target.checked?new Set(visible.value.map(f=>f.name)):new Set(); emitSel() }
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
function act(type,row){ menu.value=null; emit('action',{type,row,rows:selRows(row),side:props.local?'local':'remote',path:path.value});
  flash({copy:$t('已复制'),cut:$t('已剪切'),paste:$t('已粘贴'),compress:$t('正在压缩…'),download:$t('开始下载 ')+row?.name,upload:$t('开始上传 ')+row?.name}[type]||type) }
function openMenu(e,row){ if(row && !selected.value.has(row.name)) select(row,{})
  menu.value={x:Math.min(e.clientX,innerWidth-230),y:Math.max(8,Math.min(e.clientY,innerHeight-(row?640:340))),row} }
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
let offSettings=null
onMounted(()=>{ addEventListener('click',closeMenu)
  offSettings=onSettingsChange(()=>{ showHidden.value=settingBool('appearance-terminal/文件列表显示/显示隐藏文件') }) })
onUnmounted(()=>{ offSettings?.(); removeEventListener('click',closeMenu) })
defineExpose({ navigate, refresh })
</script>
<style scoped>
.file-browser{display:flex;flex-direction:column;height:100%;min-height:0;background:var(--surface);container-type:inline-size}
.fb-toolbar{display:flex;align-items:center;gap:3px;height:38px;padding:5px;border-bottom:1px solid var(--border-soft)}
.fb-title{display:flex;align-items:center;gap:5px;font-weight:600;font-size:12px;margin-right:4px;white-space:nowrap}
.path-box,.search-box{display:flex;align-items:center;gap:4px;height:28px;padding:0 6px;border:1px solid var(--input-border);border-radius:6px;background:var(--input-light-bg);color:var(--muted)}
.path-box{flex:1;min-width:80px}.search-box{width:150px;flex:none}
.path-input{flex:1;min-width:0;border:none;outline:none;background:transparent;font-size:12px}
.mini{width:18px;height:18px}
.hide-toggle{display:flex;align-items:center;gap:4px;font-size:12px;color:var(--muted);white-space:nowrap;cursor:pointer}
.spin :deep(.v-icon){animation:sp .45s linear}@keyframes sp{to{transform:rotate(360deg)}}
.fb-quick{display:flex;gap:4px;min-height:30px;padding:3px 8px;align-items:center;border-bottom:1px solid var(--border-soft);overflow-x:auto}
.quick{display:inline-flex;align-items:center;gap:4px;height:24px;padding:0 9px;border-radius:4px;transition:background-color .2s var(--ease),color .2s var(--ease);font-size:12px;color:var(--muted);white-space:nowrap}
.quick:hover{background:var(--hover)}.quick.on{background:var(--primary-soft);color:var(--primary);font-weight:600}
.fb-body{flex:1;min-height:0;overflow:auto;display:flex;flex-direction:column}
.fb-body>:first-child{flex:1;min-height:0}
.sortable{cursor:pointer}.fname{display:flex;align-items:center;gap:7px;min-width:0}.fname span{overflow:hidden;text-overflow:ellipsis}.link{color:var(--primary)}
.empty{text-align:center;color:var(--muted);font-size:12px;padding:28px!important}
.fb-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(104px,1fr));gap:8px;padding:12px}
.grid-item{display:flex;flex-direction:column;align-items:center;gap:4px;padding:14px 6px;border-radius:4px;transition:background-color .2s var(--ease),color .2s var(--ease);text-align:center;font-size:12px;word-break:break-all}
.grid-item:hover{background:var(--hover)}.grid-item.sel{background:var(--selected-list);color:var(--selected-font)}
.fb-foot{display:flex;align-items:center;gap:4px;height:25px;padding:0 10px;font-size:11px;color:var(--muted);border-top:1px solid var(--border-soft)}
.sp{flex:1}.notice{color:var(--success)}
.chk{display:flex;align-items:center;gap:6px;font-size:12px;margin-top:10px;cursor:pointer}
.chmod-head,.chmod-row{display:grid;grid-template-columns:1fr 52px 52px 52px;align-items:center;text-align:center;padding:6px 0}
.chmod-head{color:var(--muted);font-size:12px;border-bottom:1px solid var(--border-soft)}
.chmod-row span{text-align:left}.chmod-row input{justify-self:center;width:16px;height:16px}
.chmod-octal{display:flex;align-items:center;gap:8px;margin-top:12px}.octal{font-size:16px;font-weight:700}
.chmod-octal .chk{margin:0 0 0 auto}
.mi.danger{color:var(--danger)}
.fb-ctx{width:210px;min-width:210px}
.fb-ctx .mi.disabled{color:var(--muted)}
.mi-hotkey{margin-left:auto;font-size:11px;opacity:.65;padding-left:24px}
.perm-sec{margin-bottom:10px}.perm-who{font-size:12px;padding:6px 2px;border-bottom:1px solid var(--border-soft)}
.perm-row{display:flex;justify-content:space-around;padding:12px 0 4px}
.perm-chk{display:inline-flex;align-items:center;gap:6px;font-size:12px;cursor:pointer}
.perm-chk input{width:16px;height:16px}.perm-chk.read input{accent-color:#12A594}.perm-chk.read input:checked{background-color:#12A594;border-color:#12A594}.perm-chk.write input{accent-color:#E8912D}.perm-chk.write input:checked{background-color:#E8912D;border-color:#E8912D}
.perm-chk.dis{opacity:.45;cursor:not-allowed}.perm-text{padding:10px 2px 8px;font-size:12px}
.perm-opts{display:flex;gap:18px;flex-wrap:wrap;padding:2px}
</style>
