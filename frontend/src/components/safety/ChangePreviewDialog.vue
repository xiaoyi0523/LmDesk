<template>
  <!-- SAFE02 变更预览 + SAFE03 高风险确认 + SAFE06 恢复说明（统一入口） -->
  <div v-if="open" class="cp-mask" @click.self="cancel">
    <div class="cp-panel" role="dialog" aria-modal="true">
      <div class="cp-title">{{ $t(spec.title || '') }}</div>
      <div class="cp-target">{{ previewTarget }}</div>
      <div v-if="!preview" class="cp-body">
        <div>{{ $t('目标') }}：{{ target || $t('未提供预览') }}</div>
        <div class="warn">{{ $t('无变更预览：影响范围未知，确认后直接执行') }}</div>
      </div>
      <div v-if="preview" class="cp-body">
        <div>{{ $t('连接') }}：{{ preview.assetName }}（{{ preview.env || $t('未标记') }}）</div>
        <div v-if="preview.database">{{ $t('库') }}：{{ preview.database }}
          <template v-if="preview.schema"> / {{ preview.schema }}</template>
          <template v-if="preview.table"> / {{ preview.table }}</template></div>
        <div v-if="preview.summary" class="cp-summary">{{ masked(preview.summary) }}</div>
        <table v-if="preview.changes?.length" class="cp-table">
          <thead><tr><th>{{ $t('字段') }}</th><th>{{ $t('修改前') }}</th><th>{{ $t('修改后') }}</th></tr></thead>
          <tbody><tr v-for="c in preview.changes" :key="c.field">
            <td>{{ c.field }}</td><td>{{ c.before == null ? 'NULL' : masked(c.before, c.field) }}</td><td>{{ c.after == null ? 'NULL' : masked(c.after, c.field) }}</td>
          </tr></tbody>
        </table>
        <div v-if="preview.deleteCount">{{ $t('删除 {0} 行', [preview.deleteCount]) }}</div>
        <div v-else-if="preview.deleteCount === null" class="warn">{{ $t('删除行数未知') }}</div>
        <div :class="{ warn: preview.estimatedRows == null }">{{ estimatedRowsLabel(preview) }}</div>
        <div v-if="stale" class="warn">{{ $t('目标或筛选条件已变化，旧预览已失效，请取消后重新预览') }}</div>
        <div v-else-if="needsReconfirm" class="warn">{{ $t('影响范围较大或未知，请再次确认') }}</div>
      </div>
      <div class="cp-note">{{ $t(RECOVERY_NOTES[recoverySupport]) }}</div>
      <label v-if="spec.requireTypedConfirm" class="cp-typed">
        {{ $t('高风险操作，请输入连接名确认') }}
        <input v-model="typed" class="cp-input" :placeholder="typedTarget">
      </label>
      <label class="cp-check">
        <input type="checkbox" v-model="checked"> {{ $t('我已核对目标与影响范围') }}
      </label>
      <div class="cp-actions">
        <button class="lm-btn" @click="cancel">{{ $t('取消') }}</button>
        <button class="lm-btn danger" :disabled="!canConfirm" @click="confirm">
          {{ needsReconfirm && !armed ? $t('我已核对，继续') : $t('确认执行') }}</button>
      </div>
    </div>
  </div>
</template>
<script setup>
import { computed, ref, watch } from 'vue'
import { t as $t } from '../../locales/index.js'
import { confirmSpec, estimatedRowsLabel, previewNeedsReconfirm, previewStale,
  RECOVERY_NOTES, defaultProtectionPolicy, maskCell } from './safety.js'
import { loadPrivacy } from './safety-runtime.js'
const props = defineProps({
  open: { type: Boolean, default: false }, action: { type: String, default: 'sql_write' },
  env: { type: String, default: '' }, target: { type: String, default: '' },
  preview: { type: Object, default: null }, currentPreview: { type: Object, default: null },
  recoverySupport: { type: String, default: 'unsupported' },
  policy: { type: Object, default: () => defaultProtectionPolicy() },
})
const emit = defineEmits(['confirm', 'cancel'])
const checked = ref(false); const typed = ref(''); const armed = ref(false)
watch(() => props.open, (v) => { if (v) { checked.value = false; typed.value = ''; armed.value = false } })
const spec = computed(() => confirmSpec(props.action, props.env, props.target))
const previewTarget = computed(() => props.target)
const stale = computed(() => !!(props.preview && props.currentPreview
  && previewStale(props.preview, props.currentPreview)))
const needsReconfirm = computed(() => !!(props.preview
  && previewNeedsReconfirm(props.preview, props.policy)))
const typedTarget = computed(() => props.preview?.assetName || props.target || '')
const canConfirm = computed(() => checked.value && !stale.value
  && (!spec.value.requireTypedConfirm || !typedTarget.value || typed.value === typedTarget.value))
// SAFE05：预览按屏幕出口脱敏展示，原值只进快照不回显
function masked(v, field) {
  const policy = loadPrivacy()
  return maskCell(field, v, 'screen', policy)
}
function confirm() {
  if (!canConfirm.value) return
  // 大影响/未知影响需第二次明确动作（37）
  if (needsReconfirm.value && !armed.value) { armed.value = true; return }
  emit('confirm')
}
function cancel() { emit('cancel') } // 取消即无写入（SAFE03）
</script>
<style scoped>
.cp-mask{position:fixed;inset:0;z-index:1300;background:rgba(0,0,0,.35);
  display:flex;align-items:center;justify-content:center}
.cp-panel{width:520px;max-width:calc(100vw - 32px);max-height:calc(100vh - 64px);overflow:auto;
  background:var(--surface,#fff);color:var(--text);border:1px solid var(--border);
  border-radius:8px;padding:16px;font-size:13px}
.cp-title{font-size:15px;font-weight:600;margin-bottom:4px}
.cp-target{color:var(--danger,#d64545);margin-bottom:10px;word-break:break-all}
.cp-body{display:flex;flex-direction:column;gap:6px}
.cp-table{width:100%;border-collapse:collapse}
.cp-table th,.cp-table td{border-bottom:1px solid var(--border);padding:4px 6px;text-align:left}
.warn{color:var(--danger,#d64545)}
.cp-summary{word-break:break-all;color:var(--text-2)}
.cp-note{margin-top:10px;color:var(--text-2)}
.cp-typed,.cp-check{display:flex;flex-direction:column;gap:6px;margin-top:12px}
.cp-check{flex-direction:row;align-items:center}
.cp-input{height:30px;border:1px solid var(--border);border-radius:6px;padding:0 8px;
  background:var(--surface,#fff);color:var(--text)}
.cp-actions{display:flex;justify-content:flex-end;gap:8px;margin-top:16px}
</style>
