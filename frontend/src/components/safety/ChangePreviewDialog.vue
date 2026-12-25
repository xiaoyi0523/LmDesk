<template>
  <!-- SAFE02 变更预览 + SAFE03 高风险确认 + SAFE06 恢复说明（统一入口）
       层级：Teleport 到 body + z-index 2600，高于 LmDialog(2000)，
       从 AI 补全注释等弹窗里触发确认时不再被遮挡；低于菜单/tooltip(3000)。 -->
  <Teleport to="body">
    <Transition name="lm-pop">
      <div v-if="open" class="cp-mask" @click.self="cancel">
        <div class="cp-panel" role="dialog" aria-modal="true">
          <div class="cp-head">
            <span class="cp-head-icon"><v-icon size="20">mdi-shield-alert-outline</v-icon></span>
            <div class="cp-head-text">
              <div class="cp-title">{{ actionLabel }}</div>
              <div v-if="previewTarget" class="cp-target" :title="previewTarget">{{ previewTarget }}</div>
            </div>
            <button class="lm-icon-btn" :title="$t('关闭')" @click="cancel"><v-icon size="17">mdi-close</v-icon></button>
          </div>

          <div class="cp-scroll">
            <div v-if="!preview" class="cp-card">
              <div class="cp-row">
                <span class="cp-label">{{ $t('目标') }}</span>
                <span class="cp-value">{{ target || $t('未提供预览') }}</span>
              </div>
              <div class="cp-warn"><v-icon size="15">mdi-alert-circle-outline</v-icon>{{ $t('无变更预览：影响范围未知，确认后直接执行') }}</div>
            </div>

            <div v-if="preview" class="cp-card">
              <div class="cp-row">
                <span class="cp-label">{{ $t('连接') }}</span>
                <span class="cp-value">
                  <v-icon size="14" class="cp-value-icon">mdi-database-outline</v-icon>{{ preview.assetName }}
                  <span class="lm-tag" :class="{ prod: isProdEnv }">{{ preview.env || $t('未标记') }}</span>
                </span>
              </div>
              <div v-if="preview.database" class="cp-row">
                <span class="cp-label">{{ $t('库') }}</span>
                <span class="cp-value mono">{{ preview.database }}<template v-if="preview.schema"> / {{ preview.schema }}</template><template v-if="preview.table"> / {{ preview.table }}</template></span>
              </div>
              <div v-if="preview.summary" class="cp-summary mono">{{ masked(preview.summary) }}</div>

              <div v-if="preview.changes?.length" class="cp-table-wrap">
                <table class="cp-table">
                  <thead><tr><th>{{ $t('字段') }}</th><th>{{ $t('修改前') }}</th><th>{{ $t('修改后') }}</th></tr></thead>
                  <tbody><tr v-for="c in preview.changes" :key="c.field">
                    <td class="mono">{{ c.field }}</td>
                    <td class="cp-before">{{ c.before == null ? 'NULL' : masked(c.before, c.field) }}</td>
                    <td class="cp-after">{{ c.after == null ? 'NULL' : masked(c.after, c.field) }}</td>
                  </tr></tbody>
                </table>
              </div>

              <div class="cp-stats">
                <div class="cp-stat" :class="{ warn: preview.deleteCount === null }">
                  <span class="cp-stat-value">{{ preview.deleteCount == null ? '—' : preview.deleteCount }}</span>
                  <span class="cp-stat-label">{{ preview.deleteCount === null ? $t('删除行数未知') : $t('删除行数') }}</span>
                </div>
                <div class="cp-stat" :class="{ warn: preview.estimatedRows == null }">
                  <span class="cp-stat-value">{{ preview.estimatedRows == null ? '—' : preview.estimatedRows }}</span>
                  <span class="cp-stat-label">{{ preview.estimatedRows == null ? $t('预计影响行数未知') : $t('预计影响行数') }}</span>
                </div>
              </div>

              <div v-if="stale" class="cp-warn"><v-icon size="15">mdi-alert-circle-outline</v-icon>{{ $t('目标或筛选条件已变化，旧预览已失效，请取消后重新预览') }}</div>
              <div v-else-if="needsReconfirm" class="cp-warn"><v-icon size="15">mdi-alert-circle-outline</v-icon>{{ $t('影响范围较大或未知，请再次确认') }}</div>
            </div>

            <div class="cp-note">
              <v-icon size="15">mdi-information-outline</v-icon>
              <span>{{ $t(RECOVERY_NOTES[recoverySupport]) }}</span>
            </div>

            <label v-if="spec.requireTypedConfirm" class="cp-typed">
              <span>{{ $t('高风险操作，请输入连接名确认') }}</span>
              <input v-model="typed" class="lm-input" :placeholder="typedTarget">
            </label>
            <label class="cp-check" :class="{ on: checked }">
              <input type="checkbox" v-model="checked">
              <span>{{ $t('我已核对目标与影响范围') }}</span>
            </label>
          </div>

          <div class="cp-actions">
            <button class="lm-btn cp-btn" @click="cancel">{{ $t('取消') }}</button>
            <button class="lm-btn danger cp-btn" :disabled="!canConfirm" @click="confirm">
              <v-icon size="14">mdi-check</v-icon>
              {{ needsReconfirm && !armed ? $t('我已核对，继续') : $t('确认执行') }}</button>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>
