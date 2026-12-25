<template>
  <!-- 34 项模块卡片：按组展示，每卡跳对应页面或带类型化上下文问 AI -->
  <section class="af-sec">
    <h3 class="af-sec-t">{{ $t('全模块融合') }}
      <span style="flex:1"></span>
      <input v-model="kw" class="lm-input" style="width:190px" :placeholder="$t('搜索模块…')">
    </h3>
    <div v-if="!visibleGroups.length" class="af-empty">{{ $t('没有匹配的模块') }}</div>
    <template v-for="g in visibleGroups" :key="g.key">
      <h4 class="af-group">{{ $t(g.label) }}</h4>
      <div class="af-grid">
        <div v-for="m in g.items" :key="m.no" class="af-tile" role="button" tabindex="0"
          @click="m.jump ? openModule(m) : askModule(m)"
          @keyup.enter="m.jump ? openModule(m) : askModule(m)">
          <span class="af-ico"><v-icon size="17">{{ m.icon }}</v-icon></span>
          <span class="af-tile-t">{{ $t(m.title) }}</span>
          <button class="af-ask" :title="$t('问 AI')" @click.stop="askModule(m)">
            <v-icon size="15">mdi-creation-outline</v-icon></button>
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
      || m.title.toLowerCase().includes(q)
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
