<template>
  <!-- SAFE02/03 全局变更预览宿主：队列逐个弹 ChangePreviewDialog，
       轮询 getCurrentPreview 使指纹失效（目标/筛选变化）实时禁用确认 -->
  <ChangePreviewDialog v-if="current" open :action="current.action" :env="current.env"
    :target="current.target" :preview="current.preview" :current-preview="livePreview"
    :recovery-support="current.recoverySupport" :policy="current.policy"
    @confirm="settle(true)" @cancel="settle(false)" />
</template>
<script setup>
import { onMounted, onUnmounted, ref } from 'vue'
import ChangePreviewDialog from './ChangePreviewDialog.vue'
import { setConfirmHostReady } from './safety-runtime.js'

const queue = []
const current = ref(null)
const livePreview = ref(null)
let timer = null

function refreshLive() {
  const req = current.value
  if (!req) return
  try { livePreview.value = req.getCurrentPreview ? req.getCurrentPreview() : req.preview }
  catch { livePreview.value = null }
}
function next() {
  current.value = queue.shift() || null
  livePreview.value = current.value?.preview || null
  refreshLive()
  clearInterval(timer)
  if (current.value?.getCurrentPreview) timer = setInterval(refreshLive, 500)
}
function settle(ok) {
  const req = current.value
  current.value = null
  clearInterval(timer)
  req?.resolve(!!ok)
  next()
}
function onRequest(e) {
  queue.push(e.detail)
  if (!current.value) next()
}
onMounted(() => {
  addEventListener('lmdesk:change-preview', onRequest)
  setConfirmHostReady(true)
})
onUnmounted(() => {
  removeEventListener('lmdesk:change-preview', onRequest)
  setConfirmHostReady(false)
  clearInterval(timer)
  // 宿主卸载时未决请求一律取消，避免写入悬空执行
  if (current.value) current.value.resolve(false)
  queue.forEach(r => r.resolve(false))
})
</script>
