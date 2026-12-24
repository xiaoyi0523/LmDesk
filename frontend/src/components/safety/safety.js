// 生产环境保护纯逻辑（SAFE01/02/03/05/06），与后端 lm-core::safety 同口径。
import { t as $t } from '../../locales/index.js'

export function envKindOf(env) {
  const e = String(env || '').trim().toLowerCase()
  if (['生产', 'production', 'prod', 'live', 'online', '正式'].includes(e)) return 'production'
  if (['预发', 'staging', 'stage', 'preprod', 'pre-prod', 'uat'].includes(e)) return 'staging'
  if (['测试', 'test', 'testing', 'qa'].includes(e)) return 'test'
  if (['开发', 'dev', 'development', 'local', '本地'].includes(e)) return 'dev'
  return 'unknown'
}
export const isProduction = (env) => envKindOf(env) === 'production'
export const envNeedsProtection = (env) =>
  ['production', 'unknown'].includes(envKindOf(env))
export const normalizeAssetId = (id) => {
  const t = String(id ?? '').trim()
  return /^\d+$/.test(t) ? t.replace(/^0+(?=\d)/, '') : t
}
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
  const mins = Number(minutes)
  if (!Number.isFinite(mins) || mins <= 0)
    throw new Error($t('授权分钟数必须大于 0'))
  if (!policy.grantMaxMinutes) throw new Error($t('临时写入授权未启用'))
  if (mins > policy.grantMaxMinutes)
    throw new Error($t('临时授权最长 {0} 分钟', [policy.grantMaxMinutes]))
  return { assetId: String(assetId), grantedAt: now, expiresAt: now + mins * 60000, reason }
}
export const pruneExpiredGrants = (grants, now = Date.now()) =>
  Object.fromEntries(Object.entries(grants || {})
    .filter(([, g]) => g && g.expiresAt > now))
/** 返回 allowed|allowed_by_grant|needs_confirm|blocked_readonly|blocked_grant_expired */
export function evaluateWrite({ env, explicitReadonly, policy, grant, assetId, now = Date.now() }) {
  if (explicitReadonly) return 'blocked_readonly'
  if (policy.productionMode === 'off') return 'allowed'
  const kind = envKindOf(env)
  const grantMatch = grant
    && normalizeAssetId(grant.assetId) === normalizeAssetId(assetId)
  if (kind === 'unknown') {
    // 未标记环境默认需确认（36），有效授权可放行，过期回落确认不死锁
    if (grantMatch && now < grant.expiresAt) return 'allowed_by_grant'
    return 'needs_confirm'
  }
  if (kind !== 'production') return 'allowed'
  if (grantMatch) return now < grant.expiresAt ? 'allowed_by_grant' : 'blocked_grant_expired'
  return policy.productionMode === 'confirm_write' ? 'needs_confirm' : 'blocked_readonly'
}
export const grantRemainingText = (grant, now = Date.now()) => {
  if (!grant) return ''
  const s = Math.max(0, Math.ceil((grant.expiresAt - now) / 1000))
  return s > 0 ? $t('临时写入授权剩余 {0} 分 {1} 秒', [Math.floor(s / 60), s % 60]) : $t('临时写入授权已到期')
}

