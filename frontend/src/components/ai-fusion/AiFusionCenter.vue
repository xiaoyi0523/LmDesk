<template>
  <!-- AI 全域融合中心：早报 / 事故工作台 / 34 项模块 / 运行记录 / 知识库 / 模型控制台 -->
  <div class="af" :class="{ embedded }">
    <div class="af-head">
      <nav class="af-tabs">
        <button v-for="t in TABS" :key="t.key" class="af-tab" :class="{ on: tab === t.key }"
          @click="tab = t.key">
          <v-icon size="14">{{ t.icon }}</v-icon>{{ $t(t.label) }}</button>
      </nav>
      <span v-if="fusionIsMock()" class="af-chip">{{ $t('浏览器模拟') }}</span>
      <span style="flex:1"></span>
      <label class="af-row"><v-icon size="15" class="muted">mdi-link-variant</v-icon>
        <select v-model="selectedId" class="lm-input" style="width:190px" :title="$t('上下文连接')">
          <option value="">{{ $t('不指定连接') }}</option>
          <option v-for="a in assets" :key="a.id" :value="String(a.id)">
            {{ a.name }}（{{ a.type }}）</option>
        </select></label>
    </div>
    <div class="af-body">
      <template v-if="tab === 'overview'">
        <FusionBriefing ref="briefing" :assets="assets" :ask="ask" :action="action" />
        <FusionFlagships :assets="assets" :selected-asset="selectedAsset"
          :ask="ask" :jump="jump" :toast="toast" />
        <FusionModules :assets="assets" :selected-asset="selectedAsset"
          :ask="ask" :jump="jump" :action="action" :toast="toast" />
      </template>
      <FusionIncidents v-else-if="tab === 'incidents'" :assets="assets"
        :toast="toast" :action="action" :jump="jump" />
      <FusionRuns v-else-if="tab === 'runs'" :selected-asset="selectedAsset" :toast="toast" />
      <FusionKnowledge v-else-if="tab === 'knowledge'"
        :selected-asset="selectedAsset" :ask="ask" :toast="toast" />
      <FusionModelConsole v-else-if="tab === 'model'" :jump="jump" />
    </div>
  </div>
</template>
<script setup>
import { computed, defineAsyncComponent, ref, watch } from 'vue'
import { t as $t } from '../../locales/index.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { buildContext, contextLines, fusionIsMock } from '../../api/ai-fusion.js'
import './ai-fusion.css'

const FusionBriefing = defineAsyncComponent(() => import('./FusionBriefing.vue'))
const FusionFlagships = defineAsyncComponent(() => import('./FusionFlagships.vue'))
const FusionModules = defineAsyncComponent(() => import('./FusionModules.vue'))
const FusionIncidents = defineAsyncComponent(() => import('./FusionIncidents.vue'))
const FusionRuns = defineAsyncComponent(() => import('./FusionRuns.vue'))
const FusionKnowledge = defineAsyncComponent(() => import('./FusionKnowledge.vue'))
const FusionModelConsole = defineAsyncComponent(() => import('./FusionModelConsole.vue'))

const props = defineProps({
  asset: { type: Object, default: null },
  assets: { type: Array, default: () => [] },
  initialTab: { type: String, default: 'overview' },
  embedded: { type: Boolean, default: false },
})
const emit = defineEmits(['toast', 'navigate', 'open-hub'])
const TABS = [
  { key: 'overview', label: '总览', icon: 'mdi-view-dashboard-outline' },
  { key: 'incidents', label: '事故工作台', icon: 'mdi-bell-alert-outline' },
  { key: 'runs', label: '运行记录', icon: 'mdi-timeline-clock-outline' },
  { key: 'knowledge', label: '知识库', icon: 'mdi-book-open-outline' },
  { key: 'model', label: '模型控制台', icon: 'mdi-brain' },
]
const tab = ref(TABS.some(t => t.key === props.initialTab) ? props.initialTab : 'overview')
watch(() => props.initialTab, (v) => {
  if (TABS.some(t => t.key === v)) tab.value = v
})
const selectedId = ref(props.asset?.id != null ? String(props.asset.id) : '')
watch(() => props.asset, (a) => {
  if (a?.id != null) selectedId.value = String(a.id)
})
const selectedAsset = computed(() =>
  props.assets.find(a => String(a.id) === selectedId.value) || null)
const briefing = ref(null)

function toast(text) {
  emit('toast', text)
  dispatchEvent(new CustomEvent('lmdesk:toast', { detail: text }))
}
/** 中心内部动作：切页签 / 刷新早报 / 打开任务与诊断枢纽页签 */
function action(name) {
  if (name === 'briefing') { tab.value = 'overview'; briefing.value?.load?.(); return }
  if (name?.startsWith('hub:')) { emit('open-hub', name.slice(4)); return }
  if (TABS.some(t => t.key === name)) tab.value = name
}
/** 跳对应页面：统一走场景意图路由器，跳前先关融合中心弹窗 */
function jump(target, asset, scene) {
  if (!target?.kind) return
  emit('navigate')
  dispatchSceneIntent({
    kind: target.kind, mode: 'prefill',
    source: { module: 'ai-fusion', label: scene || 'ai-fusion' },
    target: {
      assetId: asset?.id ?? null,
      monitorTab: target.monitorTab || null,
      monitorSourceId: target.monitorSourceId || monitorSourceOf(asset),
      settingPage: target.settingPage || null,
    },
    payload: { context: buildContext({ scene, asset }) },
  })
}
/** 监控源 id 与 monitor-store.syncSources 同规则，推导不出回本机 */
function monitorSourceOf(asset) {
  if (!asset) return 'local'
  if (asset.type === 'SSH') return 'ssh:' + asset.id
  if (asset.type === 'Docker') return 'docker:' + asset.id
  return 'local'
}
/** 带类型化上下文问 AI：payload.context 含 asset_ids/selection/scene，
 *  文本里也附上下文行，当前只预填文本的 AI 面板不丢类型信息 */
function ask(scene, question, asset, selection = null) {
  const target = asset || selectedAsset.value
  const context = buildContext({ scene, asset: target, selection })
  emit('navigate')
  dispatchSceneIntent({
    kind: 'ask-ai', mode: 'prefill',
    source: { module: 'ai-fusion', label: scene },
    target: { assetId: context.asset_ids[0] || null },
    payload: {
      text: `${question}\n\n[${$t('上下文')}]\n${contextLines(context, target)}`,
      context,
    },
  })
}
</script>
