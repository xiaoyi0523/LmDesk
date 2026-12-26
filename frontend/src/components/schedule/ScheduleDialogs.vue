<template>
  <LmDialog :title="title" :width="mode==='versions' ? 720 : 620" @close="emit('close')"
    @confirm="mode==='diff' && emit('confirm-save')">
    <!-- 版本历史：diff 回滚 -->
    <template v-if="mode==='versions'">
      <div v-if="loading" class="sc-empty">{{ $t('正在加载…') }}</div>
      <div v-else-if="!versions.length" class="sc-empty">{{ $t('暂无版本记录') }}</div>
      <div v-for="(v,i) in versions" :key="v.version" class="sd-ver sc-card sc-rise" :style="{'--i':i}">
        <div class="sd-ver-head">
          <span class="sc-tag">v{{ v.version }}</span>
          <span class="mono muted">{{ fmtTime(v.at) }}</span>
          <span>{{ $t(v.note || '') }}</span>
          <span class="sp"></span>
          <button class="lm-btn" @click="diffVersion = diffVersion===v.version ? null : v.version">
            <v-icon size="14">mdi-compare-horizontal</v-icon>{{ $t('与当前对比') }}</button>
          <button class="lm-btn" @click="rollback(v)">
            <v-icon size="14">mdi-restore</v-icon>{{ $t('回滚到此版本') }}</button>
        </div>
        <div v-if="diffVersion===v.version" class="sd-diff">
          <div v-if="!versionDiff(v).length" class="sc-hint">{{ $t('与当前版本无差异') }}</div>
          <div v-for="row in versionDiff(v)" :key="row.label" class="sd-diff-row">
            <span class="sd-diff-l">{{ $t(row.label || '') }}</span>
            <span class="sc-diff-from">{{ row.from || '—' }}</span>
            <v-icon size="13">mdi-arrow-right</v-icon>
            <span class="sc-diff-to">{{ row.to || '—' }}</span>
          </div>
        </div>
      </div>
    </template>

    <!-- 回收站 -->
    <template v-else-if="mode==='trash'">
      <div v-if="loading" class="sc-empty">{{ $t('正在加载…') }}</div>
      <div v-else-if="!trash.length" class="sc-empty">{{ $t('回收站是空的') }}</div>
      <div v-for="(t,i) in trash" :key="t.id" class="sd-row sc-rise" :style="{'--i':i}">
        <v-icon size="16" color="var(--muted)">mdi-trash-can-outline</v-icon>
        <span class="sd-row-name">{{ t.name }}</span>
        <span class="sc-tag">{{ scheduleSummary(t) }}</span>
        <button class="lm-btn" @click="restore(t)"><v-icon size="14">mdi-restore</v-icon>{{ $t('恢复') }}</button>
      </div>
    </template>

    <!-- 全局变量库 -->
    <template v-else-if="mode==='global'">
      <p class="sc-hint" style="margin-bottom:12px">
        {{ $t('所有任务可引用，任务变量可覆盖；密钥加密存储不回显') }}</p>
      <div v-for="(v,i) in globalVars" :key="i" class="sd-var-row sc-rise" :style="{'--i':i}">
        <input v-model="v.key" class="lm-input mono" :placeholder="$t('变量名')">
        <input v-model="v.value" class="lm-input mono" :type="v.secret ? 'password' : 'text'"
          :placeholder="$t('变量值')">
        <label class="sd-check"><input v-model="v.secret" type="checkbox">{{ $t('密钥') }}</label>
        <button class="lm-icon-btn" :title="$t('删除变量')" @click="globalVars.splice(i,1)">
          <v-icon size="14">mdi-delete-outline</v-icon></button>
      </div>
      <button class="lm-btn" @click="globalVars.push({key:'',value:'',secret:false})">
        <v-icon size="15">mdi-plus</v-icon>{{ $t('添加变量') }}</button>
    </template>

    <!-- 模拟运行结果 -->
    <template v-else-if="mode==='dry'">
      <div v-if="!dryResult" class="sc-empty">{{ $t('正在模拟…') }}</div>
      <template v-else>
        <div class="lm-msg" :class="dryResult.ok ? 'ok' : 'warn'" style="margin-bottom:12px">
          {{ dryResult.ok ? $t('校验通过，以下为将执行的内容（未真执行）') : $t('校验未通过') }}</div>
        <div class="sd-kv"><span>{{ $t('目标') }}</span>
          <b>{{ (dryResult.targets || []).join('、') || '—' }}</b></div>
        <div v-for="(s,i) in dryResult.steps || []" :key="i" class="sd-step sc-rise" :style="{'--i':i}">
          <v-icon size="15" :color="s.danger ? 'var(--danger)' : 'var(--primary)'">
            {{ actionOf(s.action).icon }}</v-icon>
          <span class="sd-row-name">{{ s.name }}</span>
          <span v-if="s.danger" class="sc-tag danger">{{ $t('危险步') }}</span>
          <span class="mono muted sd-preview">{{ s.preview }}</span>
        </div>
        <div v-for="w in dryResult.warnings || []" :key="w" class="lm-msg warn" style="margin-top:10px">{{ w }}</div>
      </template>
    </template>

    <!-- 变更预览 diff -->
    <template v-else-if="mode==='diff'">
      <p class="sc-hint" style="margin-bottom:12px">{{ $t('保存前确认以下变更') }}</p>
      <div v-if="!diffRows.length" class="sc-empty">{{ $t('没有变更') }}</div>
      <div v-for="(row,i) in diffRows" :key="row.label + i" class="sd-diff-block sc-rise" :style="{'--i':i}">
        <div class="sd-diff-row">
          <span class="sc-tag" :class="{ok:row.kind==='add',danger:row.kind==='del',warn:row.kind==='change'}">
            {{ $t({add:'新增',del:'删除',change:'变更'}[row.kind] || '变更') }}</span>
          <span class="sd-diff-l">{{ $t(row.label || '') }}</span>
          <span class="sc-diff-from">{{ row.from || '—' }}</span>
          <v-icon size="13">mdi-arrow-right</v-icon>
          <span class="sc-diff-to">{{ row.to || '—' }}</span>
        </div>
        <pre v-if="row.lines?.length" class="sd-lines mono"><span v-for="(l,j) in row.lines" :key="j"
          :class="'sd-line-' + l.kind">{{ l.kind==='add' ? '+ ' : l.kind==='del' ? '- ' : '  ' }}{{ l.text }}
