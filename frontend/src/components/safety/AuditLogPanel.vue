<template>
  <!-- SAFE04 操作审计 + SAFE05 隐私出口设置 + SAFE06 变更快照恢复 -->
  <div class="rh-panel">
    <div class="rh-toolbar">
      <input v-model="filter.target" class="lm-input mid" :placeholder="$t('目标/连接')">
      <input v-model="filter.project" class="lm-input mid" :placeholder="$t('项目')">
      <select v-model="filter.entrypoint" class="lm-input">
        <option value="">{{ $t('全部入口') }}</option>
        <option v-for="e in ENTRYPOINTS" :key="e" :value="e">{{ $t(e) }}</option>
      </select>
      <select v-model="filter.result" class="lm-input">
        <option value="">{{ $t('全部结果') }}</option>
        <option v-for="(label, k) in RESULTS" :key="k" :value="k">{{ $t(label) }}</option>
      </select>
      <input v-model="filter.task_id" class="lm-input mid" :placeholder="$t('任务 ID')">
      <button class="lm-btn" @click="load">{{ $t('查询') }}</button>
    </div>
    <div class="rh-row" style="margin-bottom:2px">
      <span class="rh-sub">{{ $t('隐私脱敏') }}：</span>
      <label v-for="exit in EXITS" :key="exit.key" class="rh-label">
        <input type="checkbox" v-model="privacy[exit.key]" @change="onPrivacyChange">
        {{ $t(exit.label) }}
      </label>
      <span class="rh-sub">{{ $t('脱敏展示不会被当作真实值保存') }}</span>
    </div>
    <div v-if="error" class="rh-warn">{{ error }}</div>
    <div v-if="notice" class="lm-snap-notice">{{ notice }}</div>

    <div class="lm-snap-head">
      <b>{{ $t('变更前快照') }}</b>
      <span class="rh-sub">{{ $t('写操作前自动保存，可预览后恢复；不可恢复的操作会标明原因') }}</span>
      <button class="lm-btn" @click="refreshSnapshots">{{ $t('刷新') }}</button>
    </div>
    <div class="lm-snap-list">
      <div v-for="snap in snapshots" :key="snap.id" class="lm-snap-item">
        <div class="lm-snap-main">
          <span class="lm-snap-title">{{ snap.action || snap.kind }}</span>
          <span class="rh-sub">{{ snap.target || snap.assetName || snap.path || snap.key || '' }}</span>
          <span class="rh-sub">{{ fmtTime(Math.floor(snap.createdAt / 1000)) }}</span>
          <span class="rh-tag" :class="{ warn: !snap.recoverable, bad: snap.status === 'failed' }">
            {{ snap.status === 'restored' ? $t('已恢复')
              : snap.recoverable ? $t('可恢复') : $t('不可自动恢复') }}
          </span>
        </div>
        <div class="lm-snap-detail">
          {{ $t('修改前') }}：{{ maskedSummary(snap.before) }}
          → {{ $t('修改后') }}：{{ maskedSummary(snap.after) }}
          <span v-if="snap.note" class="rh-warn">{{ snap.note }}</span>
        </div>
        <div class="lm-snap-actions">
          <button v-if="snap.recoverable && snap.status !== 'restored'" class="lm-btn"
            :disabled="restoring === snap.id" @click="restore(snap)">
            {{ restoring === snap.id ? $t('恢复中…') : $t('预览并恢复') }}
          </button>
          <button class="lm-btn" @click="removeSnapshot(snap.id)">{{ $t('删除快照') }}</button>
        </div>
      </div>
      <div v-if="!snapshots.length" class="rh-sub">{{ $t('暂无快照，执行写操作后自动生成') }}</div>
    </div>

    <div class="lm-grid-wrap rh-scroll">
      <table class="lm-grid">
        <thead><tr><th>{{ $t('时间') }}</th><th>{{ $t('项目') }}</th><th>{{ $t('目标') }}</th>
          <th>{{ $t('入口') }}</th><th>{{ $t('动作') }}</th><th>{{ $t('结果') }}</th><th>{{ $t('任务 ID') }}</th></tr></thead>
        <tbody>
          <tr v-for="e in rows" :key="e.id">
            <td>{{ fmtTime(e.created_at) }}</td><td>{{ e.project }}</td>
            <td :title="maskedText(e.detail)">{{ maskedText(e.target || e.asset_name) }}</td>
            <td>{{ $t(e.entrypoint) }}</td><td>{{ e.action }}</td>
            <td>
              <span class="rh-tag" :class="{ warn: e.result === 'unknown', bad: e.result === 'failed' }">
                {{ $t(RESULTS[e.result] || e.result) }}
              </span>
            </td>
            <td class="rh-mono">{{ e.task_id }}</td>
          </tr>
          <tr v-if="!rows.length"><td colspan="7" class="rh-sub">{{ $t('暂无数据') }}</td></tr>
        </tbody>
      </table>
    </div>
  </div>
