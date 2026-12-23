<template>
  <div>
    <div class="sc-section"><v-icon size="16">mdi-sitemap-outline</v-icon>{{ $t('动作 / 流水线') }}
      <span class="sc-tag">{{ $t('{0} 步', [spec.steps.length]) }}</span></div>
    <p class="sc-hint" style="margin-bottom:10px">
      {{ $t('步骤按序执行，同并行组并发；拖动手柄排序，点开配置动作参数') }}</p>
    <div class="es-list">
      <template v-for="(step,i) in spec.steps" :key="step.id">
        <div v-if="i>0" class="es-link"><v-icon size="14">mdi-arrow-down</v-icon>
          <span v-if="step.parallel_group && step.parallel_group===spec.steps[i-1].parallel_group"
                class="sc-tag">{{ $t('并行组 {0}', [step.parallel_group]) }}</span></div>
        <div class="es-card sc-card sc-rise" :style="{'--i':i}"
             :class="{'sc-dragging':dragIndex===i,'sc-drag-over':overIndex===i && dragIndex!==i}"
             draggable="true" @dragstart="dragIndex=i" @dragend="dragIndex=-1;overIndex=-1"
             @dragover.prevent="overIndex=i" @drop.prevent="drop(i)">
          <div class="es-head" @click="expanded = expanded===step.id ? '' : step.id">
            <v-icon size="16" class="es-grip" :title="$t('拖拽排序')">mdi-dots-vertical</v-icon>
            <span class="es-seq">{{ i+1 }}</span>
            <v-icon size="16" :color="actionOf(step.action).danger ? 'var(--danger)' : 'var(--primary)'">
              {{ actionOf(step.action).icon }}</v-icon>
            <span class="es-name">{{ step.name || $t(actionOf(step.action).label) }}</span>
            <span v-if="actionOf(step.action).danger" class="sc-tag danger">{{ $t('危险动作') }}</span>
            <span v-if="step.condition!=='success'" class="sc-tag">{{ $t(conditionLabel(step.condition)) }}</span>
            <span v-if="step.parallel_group" class="sc-tag">{{ $t('并行 {0}', [step.parallel_group]) }}</span>
            <button class="lm-icon-btn" :title="$t('复制步骤')" @click.stop="duplicate(i)">
              <v-icon size="14">mdi-content-copy</v-icon></button>
            <button class="lm-icon-btn" :title="$t('删除步骤')" @click.stop="remove(i)">
              <v-icon size="14">mdi-delete-outline</v-icon></button>
            <v-icon size="16" class="es-chev" :class="{open:expanded===step.id}">mdi-chevron-down</v-icon>
          </div>
          <div v-if="expanded===step.id" class="es-body">
            <div class="sc-grid2">
              <LmField :label="$t('步骤名称')"><input v-model="step.name" class="lm-input"
                :placeholder="$t(actionOf(step.action).label)"></LmField>
              <LmField :label="$t('动作类型')">
                <select v-model="step.action" class="lm-input" @change="step.config={}">
                  <optgroup v-for="g in ACTION_GROUPS" :key="g" :label="$t(g)">
                    <option v-for="a in ACTION_TYPES.filter(x=>x.group===g)" :key="a.v" :value="a.v">
                      {{ $t(a.label) }}</option>
                  </optgroup>
                </select></LmField>
            </div>
            <div class="sc-grid2">
              <LmField v-for="fld in actionOf(step.action).fields" :key="fld.k" :label="$t(fld.label)">
                <select v-if="fld.type==='select'" v-model="step.config[fld.k]" class="lm-input">
                  <option v-for="o in fld.options" :key="o.v" :value="o.v">{{ $t(o.l) }}</option></select>
                <label v-else-if="fld.type==='check'" class="es-check">
                  <input v-model="step.config[fld.k]" type="checkbox">{{ $t('开启') }}</label>
                <textarea v-else-if="fld.type==='area'" v-model="step.config[fld.k]" rows="3"
                  class="lm-input" :class="{mono:fld.mono}" :placeholder="fld.ph ? $t(fld.ph) : ''"></textarea>
                <input v-else v-model="step.config[fld.k]" class="lm-input" :class="{mono:fld.mono}"
                  :type="fld.type==='num' ? 'number' : 'text'" :placeholder="fld.ph ? $t(fld.ph) : ''">
              </LmField>
            </div>
            <div class="sc-section" style="margin-top:6px"><v-icon size="15">mdi-cog-outline</v-icon>{{ $t('步骤策略') }}</div>
            <div class="sc-grid3">
              <LmField :label="$t('执行条件')" :hint="$t('上一步结果满足才执行')">
                <select v-model="step.condition" class="lm-input">
                  <option value="success">{{ $t('上一步成功') }}</option>
                  <option value="failure">{{ $t('上一步失败') }}</option>
                  <option value="always">{{ $t('总是执行') }}</option></select></LmField>
              <LmField :label="$t('并行组')" :hint="$t('同组并发，留空串行')">
                <input v-model="step.parallel_group" class="lm-input" :placeholder="$t('如：A')"></LmField>
              <LmField :label="$t('失败回滚步骤')">
                <select v-model="step.rollback" class="lm-input">
                  <option value="">{{ $t('无') }}</option>
                  <option v-for="s in spec.steps.filter(x=>x.id!==step.id)" :key="s.id" :value="s.id">
                    {{ s.name || $t(actionOf(s.action).label) }}</option></select></LmField>
              <LmField :label="$t('单步超时（秒）')" :hint="$t('0 为默认 600 秒')"><input v-model.number="step.timeout_secs" type="number" min="0" class="lm-input"></LmField>
              <LmField :label="$t('失败重试次数')"><input v-model.number="step.retry_count" type="number" min="0" class="lm-input"></LmField>
            </div>
            <div class="sc-grid2">
              <LmField :label="$t('变量提取：变量名')" :hint="$t('后续步骤以双花括号 steps.变量名 引用')">
                <input v-model="step.extract.var" class="lm-input mono" :placeholder="$t('如：backup_path')"></LmField>
              <LmField :label="$t('变量提取：JSON 路径/正则')">
                <input v-model="step.extract.path" class="lm-input mono" placeholder="$.data.path"></LmField>
            </div>
          </div>
        </div>
      </template>
      <div v-if="!spec.steps.length" class="sc-empty">{{ $t('暂无步骤，添加第一个动作') }}</div>
    </div>
    <div class="es-add">
      <select v-model="newAction" class="lm-input" style="width:auto;flex:1">
        <optgroup v-for="g in ACTION_GROUPS" :key="g" :label="$t(g)">
          <option v-for="a in ACTION_TYPES.filter(x=>x.group===g)" :key="a.v" :value="a.v">{{ $t(a.label) }}</option>
        </optgroup>
      </select>
      <button class="lm-btn primary" @click="add"><v-icon size="15">mdi-plus</v-icon>{{ $t('添加步骤') }}</button>
      <button class="lm-btn" @click="addApproval">
        <v-icon size="15">mdi-clipboard-check-outline</v-icon>{{ $t('插入审批步') }}</button>
    </div>
  </div>
