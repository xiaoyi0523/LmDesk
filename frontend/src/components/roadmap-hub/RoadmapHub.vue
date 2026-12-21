<template>
  <!-- 路线图面板枢纽：任务中心/操作审计（A）+ 诊断/告警/项目空间/巡检/AI（D）
       统一从顶栏进入；D 面板经 registry 懒加载，props 用当前连接与连接列表现读。 -->
  <div class="rh">
    <div class="rh-tabs">
      <button v-for="t in TABS" :key="t.key" class="rh-tab" :class="{ on: tab === t.key }"
        @click="tab = t.key">
        <v-icon size="14">{{ t.icon }}</v-icon>{{ $t(t.label) }}
      </button>
    </div>
    <div class="rh-body">
      <TaskCenterPanel v-if="tab === 'tasks'" />
      <AuditLogPanel v-else-if="tab === 'audit'" />
      <component v-else-if="panelComp" :is="panelComp" v-bind="panelProps" />
    </div>
  </div>
</template>
<script setup>
import { computed, defineAsyncComponent, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { asyncComponent } from '../../registry.js'
import '../roadmap-d/roadmap-d.css'

const TaskCenterPanel = defineAsyncComponent(
  () => import('../task-center/TaskCenterPanel.vue'))
const AuditLogPanel = defineAsyncComponent(
  () => import('../safety/AuditLogPanel.vue'))

const props = defineProps({
  // 当前标签连接（包装对象，含 raw）；诊断面板用 raw，空间面板用摘要列表
  asset: { type: Object, default: null },
  assets: { type: Array, default: () => [] },
  initialTab: { type: String, default: 'tasks' },
})
const TABS = [
  { key: 'tasks', label: '任务中心', icon: 'mdi-format-list-checks' },
  { key: 'audit', label: '操作审计', icon: 'mdi-history' },
  { key: 'diag', label: '性能诊断', icon: 'mdi-pulse' },
  { key: 'alert', label: '告警', icon: 'mdi-alert-circle-outline' },
  { key: 'space', label: '项目空间', icon: 'mdi-folder-outline' },
  { key: 'check', label: '项目巡检', icon: 'mdi-clipboard-text-outline' },
  { key: 'ai', label: 'AI 诊断', icon: 'mdi-creation-outline' },
]
const tab = ref(TABS.some(t => t.key === props.initialTab) ? props.initialTab : 'tasks')
const PANELS = { diag: 'DiagPanel', alert: 'AlertPanel', space: 'SpacePanel',
  check: 'CheckPanel', ai: 'AiInsightPanel' }
const panelComp = computed(() => asyncComponent(PANELS[tab.value]))
const panelProps = computed(() => {
  if (tab.value === 'diag') return { asset: props.asset?.raw || props.asset }
  if (tab.value === 'space') return { assets: props.assets.map(a => ({
    id: a.id, name: a.name, kind: a.type, host: a.host, port: a.port,
    database: a.raw?.database || '' })) }
  return {}
})
</script>
<style scoped>
.rh{display:flex;flex-direction:column;height:min(72vh,680px);font-size:12px;color:var(--text);margin:-2px 0}
.rh-tabs{display:flex;align-items:center;gap:2px;flex-wrap:wrap;padding:0 0 10px;border-bottom:1px solid var(--border-soft)}
.rh-tab{display:inline-flex;align-items:center;gap:5px;height:28px;padding:0 12px;border:0;border-radius:6px;background:transparent;color:var(--text-2);font-size:12px;cursor:pointer}
.rh-tab:hover{background:var(--hover);color:var(--text)}
.rh-tab.on{background:var(--hover);color:var(--text);font-weight:600}
.rh-body{flex:1;min-height:0;overflow:auto;padding-top:10px}
</style>