</template>
<script setup>
import { onMounted, onUnmounted, reactive, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { auditList } from '../../api/safety-tasks.js'
import { basePreview, snapshotConflicts, assetEnvOf, targetLabel } from './safety.js'
import {
  loadPrivacy, savePrivacy, maskForCurrentExit, listSnapshots,
  updateSnapshot, deleteSnapshot, requestChangePreview,
} from './safety-runtime.js'
import '../roadmap-d/roadmap-d.css'

const ENTRYPOINTS = ['sql', 'table', 'sync', 'redis', 'file', 'docker', 'ai', 'terminal', 'schedule']
const RESULTS = { completed: '已完成', partial: '部分成功', failed: '失败', cancelled: '已取消', unknown: '结果未知' }
const EXITS = [{ key: 'screen', label: '屏幕' }, { key: 'copy', label: '复制' },
  { key: 'export', label: '导出' }, { key: 'ai', label: '发送给 AI' }]
const filter = reactive({ target: '', project: '', entrypoint: '', result: '', task_id: '', limit: 200 })
// SAFE05：开关持久化并被屏幕/复制/导出/AI 四出口实际消费
const privacy = reactive({ ...loadPrivacy() })
defineExpose({ privacy })
function onPrivacyChange() { savePrivacy({ ...privacy }) }
const rows = ref([]); const error = ref(''); const notice = ref('')
const snapshots = ref(listSnapshots()); const restoring = ref('')
const fmtTime = (s) => s ? new Date(s * 1000).toLocaleString() : ''
const maskedText = (v) => maskForCurrentExit(v ?? '', 'screen')
const maskedSummary = (v) => maskedText(
  v === null || v === undefined ? 'NULL'
    : typeof v === 'string' ? v.slice(0, 160) : JSON.stringify(v).slice(0, 160))
function refreshSnapshots() { snapshots.value = listSnapshots() }
function removeSnapshot(id) { deleteSnapshot(id); refreshSnapshots() }
async function load() {
  error.value = ''
  try { rows.value = await auditList({ ...filter }) || [] }
  catch (e) { error.value = String(e?.message || e) }
  refreshSnapshots()
}

async function resolveAsset(snap) {
  if (!snap.assetId) return {}
  const { assetList } = await import('../../api/tauri.js')
  const list = await assetList(null).catch(() => [])
  const found = (list || []).find(a => String(a.id) === String(snap.assetId))
  if (!found) throw new Error($t('原连接已不存在，无法恢复；请先恢复连接「{0}」', [snap.assetName || snap.assetId]))
  return snap.database ? { ...found, database: snap.database } : found
}

/** SAFE06 恢复：先取当前值做冲突检测，预览确认后才执行逆向操作 */
async function restore(snap) {
  restoring.value = snap.id; error.value = ''; notice.value = ''
  try {
    const tauri = await import('../../api/tauri.js')
    const asset = await resolveAsset(snap)
    let conflicts = []
    let checkNote = ''
    if (snap.kind === 'redis-string') {
      const current = await tauri.redisGet(asset, snap.key).catch(() => undefined)
      conflicts = snapshotConflicts(snap, current)
    } else if (snap.kind === 'local-file') {
      const current = await tauri.localReadFile(snap.path).catch(() => null)
      conflicts = snapshotConflicts(snap, current)
    } else if (snap.kind === 'table' && snap.checkSql?.length) {
      const counts = []
      for (const sql of snap.checkSql) {
        const res = await tauri.dbExecute(asset, sql).catch(() => null)
        counts.push(Number(res?.[0]?.rows?.[0]?.[0] ?? NaN))
      }
      checkNote = $t('当前匹配行数：{0}', [counts.join(', ')])
      if (counts.some(n => n === 0)) conflicts = [snap.table || 'table']
    }
    const preview = basePreview(asset, {
      assetName: snap.assetName || asset.name || '', database: snap.database || '',
      table: snap.table || snap.key || snap.path || '',
      summary: conflicts.length
        ? $t('检测到后续修改（冲突：{0}），恢复将覆盖当前值，请确认', [conflicts.join(', ')])
        : $t('恢复到变更前快照{0}', [checkNote ? '（' + checkNote + '）' : '']),
      changes: [{ field: snap.key || snap.table || snap.path || snap.kind,
        before: maskedSummary(snap.after), after: maskedSummary(snap.before) }],
      estimatedRows: 1, filter: snap.id + conflicts.join(','),
    })
    const ok = await requestChangePreview({
      action: 'restore_snapshot', env: assetEnvOf(asset),
      target: snap.target || targetLabel(asset), preview,
      recoverySupport: 'snapshot_restore',
    })
    if (!ok) { notice.value = $t('已取消恢复，未写入'); return }
    const skip = { skipPreview: true, skipSnapshot: true }
    if (snap.kind === 'redis-string') {
      if (snap.existed) await tauri.redisSet(asset, snap.key, snap.before, skip)
      else await tauri.redisDelete(asset, snap.key, skip)
    } else if (snap.kind === 'redis-lines') {
      await tauri.dbExecute(asset, (snap.beforeLines || []).join('\n'),
        { entrypoint: 'redis', ...skip })
    } else if (snap.kind === 'redis-import') {
      for (const key of snap.keys || []) {
        const before = snap.before?.[key]
        if (before === null || before === undefined) await tauri.redisDelete(asset, key, skip)
        else await tauri.redisSet(asset, key, before, skip)
      }
    } else if (snap.kind === 'table') {
      for (const sql of snap.restoreSql || []) {
        await tauri.dbExecute(asset, sql, { entrypoint: 'table', ...skip })
      }
    } else if (snap.kind === 'table-changeset') {
      const inverse = { rows: (snap.changeset?.rows || []).map(r => ({
        ...r, changes: (r.changes || []).map(c => ({
          ...c, old_value: c.new_value, new_value: c.old_value })) })) }
      const { wbBatchEditApply } = await import('../../api/db-workbench.js')
      await wbBatchEditApply(asset, snap.database || null, snap.table, inverse, skip)
    } else if (snap.kind === 'local-file') {
      if (snap.existed) await tauri.localWriteFile(snap.path, snap.before, skip)
      else await tauri.localRemove(snap.path, false, skip)
    } else if (snap.kind === 'rename') {
      if (snap.scope === 'local') await tauri.localRename(snap.to, snap.from, skip)
      else if (snap.scope === 'ftp') await tauri.ftpRename(asset, snap.to, snap.from, skip)
      else if (snap.scope === 'sftp') await tauri.sftpRename(asset, snap.to, snap.from, skip)
      else await tauri.remoteFileOp(asset, 'move', snap.to, snap.from, null, false, false, null, null, skip)
    } else {
      throw new Error($t('该快照类型不支持自动恢复'))
    }
    updateSnapshot(snap.id, { status: 'restored', restoredAt: Date.now() })
    notice.value = $t('已恢复到变更前快照')
    refreshSnapshots(); load()
  } catch (e) {
    error.value = $t('恢复失败：') + String(e?.message || e)
  } finally { restoring.value = '' }
}
onMounted(() => { load(); addEventListener('lmdesk:snapshots-changed', refreshSnapshots) })
onUnmounted(() => removeEventListener('lmdesk:snapshots-changed', refreshSnapshots))
</script>
<style scoped>
.lm-snap-head{display:flex;align-items:center;gap:8px;margin:8px 0 6px}
.lm-snap-list{display:flex;flex-direction:column;gap:6px;max-height:240px;overflow:auto;margin-bottom:10px}
.lm-snap-item{border:1px solid var(--border-soft,#e5e5e5);border-radius:6px;padding:8px 10px}
.lm-snap-main{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.lm-snap-title{font-weight:600}
.lm-snap-detail{margin-top:4px;word-break:break-all;color:var(--text-2)}
.lm-snap-actions{display:flex;gap:8px;margin-top:6px}
.lm-snap-notice{margin:6px 0;color:var(--success,#2e9e5b)}
</style>
