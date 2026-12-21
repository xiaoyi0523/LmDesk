<template>
  <HxDialog v-model="open" :title="$t('连接配置导入')" :width="480" :preview="preview" @close="emit('close')">
    <HxField :label="$t('配置文件')" required>
      <div class="drop" :class="{has:fileName}" @click="pick" @dragover.prevent @drop.prevent="onDrop">
        <v-icon size="26" :color="fileName?'var(--primary)':'var(--muted)'">{{ fileName?'mdi-file-check-outline':'mdi-file-upload-outline' }}</v-icon>
        <div v-if="fileName" class="fname mono">{{ fileName }}</div>
        <div v-else class="fname">{{ $t('请选择配置文件') }}</div>
        <div class="muted tip">{{ $t('点击选择，或将 LmDesk-配置.json 拖到此处') }}</div>
        <input ref="fileInp" type="file" accept=".json,application/json" hidden @change="onPick" />
      </div>
    </HxField>
    <div v-if="summary" class="summary">
      <template v-if="summary.encrypted">
        <v-icon size="15">mdi-lock-outline</v-icon><span><b>{{ $t('加密文件') }}</b>{{ $t('，需输入密码') }}</span>
      </template>
      <template v-else>
        <span>{{ $t('检测到') }} <b>{{ summary.groups }}</b> {{ $t('个分组') }}</span><span class="dot">·</span><span><b>{{ summary.count }}</b> {{ $t('个连接') }}</span>
      </template>
      <span v-if="!realEnv" class="hx-tag enc">{{ $t('浏览器模拟') }}</span>
    </div>
    <HxField :label="$t('或粘贴 JSON')" :hint="$t('粘贴 asset_export 导出的 JSON 数组或加密信封')">
      <textarea v-model="pasted" class="hx-input paste" rows="4" placeholder='[{"name":"…","kind":"mysql",…}]' @input="onPaste"></textarea>
    </HxField>
    <HxField :label="$t('加密密码')" :hint="summary?.encrypted?$t('该文件已加密，请输入导出时设置的密码；密码错误后端会明确报错'):$t('文件导出时设置了加密密码，请输入后导入；未加密可留空')">
      <div class="pw">
        <input v-model="password" class="hx-input" :type="show?'text':'password'" :placeholder="$t('请输入导出时设置的加密密码')" />
        <button class="hx-icon-btn" :title="show?$t('隐藏'):$t('显示')" @click="show=!show">
          <v-icon size="16">{{ show?'mdi-eye-off':'mdi-eye' }}</v-icon></button>
      </div>
    </HxField>
    <div v-if="msg" class="msg" :class="msgOk?'ok':'err'">
      <v-icon size="16">{{ msgOk?'mdi-check-circle':'mdi-alert-circle-outline' }}</v-icon>{{ msg }}</div>
    <template #footer>
      <button class="hx-btn" @click="open=false">{{ $t('取消') }}</button>
      <button class="hx-btn primary" :disabled="!jsonText||loading" @click="doImport">
        <v-icon size="15" :class="{spin:loading}">{{ loading?'mdi-loading':'mdi-import' }}</v-icon>
        {{ loading?$t('正在导入'):$t('导入') }}</button>
    </template>
  </HxDialog>
</template>
<script setup>
import { friendlyError } from '../../utils/errors.js'
import { ref, computed } from 'vue'
import HxDialog from '../shared/HxDialog.vue'
import HxField from '../shared/HxField.vue'
import { inTauriEnv, invoke } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'
defineProps({ asset:Object, preview:Boolean })
const emit = defineEmits(['close','imported'])
const realEnv = inTauriEnv()
const open = ref(true)
const fileName = ref(realEnv ? '' : $t('LmDesk-配置.json')) // 浏览器预览保留模拟文件名
const jsonText = ref(realEnv ? '' : JSON.stringify(
  [$t('生产环境'),$t('测试环境'),$t('其他连接')].flatMap((g,gi)=>Array.from({length:[10,9,5][gi]},(_,i)=>
    ({id:`mock-${gi}-${i}`,name:$t('模拟连接 {0}-{1}', [gi+1, i+1]),kind:'mysql',group:g,host:'127.0.0.1',port:3306}))),null,2))