</span></pre>
      </div>
    </template>

    <template #footer>
      <button class="lm-btn" @click="emit('close')">{{ $t('关闭') }}</button>
      <button v-if="mode==='global'" class="lm-btn primary" @click="saveGlobal">
        <v-icon size="15">mdi-content-save-outline</v-icon>{{ $t('保存变量') }}</button>
      <button v-if="mode==='diff'" class="lm-btn primary" @click="emit('confirm-save')">
        <v-icon size="15">mdi-check</v-icon>{{ $t('确认保存') }}</button>
    </template>
  </LmDialog>
</template>
<script setup>
// 自动化弹窗集：版本历史（diff/回滚）、回收站恢复、全局变量库、
// 模拟运行结果、保存前变更预览。mode 决定内容，父级 v-if 挂载。
import { computed, onMounted, ref } from 'vue'
import './schedule.css'
import LmDialog from '../shared/LmDialog.vue'
import { scheduleVersions, scheduleRollback, scheduleTrashList, scheduleTrashRestore,
  scheduleGlobalVarsGet, scheduleGlobalVarsSet, scheduleSummary, fmtTime } from '../../api/schedule.js'
import { actionOf, diffSchedules } from './schedule-meta.js'
import { friendlyError } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ mode: { type: String, required: true },
  task: { type: Object, default: null }, diffRows: { type: Array, default: () => [] },
  dryResult: { type: Object, default: null } })
const emit = defineEmits(['close', 'toast', 'refresh', 'confirm-save'])
const loading = ref(true)
const versions = ref([]), trash = ref([]), globalVars = ref([])
const diffVersion = ref(null)
const title = computed(() => ({
  versions: $t('版本历史 · {0}', [props.task?.name || '']),
  trash: $t('回收站'), global: $t('全局变量库'),
  dry: $t('模拟运行'), diff: $t('变更预览'),
}[props.mode] || ''))
const versionDiff = (v) => diffSchedules(v.schedule, props.task)

async function load() {
  loading.value = true
  try {
    if (props.mode === 'versions') versions.value = (await scheduleVersions(props.task.id) || []).slice().reverse()
    else if (props.mode === 'trash') trash.value = await scheduleTrashList() || []
    else if (props.mode === 'global') globalVars.value = await scheduleGlobalVarsGet() || []
  } catch (e) { emit('toast', friendlyError(e)) }
  finally { loading.value = false }
}
async function rollback(v) {
  try {
    await scheduleRollback(props.task.id, v.version)
    emit('toast', $t('已回滚到 v{0}', [v.version]))
    emit('refresh'); emit('close')
  } catch (e) { emit('toast', friendlyError(e)) }
}
async function restore(t) {
  try {
    await scheduleTrashRestore(t.id)
    emit('toast', $t('已恢复「{0}」', [t.name]))
    await load(); emit('refresh')
  } catch (e) { emit('toast', friendlyError(e)) }
}
async function saveGlobal() {
  try {
    await scheduleGlobalVarsSet(globalVars.value.filter(v => v.key.trim()))
    emit('toast', $t('全局变量已保存'))
    emit('close')
  } catch (e) { emit('toast', friendlyError(e)) }
}
onMounted(load)
</script>
<style scoped>
.sp{flex:1}
.sd-ver{padding:10px 12px;margin-bottom:8px}
.sd-ver-head{display:flex;align-items:center;gap:8px;font-size:12.5px}
.sd-diff{margin-top:10px;border-top:1px dashed var(--border-soft);padding-top:10px}
.sd-diff-row{display:flex;align-items:center;gap:10px;padding:5px 0;font-size:12.5px}
.sd-diff-l{width:110px;flex:none;color:var(--muted)}
.sd-row{display:flex;align-items:center;gap:8px;padding:8px 6px;border-radius:6px;font-size:12.5px}
.sd-row:hover{background:var(--hover)}
.sd-row-name{flex:1;min-width:0;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.sd-var-row{display:flex;align-items:center;gap:8px;margin-bottom:8px}
.sd-var-row .lm-input{flex:1}
.sd-check{display:inline-flex;align-items:center;gap:5px;cursor:pointer;font-size:12.5px}
.sd-lines{margin:2px 0 6px 118px;padding:6px 8px;border-radius:6px;
  background:var(--surface-2);font-size:11px;white-space:pre-wrap;word-break:break-all}
.sd-line-add{color:var(--success)}
.sd-line-del{color:var(--danger);text-decoration:line-through}
.sd-kv{display:flex;gap:10px;font-size:12.5px;margin-bottom:12px}
.sd-kv span{color:var(--muted)}
.sd-step{display:flex;align-items:center;gap:8px;padding:7px 6px;border-radius:6px;font-size:12.5px}
.sd-step:hover{background:var(--hover)}
.sd-preview{max-width:300px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;font-size:11.5px}
</style>
