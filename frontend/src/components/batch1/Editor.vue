<template>
  <!-- 参考实现 /editor 实测：独立页，页签栏高30（× 图标 文件名，选中下划线），编辑器全区，无工具栏/状态栏，右键菜单操作 -->
  <div class="editor-page" @contextmenu.prevent="openCtx">
    <div class="editor-tabs">
      <button v-for="f in files" :key="f.name" class="etab" :class="{on:active===f}" @click="active=f">
        <span class="etab-close" @click.stop="closeFile(f)"><v-icon size="12">mdi-close</v-icon></span>
        <v-icon size="14" :color="f.color">{{ f.icon }}</v-icon>{{ f.name }}
        <span v-if="f.dirty" class="dirty-dot" :title="$t('未保存')"></span>
      </button>
      <span class="etab-fill"></span>
      <input ref="fileInput" type="file" hidden @change="onBrowserFile">
    </div>
    <div class="editor-body" :class="splitDir">
      <div class="editor-pane">
        <CodeEditor v-if="active" ref="codeRef" :key="active.name" v-model="active.content" :language="active.language"
                    :toolbar="false" @change="active.dirty=true" @save="save" />
        <div v-else class="editor-empty">
          <v-icon size="44" color="var(--muted)">mdi-file-document-outline</v-icon>
          <div>{{ $t('没有打开的文件') }}</div>
          <button class="lm-btn primary" @click="newFile">{{ $t('新建文件') }}</button>
        </div>
      </div>
      <div v-if="splitDir && active" class="editor-pane">
        <CodeEditor :key="active.name+'-split'" v-model="active.content" :language="active.language"
                    :toolbar="false" @change="active.dirty=true" @save="save" />
      </div>
    </div>
    <div v-if="ctx" class="lm-menu" :style="{left:ctx.x+'px',top:ctx.y+'px',minWidth:'190px'}" @click.stop>
      <div class="mi-head">{{ $t('操作') }}</div>
      <div class="mi" @click="ctxAct('refresh')"><v-icon size="15">mdi-refresh</v-icon>{{ $t('刷新') }}</div>
      <div class="mi" @click="ctxAct('copy')"><v-icon size="15">mdi-content-copy</v-icon>{{ $t('复制') }}</div>
      <div class="mi" @click="ctxAct('cut')"><v-icon size="15">mdi-content-cut</v-icon>{{ $t('剪切') }}</div>
      <div class="mi" @click="ctxAct('paste')"><v-icon size="15">mdi-content-paste</v-icon>{{ $t('粘贴') }}</div>
      <div class="mi" @click="ctxAct('save')"><v-icon size="15">mdi-content-save-outline</v-icon>{{ $t('保存') }}</div>
      <div class="mi" @click="ctxAct('vsplit')"><v-icon size="15">mdi-view-split-horizontal</v-icon>{{ $t('垂直分屏') }}<span class="mi-hot">Ctrl+Shift+=</span></div>
      <div class="mi" @click="ctxAct('hsplit')"><v-icon size="15">mdi-view-split-vertical</v-icon>{{ $t('水平分屏') }}<span class="mi-hot">Ctrl+Shift+-</span></div>
      <div class="mi-sep"></div>
      <div class="mi" @click="ctxAct('open')"><v-icon size="15">mdi-folder-open-outline</v-icon>{{ $t('打开文件…') }}</div>
      <div class="mi" @click="ctxAct('saveAs')"><v-icon size="15">mdi-content-save-edit-outline</v-icon>{{ $t('另存为…') }}</div>
      <div class="mi" @click="ctxAct('new')"><v-icon size="15">mdi-file-plus-outline</v-icon>{{ $t('新建文件') }}</div>
      <div class="mi" @click="ctxAct('find')"><v-icon size="15">mdi-magnify</v-icon>{{ $t('查找') }}</div>
      <div class="mi" @click="ctxAct('replace')"><v-icon size="15">mdi-find-replace</v-icon>{{ $t('替换') }}</div>
    </div>
    <div v-if="toast" class="editor-toast">{{ toast }}</div>
  </div>
