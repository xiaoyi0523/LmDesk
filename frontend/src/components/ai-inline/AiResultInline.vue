<template>
  <span v-if="names.length" class="ai-result">
    <select v-model="col" class="lm-input ai-result-sel" :title="$t('列')">
      <option v-for="(n, i) in names" :key="i" :value="i">{{ n }}</option>
    </select>
    <button class="lm-btn ghost" :title="$t('列画像')" @click="profile">
      <v-icon size="14">mdi-creation-outline</v-icon>{{ $t('列画像') }}</button>
    <button class="lm-btn ghost" :title="$t('敏感列')" @click="sensitive">
      <v-icon size="14">mdi-auto-fix</v-icon>{{ $t('敏感列') }}</button>
  </span>
</template>

<script setup>
// 结果集列画像 + 敏感列识别：只读结论，数据取当前结果集真值。
import { ref, computed, watch } from 'vue'
import { runAiAction } from './ai-inline.js'

const props = defineProps({
  cols: { type: Array, default: () => [] },
  rows: { type: Array, default: () => [] },
  asset: { type: Object, default: null },
  objectName: { type: String, default: '' },
})
const col = ref(0)
const names = computed(() => props.cols.map(c =>
  typeof c === 'string' ? c : (c.title || c.key || '')))
watch(names, () => { if (col.value >= names.value.length) col.value = 0 })

function values() {
  const i = col.value, name = names.value[i]
  return props.rows.map(r => Array.isArray(r) ? r[i] : r?.[name] ?? r?.['c' + i])
}
function profile() {
  runAiAction('result.profile', { values: values(), name: names.value[col.value],
    asset: props.asset, objectName: props.objectName,
    selection: names.value[col.value] })
}
function sensitive() {
  runAiAction('result.sensitive', { columns: names.value,
    asset: props.asset, objectName: props.objectName })
}
</script>

<style scoped>
.ai-result { display: inline-flex; align-items: center; gap: 4px; }
.ai-result-sel { width: 120px; height: 24px; }
</style>
