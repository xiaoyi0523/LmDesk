<template>
  <span ref="wrapEl" class="ddl-wrap">
    <slot />
    <Teleport to="body">
      <Transition name="ddl-pop">
        <div v-if="open" class="ddl-pop-anchor" :style="pos" @click.stop>
          <div class="ddl-pop">
            <div class="ddl-pop-head">
              <b>{{ title }}</b>
              <button type="button" class="lm-btn ghost" @click="$emit('copy')">{{ $t('复制') }}</button>
              <span class="sp"></span>
              <button type="button" class="lm-icon-btn" :title="$t('关闭')" @click="$emit('close')">
                <v-icon size="15">mdi-close</v-icon>
              </button>
            </div>
            <pre class="ddl-pop-body"><span v-for="(tok, ti) in tokens" :key="ti" :class="tok.cls || undefined">{{ tok.text }}</span></pre>
          </div>
        </div>
      </Transition>
    </Teleport>
  </span>
</template>

<script setup>
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { jsonTokens } from '../../utils/json-highlight.js'
import { sqlTokens } from '../../utils/sql-highlight.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  open: { type: Boolean, default: false },
  text: { type: String, default: '' },
  title: { type: String, default: 'DDL' },
})
const emit = defineEmits(['close', 'copy'])

const wrapEl = ref(null)
const pos = ref({})
let ignoreDoc = false

const tokens = computed(() => {
  const s = String(props.text || '')
  const trim = s.trimStart()
  if (trim.startsWith('{') || trim.startsWith('[')) return jsonTokens(s)
  return sqlTokens(s)
})

function place() {
  const btn = wrapEl.value?.querySelector('button') || wrapEl.value
  if (!btn) return
  const r = btn.getBoundingClientRect()
  const w = Math.min(560, Math.max(360, window.innerWidth - 24))
  let left = Math.min(r.left, window.innerWidth - w - 8)
  left = Math.max(8, left)
  let top = r.bottom + 6
  const maxH = Math.min(420, window.innerHeight - 24)
  if (top + maxH > window.innerHeight - 8) {
    top = Math.max(8, r.top - maxH - 6)
  }
  pos.value = {
    position: 'fixed',
    left: left + 'px',
    top: top + 'px',
    width: w + 'px',
    maxHeight: maxH + 'px',
    zIndex: 9999,
  }
}

watch(() => props.open, async (v) => {
  if (!v) return
  place()
  ignoreDoc = true
  await nextTick()
  ignoreDoc = false
})

function onDoc(e) {
  if (!props.open || ignoreDoc) return
  if (e.target?.closest?.('.ddl-pop') || e.target?.closest?.('.ddl-wrap')) return
  emit('close')
}
function onKey(e) { if (e.key === 'Escape' && props.open) emit('close') }
function onResize() { if (props.open) place() }

onMounted(() => {
  document.addEventListener('mousedown', onDoc, true)
  document.addEventListener('keydown', onKey)
  window.addEventListener('resize', onResize)
  window.addEventListener('scroll', onResize, true)
})
onUnmounted(() => {
  document.removeEventListener('mousedown', onDoc, true)
  document.removeEventListener('keydown', onKey)
  window.removeEventListener('resize', onResize)
  window.removeEventListener('scroll', onResize, true)
})
</script>

<style scoped>
.ddl-wrap{display:inline-flex;align-items:center}
.ddl-pop-anchor{display:flex;flex-direction:column;transform-origin:top right}
.ddl-pop{
  display:flex;flex-direction:column;min-height:0;max-height:inherit;
  background:var(--menu-bg,var(--surface));border:.5px solid var(--border-soft);
  border-radius:8px;box-shadow:var(--shadow-menu,0 8px 28px rgba(0,0,0,.18));overflow:hidden;
}
.ddl-pop-head{
  flex:none;display:flex;align-items:center;gap:8px;height:34px;padding:0 10px;
  border-bottom:1px solid var(--border-soft);font-size:12px;font-weight:600;
}
.ddl-pop-head .sp{flex:1}
.ddl-pop-body{
  flex:1;min-height:0;margin:0;padding:12px 14px;overflow:auto;
  font-family:var(--mono);font-size:12px;line-height:1.65;white-space:pre;tab-size:2;
  color:var(--text);background:var(--surface-2,var(--surface));
}
.ddl-pop-body :deep(.tok-kw){color:var(--tok-keyword);font-weight:600}
.ddl-pop-body :deep(.tok-type){color:var(--tok-type)}
.ddl-pop-body :deep(.tok-str){color:var(--tok-string)}
.ddl-pop-body :deep(.tok-num){color:var(--tok-number)}
.ddl-pop-body :deep(.tok-def){color:var(--tok-def)}
.ddl-pop-body :deep(.tok-op){color:var(--tok-operator)}
.ddl-pop-body :deep(.tok-meta){color:var(--tok-meta);font-style:italic}
.ddl-pop-body :deep(.tok-key){color:var(--tok-property)}
.ddl-pop-body :deep(.tok-lit){color:var(--tok-keyword)}
</style>

<!-- 与 .lm-menu / silent-pop 同款：动画挂在 Transition 根节点；并对 html.no-anim 本地放行 -->
<style>
@keyframes ddl-pop-in{from{opacity:0;transform:translateY(-8px) scale(.96)}to{opacity:1;transform:none}}
@keyframes ddl-pop-out{from{opacity:1;transform:none}to{opacity:0;transform:translateY(-8px) scale(.96)}}
.ddl-pop-enter-active{animation:ddl-pop-in .2s cubic-bezier(0,0,.2,1) both}
.ddl-pop-leave-active{animation:ddl-pop-out .16s cubic-bezier(0,0,.2,1) both;pointer-events:none}
html.no-anim .ddl-pop-enter-active{animation-duration:.2s!important}
html.no-anim .ddl-pop-leave-active{animation-duration:.16s!important}
</style>
