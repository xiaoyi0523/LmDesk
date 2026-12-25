// AI 静默权限：本地持久化 + 审批自动放行/拦截判定
// 静默执行仅对已 @ 引用资产生效；未引用资产仍弹窗（或拦截开关开启时直接拒绝）

import { guardGet, guardSet, guardCached } from './guard-state.js'

export const SILENT_DEFAULTS = {
  aiSmartReview: false,
  fullTrust: false,
  silentRead: true,
  silentWrite: false,
  silentSqlReadonly: true,
  silentCommand: false,
  blockUnmentioned: false,
  forbidLocal: false,
}

let state = { ...SILENT_DEFAULTS }
let warmed = false
export async function warmSilentPerms() {
  const saved = await guardGet('ai_silent_perms', null).catch(() => null)
  state = { ...SILENT_DEFAULTS, ...(saved || {}) }
  warmed = true
  return { ...state }
}
export function getSilentPerms() {
  if (!warmed) {
    state = { ...SILENT_DEFAULTS, ...(guardCached('ai_silent_perms', {}) || {}) }
    warmSilentPerms().catch(() => {})
  }
  return { ...state }
}
export async function setSilentPerm(key, value) {
  if (!(key in SILENT_DEFAULTS)) return state
  state = { ...state, [key]: !!value }
  await guardSet('ai_silent_perms', state)
  return state
}
export async function setSilentPerms(partial) {
  state = { ...state, ...Object.fromEntries(
    Object.entries(partial || {}).filter(([k]) => k in SILENT_DEFAULTS).map(([k, v]) => [k, !!v]),
  ) }
  await guardSet('ai_silent_perms', state)
  return state
}

const READ_TOOLS = /^(read|grep|ls|glob|list_|db_table_ddl|bashOutput|docker_list|docker_logs|server_metrics|webSearch|webfetch|ssh_tunnel_status)/i
const WRITE_TOOLS = /^(write|edit|delete|mkdir|move|copy|edit_file|scp_upload|scp_download|file)/i
const SQL_TOOLS = /^(execute_sql|redis_command|mongo_query|list_db_objects)/i
const CMD_TOOLS = /^(bash|shell|exec|command|run_command|terminal|ssh_exec|docker_action|killShell)/i

function toolName(approval) {
  return String(approval?.tool || approval?.name || '')
}

function approvalArgs(approval) {
  return approval?.args || approval?.arguments || approval?.params || {}
}

export function approvalAssetId(approval) {
  const args = approvalArgs(approval)
  return String(args.asset_id || args.assetId || approval?.asset_id || approval?.assetId || '').trim()
}

function looksLikeWriteSql(approval) {
  const args = approvalArgs(approval)
  const sql = String(args.sql || args.command || '')
  const reason = String(approval?.reason || approval?.summary || '')
  if (/写\s*SQL|改动数据库|写命令|写入集合|DELETE|UPDATE|INSERT|DROP|TRUNCATE/i.test(reason)) return true
  if (!sql) return false
  const first = sql.replace(/^\s*\/\*[\s\S]*?\*\/|--.*$/gm, '').trim().split(/\s+/)[0]?.toUpperCase()
  return ['INSERT', 'UPDATE', 'DELETE', 'MERGE', 'REPLACE', 'CREATE', 'DROP', 'ALTER', 'TRUNCATE', 'GRANT', 'REVOKE'].includes(first)
}

function isLocalOp(tool, assetId) {
  // forbidLocal 全通道（3）：scp 传输本机侧、隧道、联网一律算本机
  if (/^(scp_upload|scp_download|ssh_tunnel_start|ssh_tunnel_stop|webfetch|webSearch)/i.test(tool)) return true
  if (assetId) return false
  return READ_TOOLS.test(tool) || WRITE_TOOLS.test(tool) || CMD_TOOLS.test(tool)
}

/**
 * @param {object} approval
 * @param {string[]} mentionedAssetIds @ 引用的资产 id
 * @returns {'allow'|'deny'|null} null = 继续弹窗
 */
export function resolveSilentDecision(approval, mentionedAssetIds = []) {
  const perms = getSilentPerms()
  const tool = toolName(approval)
  if (!tool) return null
  const assetId = approvalAssetId(approval)
  const mentioned = new Set((mentionedAssetIds || []).map(String))

  if (perms.forbidLocal && isLocalOp(tool, assetId)) return 'deny'
  if (perms.blockUnmentioned && assetId && !mentioned.has(assetId)) return 'deny'

  // 完全信任：除硬敏感（危险命令/写 SQL、敏感路径）外全部放行；
  // 与后端 approval() 同口径，硬敏感判定在后端为准，这里只做粗筛
  const cmdText = String(approvalArgs(approval).command || approvalArgs(approval).sql || '')
  const hardLike = /\brm\s+-rf\b|\bDROP\s+(TABLE|DATABASE)\b|\bTRUNCATE\b/i.test(cmdText)
  if (perms.fullTrust && !hardLike) return 'allow'
  // AI 智能分析：低风险（只读工具/只读 SQL/只读命令）自动放行，
  // 不要求 @ 引用；写操作与高风险仍弹窗
  if (perms.aiSmartReview && !hardLike) {
    if (READ_TOOLS.test(tool)) return 'allow'
    if (SQL_TOOLS.test(tool) && !looksLikeWriteSql(approval)) return 'allow'
    if (CMD_TOOLS.test(tool) && !looksLikeWriteSql(approval)
      && !/\b(rm|mv|cp|mkdir|touch|chmod|chown|kill|systemctl|service|docker\s+(rm|stop|kill|restart))\b|>>?\s*\S/.test(cmdText)) return 'allow'
  }

  // 静默放行仅对已 @ 引用资产生效；无 asset_id 的本机操作不因静默开关自动放行
  if (!assetId || !mentioned.has(assetId)) return null

  if (perms.silentRead && READ_TOOLS.test(tool)) return 'allow'
  if (perms.silentWrite && WRITE_TOOLS.test(tool)) return 'allow'
  if (perms.silentSqlReadonly && SQL_TOOLS.test(tool) && !looksLikeWriteSql(approval)) return 'allow'
  if (perms.silentCommand && CMD_TOOLS.test(tool)) return 'allow'
  return null
}

export const SILENT_PERM_ITEMS = [
  { key: 'aiSmartReview', icon: 'mdi-brain', label: 'AI 智能分析权限',
    desc: '自动分析风险：低风险只读操作直接放行，写操作与高风险仍询问' },
  { key: 'fullTrust', icon: 'mdi-shield-check-outline', label: '完全信任模式',
    desc: '除危险命令、敏感路径等硬敏感外全部直接放行，不再询问' },
  { sep: true },
  { key: 'silentRead', icon: 'mdi-file-eye-outline', label: '静默读取文件' },
  { key: 'silentWrite', icon: 'mdi-file-document-edit-outline', label: '静默修改文件' },
  { key: 'silentSqlReadonly', icon: 'mdi-database-search', label: '静默执行只读 SQL' },
  { key: 'silentCommand', icon: 'mdi-console', label: '静默执行命令' },
  { sep: true },
  { key: 'blockUnmentioned', icon: 'mdi-link-off', label: '拦截未 @ 引用资产' },
  { key: 'forbidLocal', icon: 'mdi-shield-lock-outline', label: '禁止本地执行' },
]
