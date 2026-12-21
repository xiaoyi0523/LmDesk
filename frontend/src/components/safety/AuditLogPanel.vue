<template>
  <!-- SAFE04 操作审计 + SAFE05 隐私出口设置 -->
  <div class="al-panel">
    <div class="al-head">
      <strong>{{ $t('操作审计') }}</strong>
      <input v-model="filter.target" class="al-input" :placeholder="$t('目标/连接')">
      <input v-model="filter.project" class="al-input" :placeholder="$t('项目')">
      <select v-model="filter.entrypoint" class="al-input">
        <option value="">{{ $t('全部入口') }}</option>
        <option v-for="e in ENTRYPOINTS" :key="e" :value="e">{{ $t(e) }}</option>
      </select>
      <select v-model="filter.result" class="al-input">
        <option value="">{{ $t('全部结果') }}</option>
        <option v-for="(label, k) in RESULTS" :key="k" :value="k">{{ $t(label) }}</option>
      </select>
      <input v-model="filter.task_id" class="al-input" :placeholder="$t('任务 ID')">
      <button class="hx-btn" @click="load">{{ $t('查询') }}</button>
    </div>
    <div class="al-privacy">
      <span>{{ $t('隐私脱敏') }}：</span>
      <label v-for="exit in EXITS" :key="exit.key">
        <input type="checkbox" v-model="privacy[exit.key]"> {{ $t(exit.label) }}
      </label>
      <span class="al-dim">{{ $t('脱敏展示不会被当作真实值保存') }}</span>
    </div>
    <div v-if="error" class="al-err">{{ error }}</div>
    <table class="al-table">
      <thead><tr><th>{{ $t('时间') }}</th><th>{{ $t('项目') }}</th><th>{{ $t('目标') }}</th>
        <th>{{ $t('入口') }}</th><th>{{ $t('动作') }}</th><th>{{ $t('结果') }}</th><th>{{ $t('任务 ID') }}</th></tr></thead>
      <tbody>
        <tr v-for="e in rows" :key="e.id">
          <td>{{ fmtTime(e.created_at) }}</td><td>{{ e.project }}</td>
          <td :title="e.detail">{{ e.target || e.asset_name }}</td>
          <td>{{ $t(e.entrypoint) }}</td><td>{{ e.action }}</td>
          <td :class="{ warn: e.result === 'unknown' || e.result === 'failed' }">{{ $t(RESULTS[e.result] || e.result) }}</td>
          <td class="al-mono">{{ e.task_id }}</td>
        </tr>
        <tr v-if="!rows.length"><td colspan="7" class="al-dim">{{ $t('暂无数据') }}</td></tr>
      </tbody>
    </table>
  </div>
</template>
<script setup>
import { onMounted, reactive, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { auditList } from '../../api/safety-tasks.js'
import { defaultPrivacyPolicy } from './safety.js'
const ENTRYPOINTS = ['sql', 'table', 'sync', 'redis', 'file', 'docker', 'ai', 'terminal', 'schedule']
const RESULTS = { completed: '已完成', partial: '部分成功', failed: '失败', cancelled: '已取消', unknown: '结果未知' }
const EXITS = [{ key: 'screen', label: '屏幕' }, { key: 'copy', label: '复制' },
  { key: 'export', label: '导出' }, { key: 'ai', label: '发送给 AI' }]
const filter = reactive({ target: '', project: '', entrypoint: '', result: '', task_id: '', limit: 200 })
const privacy = reactive(defaultPrivacyPolicy())
defineExpose({ privacy })
const rows = ref([]); const error = ref('')
const fmtTime = (s) => s ? new Date(s * 1000).toLocaleString() : ''
async function load() {
  error.value = ''
  try { rows.value = await auditList({ ...filter }) || [] }
  catch (e) { error.value = String(e?.message || e) }
}
onMounted(load)
</script>
<style scoped>
.al-panel{font-size:12px;color:var(--text);padding:12px}
.al-head{display:flex;flex-wrap:wrap;gap:8px;align-items:center;margin-bottom:10px}
.al-input{height:28px;border:1px solid var(--border);border-radius:6px;padding:0 8px;
  background:var(--surface,#fff);color:var(--text)}
.al-privacy{display:flex;flex-wrap:wrap;gap:12px;align-items:center;margin-bottom:10px}
.al-dim{color:var(--text-2)} .al-err{color:var(--danger,#d64545);margin-bottom:8px}
.al-table{width:100%;border-collapse:collapse}
.al-table th,.al-table td{border-bottom:1px solid var(--border);padding:6px;text-align:left}
.warn{color:var(--danger,#d64545)} .al-mono{font-family:monospace;font-size:11px}
</style>
