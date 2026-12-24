<template>
  <button v-if="src" class="scene-return" :title="$t('返回来源：{0}', [src.label])"
    @click="goBack">
    <v-icon size="14">mdi-arrow-left</v-icon>
    <span>{{ $t('来自') }} {{ $t(src.label) }}<span v-if="traceDetail" class="sr-trace"> · {{ traceDetail }}</span></span>
    <span class="sr-x" :title="$t('关闭')" @click.stop="dismiss">
      <v-icon size="12">mdi-close</v-icon></span>
  </button>
</template>

<script setup>
// 阶段 3 来源返回面包屑：场景跳转后顶栏显示「来自 X」，可点回
// 来源页面（returnHash），10 分钟过期或手动关闭后消失。
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { lastIntentSource, clearIntentSource } from '../../app-intent.js'
import { revisionLabel } from '../../api/trace-chain.js'
import { setAppHash } from '../../app-route.js'

const src = ref(null)
// 来源引用细节：原始 run/告警/revision 随面包屑展示，可对账回溯
const traceDetail = computed(() => {
  const t = src.value?.trace
  if (!t) return ''
  return [t.runId && `#${t.runId}`, t.incidentId, revisionLabel(t)]
    .filter(Boolean).join(' · ')
})
let timer = null
function refresh() { src.value = lastIntentSource() }
function dismiss() { clearIntentSource(); src.value = null }
function goBack() {
  const back = src.value?.returnHash
  dismiss()
  if (back && back !== location.hash) setAppHash(back)
}
onMounted(() => { refresh(); timer = setInterval(refresh, 2000) })
onBeforeUnmount(() => clearInterval(timer))
</script>

<style scoped>
.scene-return{display:inline-flex;align-items:center;gap:5px;margin-left:10px;
  padding:2px 8px;border:1px solid var(--border);border-radius:999px;
  background:var(--surface-2,var(--surface));color:var(--text-2);
  font-size:12px;cursor:pointer;white-space:nowrap}
.scene-return:hover{color:var(--text);border-color:var(--accent,#4c8dff)}
.sr-x{display:inline-flex;opacity:.6}
.sr-x:hover{opacity:1}
</style>