const pasted = ref('')
const password = ref('')
const show = ref(false); const loading = ref(false)
const msg = ref(''); const msgOk = ref(false)
const fileInp = ref(null)
const summary = computed(()=>{
  if(!jsonText.value) return realEnv ? null : {groups:3,count:24}
  try{
    const arr = JSON.parse(jsonText.value)
    if(arr && !Array.isArray(arr) && arr.format==='lmdesk-export-encrypted') return { encrypted:true }
    if(!Array.isArray(arr)) return null
    return { groups:new Set(arr.map(a=>a.group||'未分组')).size, count:arr.length }
  }catch{ return null }
})
function pick(){ fileInp.value?.click() }
async function readFile(f){
  if(!f) return
  fileName.value = f.name; msg.value=''
  try{ jsonText.value = await f.text(); pasted.value='' }
  catch(e){ msgOk.value=false; msg.value=$t('读取文件失败：')+e }
}
function onPick(e){ readFile(e.target.files[0]) }
function onDrop(e){ readFile(e.dataTransfer.files[0]) }
function onPaste(){ jsonText.value = pasted.value.trim(); if(jsonText.value) fileName.value=''; msg.value='' }
async function doImport(){
  if(!jsonText.value) return
  msg.value=''
  // 先本地校验 JSON 形状（连接数组或加密信封），给明确报错
  try{
    const arr = JSON.parse(jsonText.value)
    const isEnvelope = arr && !Array.isArray(arr) && arr.format==='lmdesk-export-encrypted'
    if(!Array.isArray(arr) && !isEnvelope) throw new Error($t('顶层必须是连接数组或 lmdesk-export-encrypted 加密信封'))
  }catch(e){ msgOk.value=false; msg.value=$t('JSON 解析失败：')+e.message; return }
  if(!realEnv){
    if(summary.value?.encrypted && !password.value){
      msgOk.value=false; msg.value=$t('加密文件，需输入密码（浏览器模拟）'); return
    }
    loading.value=true
    setTimeout(()=>{ loading.value=false; msgOk.value=true
      msg.value=$t('导入成功（浏览器模拟，未写入连接库），共 {0} 个连接', [summary.value?.count ?? 0])
      emit('imported', summary.value?.count ?? 0) },600)
    return
  }
  loading.value=true
  try{
    const n = await invoke('asset_import',{json:jsonText.value,password:password.value||null})
    msgOk.value=true; msg.value=$t('导入成功，共 {0} 个连接已合并到连接库（按 id 覆盖）', [n])
    emit('imported', n)
  }catch(e){ msgOk.value=false; msg.value=friendlyError(e) } // 后端中文错误原样展示（密码错/需密码等）
  finally{ loading.value=false }
}
</script>
<style scoped>
.drop{border:1.5px dashed var(--border);border-radius:10px;padding:22px 16px;text-align:center;cursor:pointer;transition:.15s}
.drop:hover{border-color:var(--primary);background:var(--primary-soft)}
.drop.has{border-style:solid;border-color:var(--border-soft);background:var(--surface-2)}
.fname{margin-top:8px;font-weight:550;word-break:break-all}.tip{font-size:12px;margin-top:3px}
.summary{display:flex;align-items:center;gap:6px;flex-wrap:wrap;background:var(--surface-2);border:1px solid var(--border-soft);
  border-radius:8px;padding:8px 12px;margin-bottom:14px;font-size:12.5px;color:var(--muted)}
.summary b{color:var(--text)}.dot{opacity:.5}.enc{margin-left:auto;display:inline-flex;gap:3px;align-items:center}
.pw{display:flex;gap:4px;align-items:center}
.msg{display:flex;gap:7px;align-items:flex-start;border-radius:6px;padding:8px 10px;font-size:12.5px;line-height:1.55}
.msg.ok{color:var(--success);background:rgba(46,158,91,.1)}
.msg.err{color:var(--danger);background:rgba(214,69,69,.09)}
.spin{animation:sp 1s linear infinite}@keyframes sp{to{transform:rotate(360deg)}}
.hx-btn:disabled{opacity:.45;cursor:not-allowed}
.paste{width:100%;resize:vertical;font-family:monospace;font-size:12px;padding:8px}
</style>
