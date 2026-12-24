// 写入口统一守卫（SAFE01/03/04 + TASK01）：所有经 tauri.js / roadmap-c.js
// 的写操作先过 evaluateWrite（生产默认只读、临时授权到期回收、
// confirm_write 模式需确认），再登记任务中心并写操作审计。
// 审计/任务落盘失败（连接库未解锁等）不阻断业务本身，只吞掉记录错误。
import { t as $t } from '../locales/index.js'
import { assetEnvOf, evaluateWrite, createGrant, targetLabel,
  defaultProtectionPolicy } from '../components/safety/safety.js'
import { createTask, registerTask } from '../components/task-center/task-center.js'
import { auditAppend, taskUpsert } from './safety-tasks.js'
import { guardGet, guardSet, guardCached } from './guard-state.js'
import { pruneExpiredGrants, normalizeAssetId } from '../components/safety/safety.js'
import { requestChangePreview, previewSummaryText, saveSnapshot, updateSnapshot }
  from '../components/safety/safety-runtime.js'
import { targetFingerprint, targetDescriptor, targetLabelOf } from './target-identity.js'

let policyCache = null
let grantsCache = null
export async function warmSafetyState() {
  const [policy, grants] = await Promise.all([
    guardGet('safety_policy', null).catch(() => null),
    guardGet('safety_grants', null).catch(() => null),
  ])
  policyCache = { ...defaultProtectionPolicy(), ...(policy || {}) }
  grantsCache = pruneExpiredGrants(grants || {})
  return { policy: policyCache, grants: grantsCache }
}
export function loadPolicy() {
  if (!policyCache) {
    policyCache = { ...defaultProtectionPolicy(),
      ...(guardCached('safety_policy', {}) || {}) }
    warmSafetyState().catch(() => {})
  }
  return policyCache
}
export async function savePolicy(policy) {
  policyCache = { ...defaultProtectionPolicy(), ...policy }
  await guardSet('safety_policy', policyCache)
  return policyCache
}
export function grantFor(assetId) {
  if (!assetId) return null
  if (!grantsCache) {
    grantsCache = pruneExpiredGrants(guardCached('safety_grants', {}) || {})
    warmSafetyState().catch(() => {})
  }
  const hit = Object.entries(grantsCache)
    .find(([id]) => normalizeAssetId(id) === normalizeAssetId(assetId))
  return hit ? hit[1] : null
}
export async function saveGrant(grant) {
  if (!grantsCache) await warmSafetyState()
  grantsCache = pruneExpiredGrants({ ...grantsCache, [grant.assetId]: grant })
  await guardSet('safety_grants', grantsCache)
  return grant
}
export async function revokeGrant(assetId) {
  if (!grantsCache) await warmSafetyState()
  const next = { ...grantsCache }
  for (const id of Object.keys(next)) {
    if (normalizeAssetId(id) === normalizeAssetId(assetId)) delete next[id]
  }
  grantsCache = next
  await guardSet('safety_grants', grantsCache)
}
/** 顶栏 SafetyBadge「临时授权写入」：问分钟数 -> 落授权 + 审计。取消返回 null。 */
export async function requestGrant(asset) {
  await warmSafetyState()
  const policy = loadPolicy()
  const input = prompt(
    $t('为生产连接「{0}」临时授权写入（最长 {1} 分钟），请输入分钟数', [asset?.name || '', policy.grantMaxMinutes]),
    String(Math.min(10, policy.grantMaxMinutes || 10)))
  if (input === null) return null
  const grant = createGrant(asset.id, Number(input), policy)
  await saveGrant(grant)
  auditAppend({ project: '', asset_id: String(asset.id || ''), asset_name: asset?.name || '',
    env: assetEnvOf(asset), target: targetLabel(asset), entrypoint: 'sql',
    action: '临时授权写入', result: 'completed', task_id: '',
    detail: $t('授权 {0} 分钟，到期自动回收', [Number(input)]) }).catch(() => {})
  return grant
}

const swallow = (p) => Promise.resolve(p).catch(() => null)

/**
 * 包裹一次写操作。meta: {asset, entrypoint, action, title, detail, kind,
 *   riskAction, preview, getCurrentPreview, requireConfirm, snapshot,
 *   recoverySupport, database}
 * - blocked_readonly / blocked_grant_expired：记审计（cancelled）后抛错，不执行
 * - SAFE02/03：带 preview 或 requireConfirm 或生产 confirm_write 时执行前
 *   弹 ChangePreviewDialog（指纹失效/超阈值再确认在弹窗内），取消无写入
 * - SAFE06：meta.snapshot 在确认后、执行前落本地存储，状态随结果更新；
 *   无快照且 recoverySupport=unsupported 时预览与审计明示不可恢复
 * - 执行前后 taskUpsert running -> completed/failed，auditAppend 对应结果
 * opts.skipGuard 供内部已确认过的调用显式绕过生产拦截（仍走预览/快照）；
 * opts.skipPreview 供整批已确认一次的内部逐项调用；opts.confirmFn 测试注入。
 */
