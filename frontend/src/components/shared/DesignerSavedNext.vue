<template>
  <div v-if="show" class="saved-next" role="status">
    <v-icon size="15" color="success">mdi-check-circle-outline</v-icon>
    <span>{{ $t('表 {0} 已保存', [table]) }}</span>
    <button v-for="a in actions" :key="a.key" class="lm-btn small"
      @click="go(a)">
      <v-icon size="13">{{ a.icon }}</v-icon>{{ $t(a.label) }}
    </button>
    <span class="sn-x" :title="$t('关闭')" @click="show = false">
      <v-icon size="13">mdi-close</v-icon></span>
  </div>
</template>

<script setup>
// 阶段 2 设计器保存后下一步：回 ER 图定位 + 打开数据验证。
import { computed, ref, watch } from 'vue'
import { designerSavedActions } from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'

const props = defineProps({ asset: { type: Object, default: null },
  db: { type: String, default: '' }, schema: { type: String, default: '' },
  table: { type: String, default: '' }, tick: { type: Number, default: 0 } })
const show = ref(false)
watch(() => props.tick, (v) => { if (v) show.value = true })
const actions = computed(() => designerSavedActions(
  { asset: props.asset, db: props.db, schema: props.schema,
    table: props.table }))
function go(a) { dispatchSceneIntent(a.intent); show.value = false }
</script>

<style scoped>
.saved-next{display:flex;align-items:center;gap:8px;padding:6px 12px;
  margin:6px 0;border:1px solid var(--border);border-radius:8px;
  background:var(--surface-2,var(--surface));font-size:12.5px}
.lm-btn.small{display:inline-flex;align-items:center;gap:3px;
  padding:2px 8px;font-size:12px}
.sn-x{margin-left:auto;cursor:pointer;opacity:.6}
.sn-x:hover{opacity:1}
</style>
