<template>
  <Teleport to="body">
    <Transition name="lm-pop" @after-leave="onAfterLeave">
      <div v-if="shown" class="lm-overlay" @mousedown.self="close">
        <div ref="dialogEl" class="lm-dialog" role="dialog" aria-modal="true" tabindex="-1" :style="{width: width+'px'}">
          <div v-if="title" class="lm-dialog-head"><span class="title">{{ title }}</span>
            <button v-if="!hideClose" class="lm-icon-btn" :title="$t('关闭')" @click="close"><v-icon size="17">mdi-close</v-icon></button></div>
          <button v-if="!title && !hideClose" class="lm-icon-btn lm-dialog-close" :title="$t('关闭')" @click="close"><v-icon size="17">mdi-close</v-icon></button>
          <div class="lm-dialog-body" :class="{flush:!title}"><slot /></div>
          <div v-if="$slots.footer" class="lm-dialog-foot"><slot name="footer" /></div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>
<script setup>
import { nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { mountDialogFocus } from '../../utils/dialog-focus.js'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ title:{type:String,default:''}, width:{type:Number,default:560}, modelValue:{type:Boolean,default:undefined}, preview:{type:Boolean,default:false}, hideClose:{type:Boolean,default:false} })
const emit = defineEmits(['update:modelValue','close','confirm'])
const shown = ref(props.preview || props.modelValue !== false)
let closing = false
let leaveTimer = null
watch(()=>props.modelValue, v=>{
  if(v===undefined) return
  if(v){ clearTimeout(leaveTimer); closing=false; shown.value=true }
  else if(shown.value){ close() }
})
function finishClose(){
  if(!closing) return
  closing = false
  clearTimeout(leaveTimer)
  leaveTimer = null
  emit('update:modelValue',false); emit('close')
}
function close(){
  if(closing || !shown.value) return
  closing = true; shown.value = false
  // Transition after-leave 偶发不触发时仍关掉（父级 v-if 依赖 close）
  clearTimeout(leaveTimer)
  leaveTimer = setTimeout(finishClose, 400)
}
function onAfterLeave(){ finishClose() }
// 焦点管理统一：打开聚焦、Tab 圈定、Esc 关闭、Enter 确认、关闭恢复焦点
const dialogEl = ref(null)
let unmountFocus = null
function wireFocus(){
  unmountFocus?.(); unmountFocus = null
  if(!shown.value) return
  nextTick(()=>{ if(dialogEl.value && shown.value)
    unmountFocus = mountDialogFocus(dialogEl.value,
      { onClose: close, onConfirm: () => emit('confirm') }) })
}
watch(shown, wireFocus)
onMounted(wireFocus)
onUnmounted(()=>{ clearTimeout(leaveTimer); unmountFocus?.(); if(closing) finishClose() })
defineExpose({ close, open: shown })
</script>
<style scoped>
/* 参考实现 Vuetify dialog：scrim opacity .32（深色 .18）、进 225ms/退 125ms（theme.css lm-pop）、
   卡片阴影 --shadow、v-card-actions min-height 52 padding 8 */
.lm-overlay{position:fixed;inset:0;background:rgba(0,0,0,.32);z-index:2000;display:flex;align-items:center;justify-content:center}
.lm-dialog{position:relative;background:var(--surface);color:var(--text);border-radius:6px;box-shadow:var(--shadow);max-width:calc(100vw - 48px);max-height:calc(100vh - 48px);display:flex;flex-direction:column;overflow:hidden}
.lm-dialog-head{display:flex;align-items:center;justify-content:space-between;gap:12px;padding:12px 12px 6px 16px;flex:none}
.lm-dialog-head .title{font-size:15px;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.lm-dialog-close{position:absolute;top:8px;right:8px;z-index:5}
.lm-dialog-body{padding:6px 16px 16px;overflow:auto;font-size:12px}
.lm-dialog-body.flush{padding:0}
.lm-dialog-foot{display:flex;align-items:center;justify-content:flex-end;gap:8px;min-height:52px;padding:8px 16px;border-top:1px solid var(--border-soft);flex:none}
html[data-theme="dark"] .lm-overlay{background:rgba(0,0,0,.18)}
</style>
