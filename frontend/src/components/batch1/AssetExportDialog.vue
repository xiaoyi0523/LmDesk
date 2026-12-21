<template>
  <HxDialog v-model="open" :title="$t('连接配置导出')" :width="460" :preview="preview" @close="emit('close')">
    <div class="summary">
      <div class="srow"><v-icon size="16">mdi-folder-outline</v-icon>{{ $t('连接分组') }}<span class="v">{{ $t('{0} 个', [groupCount]) }}</span></div>
      <div class="srow"><v-icon size="16">mdi-database-outline</v-icon>{{ $t('连接') }}<span class="v">{{ $t('{0} 个', [assetCount]) }}</span></div>
      <div class="srow"><v-icon size="16">mdi-file-outline</v-icon>{{ $t('导出文件') }}<span class="v mono">{{ $t('LmDesk-配置.json') }}</span></div>
    </div>
    <div v-if="err" class="err"><v-icon size="16">mdi-alert-circle-outline</v-icon>{{ err }}
      <button class="hx-btn" @click="loadExport">{{ $t('重试') }}</button></div>
    <HxField v-if="jsonText" :label="$t('导出 JSON')" :hint="realEnv&&password?$t('当前预览为明文，下载/复制时将带密码重新取加密 JSON'):$t('含明文密码，请妥善保管')">
      <textarea ref="jsonEl" class="hx-input json" rows="7" readonly :value="jsonText"></textarea>
    </HxField>
    <HxField :label="$t('加密密码(非必填)')" :hint="realEnv?$t('设置后导出文件将用该密码真加密，导入时需输入相同密码；留空则导出明文 JSON（含明文密码，请妥善保管）'):$t('浏览器模拟：密码不会真加密；桌面版设置后导出文件将真加密，导入时需输入相同密码')">
      <div class="pw">
        <input v-model="password" class="hx-input" :type="show?'text':'password'" :placeholder="$t('留空表示不加密')" />
        <button class="hx-icon-btn" :title="show?$t('隐藏'):$t('显示')" @click="show=!show">
          <v-icon size="16">{{ show?'mdi-eye-off':'mdi-eye' }}</v-icon></button>
      </div>
    </HxField>
    <HxField v-if="password" :label="$t('确认加密密码')" :hint="mismatch?$t('两次输入的密码不一致'):''">
      <input v-model="confirm" class="hx-input" type="password" :placeholder="$t('再次输入加密密码')" />
    </HxField>
    <div v-if="done" class="ok"><v-icon size="16">mdi-check-circle</v-icon>{{ done }}</div>
    <template #footer>
      <button class="hx-btn" @click="open=false">{{ $t('取消') }}</button>
      <button class="hx-btn" :disabled="mismatch||!jsonText||busy" @click="copyJson"><v-icon size="15">mdi-content-copy</v-icon>{{ $t('复制 JSON') }}</button>
      <button class="hx-btn primary" :disabled="mismatch||!jsonText||busy" @click="doExport">
        <v-icon size="15">mdi-export</v-icon>{{ $t('下载导出') }}</button>
    </template>
  </HxDialog>
</template>
<script setup>
import { friendlyError } from '../../utils/errors.js'
import { ref, computed, onMounted } from 'vue'
import HxDialog from '../shared/HxDialog.vue'
import HxField from '../shared/HxField.vue'
import { assetGroups, allAssets } from '../../mock/data.js'
import { inTauriEnv, invoke } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'
defineProps({ asset:Object, preview:Boolean })
const emit = defineEmits(['close','exported'])
const realEnv = inTauriEnv()
const open = ref(true); const password = ref(''); const confirm = ref(''); const show = ref(false)
const done = ref(''); const err = ref(''); const jsonText = ref(''); const jsonEl = ref(null); const busy = ref(false)
const mismatch = computed(()=>!!password.value && confirm.value!==password.value)
const parsed = computed(()=>{ try{ const a=JSON.parse(jsonText.value); return Array.isArray(a)?a:null }catch{ return null } })
const assetCount = computed(()=> parsed.value ? parsed.value.length : allAssets.length)
const groupCount = computed(()=> parsed.value ? new Set(parsed.value.map(a=>a.group||'未分组')).size : assetGroups.length)
async function loadExport(){
  err.value=''; done.value=''
  if(!realEnv){
    // 浏览器预览：用模拟连接拼一份同形状 JSON，可复制/下载但不含真数据
    jsonText.value = JSON.stringify(assetGroups.flatMap(g=>g.assets.map(a=>({id:String(a.id),name:a.name,kind:a.type,group:g.name,host:a.host,port:a.port||null,username:a.user||null}))),null,2)
    return
  }
  try{ jsonText.value = await invoke('asset_export',{password:null}) }
  catch(e){ err.value=$t('导出失败：')+friendlyError(e) }
}
onMounted(loadExport)
/* 填了密码且在 Tauri 环境：带密码重新取加密 JSON；无密码走已加载的明文 */
async function resolveExportJson(){
  if(realEnv && password.value) return await invoke('asset_export',{password:password.value||null})
  return jsonText.value
}
async function copyJson(){
  if(mismatch.value) return
  err.value=''; busy.value=true
  let text
  try{ text = await resolveExportJson() }
  catch(e){ err.value=$t('加密导出失败：')+friendlyError(e); busy.value=false; return }
  busy.value=false
  try{
    await navigator.clipboard.writeText(text)
    done.value = realEnv && password.value ? $t('加密 JSON 已复制到剪贴板，导入时需输入加密密码') : $t('JSON 已复制到剪贴板')
  }catch{
    if(text!==jsonText.value){ err.value=$t('自动复制加密 JSON 失败，请改用下载导出'); return }
    jsonEl.value?.select(); done.value=$t('自动复制失败，已全选文本请手动复制')
  }
}
async function doExport(){
  if(mismatch.value) return
  err.value=''; busy.value=true
  let text
  try{ text = await resolveExportJson() }
  catch(e){ err.value=$t('加密导出失败：')+friendlyError(e); return }
  finally{ busy.value=false }
  const blob = new Blob([text],{type:'application/json'})
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href=url; a.download=$t('LmDesk-配置.json'); a.click()
  setTimeout(()=>URL.revokeObjectURL(url),2000)
  done.value = !realEnv ? $t('导出完毕（浏览器模拟数据，未真加密）')
    : password.value ? $t('加密导出完毕，文件已保存到下载目录，导入时需输入加密密码')
    : $t('导出完毕（明文），文件已保存到下载目录')
  emit('exported')
}
</script>
<style scoped>
.summary{background:var(--surface-2);border:1px solid var(--border-soft);border-radius:8px;padding:8px 12px;margin-bottom:14px}
.srow{display:flex;align-items:center;gap:8px;padding:5px 0;color:var(--muted)}
.srow .v{margin-left:auto;color:var(--text);font-weight:550}
.pw{display:flex;gap:4px;align-items:center}
.ok{display:flex;align-items:center;gap:6px;color:var(--success);background:rgba(46,158,91,.1);border-radius:6px;padding:8px 10px;font-size:12.5px}
.hx-btn:disabled{opacity:.45;cursor:not-allowed}
.json{width:100%;resize:vertical;font-family:monospace;font-size:11.5px;padding:8px}
.err{display:flex;align-items:center;gap:7px;color:var(--danger);background:rgba(214,69,69,.09);
  border-radius:6px;padding:8px 10px;font-size:12.5px;margin-bottom:12px}
.err .hx-btn{margin-left:auto}
</style>