export async function guardedWrite(meta, fn, opts = {}) {
  await warmSafetyState().catch(() => {})
  const asset = meta.asset || {}
  const env = assetEnvOf(asset)
  const target = meta.target || targetLabel(asset, meta.database)
  const auditBase = { project: meta.project || '', asset_id: String(asset.id || ''),
    asset_name: asset.name || '', env, target, entrypoint: meta.entrypoint || 'sql',
    action: meta.action || meta.title || '', detail: String(meta.detail || '').slice(0, 500) }
  {
    const decision = opts.skipGuard ? 'allowed' : evaluateWrite({ env,
      explicitReadonly: !!opts.explicitReadonly,
      policy: loadPolicy(), grant: grantFor(asset.id), assetId: asset.id })
    if (decision === 'blocked_readonly' || decision === 'blocked_grant_expired') {
      const msg = decision === 'blocked_grant_expired'
        ? $t('生产连接「{0}」的临时写入授权已到期，写入已拦截。请在顶栏重新临时授权后重试', [asset.name || target])
        : $t('生产连接「{0}」处于默认只读保护，写入已拦截。请在顶栏点「临时授权写入」后再重试', [asset.name || target])
      await swallow(auditAppend({ ...auditBase, result: 'cancelled', task_id: '', detail: msg }))
      throw new Error(msg)
    }
    const needPreview = !opts.skipPreview
      && (meta.preview || meta.requireConfirm || decision === 'needs_confirm')
    if (needPreview) {
      const req = {
        action: meta.riskAction || 'sql_write', env, target,
        preview: meta.preview || null,
        getCurrentPreview: meta.getCurrentPreview || null,
        recoverySupport: meta.recoverySupport
          || (meta.snapshot ? 'snapshot_restore' : 'unsupported'),
        policy: loadPolicy(),
      }
      const ok = opts.confirmFn
        ? await opts.confirmFn(previewSummaryText(req), req)
        : await requestChangePreview(req)
      if (!ok) {
        await swallow(auditAppend({ ...auditBase, result: 'cancelled', task_id: '',
          detail: $t('用户在变更预览中取消，未写入') }))
        throw new Error($t('已取消，未写入'))
      }
    }
  }
  // SAFE06 写前快照：确认通过后、真正执行前落盘
  let snapshot = null
  if (meta.snapshot && !opts.skipSnapshot) {
    const snap = typeof meta.snapshot === 'function' ? meta.snapshot() : meta.snapshot
    if (snap) {
      // R08：快照冻结目标身份指纹（非敏感端点信息），恢复时核对
      // 当前连接是否仍指向同一目标，防连接被改指向生产机后误恢复。
      const identityExtra = { database: meta.database || snap.database || asset.database || '' }
      snapshot = await saveSnapshot({
        assetId: String(asset.id || ''), assetName: asset.name || '', env, target,
        entrypoint: meta.entrypoint || 'sql', action: meta.action || meta.title || '',
        targetFingerprint: targetFingerprint(asset, identityExtra),
        targetLabel: targetLabelOf(targetDescriptor(asset, identityExtra)),
        ...snap,
      })
      if (snapshot) auditBase.detail = $t("{0} [快照 {1}]", [auditBase.detail, snapshot.id]).trim().slice(0, 500)
    }
  }
  const task = registerTask(createTask({ kind: meta.kind || meta.entrypoint || 'write',
    title: meta.title || meta.action || '', source: meta.entrypoint || '',
    project: meta.project || '', assetId: String(asset.id || ''), target,
    supportsCancel: false, supportsRetry: false, isWrite: true }))
  task.status = 'running'; task.startedAt = Date.now()
  await swallow(taskUpsert(task))
  try {
    const result = await fn()
    if (snapshot) await updateSnapshot(snapshot.id, { status: 'completed', taskId: task.id }).catch(() => {})
    task.status = 'completed'; task.progress = 1; task.finishedAt = Date.now()
    await swallow(taskUpsert(task))
    await swallow(auditAppend({ ...auditBase, result: 'completed', task_id: task.id }))
    return result
  } catch (e) {
    if (snapshot) await updateSnapshot(snapshot.id, { status: 'failed', taskId: task.id }).catch(() => {})
    task.status = 'failed'; task.error = String(e?.message || e); task.finishedAt = Date.now()
    await swallow(taskUpsert(task))
    await swallow(auditAppend({ ...auditBase, result: 'failed', task_id: task.id,
      detail: `${auditBase.detail} ${task.error}`.trim().slice(0, 500) }))
    throw e
  }
}

// ---------- TASK04 定时调度（后端进程内调度器真执行，29） ----------
// 前端不再假装执行：到期由后端 schedule executor 真跑并落任务中心，
// 这里只监听提醒/失败事件转 toast。应用退出后不执行，下次启动按
// missed 策略补跑（任务中心明示）。
let eventBound = false
export function startScheduleTicker() {
  if (eventBound || typeof addEventListener !== 'function') return null
  eventBound = true
  const toast = (text) => dispatchEvent(new CustomEvent('lmdesk:toast', { detail: text }))
  addEventListener('lmdesk:schedule-remind', (e) => {
    toast($t('定时提醒：{0}', [e.detail?.title || '']))
  })
  addEventListener('lmdesk:task-failed', (e) => {
    toast($t('自动化「{0}」执行失败：{1}', [e.detail?.title || '', e.detail?.error || '']))
  })
  // 默认通知渠道 feed/toast（后端事件桥接后在此真处理，不再发进虚空）
  addEventListener('lmdesk:schedule-toast', (e) => {
    const d = e.detail || {}
    toast([d.title, d.text].filter(Boolean).join('：'))
  })
  addEventListener('lmdesk:schedule-feed', (e) => {
    const d = e.detail || {}
    if (d.title) toast(d.text ? `${d.title}：${d.text}` : d.title)
  })
  return true
}
export function stopScheduleTicker() { /* 事件监听随页面生命周期，无定时器可停 */ }
