<template>
  <!-- SAFE01 环境徽标：同名连接靠环境+目标区分；生产默认只读/临时授权倒计时 -->
  <span class="sb-wrap">
    <span class="sb-badge" :class="{ prod: isProduction(env) }" :title="targetLabel(asset, database)">
      {{ env || $t('未标记') }}<template v-if="readonly"> · {{ $t('只读') }}</template>
    </span>
    <span v-if="grant" class="sb-grant" :class="{ soon: grantSoon }">
      {{ grantRemainingText(grant, now) }}
      <template v-if="grantSoon">· {{ $t('即将到期') }}</template></span>
    <button v-if="envKind === 'unknown'" class="lm-btn ghost sb-act"
      :title="$t('未标记环境默认需确认写入，请在连接设置中标记生产/测试/开发')"
      @click="emit('mark-env')">{{ $t('标记环境') }}</button>
    <button v-if="envNeedsProtection(env) && !readonly && decision !== 'allowed_by_grant'"
      class="lm-btn ghost sb-act" @click="emit('request-grant')">{{ $t('临时授权写入') }}</button>
  </span>
</template>
<script setup>
import { computed, onBeforeUnmount, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { assetEnvOf, isProduction, envKindOf, envNeedsProtection, targetLabel,
  evaluateWrite, grantRemainingText, defaultProtectionPolicy } from './safety.js'
const props = defineProps({
  asset: { type: Object, required: true }, database: { type: String, default: '' },
  readonly: { type: Boolean, default: false }, grant: { type: Object, default: null },
  policy: { type: Object, default: () => defaultProtectionPolicy() },
})
const emit = defineEmits(['request-grant', 'mark-env', 'grant-expired'])
const now = ref(Date.now())
const timer = setInterval(() => { now.value = Date.now() }, 1000)
onBeforeUnmount(() => clearInterval(timer))
const env = computed(() => assetEnvOf(props.asset))
const decision = computed(() => evaluateWrite({ env: env.value,
  explicitReadonly: props.readonly, policy: props.policy, grant: props.grant,
  assetId: props.asset.id, now: now.value }))
const envKind = computed(() => envKindOf(env.value))
const grantSoon = computed(() => !!props.grant
  && props.grant.expiresAt - now.value > 0 && props.grant.expiresAt - now.value < 60000)
let expiredNotified = false
const timerCheck = setInterval(() => {
  if (props.grant && props.grant.expiresAt <= Date.now() && !expiredNotified) {
    expiredNotified = true
    emit('grant-expired', props.grant)
  }
  if (!props.grant) expiredNotified = false
}, 1000)
onBeforeUnmount(() => clearInterval(timerCheck))
</script>
<style scoped>
.sb-wrap{display:inline-flex;align-items:center;gap:6px;margin-left:10px;font-size:12px}
.sb-badge{padding:1px 8px;border-radius:10px;background:var(--hover,rgba(0,0,0,.06));color:var(--text-2)}
.sb-badge.prod{background:rgba(214,69,69,.14);color:var(--danger,#d64545);font-weight:600}
.sb-grant{color:var(--danger,#d64545)}
.sb-grant.soon{font-weight:700}
.sb-act{height:22px;font-size:12px}
</style>
