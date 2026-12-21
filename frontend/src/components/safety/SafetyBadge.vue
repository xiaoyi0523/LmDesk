<template>
  <!-- SAFE01 环境徽标：同名连接靠环境+目标区分；生产默认只读/临时授权倒计时 -->
  <span class="sb-wrap">
    <span class="sb-badge" :class="{ prod: isProduction(env) }" :title="targetLabel(asset, database)">
      {{ env || $t('未标记') }}<template v-if="readonly"> · {{ $t('只读') }}</template>
    </span>
    <span v-if="grant" class="sb-grant">{{ grantRemainingText(grant, now) }}</span>
    <button v-if="isProduction(env) && !readonly && decision !== 'allowed_by_grant'"
      class="hx-btn ghost sb-act" @click="emit('request-grant')">{{ $t('临时授权写入') }}</button>
  </span>
</template>
<script setup>
import { computed, onBeforeUnmount, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { assetEnvOf, isProduction, targetLabel, evaluateWrite, grantRemainingText,
  defaultProtectionPolicy } from './safety.js'
const props = defineProps({
  asset: { type: Object, required: true }, database: { type: String, default: '' },
  readonly: { type: Boolean, default: false }, grant: { type: Object, default: null },
  policy: { type: Object, default: () => defaultProtectionPolicy() },
})
const emit = defineEmits(['request-grant'])
const now = ref(Date.now())
const timer = setInterval(() => { now.value = Date.now() }, 1000)
onBeforeUnmount(() => clearInterval(timer))
const env = computed(() => assetEnvOf(props.asset))
const decision = computed(() => evaluateWrite({ env: env.value,
  explicitReadonly: props.readonly, policy: props.policy, grant: props.grant,
  assetId: props.asset.id, now: now.value }))
</script>
<style scoped>
.sb-wrap{display:inline-flex;align-items:center;gap:6px;margin-left:10px;font-size:12px}
.sb-badge{padding:1px 8px;border-radius:10px;background:var(--hover,rgba(0,0,0,.06));color:var(--text-2)}
.sb-badge.prod{background:rgba(214,69,69,.14);color:var(--danger,#d64545);font-weight:600}
.sb-grant{color:var(--danger,#d64545)}
.sb-act{height:22px;font-size:12px}
</style>