</template>
<script setup>
import { ref, onMounted, onUnmounted } from 'vue'
import CodeEditor from './CodeEditor.vue'
import { inTauriEnv, localReadFile, localWriteFile } from '../../api/tauri.js'
import { friendlyError } from '../../utils/errors.js'
import { appSettings } from '../../api/app-settings.js'
import { langOfFile, iconOfLang } from '../../utils/editor-languages.js'
import { t as $t } from '../../locales/index.js'
function applyEol(text){ const e=appSettings['general/编辑器/换行符']; const nl=e==='\\n'?'\n':e==='\\r'?'\r':'\r\n'; return String(text).replace(/\r\n|\r|\n/g,nl) }
defineProps({ asset:{type:Object,default:null}, preview:Boolean })

const files = ref([
  { name:'query.sql', path:'~/lmdesk/queries/query.sql', language:'sql', icon:'mdi-database-outline', color:'#3671E8', dirty:false,
    content:`-- 订单汇总查询\nSELECT o.id, o.order_no, u.nickname,\n       o.amount, o.status, o.created_at\nFROM orders o\nJOIN users u ON u.id = o.user_id\nWHERE o.created_at >= '2026-12-01'\n  AND o.status IN (1, 2, 3)\nORDER BY o.created_at DESC\nLIMIT 100;` },
  { name:'deploy.sh', path:'~/lmdesk/scripts/deploy.sh', language:'shell', icon:'mdi-console', color:'#2E9E5B', dirty:false,
    content:$t('#!/usr/bin/env bash\nset -e\n\necho "开始部署 lingmeng ..."\ncd /opt/lingmeng\ndocker compose pull\ndocker compose up -d\necho "部署完成"') },
  { name:'config.json', path:'~/lmdesk/config.json', language:'json', icon:'mdi-code-json', color:'#D9930D', dirty:false,
    content:`{\n  "name": "lmdesk",\n  "theme": "light",\n  "editor": {\n    "fontSize": 14,\n    "tabSize": 2,\n    "wordWrap": false\n  }\n}` },
])
const active = ref(files.value[0])
const splitDir = ref('')
const ctx = ref(null)
function openCtx(e){ ctx.value={x:Math.min(e.clientX,innerWidth-200),y:Math.min(e.clientY,innerHeight-380)} }
function closeCtx(){ ctx.value=null }
async function ctxAct(a){
  ctx.value=null
  if(a==='save') save()
  else if(a==='saveAs') saveAs()
  else if(a==='open') openFile()
  else if(a==='new') newFile()
  else if(a==='find') codeRef.value?.openFind()
  else if(a==='replace') codeRef.value?.openReplace()
  else if(a==='vsplit') splitDir.value = splitDir.value==='vsplit'?'':'vsplit'
  else if(a==='hsplit') splitDir.value = splitDir.value==='hsplit'?'':'hsplit'
  else if(a==='refresh'){ if(active.value) active.value.dirty=false; toast.value=$t('已刷新') }
  else if(a==='copy'||a==='cut'){
    const sel=getSelection()?.toString()||''
    if(sel){ try{ await navigator.clipboard.writeText(sel); toast.value=$t('已复制') }catch{ toast.value=$t('复制失败') } }
    else toast.value=$t('先选中文本再')+(a==='copy'?$t('复制'):$t('剪切'))
  }
  else if(a==='paste'){
    try{ const t=await navigator.clipboard.readText(); if(active.value&&t){ active.value.content+=t; active.value.dirty=true; toast.value=$t('已粘贴到文件末尾') } }
    catch{ toast.value=$t('粘贴失败：浏览器未授权读取剪贴板') }
  }
}
const toast = ref('')
let seq = 0
function newFile(){
  seq++
  const f = { name:$t('未命名-{0}.sql', [seq]), path:$t('~/lmdesk/queries/未命名-{0}.sql', [seq]), language:'sql',
    icon:'mdi-database-outline', color:'#3671E8', dirty:true, content:'-- 新建查询\nSELECT 1;' }
  files.value.push(f); active.value = f
}
function closeFile(f){
  files.value = files.value.filter(x=>x!==f)
  if (active.value===f) active.value = files.value[files.value.length-1]||null
}
const codeRef = ref(null); const fileInput = ref(null)
const langOf = langOfFile
function addOpenedFile(path, content){
  const name = path.split(/[\\/]/).pop()
  const exist = files.value.find(f=>f.path===path)
  if(exist){ exist.content = content; exist.dirty = false; active.value = exist; return }
  const f = { name, path, language:langOf(name), icon:iconOfLang(langOf(name)), color:'#3671E8', dirty:false, content }
  files.value.push(f); active.value = f
}
async function openFile(){
  if(!inTauriEnv()){ fileInput.value?.click(); return }
  try{
    const { open } = await import('@tauri-apps/plugin-dialog')
    const path = await open({ multiple:false })
    if(!path) return
    addOpenedFile(path, await localReadFile(path))
    toast.value = $t('已打开 ') + path
  }catch(e){ toast.value = $t('打开失败：') + friendlyError(e) }
}
async function onBrowserFile(e){
  const f = e.target.files?.[0]; e.target.value = ''
  if(!f) return
  addOpenedFile(f.name, await f.text())
  toast.value = $t('已打开 ') + f.name
}
function download(name, content){
  const a = document.createElement('a')
  a.href = URL.createObjectURL(new Blob([content], {type:'text/plain;charset=utf-8'}))
  a.download = name; a.click(); URL.revokeObjectURL(a.href)
}
async function save(){
  const f = active.value; if(!f) return
  if(!inTauriEnv()){ download(f.name, applyEol(f.content)); f.dirty=false; toast.value=$t('已下载 {0}', [f.name]); return }
  if(!f.path.startsWith('/')){ await saveAs(); return }
  try{ await localWriteFile(f.path, applyEol(f.content)); f.dirty=false; toast.value=$t('已保存 {0}', [f.path]) }
  catch(e){ toast.value = $t('保存失败：') + friendlyError(e) }
}
async function saveAs(){
  const f = active.value; if(!f) return
  if(!inTauriEnv()){ download(f.name, applyEol(f.content)); f.dirty=false; toast.value=$t('已下载 {0}', [f.name]); return }
  try{
    const { save: saveDialog } = await import('@tauri-apps/plugin-dialog')
    const path = await saveDialog({ defaultPath: f.name })
    if(!path) return
    await localWriteFile(path, applyEol(f.content))
    f.path = path; f.name = path.split(/[\\/]/).pop(); f.language = langOf(f.name); f.dirty=false
    toast.value = $t('已另存为 ') + path
  }catch(e){ toast.value = $t('另存为失败：') + friendlyError(e) }
}
function onSaveHotkey(e){ if(e.detail==='save' && !codeRef.value) save() }
onMounted(()=>{ addEventListener('lmdesk:hotkey', onSaveHotkey); addEventListener('click', closeCtx) })
onUnmounted(()=>{ removeEventListener('lmdesk:hotkey', onSaveHotkey); removeEventListener('click', closeCtx) })
function langLabel(l){ return {sql:'SQL',javascript:'JavaScript',typescript:'TypeScript',json:'JSON',yaml:'YAML',markdown:'Markdown',shell:'Shell',python:'Python',css:'CSS',html:'HTML',text:$t('纯文本')}[l]||l }
</script>
<style scoped>
.editor-page{position:relative;display:flex;flex-direction:column;height:100%;min-height:520px;background:var(--surface)}
.editor-tabs{display:flex;align-items:stretch;height:30px;flex:none;border-bottom:1px solid var(--border-soft);overflow-x:auto}
.etab{display:inline-flex;align-items:center;gap:5px;padding:0 10px;font-size:12px;color:var(--muted);white-space:nowrap;border-bottom:2px solid transparent}
.etab:hover{background:var(--hover)}
.etab.on{color:var(--text);border-bottom-color:var(--text)}
.etab-fill{flex:1;border-bottom:1px solid var(--border-soft)}
.etab-close{display:inline-flex;border-radius:4px;padding:1px}
.etab-close:hover{background:var(--hover)}
.dirty-dot{width:7px;height:7px;border-radius:50%;background:var(--warning)}
.editor-body{flex:1;min-height:0;display:flex}
.editor-body.vsplit{flex-direction:column}
.editor-body.hsplit{flex-direction:row}
.editor-pane{flex:1;min-width:0;min-height:0;display:flex;flex-direction:column}
.editor-pane :deep(.code-editor-wrap){flex:1}
.editor-empty{flex:1;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:12px;color:var(--muted)}
.mi-hot{margin-left:auto;color:var(--muted);font-size:11px}
.editor-toast{position:absolute;left:50%;bottom:18px;transform:translateX(-50%);background:var(--surface);border:1px solid var(--border-soft);
  border-radius:6px;box-shadow:var(--shadow-menu);padding:6px 14px;font-size:12px;color:var(--text-2)}
</style>
