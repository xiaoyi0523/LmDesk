<template>
  <div class="async-state" role="alert">
    <v-icon size="30" color="var(--danger)">mdi-alert-circle-outline</v-icon>
    <div class="title">{{ $t('页面加载失败') }}</div>
    <div class="muted detail">{{ friendlyError(error, $t('组件加载失败')) }}</div>
    <button class="lm-btn primary" @click="retry && retry()">{{ $t('重新加载') }}</button>
  </div>
</template>
<script setup>
import { friendlyError } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
defineProps({ error: { type: [Object, String], default: null }, retry: Function, fail: Function })
</script>
<style scoped>
.async-state{height:100%;min-height:160px;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:10px;padding:24px;text-align:center}
.title{font-weight:600;font-size:14px}
.detail{font-size:12.5px;max-width:560px;word-break:break-word;line-height:1.6}
</style>
