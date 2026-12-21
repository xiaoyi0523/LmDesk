<template>
  <LmDialog v-if="!embedded" ref="dlg" :title="$t('SSH 隧道管理')" :width="980" preview @close="$emit('close')">
    <Panel />
    <template #footer><button class="lm-btn" @click="dlg?.close()">{{ $t('关闭') }}</button></template>
  </LmDialog>
  <Panel v-else />
</template>

<script setup>
import { ref } from 'vue'
import LmDialog from './LmDialog.vue'
import Panel from './TunnelPanel.vue'

defineProps({ embedded: { type: Boolean, default: false } })
defineEmits(['close'])
const dlg = ref(null)
</script>