<script setup>
import { computed, ref, watch } from 'vue'
import { t as $t } from '../../locales/index.js'
import { confirmSpec, previewNeedsReconfirm, previewStale,
  RECOVERY_NOTES, RISK_ACTIONS, defaultProtectionPolicy, maskCell } from './safety.js'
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
const actionLabel = computed(() => $t(RISK_ACTIONS[props.action] || props.action))
const previewTarget = computed(() => props.target)
const isProdEnv = computed(() => /prod|生产/i.test(props.preview?.env || props.env || ''))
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
/* 现代确认弹窗：与 LmDialog 同一套主题变量（surface/primary/danger/shadow），
   圆角与留白放大一档，信息分区卡片化；层级 2600 压过普通弹窗 2000。 */
.cp-mask{position:fixed;inset:0;z-index:2600;background:rgba(0,0,0,.38);
  backdrop-filter:blur(2px);-webkit-backdrop-filter:blur(2px);
  display:flex;align-items:center;justify-content:center;padding:24px}
html[data-theme="dark"] .cp-mask{background:rgba(0,0,0,.5)}
.cp-panel{width:560px;max-width:100%;max-height:100%;display:flex;flex-direction:column;
  background:var(--surface);color:var(--text);border:1px solid var(--border-soft);
  border-radius:14px;box-shadow:var(--shadow);overflow:hidden;font-size:13px}
.cp-head{display:flex;align-items:flex-start;gap:12px;padding:18px 18px 14px;flex:none}
.cp-head-icon{width:40px;height:40px;flex:none;display:flex;align-items:center;justify-content:center;
  border-radius:11px;color:var(--danger);background:rgba(216,67,21,.1)}
.cp-head-text{flex:1;min-width:0;padding-top:1px}
.cp-title{font-size:16px;font-weight:700;line-height:1.35}
.cp-target{margin-top:2px;font-size:12px;color:var(--muted);word-break:break-all;
  display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.cp-scroll{overflow:auto;padding:2px 18px 16px;display:flex;flex-direction:column;gap:12px}
.cp-card{background:var(--surface-2);border:1px solid var(--border-soft);border-radius:11px;
  padding:13px 14px;display:flex;flex-direction:column;gap:10px}
.cp-row{display:flex;align-items:center;gap:12px;min-height:20px}
.cp-label{width:44px;flex:none;font-size:12px;color:var(--muted)}
.cp-value{display:inline-flex;align-items:center;gap:6px;font-weight:600;word-break:break-all}
.cp-value-icon{color:var(--muted)}
.cp-value .lm-tag{font-weight:400}
.cp-value .lm-tag.prod{color:var(--danger);border-color:rgba(216,67,21,.45);background:rgba(216,67,21,.08)}
.cp-summary{background:var(--editor);border:1px solid var(--border-soft);border-radius:8px;
  padding:9px 11px;font-size:12px;line-height:1.55;color:var(--text-2);
  word-break:break-all;white-space:pre-wrap;max-height:132px;overflow:auto}
.cp-table-wrap{border:1px solid var(--border-soft);border-radius:8px;overflow:auto;max-height:220px;background:var(--surface)}
.cp-table{width:100%;border-collapse:collapse;font-size:12px}
.cp-table th{position:sticky;top:0;background:var(--th-bg);color:var(--muted);font-weight:600;
  text-align:left;padding:7px 10px;border-bottom:1px solid var(--border-soft);white-space:nowrap}
.cp-table td{padding:7px 10px;border-bottom:1px solid var(--border-soft);word-break:break-all;vertical-align:top}
.cp-table tbody tr:last-child td{border-bottom:none}
.cp-before{color:var(--muted)}
.cp-after{font-weight:600}
.cp-stats{display:flex;gap:10px}
.cp-stat{flex:1;display:flex;flex-direction:column;align-items:center;gap:1px;
  background:var(--surface);border:1px solid var(--border-soft);border-radius:9px;padding:9px 8px}
.cp-stat-value{font-size:18px;font-weight:700;line-height:1.25}
.cp-stat-label{font-size:11px;color:var(--muted);text-align:center}
.cp-stat.warn .cp-stat-value,.cp-stat.warn .cp-stat-label{color:var(--danger)}
.cp-warn{display:flex;align-items:flex-start;gap:7px;padding:9px 11px;border-radius:8px;
  color:var(--danger);background:rgba(216,67,21,.07);border:1px solid rgba(216,67,21,.35);
  font-size:12px;line-height:1.5}
.cp-warn .v-icon{flex:none;margin-top:1px}
.cp-note{display:flex;align-items:flex-start;gap:7px;color:var(--muted);font-size:12px;line-height:1.55;padding:0 2px}
.cp-note .v-icon{flex:none;margin-top:1px}
.cp-typed{display:flex;flex-direction:column;gap:7px;font-size:12px;color:var(--text-2)}
.cp-check{display:flex;align-items:center;gap:9px;padding:11px 13px;cursor:pointer;
  border:1px solid var(--border-soft);border-radius:10px;background:var(--surface);
  font-size:13px;transition:border-color .15s var(--ease),background-color .15s var(--ease)}
.cp-check:hover{border-color:var(--border)}
.cp-check.on{border-color:var(--primary);background:var(--primary-soft)}
.cp-check input{width:16px;height:16px;accent-color:var(--primary);flex:none;cursor:pointer}
.cp-actions{display:flex;justify-content:flex-end;gap:9px;flex:none;
  padding:13px 18px;border-top:1px solid var(--border-soft);background:var(--surface-2)}
.cp-btn{height:34px;min-width:84px;padding:0 18px;border-radius:8px;font-size:13px;font-weight:600}
</style>
