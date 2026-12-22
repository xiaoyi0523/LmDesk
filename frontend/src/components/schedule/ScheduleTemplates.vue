<template>
  <div class="st">
    <div class="st-tools">
      <div class="sc-search" style="width:220px">
        <v-icon size="15">mdi-magnify</v-icon>
        <input v-model="query" class="lm-input" :placeholder="$t('搜索模板')">
      </div>
      <span class="sp"></span>
      <button class="lm-btn" @click="openExport"><v-icon size="15">mdi-export</v-icon>{{ $t('导出 JSON') }}</button>
      <button class="lm-btn" @click="dialog='import'"><v-icon size="15">mdi-import</v-icon>{{ $t('导入 JSON') }}</button>
      <button class="lm-btn" @click="openCrontab"><v-icon size="15">mdi-console</v-icon>crontab</button>
    </div>

    <div class="sc-section"><v-icon size="16">mdi-clipboard-text-outline</v-icon>{{ $t('任务另存为模板') }}</div>
    <div class="st-save">
      <select v-model="saveTaskId" class="lm-input" style="width:auto;flex:1">
        <option value="">{{ $t('选择已有任务') }}</option>
        <option v-for="t in tasks" :key="t.id" :value="t.id">{{ t.name }}</option>
      </select>
      <input v-model="saveName" class="lm-input" style="flex:1" :placeholder="$t('模板名称（留空用任务名）')">
      <button class="lm-btn primary" :disabled="!saveTaskId" @click="saveTemplate">
        <v-icon size="15">mdi-content-save-outline</v-icon>{{ $t('另存为模板') }}</button>
    </div>

    <div v-if="loading" class="sc-empty">{{ $t('正在加载…') }}</div>
    <div v-else class="st-grid">
      <div v-for="(tpl,i) in filtered" :key="tpl.id" class="st-card sc-card hoverable sc-rise" :style="{'--i':i}">
        <div class="st-card-head">
          <v-icon size="18" color="var(--primary)">{{ tplIcon(tpl) }}</v-icon>
          <span class="st-card-name">{{ tpl.name }}</span>
          <span class="sc-tag" :class="tpl.builtin ? '' : 'ok'">{{ tpl.builtin ? $t('内置') : $t('我的') }}</span>
        </div>
        <p class="st-card-desc">{{ tpl.desc || scheduleSummary(tpl.schedule) }}</p>
        <div class="st-card-meta">
          <span class="sc-tag">{{ scheduleSummary(tpl.schedule) }}</span>
          <span class="sc-tag">{{ $t(actionOf(firstAction(tpl)).label) }}</span>
        </div>
        <button class="lm-btn primary st-use" @click="emit('use-template', tpl)">
          <v-icon size="15">mdi-plus</v-icon>{{ $t('用此模板新建') }}</button>
      </div>
      <div v-if="!filtered.length" class="sc-empty">{{ $t('没有匹配的模板') }}</div>
    </div>

    <LmDialog v-if="dialog" :title="dialogTitle" :width="640" @close="dialog=''">
      <p class="sc-hint" style="margin-bottom:10px">{{ dialogHint }}</p>
      <textarea v-model="dialogText" rows="14" class="lm-input mono" style="height:auto"></textarea>
      <template #footer>
        <button class="lm-btn" @click="dialog=''">{{ $t('关闭') }}</button>
        <button v-if="dialog==='export' || dialog==='crontab'" class="lm-btn" @click="copyText">
          <v-icon size="15">mdi-content-copy</v-icon>{{ $t('复制') }}</button>
        <button v-if="dialog==='import'" class="lm-btn primary" @click="doImport">{{ $t('导入') }}</button>
        <button v-if="dialog==='crontab'" class="lm-btn primary" @click="doCrontabImport">
          {{ $t('从文本导入为任务') }}</button>
      </template>
    </LmDialog>
  </div>
