<template>
  <!-- 参考实现关于弹窗实测：宽约400，标题20，信息行14/21左对齐，官网链接，客服微信居中，右下「关闭」文字钮 -->
  <LmDialog v-model="open" :width="400" hide-close :preview="preview" @close="emit('close')">
    <div class="about">
      <div class="about-name">LmDesk</div>
      <div class="about-line">{{ $t('环境: {0}', [env]) }}</div>
      <div class="about-line">{{ $t('App版本: {0}', [version]) }}</div>
      <div class="about-line">{{ $t('用户ID: None') }}</div>
      <div class="about-line">{{ $t('系统: {0}', [os]) }}</div>
      <div class="about-line">{{ $t('架构: {0}', [arch]) }}</div>
      <div class="about-line">{{ $t('官网:') }} <a href="#" @click.prevent="note=$t('官网尚未上线（开发版）')">https://lmdesk.cn</a></div>
      <div class="about-line">{{ $t('官方邮箱: support@lmdesk.cn') }}</div>
      <div class="about-wechat">{{ $t('官方客服微信') }}</div>
      <div v-if="note" class="about-note">{{ note }}</div>
    </div>
    <template #footer>
      <button class="lm-btn ghost" @click="open=false">{{ $t('关闭') }}</button>
    </template>
  </LmDialog>
</template>
<script setup>
import { ref, onMounted } from 'vue'
import LmDialog from '../shared/LmDialog.vue'
import { inTauriEnv, appInfo } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'
defineProps({ asset:Object, preview:Boolean })
const emit = defineEmits(['close'])
const open = ref(true); const note = ref('')
const env = ref(inTauriEnv() ? 'production' : $t('浏览器预览'))
const version = ref('0.1.0')
const os = ref(navigator.platform || 'unknown')
const arch = ref(/arm|aarch64/i.test(navigator.userAgent) ? 'arm64' : 'x86_64')
onMounted(async ()=>{
  if(!inTauriEnv()) return
  try{
    const info = await appInfo()
    if(info?.version) version.value = info.version
    if(info?.os) os.value = info.os
    if(info?.arch) arch.value = info.arch
  }catch{}
})
</script>
<style scoped>
.about{padding:4px 8px 0}
.about-name{font-size:20px;font-weight:600;margin-bottom:10px}
.about-line{font-size:14px;line-height:21px;word-break:break-all}
.about-line a{color:var(--primary)}
.about-wechat{text-align:center;font-size:14px;margin-top:6px}
.about-note{text-align:center;color:var(--muted);font-size:12px;margin-top:8px}
</style>
