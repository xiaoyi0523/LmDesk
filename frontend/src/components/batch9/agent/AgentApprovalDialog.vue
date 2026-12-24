<template>
  <!-- 危险操作审批弹窗：参考实现 Vuetify dialog 样式（LmDialog 壳），
       允许 / 拒绝 / 总是允许；点遮罩或关闭按拒绝处理，绝不默认放行。 -->
  <LmDialog :model-value="!!approval" :width="540" hide-close @close="decide('deny')">
    <div v-if="approval" class="approval">
      <div class="approval-head">
        <span class="approval-icon"><v-icon size="20">mdi-shield-alert-outline</v-icon></span>
        <div class="approval-titles">
          <div class="approval-title">{{ $t('危险操作审批') }}</div>
          <div class="approval-sub">{{ $t('Agent 请求执行以下操作，请确认是否允许') }}</div>
        </div>
      </div>
      <div v-if="approval.tool || approval.summary" class="approval-tool">
        <span v-if="approval.tool" class="tool-name mono">{{ approval.tool }}</span>
        <span v-if="approval.summary" class="tool-summary">{{ approval.summary }}</span>
      </div>
      <pre v-if="approval.detail" class="approval-detail mono">{{ $t(approval.detail || '') }}</pre>
      <pre v-if="diffText" class="approval-detail mono">{{ diffText }}</pre>
      <div v-if="privateTarget" class="approval-reason">
        <v-icon size="14">mdi-lan-disconnect</v-icon>
        <span>{{ $t('目标为内网/元数据地址，单次放行：') }}{{ privateTarget }}</span>
      </div>
      <div v-if="irreversible" class="approval-reason">
        <v-icon size="14">mdi-alert-octagon-outline</v-icon>
        <span>{{ $t('此操作不可撤销（超出文件账本上限或删除类操作）') }}</span>
      </div>
      <div v-if="approval.reason" class="approval-reason">
        <v-icon size="14">mdi-alert-outline</v-icon><span>{{ $t(approval.reason || '') }}</span>
      </div>
      <div v-if="error" class="approval-error">{{ error }}</div>
      <div class="approval-note">{{ $t('「总是允许」规则：') }}{{ ruleText }}</div>
      <div class="approval-actions">
        <button class="lm-btn ghost" :disabled="busy" @click="decide('deny')">{{ $t('拒绝') }}</button>
        <span class="sp"></span>
        <button class="lm-btn ghost" :disabled="busy" @click="decide('always_allow')">{{ $t('总是允许') }}</button>
        <button class="lm-btn primary" :disabled="busy" @click="decide('allow')">{{ $t('允许') }}</button>
      </div>
    </div>
  </LmDialog>
</template>
<script setup>
import LmDialog from '../../shared/LmDialog.vue'
import { t as $t } from '../../../locales/index.js'

import { computed } from 'vue'
const props = defineProps({
  approval: { type: Object, default: null },
  busy: Boolean,
  error: { type: String, default: '' },
})
const args = computed(() => props.approval?.args || {})
const ruleText = computed(() => {
  const a = args.value
  const parts = [`${$t('工具')} ${props.approval?.tool || ''}`]
  if (a.asset_id) parts.push(`${$t('资产')} ${a.asset_id}`)
  if (a.path || a.file_path) parts.push(`${$t('路径前缀')} ${a.path || a.file_path}`)
  if (a.command || a.sql) parts.push(`${$t('命令/SQL 前缀')} ${String(a.command || a.sql).slice(0, 120)}`)
  parts.push($t('有效期 30 天，可在静默权限面板撤销'))
  return parts.join(' · ')
})
const diffText = computed(() => {
  const a = args.value
  if (a.old_string != null || a.new_string != null) {
    return `- ${String(a.old_string ?? '').slice(0, 2000)}\n+ ${String(a.new_string ?? '').slice(0, 2000)}`
  }
  if (a.content != null && ['write', 'edit'].includes(props.approval?.tool)) {
    return `+ ${String(a.content).slice(0, 2000)}`
  }
  return ''
})
const privateTarget = computed(() => {
  const url = String(args.value.url || '')
  return /(^|\/\/)(127\.|10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|169\.254\.|\[::1\]|localhost)/.test(url)
    ? url : ''
})
const irreversible = computed(() => args.value.allow_irreversible === true
  || ['delete'].includes(props.approval?.tool))
const emit = defineEmits(['decide'])
function decide(decision) { emit('decide', decision) }
</script>
<style scoped>
/* 无 title 时 LmDialog body 为 flush（padding:0），此处按常规弹窗内边距补齐：
   与 lm-dialog-body 的左右/底部 16px 一致，四周留白，内容与按钮不贴边。 */
.approval{padding:16px}
.approval-head{display:flex;align-items:center;gap:12px}
.approval-icon{width:38px;height:38px;flex:none;border-radius:50%;display:inline-flex;
  align-items:center;justify-content:center;color:var(--danger);
  background:rgba(216,67,21,.10)}
.approval-title{font-size:15px;font-weight:600;color:var(--text)}
.approval-sub{font-size:12px;color:var(--muted);margin-top:2px}
.approval-tool{display:flex;align-items:baseline;gap:8px;margin-top:14px;font-size:12.5px;min-width:0}
.tool-name{flex:none;color:var(--primary);font-size:12px}
.tool-summary{color:var(--text-2);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.approval-detail{background:var(--surface-2);border:1px solid var(--border-soft);border-radius:8px;
  padding:10px 13px;margin:10px 0 0;font-size:12px;line-height:1.65;color:var(--text);
  overflow:auto;max-height:220px;white-space:pre-wrap;word-break:break-word}
.approval-reason{display:flex;gap:6px;align-items:flex-start;margin-top:10px;font-size:12px;
  color:var(--danger);line-height:1.55}
.approval-error{margin-top:10px;font-size:12px;color:var(--danger);white-space:pre-wrap;word-break:break-word}
.approval-note{margin-top:12px;font-size:11.5px;color:var(--muted)}
.approval-actions{display:flex;align-items:center;gap:8px;margin-top:18px}
.approval-actions .sp{flex:1}
.approval-actions .lm-btn{padding:0 16px;height:32px}
</style>
