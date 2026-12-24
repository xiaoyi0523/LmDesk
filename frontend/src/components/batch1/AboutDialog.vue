<template>
  <!-- 关于弹窗（审计四-31）：真实安装 ID、GitHub 仓库/反馈入口、版本/通道/许可证 -->
  <LmDialog v-model="open" :width="420" hide-close :preview="preview" @close="emit('close')">
    <div class="about">
      <div class="about-name">LmDesk</div>
      <div class="about-line">{{ $t('环境: {0}', [env]) }}</div>
      <div class="about-line">{{ $t('App版本: {0}', [version]) }}</div>
      <div class="about-line">{{ $t('Commit: {0}', [build.commitShort || $t('未注入')]) }}
        <button v-if="build.commit" class="lm-btn ghost mini" @click="copyCommit">{{ $t('复制') }}</button>
        <span v-if="!build.commit" class="about-sub">
          {{ build.commitMissingReason === 'preview'
            ? $t('（浏览器预览无构建注入）') : $t('（该构建未注入 commit，无法与发布 tag 对账）') }}</span>
      </div>
      <div v-if="build.buildTime" class="about-line">{{ $t('构建时间: {0}', [build.buildTime]) }}</div>
      <div v-if="build.profile || build.target" class="about-line">
        {{ $t('构建: {0}', [[build.profile, build.target].filter(Boolean).join(' · ')]) }}</div>
      <div class="about-line">{{ $t('更新通道: {0}', [channelLabel]) }}</div>
      <div class="about-line">
        {{ $t('安装ID: {0}', [installId || '—']) }}
        <button v-if="installId" class="lm-btn ghost mini" @click="copyId">{{ $t('复制') }}</button>
      </div>
      <div class="about-line">{{ $t('系统: {0}', [os]) }}</div>
      <div class="about-line">{{ $t('架构: {0}', [arch]) }}</div>
      <div class="about-line">{{ $t('官网:') }}
        <a href="#" @click.prevent="openExternal('https://github.com/xiaoyi0523/LmDesk')">github.com/xiaoyi0523/LmDesk</a>
      </div>
      <div class="about-line">{{ $t('问题反馈:') }}
        <a href="#" @click.prevent="openExternal('https://github.com/xiaoyi0523/LmDesk/issues')">GitHub Issues</a>
      </div>
      <div class="about-line">{{ $t('开源许可证:') }}
        <a href="#" @click.prevent="openExternal('https://github.com/xiaoyi0523/LmDesk/blob/main/LICENSE')">MIT</a>
      </div>
      <div v-if="note" class="about-note">{{ note }}</div>
    </div>
    <template #footer>
      <button class="lm-btn ghost" @click="open=false">{{ $t('关闭') }}</button>
    </template>
  </LmDialog>
</template>
<script setup>
import { ref, computed, onMounted } from 'vue'
import LmDialog from '../shared/LmDialog.vue'
import { inTauriEnv, appInfo, invoke } from '../../api/tauri.js'
import { appSettings } from '../../api/app-settings.js'
import { normalizeBuildInfo } from '../../api/build-info.js'
import { t as $t } from '../../locales/index.js'
defineProps({ asset:Object, preview:Boolean })
const emit = defineEmits(['close'])
const open = ref(true); const note = ref('')
const env = ref(inTauriEnv() ? 'production' : $t('浏览器预览'))
const version = ref('0.1.0')
const build = ref(normalizeBuildInfo({}, { preview: !inTauriEnv() }))
const installId = ref('')
const os = ref(navigator.platform || 'unknown')
const arch = ref(/arm|aarch64/i.test(navigator.userAgent) ? 'arm64' : 'x86_64')
const channelLabel = computed(() =>
  appSettings['general/基本/更新通道'] === 'beta' ? $t('测试版 (beta)') : $t('稳定版 (stable)'))
async function openExternal(url) {
  if (inTauriEnv()) {
    try { await invoke('open_external_url', { url }); return } catch {}
  }
  window.open(url, '_blank', 'noopener')
}
async function copyCommit() {
  try { await navigator.clipboard.writeText(build.value.commit); note.value = $t('Commit 已复制') }
  catch { note.value = $t('复制失败，请手动选中复制') }
}
async function copyId() {
  try { await navigator.clipboard.writeText(installId.value); note.value = $t('安装ID已复制') }
  catch { note.value = $t('复制失败，请手动选中复制') }
}
onMounted(async ()=>{
  if(!inTauriEnv()) return
  try{
    const info = await appInfo()
    build.value = normalizeBuildInfo(info || {})
    if(info?.version) version.value = info.version
    if(info?.os) os.value = info.os
    if(info?.arch) arch.value = info.arch
  }catch{}
  try{ installId.value = await invoke('install_id') }catch{}
})
</script>
<style scoped>
.about{padding:4px 8px 0}
.about-name{font-size:20px;font-weight:600;margin-bottom:10px}
.about-line{font-size:14px;line-height:21px;word-break:break-all}
.about-line a{color:var(--primary)}
.about-note{text-align:center;color:var(--muted);font-size:12px;margin-top:8px}
.mini{padding:0 6px;font-size:12px}
.about-sub{color:var(--muted);font-size:12px}
</style>
