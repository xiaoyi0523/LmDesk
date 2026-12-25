<template>
  <div v-if="inspector.open" class="ai-pop-backdrop" @click="closeInspector"></div>
  <Transition name="ai-pop">
    <aside v-if="inspector.open" class="ai-pop" :class="{ above: pos.above }"
      :style="{ left: pos.left + 'px', top: pos.top + 'px', width: pos.width + 'px', maxHeight: pos.maxHeight + 'px' }">
      <header>
        <v-icon size="16">mdi-creation-outline</v-icon>
        <div class="tt">
          <div class="t1">{{ $t(inspector.title) }}</div>
          <div v-if="inspector.objectName" class="t2">{{ inspector.objectName }}</div>
        </div>
        <button class="lm-icon-btn" :title="$t('关闭')" @click="closeInspector">
          <v-icon size="16">mdi-close</v-icon>
        </button>
      </header>
      <div class="body">
        <div v-for="(f, i) in inspector.findings" :key="i" class="finding" :class="f.level">
          <span class="dot"></span><span>{{ f.text }}</span>
        </div>
        <div v-if="inspector.busy" class="note">{{ $t('分析中…') }}</div>
        <div v-else-if="inspector.modelNote" class="note">{{ inspector.modelNote }}</div>
        <div v-if="inspector.evidence.length" class="ev">
          <div v-for="(e, i) in inspector.evidence" :key="i" class="ev-row">
            <span class="ev-k">{{ e.label }}</span><span class="ev-v">{{ e.value }}</span>
          </div>
        </div>
        <div v-if="inspector.draft" class="draft">
          <div class="draft-label">{{ $t(inspector.draft.label) }}</div>
          <pre class="before">{{ inspector.draft.before }}</pre>
          <pre class="after">{{ inspector.draft.after }}</pre>
        </div>
        <div v-if="inspector.prefill" class="draft">
          <pre :class="{ danger: inspector.prefill.danger?.length }">{{ inspector.prefill.text }}</pre>
          <div v-for="(d, i) in inspector.prefill.danger || []" :key="i" class="finding bad">
            <span class="dot"></span><span>{{ $t(d) }}</span>
          </div>
        </div>
      </div>
      <footer v-if="inspector.onApply && (inspector.draft || inspector.prefill)">
        <button class="lm-btn primary" @click="apply">
          {{ inspector.applyLabel || $t('应用草稿') }}
        </button>
      </footer>
    </aside>
  </Transition>
</template>

<script setup>
import { computed, onMounted, onUnmounted } from 'vue'
import { inspector, closeInspector } from './ai-inline.js'
import { popoverPos } from './ai-popover-pos.js'
const pos = computed(() => popoverPos(
  inspector.anchor || { left: 8, top: 80, bottom: 80 }, innerWidth, innerHeight))
function onKey(e) { if (e.key === 'Escape') closeInspector() }
onMounted(() => document.addEventListener('keydown', onKey))
onUnmounted(() => document.removeEventListener('keydown', onKey))
function apply() {
  const text = inspector.draft?.after ?? inspector.prefill?.text
  inspector.onApply?.(text, inspector.draft)
  closeInspector()
}
</script>

<style scoped>
.ai-pop-backdrop { position: fixed; inset: 0; z-index: 2099; }
.ai-pop { position: fixed; z-index: 2100; border-radius: 12px; overflow: hidden;
  background: var(--lm-surface, #fff); border: 1px solid var(--lm-border, #e5e5e5);
  display: flex; flex-direction: column; box-shadow: 0 12px 32px rgba(0,0,0,.16); }
.ai-pop.above { transform: translateY(-100%); }
header { display: flex; align-items: center; gap: 8px; padding: 12px 14px;
  border-bottom: 1px solid var(--lm-border, #e5e5e5); }
.tt { flex: 1; min-width: 0; }
.t1 { font-size: 14px; font-weight: 700; }
.t2 { font-size: 11px; opacity: .55; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.body { flex: 1; overflow-y: auto; padding: 12px 14px; display: flex; flex-direction: column; gap: 8px; }
.finding { display: flex; gap: 8px; font-size: 12.5px; line-height: 1.55; align-items: flex-start; }
.finding .dot { width: 7px; height: 7px; border-radius: 50%; margin-top: 6px; flex: none;
  background: var(--lm-text-3, #999); }
.finding.ok .dot { background: #4cd964; } .finding.warn .dot { background: #ffae1f; }
.finding.bad .dot { background: #fa5150; }
.note { font-size: 11px; opacity: .55; }
.ev { border-top: 1px solid var(--lm-border, #e5e5e5); padding-top: 8px; }
.ev-row { display: flex; gap: 8px; font-size: 11.5px; padding: 2px 0; }
.ev-k { opacity: .55; flex: none; } .ev-v { word-break: break-all; }
.draft-label { font-size: 11px; font-weight: 700; margin-bottom: 4px; }
pre { margin: 0 0 6px; padding: 8px 10px; border-radius: 8px; font-size: 12px;
  white-space: pre-wrap; word-break: break-all; background: var(--lm-surface-2, #f5f5f5); }
pre.before { opacity: .55; text-decoration: line-through; }
pre.danger { outline: 1px solid #fa5150; }
footer { padding: 12px 14px; border-top: 1px solid var(--lm-border, #e5e5e5); }
footer .lm-btn { width: 100%; }
.ai-pop-enter-active, .ai-pop-leave-active { transition: opacity .15s ease, translate .15s ease; }
.ai-pop-enter-from, .ai-pop-leave-to { opacity: 0; translate: 0 4px; }
.ai-pop.above.ai-pop-enter-from, .ai-pop.above.ai-pop-leave-to { translate: 0 -4px; }
</style>