</template>
<script setup>
// 模板子页：内置/用户模板列表、任务另存为模板、JSON 导入导出、
// crontab 文本导入导出（密钥不导出，导入后需重填）。
import { computed, onMounted, ref } from 'vue'
import './schedule.css'
import LmDialog from '../shared/LmDialog.vue'
import { scheduleTemplates, scheduleTemplateSave, scheduleExport, scheduleImport,
  scheduleUpsert, scheduleSummary } from '../../api/schedule.js'
import { actionOf, tasksToCrontab, parseCrontab } from './schedule-meta.js'
import { friendlyError } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ tasks: { type: Array, default: () => [] } })
const emit = defineEmits(['toast', 'use-template', 'refresh'])
const templates = ref([]), loading = ref(true), query = ref('')
const saveTaskId = ref(''), saveName = ref('')
const dialog = ref(''), dialogText = ref('')
const filtered = computed(() => templates.value.filter(t =>
  !query.value.trim() || `${t.name} ${t.desc || ''}`.includes(query.value.trim())))
const firstAction = (tpl) => tpl.schedule?.payload?.spec?.steps?.[0]?.action || 'local_command'
const tplIcon = (tpl) => actionOf(firstAction(tpl)).icon
const dialogTitle = computed(() => ({ export: $t('导出任务 JSON'), import: $t('导入任务 JSON'),
  crontab: 'crontab' }[dialog.value] || ''))
const dialogHint = computed(() => ({
  export: $t('密钥不导出，导入后需重新填写'),
  import: $t('粘贴导出的 JSON，任务将以新任务导入'),
  crontab: $t('上方为当前任务的 crontab 表达；也可粘贴系统 crontab 文本导入为任务'),
}[dialog.value] || ''))

async function load() {
  loading.value = true
  try { templates.value = await scheduleTemplates() || [] }
  catch (e) { emit('toast', friendlyError(e)) }
  finally { loading.value = false }
}
async function saveTemplate() {
  try {
    await scheduleTemplateSave(saveTaskId.value, saveName.value.trim())
    emit('toast', $t('已另存为模板'))
    saveName.value = ''
    load()
  } catch (e) { emit('toast', friendlyError(e)) }
}
async function openExport() {
  try { dialogText.value = await scheduleExport([]); dialog.value = 'export' }
  catch (e) { emit('toast', friendlyError(e)) }
}
function openCrontab() { dialogText.value = tasksToCrontab(props.tasks); dialog.value = 'crontab' }
async function copyText() {
  try { await navigator.clipboard.writeText(dialogText.value); emit('toast', $t('已复制')) }
  catch { emit('toast', $t('复制失败，请手动选择复制')) }
}
async function doImport() {
  try {
    const r = await scheduleImport(dialogText.value)
    emit('toast', $t('已导入 {0} 个任务', [r?.imported ?? 0]))
    dialog.value = ''; emit('refresh')
  } catch (e) { emit('toast', friendlyError(e)) }
}
async function doCrontabImport() {
  const drafts = parseCrontab(dialogText.value)
  if (!drafts.length) { emit('toast', $t('未解析到 crontab 行')); return }
  try {
    for (const d of drafts) await scheduleUpsert(d)
    emit('toast', $t('已导入 {0} 个任务', [drafts.length]))
    dialog.value = ''; emit('refresh')
  } catch (e) { emit('toast', friendlyError(e)) }
}
onMounted(load)
defineExpose({ refresh: load })
</script>
<style scoped>
.st{height:100%;overflow:auto;padding:14px}
.st-tools{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin-bottom:16px}
.sp{flex:1}
.st-save{display:flex;gap:8px;margin-bottom:20px;max-width:760px}
.st-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(240px,1fr));gap:12px}
.st-card{padding:14px;display:flex;flex-direction:column;gap:8px}
.st-card-head{display:flex;align-items:center;gap:7px}
.st-card-name{flex:1;min-width:0;font-weight:650;font-size:13px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.st-card-desc{color:var(--muted);font-size:12px;line-height:1.6;margin:0;flex:1}
.st-card-meta{display:flex;gap:6px;flex-wrap:wrap}
.st-use{justify-content:center}
</style>
