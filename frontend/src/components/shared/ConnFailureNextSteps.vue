<template>
  <span class="conn-next">
    <button class="lm-btn small" :title="$t('连接诊断')" @click="aiConn">
      <v-icon size="13">mdi-creation-outline</v-icon>{{ $t('连接诊断') }}</button>
    <button v-for="a in actions" :key="a.key" class="lm-btn small"
      :disabled="a.disabled" :title="a.disabled ? $t(a.reason) : $t(a.label)"
      @click="go(a)">
      <v-icon size="13">{{ a.icon }}</v-icon>{{ $t(a.label) }}
    </button>
  </span>
</template>

<script setup>
// 阶段 2 连接失败排查链：查看隧道 / 本地终端 ping·telnet 预填 /
// 问 AI 带错误 / 编辑连接。挂在连接错误横幅与首页离线卡。
import { computed } from 'vue'
import { connFailureActions } from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { runAiAction } from '../ai-inline/ai-inline.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ asset: { type: Object, default: null },
  error: { type: String, default: '' } })
const actions = computed(() => connFailureActions(
  { asset: props.asset, error: props.error }))
function go(a) { if (!a.disabled && a.intent) dispatchSceneIntent(a.intent) }
// 原位 AI：连接失败分类诊断只读，修复走既有排查链
function aiConn() {
  runAiAction('conn.diagnose', { title: $t('连接诊断'), asset: props.asset,
    objectName: props.asset?.name || '', text: props.error,
    evidence: [{ label: $t('报错'), value: String(props.error || '').slice(0, 160) }] })
}
</script>

<style scoped>
.conn-next{display:inline-flex;gap:6px;flex-wrap:wrap;align-items:center}
.lm-btn.small{display:inline-flex;align-items:center;gap:3px;
  padding:2px 8px;font-size:12px}
.lm-btn.small:disabled{opacity:.45;cursor:not-allowed}
</style>