// SAFE02 变更预览：estimatedRows=null 为未知，绝不显示 0；指纹变化即失效
export function previewFingerprint(p) {
  const parts = [p.assetId, p.assetName, p.env, p.database, p.schema, p.table,
    p.filter, p.params ? JSON.stringify(p.params) : '', p.deleteCount,
    p.estimatedRows, p.summary,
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
  return p.estimatedRows == null && ((p.deleteCount || 0) > 0 || p.deleteCount === null)
}

// SAFE03 高风险统一确认：删除/覆盖默认不勾选，取消即无写入
export const RISK_ACTIONS = {
  sql_write: '执行写入 SQL', table_edit: '提交表格修改', sync: '执行同步',
  redis_overwrite: '覆盖 Redis 数据', file_replace: '替换文件',
  container_delete: '删除容器', ai_tool: '执行 AI 工具',
  drop_object: '删除对象', truncate: '清空表', delete_rows: '删除数据',
  terminal_command: '执行终端命令', connection_delete: '删除连接',
  transfer_overwrite: '传输文件（同名将覆盖）', docker_delete: '删除 Docker 对象',
  container_stop: '停止/重启容器', file_delete: '删除文件', file_rename: '重命名文件',
  restore_snapshot: '恢复变更前快照',
}
const DESTRUCTIVE = new Set(['redis_overwrite', 'file_replace', 'container_delete',
  'drop_object', 'truncate', 'delete_rows', 'connection_delete', 'docker_delete',
  'file_delete', 'transfer_overwrite', 'terminal_command'])
export function confirmSpec(action, env, target) {
  return {
    action, title: `${$t(RISK_ACTIONS[action] || action)}：${target}`, target,
    requireTypedConfirm: envNeedsProtection(env) && DESTRUCTIVE.has(action),
    defaultChecked: false, cancelMeansNoWrite: true,
  }
}

// SAFE05 脱敏：屏幕/复制/导出/AI 四出口分别控制。
// 屏幕默认关：用户在自己表格里看自己的数据不脱敏（表格渲染也不走 screen
// 出口，见 canvas-grid-utils.cellSpec / DbWorkbench.fmtCell）；screen 开关只
// 管审计日志、变更预览等非数据浏览界面的展示。复制/导出/AI 默认开。
export const defaultPrivacyPolicy = () => ({ screen: false, copy: true, export: true, ai: true })
// 敏感列名按分词匹配，不做子串匹配：hotel 不命中 tel、bank_balance（余额）
// 不命中银行卡；bank_card / card_no / id_card / api_key 按词组命中。
const SENSITIVE_TOKENS = new Set(['phone', 'mobile', 'tel', 'telephone', 'email',
  'idcard', 'password', 'passwd', 'token', 'secret', 'apikey'])
const SENSITIVE_PHRASES = [['id', 'card'], ['bank', 'card'], ['bank', 'account'],
  ['card', 'no'], ['card', 'number'], ['credit', 'card'], ['api', 'key']]
const SENSITIVE_CN = ['身份证', '手机', '电话', '邮箱', '银行卡', '密码']
export const isSensitiveField = (field) => {
  const raw = String(field || '')
  if (SENSITIVE_CN.some(h => raw.includes(h))) return true
  const tokens = raw.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase()
    .split(/[^a-z0-9]+/).filter(Boolean)
  if (tokens.some(t => SENSITIVE_TOKENS.has(t))) return true
  return SENSITIVE_PHRASES.some(p => tokens.some((_, i) =>
    p.every((w, j) => tokens[i + j] === w)))
}
export function maskValue(value) {
  const v = String(value ?? '')
  if (!v.trim()) return v
  return '***'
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
  if (isMaskedValue(field, original, candidate))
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

// SAFE05 文本级脱敏：任意文本（复制/导出/AI/审计/预览）扫描手机号、邮箱、
// 身份证、银行卡与 password/token/secret/api_key 赋值；字段级走 maskForExit。
/** 身份证校验：出生日期合法 + GB11643 校验码，防 18 位雪花 ID 误伤 */
export function isValidIdCard(v) {
  const s = String(v || '')
  if (!/^[1-9]\d{16}[\dXx]$/.test(s)) return false
  const y = +s.slice(6, 10), mo = +s.slice(10, 12), d = +s.slice(12, 14)
  const dt = new Date(Date.UTC(y, mo - 1, d))
  if (y < 1900 || y > 2099 || dt.getUTCFullYear() !== y
    || dt.getUTCMonth() !== mo - 1 || dt.getUTCDate() !== d) return false
  const w = [7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2]
  const sum = w.reduce((a, wi, i) => a + wi * (+s[i]), 0)
  return '10X98765432'[sum % 11] === s[17].toUpperCase()
}
/** 银行卡校验：Luhn，防 16~19 位雪花/订单 ID 误伤 */
export function isValidBankCard(v) {
  const s = String(v || '')
  if (!/^\d{16,19}$/.test(s)) return false
  let sum = 0
  for (let i = 0; i < s.length; i++) {
    let d = +s[s.length - 1 - i]
    if (i % 2 === 1) { d *= 2; if (d > 9) d -= 9 }
    sum += d
  }
  return sum % 10 === 0
}
export function maskText(text, customRules = []) {
  let out = String(text ?? '')
  out = out.replace(/-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----/g,
    '***[私钥]')
  out = out.replace(/\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]{4,}/gi, '$1 ***[令牌]')
  out = out.replace(/\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\b/g, '***[JWT]')
  out = out.replace(/\b(AKIA|ASIA|AKID|AIza)[A-Za-z0-9_-]{8,}\b/g, '***[云密钥]')
  out = out.replace(/\b(sk-[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9]{16,}|xox[baprs]-[A-Za-z0-9-]{8,}|glpat-[A-Za-z0-9_-]{8,})\b/g,
    '***[令牌]')
  out = out.replace(/([a-zA-Z][a-zA-Z0-9+.-]*:\/\/)[^/@\s:]+:[^/@\s]+@/g, '$1***@')
  const keys = 'password|passwd|pwd|pass|token|access_token|refresh_token|secret|client_secret|api_key|apikey|api-key|access_key|secret_key|authorization|auth|private_key|credential|credentials|session|cookie|set-cookie|密码|令牌|密钥|口令'
  out = out.replace(new RegExp(`("(?:${keys})"\\s*:\\s*")[^"]*(")`, 'gi'), '$1***[凭据]$2')
  out = out.replace(new RegExp(`(\\b(?:${keys})\\b\\s*[:=]\\s*['"]?)[^\\s"',;\\}\\] ]+`, 'gi'),
    '$1***[凭据]')
  for (const rule of customRules || []) {
    if (rule?.pattern) {
      try { out = out.replace(new RegExp(rule.pattern, 'g'), '***[自定义]') } catch { /* 无效正则保存时已拦截 */ }
    }
    if (rule?.field) {
      const f = String(rule.field).replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
      out = out.replace(new RegExp(`("${f}"\\s*:\\s*")[^"]*(")`, 'gi'), '$1***[自定义]$2')
      out = out.replace(new RegExp(`(\\b${f}\\b\\s*[:=]\\s*['"]?)[^\\s"',;\\}\\] ]+`, 'gi'),
        '$1***[自定义]')
    }
  }
  out = out.replace(/\b1[3-9]\d{9}\b/g, '***[手机号]')
  // 长数字不按长度一刀切：18 位雪花 ID 与身份证同形、16~19 位订单/雪花 ID
  // 与银行卡同形，必须过校验位（身份证 GB11643 校验码+出生日期、银行卡
  // Luhn）才掩码；字段级敏感列（id_card/bank_card）仍整值掩码不受此限。
  out = out.replace(/\b[1-9]\d{16}[\dXx]\b/g,
    (m) => isValidIdCard(m) ? '***[身份证]' : m)
  out = out.replace(/\b\d{16,19}\b/g,
    (m) => isValidBankCard(m) ? '***[银行卡]' : m)
  out = out.replace(/\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g, '***[邮箱]')
  return out
}
/** 单元格脱敏（单次）：敏感字段按值脱敏，其余按文本扫描 */
export function maskCell(field, value, exit, policy) {
  if (!policy?.[exit]) return String(value ?? '')
  return isSensitiveField(field) ? maskValue(value) : maskText(value)
}
export function maskTextForExit(text, exit, policy) {
  return policy?.[exit] ? maskText(text) : String(text ?? '')
}
/** 行集脱敏：cols 为列名数组，rows 为数组行或对象行；返回新行不改原数据 */
export function maskRowsForExit(cols, rows, exit, policy) {
  if (!policy?.[exit]) return rows
  return (rows || []).map(row => Array.isArray(row)
    ? row.map((v, i) => (v == null || typeof v === 'object')
      ? v : maskCell(cols?.[i], v, exit, policy))
    : Object.fromEntries(Object.entries(row || {}).map(([k, v]) =>
      [k, (v == null || typeof v === 'object') ? v : maskCell(k, v, exit, policy)])))
}
export const isMaskedValue = (field, original, candidate) => {
  const c = String(candidate ?? '')
  if (!c.includes('*') || c === String(original ?? '')) return false
  if (maskValue(original) === c || maskText(original) === c) return true
  return /^\S{0,4}\*{3,}\S{0,8}$/.test(c) && (isSensitiveField(field) || looksSensitive(original))
}

// SAFE03 终端/sshExec 危险命令分类：dangerous 必须确认，write 走守卫确认，
// read 直通。交互式终端在回车提交时用同一分类拦截（见 safety-runtime）。
const DANGEROUS_CMD = [
  [/\brm\s+(-[a-z]*r[a-z]*f|-[a-z]*f[a-z]*r)\b/i, 'rm -rf 递归强制删除'],
  [/\brm\s+-[a-z]*r\b[^|;]*\s(\/|~|\/\*|\$HOME)(\s|$)/i, '删除根目录 / 家目录'],
  [/\bmkfs(\.\w+)?\b/i, 'mkfs 格式化文件系统'],
  [/\bdd\b[^|;]*\bof=\/dev\//i, 'dd 直接写设备'],
  [/\b(shutdown|poweroff|halt|reboot|init\s+[06])\b/i, '关机 / 重启'],
  [/\bchmod\s+(-R\s+)?0?777\b/i, 'chmod 777 放开全部权限'],
  [/\b(curl|wget)\b[^|;]*\|\s*(sudo\s+)?(ba)?sh\b/i, '下载脚本直接管道执行'],
  [/(^|[;&|]\s*)>\s*\/dev\/(sd|nvme|hd)/i, '重定向写入磁盘设备'],
  [/\bDROP\s+(TABLE|DATABASE)\b/i, 'DROP 删除表 / 库'],
  [/\bTRUNCATE\s+TABLE\b/i, 'TRUNCATE 清空表'],
  [/\bDELETE\s+FROM\s+\S+\s*(;|$)/i, 'DELETE 无 WHERE 全表删除'],
  [/\bkill(all)?\s+-9\b/i, 'kill -9 强制杀进程'],
  [/\b(userdel|groupdel)\b/i, '删除用户 / 组'],
  [/\biptables\s+-F\b/i, '清空防火墙规则'],
  [/:\(\)\s*\{\s*:\|:&\s*\}\s*;/, 'Fork 炸弹'],
  [/\bdocker\s+(rm|rmi|volume\s+rm|network\s+rm|system\s+prune|container\s+prune|image\s+prune)\b/i, 'Docker 删除/清理'],
  [/\bFLUSHALL\b|\bFLUSHDB\b/i, 'Redis 清空数据'],
]
const WRITE_CMD = /^\s*(sudo\s+)?(rm|mv|cp|mkdir|rmdir|touch|chmod|chown|ln|tee|systemctl\s+(start|stop|restart|enable|disable)|service\s+\S+\s+(start|stop|restart)|kill|pkill|docker\s+(stop|restart|kill|exec|cp)|sed\s+-i|truncate|shred)\b/i
export function classifyCommand(cmd) {
  const text = String(cmd || '')
  const hits = DANGEROUS_CMD.filter(([re]) => re.test(text)).map(([, label]) => $t(label))
  if (hits.length) return { level: 'dangerous', hits }
  const write = text.split(/[;&|]+/).some(seg => WRITE_CMD.test(seg) || /[^>]>[^>]/.test(seg))
  return { level: write ? 'write' : 'read', hits: [] }
}

// SAFE02 预览构建：estimatedRows=null 表示未知（不显示零）；
// changes 的 before/after 在弹窗按屏幕脱敏展示，原值只进快照。
const clip = (v, n = 300) => {
  const s = v == null ? null : String(v)
  return s && s.length > n ? s.slice(0, n) + '…' : s
}
export function basePreview(asset, extra = {}) {
  return {
    assetId: String(asset?.id ?? ''), assetName: asset?.name || '',
    env: assetEnvOf(asset), database: asset?.database || '', schema: '', table: '',
    changes: [], deleteCount: 0, estimatedRows: null, filter: '', summary: '',
    ...extra,
  }
}
export function sqlPreview(asset, sql, extra = {}) {
  const text = String(sql || '').trim()
  const verb = (text.match(/^[a-zA-Z]+/) || [''])[0].toUpperCase()
  const tableM = text.match(/\b(?:from|into|update|table|join)\s+["`[]?([\w.]+)/i)
  const noWhere = /\b(delete|update)\b/i.test(text) && !/\bwhere\b/i.test(text)
  return basePreview(asset, {
    table: extra.table || (tableM ? tableM[1] : ''),
    database: extra.database || asset?.database || '',
    schema: extra.schema || '',
    summary: extra.summary || `${verb || $t('写入')} ${clip(text, 220)}`,
    changes: extra.changes || [{ field: $t('语句摘要'), before: null, after: clip(text, 220) }],
    deleteCount: extra.deleteCount ?? (verb === 'DELETE' ? null : 0),
    estimatedRows: extra.estimatedRows ?? null,
    filter: extra.filter ?? text,
    ...(noWhere ? { summary: (extra.summary || clip(text, 180)) + $t('（无 WHERE，作用于全表）') } : {}),
  })
}
export function syncPreview(asset, items, schema = '') {
  const list = items || []
  const del = list.filter(i => /drop|delete|full_replace/.test(String(i.category || i.action || ''))).length
  const tables = [...new Set(list.map(i => i.table).filter(Boolean))]
  return basePreview(asset, {
    database: schema || asset?.database || '', table: tables.slice(0, 6).join(', '),
    summary: $t('同步 {0} 项到目标连接（删除/覆盖 {1} 项）', [list.length, del]),
    changes: list.slice(0, 30).map(i => ({
      field: `${i.table || ''} ${i.category || i.action || ''}`.trim(),
      before: null, after: clip(i.description || i.sql, 160),
    })),
    deleteCount: del, estimatedRows: list.length,
    filter: list.map(i => i.id).join(','),
  })
}

// SAFE06 快照冲突：当前值既不等于执行后预期、也不等于原值 => 后续被改过
export function snapshotConflicts(snapshot, current) {
  if (!snapshot || current === undefined) return []
  const cur = typeof current === 'string' ? current : JSON.stringify(current ?? null)
  const after = typeof snapshot.after === 'string' ? snapshot.after : JSON.stringify(snapshot.after ?? null)
  const before = typeof snapshot.before === 'string' ? snapshot.before : JSON.stringify(snapshot.before ?? null)
  return (cur !== after && cur !== before) ? [snapshot.key || snapshot.table || snapshot.path || 'value'] : []
}
