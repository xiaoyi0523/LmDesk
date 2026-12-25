<template>
  <!-- 34 项模块卡片：按组展示，每卡跳对应页面或带类型化上下文问 AI -->
  <section class="af-sec">
    <h3 class="af-sec-t"><v-icon size="16">mdi-view-grid-outline</v-icon>{{ $t('全模块融合') }}
      <span class="muted">{{ $t('共 {0} 项', [FUSION_MODULES.length]) }}</span>
      <span style="flex:1"></span>
      <input v-model="kw" class="lm-input" style="width:190px" :placeholder="$t('搜索模块…')">
    </h3>
    <div v-if="!visibleGroups.length" class="af-empty">{{ $t('没有匹配的模块') }}</div>
    <template v-for="g in visibleGroups" :key="g.key">
      <h4 class="af-sec-t" style="font-size:12.5px;margin-top:14px">
        <v-icon size="15">{{ g.icon }}</v-icon>{{ $t(g.label) }}
        <span class="muted">{{ g.items.length }}</span></h4>
      <div class="af-grid">
        <div v-for="m in g.items" :key="m.no" class="af-mod">
          <div class="af-mod-h"><v-icon size="16">{{ m.icon }}</v-icon>
            <span class="no">{{ m.no }}</span>{{ $t(m.title) }}
            <span style="flex:1"></span>
            <span class="af-pri" :class="m.priority.toLowerCase()">{{ m.priority }}</span></div>
          <p>{{ $t(m.desc) }}</p>
          <div class="af-mod-f">
            <button v-if="m.jump" class="lm-btn primary" @click="openModule(m)">{{ $t('打开') }}</button>
            <button class="lm-btn" :class="{ primary: !m.jump }" @click="askModule(m)">
              <v-icon size="14">mdi-creation-outline</v-icon>{{ $t('问 AI') }}</button>
            <span v-if="assetFor(m)" class="muted" style="margin-left:auto">{{ assetFor(m).name }}</span>
          </div>
        </div>
      </div>
    </template>
  </section>
</template>
<script setup>
import { computed, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { FUSION_GROUPS, FUSION_MODULES, pickAssetForModule } from './modules.js'

const props = defineProps({
  assets: { type: Array, default: () => [] },
  selectedAsset: { type: Object, default: null },
  ask: { type: Function, required: true },
  jump: { type: Function, required: true },
  action: { type: Function, required: true },
  toast: { type: Function, required: true },
})
const kw = ref('')
const visibleGroups = computed(() => {
  const q = kw.value.trim().toLowerCase()
  return FUSION_GROUPS.map(g => ({
    ...g,
    items: FUSION_MODULES.filter(m => m.group === g.key && (!q
      || m.title.toLowerCase().includes(q) || m.desc.toLowerCase().includes(q)
      || $t(m.title).toLowerCase().includes(q))),
  })).filter(g => g.items.length)
})
const assetFor = (m) => pickAssetForModule(m, props.assets, props.selectedAsset)
function openModule(m) {
  if (m.jump?.action) { props.action(m.jump.action); return }
  const asset = assetFor(m)
  const needsAsset = ['open-conn', 'open-query', 'open-designer',
    'open-terminal', 'open-files'].includes(m.jump?.kind)
  if (needsAsset && !asset) {
    props.toast($t('暂无匹配的连接，请先添加后再打开')); return
  }
  props.jump(m.jump, asset, m.scene)
}
function askModule(m) {
  props.ask(m.scene, $t(m.ask), assetFor(m),
    { module_no: m.no, module: m.scene })
}
</script>
