<template>
  <!-- SAFE04 操作审计 + SAFE05 隐私出口设置 + SAFE06 变更快照恢复 -->
  <div class="rh-panel">
    <div class="rh-stats">
      <div class="rh-stat"><div class="n">{{ total }}</div><div class="l">{{ $t('审计记录') }}</div></div>
      <div class="rh-stat"><div class="n">{{ snapshots.length }}</div><div class="l">{{ $t('变更前快照') }}</div></div>
      <div class="rh-stat"><div class="n">{{ usage ? Math.round(usage.bytes / 1024) : '—' }}<span v-if="usage" class="rh-sub"> KB</span></div><div class="l">{{ $t('快照占用') }}</div></div>
      <div class="rh-stat"><div class="n">{{ customRules.length }}</div><div class="l">{{ $t('自定义脱敏规则') }}</div></div>
    </div>
    <div class="rh-toolbar">
      <input v-model="filter.target" class="lm-input wide" :placeholder="$t('目标/连接')">
      <select v-model="filter.result" class="lm-input">
        <option value="">{{ $t('全部结果') }}</option>
        <option v-for="(label, k) in RESULTS" :key="k" :value="k">{{ $t(label) }}</option>
      </select>
      <button class="lm-btn primary" @click="page = 0; load()">{{ $t('查询') }}</button>
      <button class="rh-fold" :class="{ open: showMore }" @click="showMore = !showMore">
        {{ $t('更多筛选') }}<v-icon size="15">mdi-chevron-down</v-icon></button>
      <span style="flex:1"></span>
      <button class="lm-btn ghost" @click="exportAudit('json')">{{ $t('导出 JSON') }}</button>
      <button class="lm-btn ghost" @click="exportAudit('csv')">{{ $t('导出 CSV') }}</button>
    </div>
    <div v-if="showMore" class="rh-toolbar">
      <input v-model="filter.project" class="lm-input mid" :placeholder="$t('项目')">
      <select v-model="filter.entrypoint" class="lm-input">
        <option value="">{{ $t('全部入口') }}</option>
        <option v-for="e in ENTRYPOINTS" :key="e" :value="e">{{ $t(e) }}</option>
      </select>
      <input v-model="filter.task_id" class="lm-input mid" :placeholder="$t('任务 ID')">
      <input v-model="filter.asset_id" class="lm-input mid" :placeholder="$t('连接 ID')">
      <input v-model="filter.source" class="lm-input mid" :placeholder="$t('来源（场景链）')">
      <input v-model="fromDate" type="date" class="lm-input" :title="$t('开始日期')">
      <input v-model="toDate" type="date" class="lm-input" :title="$t('结束日期')">
      <span style="flex:1"></span>
      <button class="lm-btn ghost" @click="verifyChain">{{ $t('校验审计链') }}</button>
      <button class="lm-btn ghost" @click="pruneAudit">{{ $t('清理 90 天前') }}</button>
    </div>
    <div class="rh-sec" style="padding:12px 16px">
      <div class="rh-row">
        <span class="au-sec-t" :title="$t('脱敏展示不会被当作真实值保存')">{{ $t('隐私脱敏') }}</span>
        <label v-for="exit in EXITS" :key="exit.key" class="rh-label">
          <input type="checkbox" v-model="privacy[exit.key]" @change="onPrivacyChange">
          {{ $t(exit.label || '') }}
        </label>
        <span style="flex:1"></span>
        <button class="rh-fold" :class="{ open: showRules }" @click="showRules = !showRules">
          {{ $t('自定义脱敏规则') }}<v-icon size="15">mdi-chevron-down</v-icon></button>
      </div>
      <template v-if="showRules">
        <div class="rh-toolbar" style="margin-top:12px">
          <input v-model="ruleDraft.field" class="lm-input mid" :placeholder="$t('字段名')">
          <input v-model="ruleDraft.pattern" class="lm-input wide" :placeholder="$t('正则（可选）')">
          <input v-model="ruleSample" class="lm-input wide" :placeholder="$t('试跑样例')">
          <button class="lm-btn" @click="previewRule">{{ $t('试跑') }}</button>
          <button class="lm-btn primary" @click="addRule">{{ $t('添加规则') }}</button>
        </div>
        <div v-if="rulePreview" class="rh-note" style="margin-top:10px">{{ rulePreview }}</div>
        <div v-for="(r, i) in customRules" :key="i" class="rh-kv">
          <span class="k rh-mono">{{ r.field || '' }} {{ r.pattern || '' }}</span>
          <span class="v"><button class="lm-icon-btn" :title="$t('删除')" @click="removeRule(i)">
            <v-icon size="15">mdi-trash-can-outline</v-icon></button></span>
        </div>
      </template>
    </div>
    <div v-if="error" class="rh-warn">{{ error }}</div>
    <div v-if="notice" class="lm-snap-notice">{{ notice }}</div>

    <div class="lm-snap-head">
      <b :title="$t('写操作前自动保存，可预览后恢复；不可恢复的操作会标明原因')">{{ $t('变更前快照') }}</b>
      <span v-if="usage?.near_limit" class="rh-tag warn">{{ $t('接近上限，请清理旧快照') }}</span>
      <span style="flex:1"></span>
      <button class="lm-icon-btn" :title="$t('刷新')" @click="refreshSnapshots"><v-icon size="16">mdi-refresh</v-icon></button>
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
          <span v-if="snap.note" class="rh-warn">{{ $t(snap.note || '') }}</span>
        </div>
        <div class="lm-snap-actions">
          <button v-if="snap.recoverable && snap.status !== 'restored'" class="lm-btn"
            :disabled="restoring === snap.id" @click="restore(snap)">
            {{ restoring === snap.id ? $t('恢复中…') : $t('预览并恢复') }}
          </button>
          <button class="lm-btn" @click="removeSnapshot(snap.id)">{{ $t('删除快照') }}</button>
        </div>
      </div>
      <div v-if="!snapshots.length" class="rh-empty">{{ $t('暂无快照，执行写操作后自动生成') }}</div>
    </div>

    <div class="lm-grid-wrap rh-scroll">
      <table class="lm-grid">
        <thead><tr><th>{{ $t('时间') }}</th><th>{{ $t('项目') }}</th><th>{{ $t('目标') }}</th>
          <th>{{ $t('入口') }}</th><th>{{ $t('动作') }}</th><th>{{ $t('结果') }}</th><th>{{ $t('任务 ID') }}</th><th>{{ $t('来源') }}</th></tr></thead>
        <tbody>
          <tr v-for="e in rows" :key="e.id" :data-source-id="e.id"
            :class="{ 'lm-locate-hit': e.id === locateId }">
            <td>{{ fmtTime(e.created_at) }}</td><td>{{ e.project }}</td>
            <td :title="maskedText(e.detail)">{{ maskedText(e.target || e.asset_name) }}</td>
            <td>{{ $t(e.entrypoint || '') }}</td><td>{{ e.action }}</td>
            <td>
              <span class="rh-tag" :class="{ warn: e.result === 'unknown', bad: e.result === 'failed' }">
                {{ $t(RESULTS[e.result] || e.result) }}
              </span>
            </td>
            <td class="rh-mono">{{ e.task_id }}</td><td :title="e.source || ''">{{ e.source || '—' }}</td>
          </tr>
          <tr v-if="!rows.length"><td colspan="8" class="rh-sub">{{ $t('暂无数据') }}</td></tr>
        </tbody>
      </table>
    </div>
    <div class="rh-row" style="justify-content:center">
      <button class="lm-btn ghost" :disabled="page === 0" @click="page--; load()">{{ $t('上一页') }}</button>
      <span class="rh-tag">{{ page + 1 }}</span>
      <button class="lm-btn ghost" :disabled="(page + 1) * PAGE_SIZE >= total"
        @click="page++; load()">{{ $t('下一页') }}</button>
    </div>
  </div>
