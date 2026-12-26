<template>
  <LmDialog v-if="info" :title="$t('同名文件已存在')" :width="520" @close="finish(null)">
    <div class="route mono" :title="info.sourcePath + ' → ' + info.targetPath">
      {{ info.sourcePath }} → {{ info.targetPath }}
    </div>
    <table class="cmp">
      <thead><tr><th></th><th>{{ $t('将写入') }}</th><th>{{ $t('已存在') }}</th></tr></thead>
      <tbody>
        <tr><td>{{ $t('大小') }}</td>
          <td :class="{ diff: cmp.sizeDiff }">{{ fmtBytes(cmp.sourceSize) }}</td>
          <td :class="{ diff: cmp.sizeDiff }">{{ fmtBytes(cmp.targetSize) }}</td></tr>
        <tr><td>{{ $t('修改时间') }}</td>
          <td :class="{ diff: cmp.freshness !== 'same' && cmp.freshness !== 'unknown' }">{{ fmtTime(cmp.sourceMtime) }}</td>
          <td :class="{ diff: cmp.freshness !== 'same' && cmp.freshness !== 'unknown' }">{{ fmtTime(cmp.targetMtime) }}</td></tr>
      </tbody>
    </table>
    <div class="hint">{{ freshnessText }}</div>
    <div class="policies">
      <label v-for="p in policies" :key="p.key" class="policy">
        <input type="radio" v-model="policy" :value="p.key">{{ $t(p.label) }}
      </label>
    </div>
    <label class="remember"><input type="checkbox" v-model="remember">
      {{ $t('设为默认策略（下次同名直接按此处理）') }}</label>
    <template #footer>
      <button class="lm-btn" @click="finish(null)">{{ $t('取消传输') }}</button>
      <button class="lm-btn primary" @click="finish({ policy, remember })">
        {{ $t('按所选策略继续') }}</button>
    </template>
  </LmDialog>
</template>
<script setup>
import { ref, computed } from 'vue'
import LmDialog from '../shared/LmDialog.vue'
import { t as $t } from '../../locales/index.js'
import { compareSameName, normalizePolicy } from './ssh-file-features.js'

const info = ref(null)
const policy = ref('overwrite')
const remember = ref(false)
let resolver = null
const policies = [
  { key: 'skip', label: '跳过' },
  { key: 'overwrite', label: '覆盖' },
  { key: 'rename', label: '自动改名' },
  { key: 'newer', label: '仅更新较新文件' },
]
const cmp = computed(() => info.value
  ? compareSameName(info.value.source, info.value.target)
  : compareSameName({}, {}))
const freshnessText = computed(() => ({
  newer: $t('将写入的文件更新'),
  older: $t('已存在的文件更新，覆盖会丢失较新内容'),
  same: $t('两边修改时间相同'),
  unknown: $t('有一侧修改时间查不到，无法判断新旧'),
}[cmp.value.freshness]))
const fmtBytes = (n) => n == null ? $t('查不到')
  : n < 1024 ? n + ' B'
  : n < 1048576 ? (n / 1024).toFixed(1) + ' KB'
  : (n / 1048576).toFixed(1) + ' MB'
const fmtTime = (sec) => sec == null ? $t('查不到')
  : new Date(sec * 1000).toLocaleString('zh-CN', { hour12: false })

function open(next) {
  info.value = next
  policy.value = normalizePolicy(next.defaultPolicy)
  remember.value = false
  return new Promise((resolve) => { resolver = resolve })
}
function finish(result) {
  info.value = null
  resolver?.(result)
  resolver = null
}
defineExpose({ open })
</script>
<style scoped>
.route{font-size:12px;color:var(--text-2);word-break:break-all;margin-bottom:10px}
.cmp{width:100%;border-collapse:collapse;font-size:12px}
.cmp th,.cmp td{padding:6px 8px;border-bottom:1px solid var(--border-soft);text-align:left}
.cmp th{color:var(--text-2);font-weight:500}
.cmp td.diff{color:var(--warning);font-weight:600}
.hint{font-size:12px;color:var(--text-2);margin:8px 0}
.policies{display:grid;grid-template-columns:1fr 1fr;gap:6px;margin:8px 0}
.policy{display:flex;gap:6px;align-items:center;padding:8px 10px;
  border:1px solid var(--border-soft);border-radius:8px;cursor:pointer;font-size:13px}
.remember{display:flex;gap:6px;align-items:center;font-size:12px;color:var(--text-2)}
</style>