</template>
<script setup>
// 编辑器-流水线：步骤增删/拖拽排序/复制、动作类型全集动态表单、
// 条件/并行组/单步超时重试/变量提取/回滚/审批步。
import { computed, ref } from 'vue'
import './schedule.css'
import LmField from '../shared/LmField.vue'
import { emptyStep } from '../../api/schedule.js'
import { ACTION_TYPES, ACTION_GROUPS, actionOf } from './schedule-meta.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ draft: { type: Object, required: true } })
const spec = computed(() => props.draft.payload.spec)
const expanded = ref(spec.value.steps[0]?.id || '')
const newAction = ref('local_command')
const dragIndex = ref(-1), overIndex = ref(-1)
const conditionLabel = (c) => ({ failure: '失败时执行', always: '总是执行' }[c] || '成功后执行')

function add() {
  const step = emptyStep(newAction.value)
  spec.value.steps.push(step)
  expanded.value = step.id
}
function addApproval() {
  const step = emptyStep('approval')
  step.name = $t('等待审批')
  spec.value.steps.push(step)
  expanded.value = step.id
}
function duplicate(i) {
  const copy = JSON.parse(JSON.stringify(spec.value.steps[i]))
  copy.id = emptyStep().id
  copy.name = (copy.name || $t(actionOf(copy.action).label)) + $t('（副本）')
  spec.value.steps.splice(i + 1, 0, copy)
}
function remove(i) { spec.value.steps.splice(i, 1) }
function drop(to) {
  const from = dragIndex.value
  dragIndex.value = -1; overIndex.value = -1
  if (from < 0 || from === to) return
  const [moved] = spec.value.steps.splice(from, 1)
  spec.value.steps.splice(to, 0, moved)
}
</script>
<style scoped>
.es-list{display:flex;flex-direction:column}
.es-link{display:flex;align-items:center;gap:6px;padding:2px 0 2px 26px;color:var(--muted)}
.es-card{overflow:hidden}
.es-head{display:flex;align-items:center;gap:7px;padding:9px 10px;cursor:pointer}
.es-head:hover{background:var(--hover)}
.es-grip{color:var(--muted);cursor:grab}
.es-seq{width:20px;height:20px;border-radius:50%;background:var(--primary-soft);color:var(--primary);
  font-size:11px;font-weight:700;display:inline-flex;align-items:center;justify-content:center;flex:none}
.es-name{flex:1;min-width:0;font-weight:600;font-size:12.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.es-chev{color:var(--muted);transition:transform .2s ease}
.es-chev.open{transform:rotate(180deg)}
.es-body{padding:12px 14px 4px;border-top:1px solid var(--border-soft)}
.es-check{display:flex;align-items:center;gap:6px;height:30px;cursor:pointer}
.es-add{display:flex;gap:6px;margin-top:14px}
</style>
