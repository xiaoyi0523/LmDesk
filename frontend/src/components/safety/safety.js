// 生产环境保护纯逻辑（SAFE01/02/03/05/06），与后端 lm-core::safety 同口径。
import { t as $t } from '../../locales/index.js'

export const isProduction = (env) => env === '生产' || env === 'production' || env === 'prod'
export function assetEnvOf(asset) {
  return asset?.raw?.extra?.config?.env || asset?.extra?.config?.env || asset?.env || ''
}
export function targetLabel(asset, database) {
  const env = assetEnvOf(asset) || $t('未标记')
  const host = asset?.host || asset?.raw?.host || ''
  const db = database || asset?.database || asset?.raw?.database || ''
  return `[${env}] ${asset?.name || ''}${host ? ' · ' + host : ''}${db ? ' / ' + db : ''}`
}
export const defaultProtectionPolicy = () => ({
  productionMode: 'default_readonly', grantMaxMinutes: 30, confirmRowThreshold: 1000,
})
export function createGrant(assetId, minutes, policy, now = Date.now(), reason = '') {
  if (!minutes || !policy.grantMaxMinutes) throw new Error($t('临时写入授权未启用'))
  if (minutes > policy.grantMaxMinutes)
    throw new Error($t('临时授权最长 {0} 分钟', [policy.grantMaxMinutes]))
  return { assetId, grantedAt: now, expiresAt: now + minutes * 60000, reason }
}
/** 返回 allowed|allowed_by_grant|needs_confirm|blocked_readonly|blocked_grant_expired */
export function evaluateWrite({ env, explicitReadonly, policy, grant, assetId, now = Date.now() }) {
  if (explicitReadonly) return 'blocked_readonly'
  if (!isProduction(env) || policy.productionMode === 'off') return 'allowed'
  if (grant?.assetId === assetId) return now < grant.expiresAt ? 'allowed_by_grant' : 'blocked_grant_expired'
  return policy.productionMode === 'confirm_write' ? 'needs_confirm' : 'blocked_readonly'
}
export const grantRemainingText = (grant, now = Date.now()) => {
  if (!grant) return ''
  const s = Math.max(0, Math.ceil((grant.expiresAt - now) / 1000))
  return s > 0 ? $t('临时写入授权剩余 {0} 分 {1} 秒', [Math.floor(s / 60), s % 60]) : $t('临时写入授权已到期')
}

// SAFE02 变更预览：estimatedRows=null 为未知，绝不显示 0；指纹变化即失效
export function previewFingerprint(p) {
  const parts = [p.assetId, p.database, p.schema, p.table, p.filter, p.deleteCount,
    ...(p.changes || []).map(c => `${c.field}=${c.before ?? ''}->${c.after ?? ''}`)]
  let h = 0xcbf29ce484222325n
  for (const b of new TextEncoder().encode(parts.join('\x1f'))) {
    h ^= BigInt(b); h = (h * 0x100000001b3n) & 0xffffffffffffffffn
  }
  return h.toString(16).padStart(16, '0')
}
export const previewStale = (oldP, current) => previewFingerprint(oldP) !== previewFingerprint(current)
export const estimatedRowsLabel = (p) =>
  p.estimatedRows == null ? $t('预计影响行数未知') : $t('预计影响 {0} 行', [p.estimatedRows])
export function previewNeedsReconfirm(p, policy) {
  if (policy.confirmRowThreshold > 0 && p.estimatedRows != null
    && p.estimatedRows > policy.confirmRowThreshold) return true
  return p.estimatedRows == null && (p.deleteCount || 0) > 0
}

// SAFE03 高风险统一确认：删除/覆盖默认不勾选，取消即无写入
export const RISK_ACTIONS = {
  sql_write: '执行写入 SQL', table_edit: '提交表格修改', sync: '执行同步',
  redis_overwrite: '覆盖 Redis 数据', file_replace: '替换文件',
  container_delete: '删除容器', ai_tool: '执行 AI 工具',
  drop_object: '删除对象', truncate: '清空表', delete_rows: '删除数据',
}
const DESTRUCTIVE = new Set(['redis_overwrite', 'file_replace', 'container_delete',
  'drop_object', 'truncate', 'delete_rows'])
export function confirmSpec(action, env, target) {
  return {
    action, title: `${$t(RISK_ACTIONS[action] || action)}：${target}`, target,
    requireTypedConfirm: isProduction(env) && DESTRUCTIVE.has(action),
    defaultChecked: false, cancelMeansNoWrite: true,
  }
}

// SAFE05 脱敏：屏幕/复制/导出/AI 四出口分别控制
export const defaultPrivacyPolicy = () => ({ screen: true, copy: true, export: false, ai: true })
const SENSITIVE = ['phone', 'mobile', 'tel', 'email', 'id_card', 'idcard', '身份证', '手机',
  '电话', '邮箱', 'bank', 'card_no', '银行卡', 'password', '密码', 'token', 'secret', 'api_key']
export const isSensitiveField = (field) =>
  SENSITIVE.some(h => String(field || '').toLowerCase().includes(h))
export function maskValue(value) {
  const v = String(value ?? '').trim()
  if (!v) return String(value ?? '')
  const at = v.indexOf('@')
  if (at > 0 && v.slice(at).includes('.')) return `${v[0]}***${v.slice(at)}`
  const digits = v.replace(/\D/g, '')
  if (digits.length >= 7 && digits.length * 2 >= v.length) {
    if (digits.length === 11) return `${digits.slice(0, 3)}****${digits.slice(7)}`
    const [head, tail] = digits.length >= 10 ? [4, 4] : [2, 2]
    return digits.slice(0, head) + '*'.repeat(digits.length - head - tail) + digits.slice(-tail)
  }
  const chars = [...v]
  return chars.length <= 2 ? '*'.repeat(chars.length)
    : chars[0] + '*'.repeat(chars.length - 2) + chars[chars.length - 1]
}
const looksSensitive = (v) => {
  const s = String(v ?? ''); const d = s.replace(/\D/g, '')
  return (d.length === 11 && d.startsWith('1')) || (s.includes('@') && s.includes('.'))
}
export function maskForExit(field, value, exit, policy) {
  return policy[exit] && (isSensitiveField(field) || looksSensitive(value))
    ? maskValue(value) : String(value ?? '')
}
/** 脱敏展示不得当真实值保存 */
export function guardSaveMasked(field, original, candidate) {
  if (String(candidate).includes('*') && candidate !== original && maskValue(original) === candidate)
    throw new Error($t('字段「{0}」当前为脱敏展示，不能把脱敏值保存为真实值', [field]))
}

// SAFE06 恢复：冲突（后续修改）禁止静默覆盖；不支持回滚执行前明示
export const RECOVERY_NOTES = {
  transaction_rollback: '支持事务回滚',
  snapshot_restore: '执行前已保存变更前快照，可预览后恢复',
  unsupported: '该操作不支持回滚，执行后无法自动恢复',
}
export function recoveryPlan(support, snapshots, expectedAfter, current) {
  const conflicts = []
  if (support === 'snapshot_restore') {
    for (const snap of snapshots || []) {
      for (const [field, original] of Object.entries(snap.values || {})) {
        if (current[field] !== expectedAfter[field] && current[field] !== original)
          conflicts.push(field)
      }
    }
  }
  const uniq = [...new Set(conflicts)].sort()
  return { support, snapshots, conflicts: uniq, canRestore: support !== 'unsupported' && !uniq.length }
}