</template>
<script setup>
import { onMounted, onUnmounted, reactive, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { auditList, auditCount, auditVerify, auditExport, auditPrune,
  auditAppend, redactPreview, snapshotRestorePlan, snapshotRestoreExecute } from '../../api/safety-tasks.js'
import { guardGet, guardSet } from '../../api/guard-state.js'
import { basePreview, snapshotConflicts, assetEnvOf, targetLabel } from './safety.js'
import {
  loadPrivacy, savePrivacy, warmPrivacy, maskForCurrentExit, listSnapshots,
  updateSnapshot, deleteSnapshot, snapshotUsage, requestChangePreview,
} from './safety-runtime.js'
import { verifyTargetIdentity, targetLabelOf } from '../../api/target-identity.js'
import { restorePlanOf, checkRestoreCounts, restoreTxSql, verifyRestoreAffected,
  isRestoreConflictError } from '../batch2/table-write-safety.js'
import '../roadmap-d/roadmap-d.css'
import { consumeSourceLocate, SOURCE_LOCATE_EVENT } from '../../api/ai-fusion.js'

const ENTRYPOINTS = ['sql', 'table', 'sync', 'redis', 'file', 'docker', 'ai', 'terminal', 'schedule', 'scene']
const RESULTS = { completed: '已完成', partial: '部分成功', failed: '失败', cancelled: '已取消', unknown: '结果未知' }
const EXITS = [{ key: 'screen', label: '屏幕' }, { key: 'copy', label: '复制' },
  { key: 'export', label: '导出' }, { key: 'ai', label: '发送给 AI' }]
const PAGE_SIZE = 50
const filter = reactive({ target: '', project: '', entrypoint: '', result: '', task_id: '', asset_id: '', source: '' })
const page = ref(0); const total = ref(0)
const fromDate = ref(''); const toDate = ref('')
const usage = ref(null)
const customRules = ref([])
const ruleDraft = reactive({ field: '', pattern: '' })
const ruleSample = ref(''); const rulePreview = ref('')
// SAFE05：开关持久化并被屏幕/复制/导出/AI 四出口实际消费
const privacy = reactive({ ...loadPrivacy() })
defineExpose({ privacy })
async function onPrivacyChange() {
  const off = EXITS.filter((e) => !privacy[e.key]).map((e) => e.key)
  if (off.length && !window.confirm($t('关闭脱敏出口（{0}）后原文可能外泄，确定吗？', [off.join(', ')]))) {
    Object.assign(privacy, loadPrivacy())
    return
  }
  await savePrivacy({ ...privacy })
  auditAppend({ project: '', asset_id: '', asset_name: '', env: '', target: '',
    entrypoint: 'safety', action: 'privacy_policy_change', result: 'completed',
    task_id: '', detail: JSON.stringify(privacy) }).catch(() => {})
}
const rows = ref([]); const error = ref(''); const notice = ref('')
const locateId = ref('')
const showMore = ref(false); const showRules = ref(false)
const snapshots = ref([]); const restoring = ref('')
const fmtTime = (s) => s ? new Date(s * 1000).toLocaleString() : ''
const maskedText = (v) => maskForCurrentExit(v ?? '', 'screen')
const maskedSummary = (v) => maskedText(
  v === null || v === undefined ? 'NULL'
    : typeof v === 'string' ? v.slice(0, 160) : JSON.stringify(v).slice(0, 160))
async function refreshSnapshots() {
  snapshots.value = await listSnapshots().catch(() => [])
  usage.value = await snapshotUsage().catch(() => null)
}
async function removeSnapshot(id) {
  try { await deleteSnapshot(id) } catch (e) { error.value = String(e?.message || e) }
  refreshSnapshots()
}
function buildFilter() {
  return { ...filter,
    from: fromDate.value ? Math.floor(new Date(fromDate.value).getTime() / 1000) : null,
    to: toDate.value ? Math.floor(new Date(toDate.value).getTime() / 1000) + 86399 : null,
    limit: PAGE_SIZE, offset: page.value * PAGE_SIZE }
}
async function load() {
  error.value = ''
  try {
    const f = buildFilter()
    rows.value = await auditList(f) || []
    total.value = await auditCount(f)
  } catch (e) { error.value = String(e?.message || e) }
  refreshSnapshots()
}
async function exportAudit(format) {
  try {
    const r = await auditExport(format, buildFilter())
    const blob = new Blob([r.content], { type: format === 'csv' ? 'text/csv' : 'application/json' })
    const a = document.createElement('a')
    a.href = URL.createObjectURL(blob); a.download = `audit.${format}`; a.click()
    URL.revokeObjectURL(a.href)
    notice.value = $t('已导出 {0} 条审计（已脱敏）', [r.count])
  } catch (e) { error.value = String(e?.message || e) }
}
async function verifyChain() {
  try {
    const r = await auditVerify()
    notice.value = r.ok ? $t('审计链完整，未发现篡改')
      : $t('审计链在记录 {0} 处被篡改', [r.tampered_id])
  } catch (e) { error.value = String(e?.message || e) }
}
async function pruneAudit() {
  if (!window.confirm($t('清理 90 天前的审计记录？此操作不可恢复。'))) return
  try {
    const n = await auditPrune(Math.floor(Date.now() / 1000) - 90 * 86400)
    notice.value = $t('已清理 {0} 条审计记录', [n])
    load()
  } catch (e) { error.value = String(e?.message || e) }
}
async function previewRule() {
  try {
    const rules = [...customRules.value, { ...ruleDraft }]
    const r = await redactPreview(ruleSample.value, rules)
    rulePreview.value = `${r.redacted}（${JSON.stringify(r.hits)}）`
  } catch (e) { rulePreview.value = String(e?.message || e) }
}
async function addRule() {
  if (!ruleDraft.field.trim() && !ruleDraft.pattern.trim()) return
  try {
    const next = [...customRules.value, { field: ruleDraft.field.trim(), pattern: ruleDraft.pattern.trim() }]
    await guardSet('redact_custom_rules', next)
    customRules.value = next
    ruleDraft.field = ''; ruleDraft.pattern = ''
  } catch (e) { error.value = String(e?.message || e) }
}
async function removeRule(i) {
  const next = customRules.value.filter((_, x) => x !== i)
  await guardSet('redact_custom_rules', next)
  customRules.value = next
}

async function resolveAsset(snap) {
  if (!snap.assetId) return {}
  const { assetList } = await import('../../api/tauri.js')
  const list = await assetList(null).catch(() => [])
  const found = (list || []).find(a => String(a.id) === String(snap.assetId)
    || String(a.raw?.id) === String(snap.assetId))
  if (!found) throw new Error($t('原连接已不存在，无法恢复；请先恢复连接「{0}」', [snap.assetName || snap.assetId]))
  // R08：按快照保存时的目标指纹核对当前连接；目标已变更或旧快照
  // 无指纹时，必须向用户展示当前目标并确认，不能静默恢复到新目标。
  const check = verifyTargetIdentity(snap.targetFingerprint, found,
    { database: snap.database || found.database || found.raw?.database || '' })
  if (!check.ok) {
    const reason = check.legacy
      ? $t('该快照未记录目标指纹，无法核对连接是否仍指向原目标')
      : $t('连接目标已变更（原 {0}，现 {1}）',
          [snap.targetLabel || '', targetLabelOf(check.descriptor)])
    if (!window.confirm($t('{0}。确定仍恢复到当前目标吗？', [reason])))
      throw new Error($t('未确认恢复目标，已取消恢复'))
  }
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
    } else if (snap.kind === 'table') {
      // DB-04：逐条严格校验预期行数（更新/删新增恰 1、重插恰 0）；
      // 查询失败/NaN/多行匹配一律冲突中止，不当成功、不标 restored
      const plan = restorePlanOf(snap,
        String(asset.type || asset.kind || '').toLowerCase().replace(/[\s_-]/g, ''))
      if (!plan.length) throw new Error($t('该快照无恢复计划，无法自动恢复'))
      // R01/R03：旧版快照删新增无身份证明、未结算快照计划可能含未执行
      // 行，一律禁用自动恢复，绝不猜删
      const blocked = plan.find(x => x.blocked)
      if (blocked) {
        throw new Error(blocked.blocked === 'unsettled-snapshot'
          ? $t('该快照尚未结算（提交可能未完成），恢复计划可能含未执行行，已禁用自动恢复')
          : $t('该快照的新增行身份未经插入返回证明（旧版快照），删新增恢复已禁用，请人工核对'))
      }
      const counts = []
      for (const p of plan) {
        if (!p.checkSql) { counts.push(NaN); continue }
        const res = await tauri.dbExecute(asset, p.checkSql)
        const raw = res?.[0]?.rows?.[0]?.[0]
        counts.push(raw === null || raw === undefined || raw === '' ? NaN : Number(raw))
      }
      checkNote = $t('当前匹配行数：{0}', [counts.join(', ')])
      const chk = checkRestoreCounts(plan, counts)
      if (!chk.ok) {
        throw new Error($t('恢复校验未通过（第 {0} 条预期行数不符，当前 {1}），已中止恢复，快照保留',
          [chk.conflicts.map(i => i + 1).join(', '), counts.join(', ')]))
      }
      snap._restorePlan = plan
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
      // R02：事务方言计数/affected 守卫全在事务内，任一不符整批回滚；
      // 非事务方言逐条执行并显式报部分状态，绝不承诺原子恢复
      const plan = snap._restorePlan || restorePlanOf(snap)
      const rawKind = String(snap.dialect || asset.type || asset.kind || '')
        .toLowerCase().replace(/[\s_-]/g, '')
      const kind = { postgresql: 'postgres', mariadb: 'mysql', mssql: 'sql_server',
        sqlserver: 'sql_server' }[rawKind] || rawKind
      const tx = restoreTxSql(kind, plan)
      if (tx.blocked) {
        throw new Error($t('该恢复计划缺少事务内校验条件（{0}），已禁用自动恢复，请人工核对',
          [tx.blocked]))
      }
      if (tx.transactional) {
        let res
        try {
          res = await tauri.dbExecute(asset, tx.sql, { entrypoint: 'table', ...skip })
        } catch (e) {
          if (isRestoreConflictError(e)) {
            throw new Error($t('恢复校验未通过（数据已被他人修改），整批已回滚、未写入，快照保留'), { cause: e })
          }
          throw new Error($t('恢复执行失败，已中止并尝试回滚，请核对数据确认未部分恢复后再重试：{0}',
            [String(e?.message || e)]), { cause: e })
        }
        const verify = verifyRestoreAffected(plan, res, tx.affectedIndexes)
        if (!verify.ok) {
          throw new Error($t('恢复影响行数不符（第 {0} 条），未标记已恢复，请核对数据后重试',
            [verify.bad.map(i => i + 1).join(', ')]))
        }
      } else {
        let done = 0
        try {
          for (const item of plan) {
            if (item.checkSql) {
              const chkRes = await tauri.dbExecute(asset, item.checkSql)
              const raw = chkRes?.[0]?.rows?.[0]?.[0]
              const n = raw === null || raw === undefined || raw === '' ? NaN : Number(raw)
              if (!Number.isInteger(n) || n !== item.expectCheck) {
                throw new Error($t('第 {0} 条预期行数不符', [done + 1]))
              }
            }
            const res = await tauri.dbExecute(asset, item.sql,
              { entrypoint: 'table', ...skip })
            const verify = verifyRestoreAffected([item], res, 0)
            if (!verify.ok) throw new Error($t('第 {0} 条影响行数不符', [done + 1]))
            done++
          }
        } catch (e) {
          // 非事务引擎部分状态显式落快照，不标 restored
          await updateSnapshot(snap.id, { status: 'partial',
            note: $t('非事务恢复部分完成 {0}/{1} 条，其余未恢复，请人工核对',
              [done, plan.length]) }).catch(() => {})
          throw new Error($t('该数据库不支持事务恢复，已部分恢复 {0}/{1} 条后中止（{2}），未标记已恢复，请人工核对剩余项',
            [done, plan.length, String(e?.message || e)]), { cause: e })
        }
      }
    } else if (snap.changes?.length) {
      // changeset 快照（39）：后端恢复计划 + 冲突检测 + 真执行
      const plan = await snapshotRestorePlan(snap.id, snap.current || {})
      if (plan.conflicts?.length
        && !window.confirm($t('恢复存在 {0} 处冲突，强制恢复将覆盖当前值，确定吗？',
          [plan.conflicts.length]))) {
        notice.value = $t('已取消恢复，未写入'); return
      }
      const r = await snapshotRestoreExecute(snap.id, String(snap.assetId || ''),
        snap.current || {}, !!plan.conflicts?.length)
      notice.value = $t('恢复完成 {0}/{1} 条', [r.done, r.total])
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
    await updateSnapshot(snap.id, { status: 'restored', restoredAt: Date.now() })
    notice.value = $t('已恢复到变更前快照')
    refreshSnapshots(); load()
  } catch (e) {
    error.value = $t('恢复失败：') + String(e?.message || e)
  } finally { restoring.value = '' }
}
// A04 证据跳转定位：按审计行 ID 查询并高亮，查不到说明已过期/清理
async function locateAudit(ref) {
  if (!ref?.id) return
  locateId.value = ref.id
  try {
    const found = await auditList({ id: ref.id, limit: 1, offset: 0 }) || []
    if (!found.length) {
      notice.value = $t('源审计记录 {0} 已不存在（可能已被清理），无法定位', [ref.id])
      return
    }
    rows.value = found; total.value = 1; page.value = 0
    notice.value = $t('已定位到源审计记录 {0}', [ref.id])
    requestAnimationFrame(() => document
      .querySelector(`[data-source-id="${CSS.escape(ref.id)}"]`)
      ?.scrollIntoView({ block: 'center' }))
  } catch (e) { error.value = String(e?.message || e) }
}
const onLocate = (e) => { if (e.detail?.source === 'audit') locateAudit(consumeSourceLocate('audit') || e.detail) }
onMounted(async () => {
  Object.assign(privacy, await warmPrivacy().catch(() => loadPrivacy()))
  customRules.value = await guardGet('redact_custom_rules', []).catch(() => []) || []
  load(); addEventListener('lmdesk:snapshots-changed', refreshSnapshots)
  addEventListener(SOURCE_LOCATE_EVENT, onLocate)
  const pending = consumeSourceLocate('audit')
  if (pending) locateAudit(pending)
})
onUnmounted(() => {
  removeEventListener('lmdesk:snapshots-changed', refreshSnapshots)
  removeEventListener(SOURCE_LOCATE_EVENT, onLocate)
})
</script>
<style scoped>
.au-sec-t{font-size:13px;font-weight:600;color:var(--text)}
.lm-snap-head{display:flex;align-items:center;gap:8px;font-size:13px}
.lm-snap-list{display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:12px;max-height:280px;overflow:auto;scrollbar-width:none}
.lm-snap-list::-webkit-scrollbar{display:none}
.lm-snap-item{background:var(--surface);border:1px solid var(--border-soft);border-radius:12px;padding:14px 16px;min-width:0}
.lm-snap-main{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.lm-snap-title{font-weight:600;font-size:13px}
.lm-snap-detail{margin-top:8px;word-break:break-all;color:var(--muted);font-size:11.5px;line-height:1.6}
.lm-snap-actions{display:flex;gap:8px;margin-top:10px}
.lm-snap-notice{font-size:12px;color:var(--success);background:color-mix(in srgb,var(--success) 8%,transparent);border-radius:8px;padding:9px 12px}
.lm-locate-hit{outline:2px solid var(--accent,#3671e8);outline-offset:-2px}
</style>
