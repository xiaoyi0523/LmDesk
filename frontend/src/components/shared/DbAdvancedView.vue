<template>
  <div class="adv-view">
    <div class="adv-head">
      <button class="lm-btn ghost sm" @click="$emit('back')">
        <v-icon size="14">mdi-arrow-left</v-icon>{{ $t('返回上一级') }}</button>
      <b class="adv-title">{{ $t('数据库高级功能') }}</b>
      <span class="lm-tag"><v-icon size="12">mdi-database-outline</v-icon>{{ payload?.asset?.name || $t('当前连接') }}</span>
      <span v-if="payload?.database" class="lm-tag">{{ payload.database }}</span>
      <span v-if="payload?.dialect" class="lm-tag">{{ payload.dialect }}</span>
    </div>
    <div class="adv-tabs">
      <button v-for="sec in TABS" :key="sec.key" class="adv-tab"
        :class="{ on: section === sec.key }" @click="section = sec.key">
        <v-icon size="13">{{ sec.icon }}</v-icon>{{ sec.label }}
        <span v-if="sec.key === 'problems' && payload?.problems?.length" class="badge">
          {{ payload.problems.length }}</span>
      </button>
    </div>
    <div class="adv-body">
      <QueryBuilder v-if="section === 'builder'" embedded
        :tables="payload?.tables || []" :relations="payload?.relations || []"
        :dialect="payload?.dialect || ''" :initial-sql="payload?.initialSql || ''"
        @execute="onExecute" @save="onSave" @close="$emit('back')" />
      <SqlProblemsPanel v-else-if="section === 'problems'" class="problems-full"
        :problems="payload?.problems || []" :sql="payload?.initialSql || ''"
        @jump="onJump" @apply-fix="onFix" @close="$emit('back')" />
      <DbAdvancedDialog v-else embedded hide-tabs :initial-tab="section"
        :asset="payload?.asset" :database="payload?.database || ''"
        :tables="payload?.tables || []" :objects="payload?.objects || []"
        :dialect="payload?.dialect || ''" @close="$emit('back')" />
    </div>
  </div>
</template>
<script setup>
import { ref, computed, watch } from 'vue'
import QueryBuilder from './QueryBuilder.vue'
import DbAdvancedDialog from './DbAdvancedDialog.vue'
import SqlProblemsPanel from './SqlProblemsPanel.vue'
import { getDbAdvancedPayload } from '../../api/db-advanced-tab.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  asset: { type: Object, default: null },
  tab: { type: Object, default: null },
})
const emit = defineEmits(['back'])

const payload = computed(() => getDbAdvancedPayload(props.tab?.assetId || props.asset?.id))
const TABS = computed(() => [
  { key: 'builder', label: $t('查询构建器'), icon: 'mdi-table-plus' },
  { key: 'problems', label: $t('问题'), icon: 'mdi-alert-circle-outline' },
  { key: 'rename', label: $t('查找引用与重命名'), icon: 'mdi-rename-outline' },
  { key: 'deps', label: $t('依赖分析'), icon: 'mdi-graph-outline' },
  { key: 'model', label: $t('数据库模型'), icon: 'mdi-database-outline' },
  { key: 'git', label: 'Git', icon: 'mdi-github' },
])
const section = ref(payload.value?.section || 'builder')
// 同一标签再次从查询页打开时跳到指定分区
watch(() => payload.value?.section, (s) => { if (s) section.value = s })

function onExecute(sqlText) {
  payload.value?.onExecute?.(sqlText)
  emit('back')
}
function onSave(sqlText) { payload.value?.onSave?.(sqlText) }
function onJump(start, problem) {
  payload.value?.onJump?.(start, problem)
  emit('back')
}
function onFix(problem) { payload.value?.onFix?.(problem) }
</script>
<style scoped>
.adv-view{display:flex;flex-direction:column;height:100%;min-height:0;padding:10px 14px;gap:8px;box-sizing:border-box}
.adv-head{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.adv-title{font-size:15px}
.lm-btn.sm{padding:3px 10px;font-size:12.5px}
.adv-tabs{display:flex;gap:2px;border-bottom:1px solid var(--border-soft, rgba(128,128,128,.25));flex-wrap:wrap}
.adv-tab{border:0;background:none;padding:7px 12px;font-size:12.5px;cursor:pointer;
  color:var(--muted);border-bottom:2px solid transparent;display:flex;align-items:center;gap:5px}
.adv-tab.on{color:var(--text);border-bottom-color:var(--primary);font-weight:600}
.badge{padding:0 5px;border-radius:8px;background:var(--danger,#c62828);color:#fff;font-size:10.5px}
.adv-body{flex:1;min-height:0;overflow:auto;display:flex;flex-direction:column}
.problems-full{max-height:none;flex:1}
</style>
