<template>
  <div class="af-view">
    <div class="af-view-head">
      <button class="lm-btn ghost sm" @click="$emit('back')">
        <v-icon size="14">mdi-arrow-left</v-icon>{{ $t('返回上一级') }}</button>
    </div>
    <AiFusionCenter embedded class="af-view-body"
      :asset="payload?.asset || null" :assets="assets"
      :initial-tab="payload?.initialTab || 'overview'"
      @navigate="$emit('back')" @open-hub="(t) => payload?.onOpenHub?.(t)"
      @toast="(text) => payload?.onToast?.(text)" />
  </div>
</template>
<script setup>
import { computed, defineAsyncComponent } from 'vue'
import { getAiFusionPayload } from '../../api/ai-fusion-tab.js'

const AiFusionCenter = defineAsyncComponent(() => import('./AiFusionCenter.vue'))
const props = defineProps({
  asset: { type: Object, default: null },
  tab: { type: Object, default: null },
})
defineEmits(['back'])
const payload = computed(() => getAiFusionPayload(props.tab?.assetId || props.asset?.id))
// 连接列表经回调现取，标签开着时连接增删也能跟上
const assets = computed(() => payload.value?.getAssets?.() || [])
</script>
<style scoped>
.af-view{display:flex;flex-direction:column;height:100%;min-height:0;padding:10px 14px;gap:8px;box-sizing:border-box}
.af-view-head{display:flex;align-items:center;gap:8px}
.lm-btn.sm{padding:3px 10px;font-size:12.5px}
.af-view-body{flex:1;min-height:0}
</style>
