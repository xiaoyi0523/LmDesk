<template>
<span class="usage-ring" :class="{open:usagePanelOpen}"
      @click.stop="toggleUsagePanel"
      @mouseenter="onUsageEnter" @mouseleave="onUsageLeave">
  <svg width="20" height="20" viewBox="0 0 20 20">
    <circle cx="10" cy="10" r="8" fill="none" stroke="var(--border)" stroke-width="2.5"/>
    <circle cx="10" cy="10" r="8" fill="none" :stroke="usageRing.pct>=90?'var(--danger)':usageRing.pct>=70?'var(--warning)':'var(--primary)'"
      stroke-width="2.5" stroke-linecap="round" transform="rotate(-90 10 10)"
      :stroke-dasharray="50.27" :stroke-dashoffset="50.27*(1-usageRing.pct/100)"/>
  </svg>
  <div v-if="usagePanelOpen" class="usage-panel" @click.stop @mouseenter="onUsageEnter" @mouseleave="onUsageLeave">
    <div class="usage-panel-title">{{ $t('上下文详情') }}</div>
    <div class="usage-panel-row">
      <span>{{ $t('上下文占用') }}{{ usageRing.estimated ? $t('（估算）') : '' }}</span>
      <b>{{ usageRing.used.toLocaleString() }} / {{ usageRing.window.toLocaleString() }}</b>
    </div>
    <div class="usage-bar"><i :style="{width:usageRing.pct+'%',background:usageRing.pct>=90?'var(--danger)':usageRing.pct>=70?'var(--warning)':'var(--primary)'}"></i></div>
    <div class="usage-panel-row muted">{{ $t('约占窗口 {0}%', [usageRing.pct]) }}</div>
    <template v-if="usageRing.lastPrompt!=null">
      <div class="usage-panel-sep"></div>
      <div class="usage-panel-row"><span>{{ $t('最近一轮输入') }}</span><b>{{ usageRing.lastPrompt.toLocaleString() }}</b></div>
      <div class="usage-panel-row"><span>{{ $t('最近一轮输出') }}</span><b>{{ usageRing.lastCompletion.toLocaleString() }}</b></div>
    </template>
    <template v-if="usageRing.cumPrompt!=null">
      <div class="usage-panel-sep"></div>
      <div class="usage-panel-row"><span>{{ $t('本轮累计输入（多轮合计）') }}</span><b>{{ usageRing.cumPrompt.toLocaleString() }}</b></div>
      <div class="usage-panel-row"><span>{{ $t('本轮累计输出（多轮合计）') }}</span><b>{{ usageRing.cumCompletion.toLocaleString() }}</b></div>
    </template>
    <template v-if="usageTotal">
      <div class="usage-panel-sep"></div>
      <div class="usage-panel-row"><span>{{ $t('本会话累计输入') }}</span><b>{{ usageTotal.prompt.toLocaleString() }}</b></div>
      <div class="usage-panel-row"><span>{{ $t('本会话累计输出') }}</span><b>{{ usageTotal.completion.toLocaleString() }}</b></div>
      <div class="usage-panel-row"><span>{{ $t('本会话累计合计') }}</span><b>{{ usageTotal.total.toLocaleString() }}</b></div>
    </template>
  </div>
</span>
</template>
<script setup>
// 上下文用量环：悬停延迟展开、点击固定、点外关闭（自 LLMWindow 拆出）
import { ref, onMounted, onUnmounted } from 'vue'
import { t as $t } from '../../locales/index.js'
defineProps({ usageRing: { type: Object, required: true },
  usageTotal: { type: Object, default: null } })
const usagePanelOpen = ref(false)
let usageHoverTimer = null, usageLeaveTimer = null
let usagePanelPinned = false // 点击打开则保持，直至再点或点外侧关闭
function openUsagePanel(pin = false) { usagePanelOpen.value = true; if (pin) usagePanelPinned = true }
function closeUsagePanel() {
  usagePanelOpen.value = false
  usagePanelPinned = false
  clearTimeout(usageHoverTimer); usageHoverTimer = null
  clearTimeout(usageLeaveTimer); usageLeaveTimer = null
}
function toggleUsagePanel() {
  if (usagePanelOpen.value && usagePanelPinned) closeUsagePanel()
  else { clearTimeout(usageLeaveTimer); usageLeaveTimer = null; openUsagePanel(true) }
}
function onUsageEnter() {
  clearTimeout(usageLeaveTimer); usageLeaveTimer = null
  clearTimeout(usageHoverTimer)
  if (usagePanelOpen.value) return
  usageHoverTimer = setTimeout(() => openUsagePanel(false), 1500)
}
function onUsageLeave() {
  clearTimeout(usageHoverTimer); usageHoverTimer = null
  if (usagePanelPinned) return
  clearTimeout(usageLeaveTimer)
  usageLeaveTimer = setTimeout(() => { if (!usagePanelPinned) usagePanelOpen.value = false }, 120)
}
function onUsageDocClick() { if (usagePanelOpen.value) closeUsagePanel() }
onMounted(() => document.addEventListener('click', onUsageDocClick))
onUnmounted(() => {
  document.removeEventListener('click', onUsageDocClick)
  clearTimeout(usageHoverTimer)
  clearTimeout(usageLeaveTimer)
})
</script>
<style scoped>
.usage-ring{position:relative;width:20px;height:20px;flex:none;margin-right:2px;display:inline-flex;cursor:pointer}
.usage-panel{position:absolute;bottom:calc(100% + 6px);right:-4px;z-index:40;min-width:240px;padding:12px 14px;border-radius:10px;border:1px solid var(--border);background:var(--card,var(--bg));box-shadow:0 8px 24px rgba(0,0,0,.12);display:flex;flex-direction:column;gap:6px}
.usage-panel::after{content:'';position:absolute;top:100%;left:0;right:0;height:8px}
.usage-panel-title{font-size:12px;font-weight:600;color:var(--text);margin-bottom:2px}
.usage-panel-row{display:flex;align-items:center;justify-content:space-between;gap:12px;font-size:12px;color:var(--text)}
.usage-panel-row span{color:var(--muted)}
.usage-panel-row b{font-weight:600;font-variant-numeric:tabular-nums;white-space:nowrap}
.usage-panel-row.muted{color:var(--muted);justify-content:flex-start}
.usage-panel-sep{height:1px;background:var(--border);margin:4px 0}
.usage-bar{height:4px;border-radius:2px;background:var(--border);overflow:hidden}
.usage-bar i{display:block;height:100%;border-radius:2px;transition:width .2s ease}
</style>
