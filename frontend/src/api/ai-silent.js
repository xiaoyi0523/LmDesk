// AI 静默权限：本地持久化 + 审批自动放行/拦截判定
// 静默执行仅对已 @ 引用资产生效；未引用资产仍弹窗（或拦截开关开启时直接拒绝）

const STORAGE = 'lmdesk-ai-silent-perms'

export const SILENT_DEFAULTS = {
  silentRead: true,
  silentWrite: false,
  silentSqlReadonly: true,
  silentCommand: false,
  blockUnmentioned: false,
  forbidLocal: false,
}

function readStore() {
  try {
    const raw = JSON.parse(localStorage.getItem(STORAGE) || '{}')
    return { ...SILENT_DEFAULTS, ...raw }
  } catch {
    return { ...SILENT_DEFAULTS }
  }
}

let state = readStore()

export function getSilentPerms() {
  return { ...state }
}

export function setSilentPerm(key, value) {
  if (!(key in SILENT_DEFAULTS)) return state
  state = { ...state, [key]: !!value }
  try { localStorage.setItem(STORAGE, JSON.stringify(state)) } catch {}
  return state
}

export function setSilentPerms( partial) {
  state = { ...state, ...Object.fromEntries(
    Object.entries(partial || {}).filter(([k]) => k in SILENT_DEFAULTS).map(([k, v]) => [k, !!v]),
  ) }
  try { localStorage.setItem(STORAGE, JSON.stringify(state)) } catch {}
  return state
}

const READ_TOOLS = /^(read|grep|ls|glob|list_|db_table_ddl|bashOutput|docker_list|docker_logs|server_metrics|webSearch|webfetch|ssh_tunnel_status|scp_download)/i
const WRITE_TOOLS = /^(write|edit|delete|mkdir|move|copy|edit_file|scp_upload|file)/i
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

  // 静默放行仅对已 @ 引用资产生效；无 asset_id 的本机操作不因静默开关自动放行
  if (!assetId || !mentioned.has(assetId)) return null

  if (perms.silentRead && READ_TOOLS.test(tool)) return 'allow'
  if (perms.silentWrite && WRITE_TOOLS.test(tool)) return 'allow'
  if (perms.silentSqlReadonly && SQL_TOOLS.test(tool) && !looksLikeWriteSql(approval)) return 'allow'
  if (perms.silentCommand && CMD_TOOLS.test(tool)) return 'allow'
  return null
}

export const SILENT_PERM_ITEMS = [
  { key: 'silentRead', icon: 'mdi-file-eye-outline', label: '静默读取文件' },
  { key: 'silentWrite', icon: 'mdi-file-document-edit-outline', label: '静默修改文件' },
  { key: 'silentSqlReadonly', icon: 'mdi-database-search', label: '静默执行只读 SQL' },
  { key: 'silentCommand', icon: 'mdi-console', label: '静默执行命令' },
  { sep: true },
  { key: 'blockUnmentioned', icon: 'mdi-link-off', label: '拦截未 @ 引用资产' },
  { key: 'forbidLocal', icon: 'mdi-shield-lock-outline', label: '禁止本地执行' },
]
