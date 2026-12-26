<template>
  <div v-if="state !== 'ready' && !(state === 'stale' && hasContent)" class="ds" :class="meta.tone" role="status">
    <v-icon size="26" :class="{ 'mdi-spin': meta.spin }">{{ meta.icon }}</v-icon>
    <div class="ds-title">{{ title || meta.title }}</div>
    <div v-if="detail" class="ds-detail">{{ detail }}</div>
    <div v-if="meta.retry || $slots.actions" class="ds-actions">
      <button v-if="meta.retry" class="lm-btn" @click="emit('retry')">
        <v-icon size="14">mdi-refresh</v-icon>{{ $t('重试') }}</button>
      <slot name="actions" />
    </div>
  </div>
  <div v-else-if="state === 'stale' && hasContent" class="ds-bar" role="alert">
    <v-icon size="15">mdi-clock-alert-outline</v-icon>
    <span>{{ title || meta.title }}<template v-if="detail">：{{ detail }}</template></span>
    <span class="sp"></span>
    <button class="lm-btn ghost" @click="emit('retry')">
      <v-icon size="14">mdi-refresh</v-icon>{{ $t('重试') }}</button>
  </div>
</template>
<script setup>
// 七种状态统一组件：ready 不渲染（内容正常展示），stale 有旧数据时
// 以横条提示并保留内容，其余居中空态。判定口径见 utils/data-state.js。
import { computed } from 'vue'
import { dataStateMeta } from '../../utils/data-state.js'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ state: { type: String, default: 'empty' },
  title: { type: String, default: '' }, detail: { type: String, default: '' },
  hasContent: { type: Boolean, default: false } })
const emit = defineEmits(['retry'])
const meta = computed(() => dataStateMeta(props.state))
</script>
<style scoped>
.ds{display:flex;flex-direction:column;align-items:center;gap:8px;
  padding:36px 16px;color:var(--muted);text-align:center}
.ds.danger{color:var(--danger)}
.ds.warning{color:var(--warning)}
.ds-title{font-size:13px;font-weight:600;color:var(--text)}
.ds.danger .ds-title{color:var(--danger)}
.ds-detail{font-size:12px;max-width:480px;word-break:break-word}
.ds-actions{display:flex;gap:8px;margin-top:4px}
.ds-bar{display:flex;align-items:center;gap:8px;padding:8px 12px;
  border-radius:8px;font-size:12.5px;color:var(--warning);
  background:color-mix(in srgb,var(--warning) 10%,transparent)}
.ds-bar .sp{flex:1}
</style>
