import { t as $t } from '../locales/index.js'
import { invoke, inTauriEnv } from './invoke.js'
import { guardedWrite } from './write-guard.js'
// Tauri 命令桥：浏览器里跑时自动降级为模拟数据，桌面壳里走真命令。
// 写入口统一经 write-guard：evaluateWrite + 任务登记 + 操作审计（SAFE/TASK）。
const inTauri = inTauriEnv()
export { invoke, inTauriEnv }

export const appInfo = () => invoke('app_info')
// ---- 托盘常驻：关闭窗口行为 / 显隐窗口 / 彻底退出 ----
export const getCloseBehavior = () => invoke('get_close_behavior')
export const setCloseBehavior = (value) => invoke('set_close_behavior', { value })
export const appShowWindow = () => invoke('app_show_window')
export const appHideToTray = () => invoke('app_hide_to_tray')
export const appDestroyWindow = () => invoke('app_destroy_window')
export const appQuit = () => invoke('app_quit')

export const unlockStore = (masterPassword) => invoke('unlock_store', { masterPassword })
export const storeStatus = () => invoke('store_status')
export const storeReset = () => invoke('store_reset')
export const assetList = (search) => invoke('asset_list', { search: search || null })
export const assetCreate = (asset) => invoke('asset_create', { asset })
export const assetDelete = (id) => invoke('asset_delete', { id })
export const dbTestConnection = (asset) => invoke('db_test_connection', { asset })
export const dbMetadata = (asset) => invoke('db_metadata', { asset })
// 元数据懒加载分层（全量 dbMetadata 保留给 MCP/同步/搜索）
export const dbListDatabases = (asset, force) => invoke('db_list_databases', { asset, force: !!force })
export const dbListTables = (asset, database, schema, force) =>
  invoke('db_list_tables', { asset, database: database || null, schema: schema || null, force: !!force })
export const dbListColumns = (asset, database, schema, table) =>
  invoke('db_list_columns', { asset, database: database || null, schema: schema || null, table })
// 全局搜索：后端对全部已保存数据库连接搜库名/表/视图（并发/超时/上限在后端）
export const globalSearch = (keyword, limit) => invoke('global_search', { keyword, limit: limit ?? null })
/* ---- 查询守卫：只读模式提示 / 危险语句确认 / 截断提示 ----
   设置键与 Setting.vue 行键规则一致；后端驱动另有真拦截，前端先提示。 */
// 行数上限键 setting:database/查询/单次查询行数上限 由后端 db_execute 读取截断
const CONFIRM_DANGEROUS_KEY = 'setting:database/查询/执行前确认危险语句'
let guardSettingsCache = null, guardSettingsAt = 0
async function guardSettings() {
  if (guardSettingsCache && Date.now() - guardSettingsAt < 5000) return guardSettingsCache
  let confirmDangerous = true
  try {
    let raw = null
    if (inTauri) raw = await invoke('setting_get', { key: CONFIRM_DANGEROUS_KEY })
    else raw = JSON.parse(localStorage.getItem('lmdesk-settings') || '{}')[CONFIRM_DANGEROUS_KEY]
    if (raw !== null && raw !== undefined) confirmDangerous = raw === true || raw === 'true'
  } catch { /* 未解锁等读不到时按默认开启确认 */ }
  guardSettingsCache = { confirmDangerous }
  guardSettingsAt = Date.now()
  return guardSettingsCache
}
function stripSqlLiterals(sql) {
  return String(sql || '')
    .replace(/'(?:[^'\\]|\\.|'')*'/g, "''")
    .replace(/"(?:[^"\\]|\\.|"")*"/g, '""')
    .replace(/`(?:[^`]|``)*`/g, '``')
    .replace(/--[^\n]*/g, ' ')
    .replace(/\/\*[\s\S]*?\*\//g, ' ')
}
function sqlStatements(sql) {
  return stripSqlLiterals(sql).split(';').map(s => s.trim()).filter(Boolean)
}
function firstKeyword(stmt) {
  const m = stmt.replace(/^[\s(]+/, '').match(/^[a-zA-Z]+/)
  return m ? m[0].toLowerCase() : ''
}
const READ_KEYWORDS = new Set(['select', 'show', 'describe', 'desc', 'explain', 'values', 'table', 'use'])
export function isWriteSql(sql) {
  return sqlStatements(sql).some(stmt => {
    const kw = firstKeyword(stmt)
    const words = stmt.toLowerCase().split(/[^a-z0-9_]+/).filter(Boolean)
    if (kw === 'with') return words.some(w => ['insert', 'update', 'delete', 'merge', 'replace', 'into'].includes(w))
    if (kw === 'pragma') return stmt.includes('=')
    if (READ_KEYWORDS.has(kw)) return kw === 'select' && words.includes('into')
    return kw !== ''
  })
}
export function dangerousSql(sql) {
  for (const stmt of sqlStatements(sql)) {
    const kw = firstKeyword(stmt)
    const words = stmt.toLowerCase().split(/[^a-z0-9_]+/).filter(Boolean)
    if (kw === 'drop') return $t('DROP 将删除表/库等对象且不可恢复')
    if (kw === 'truncate') return $t('TRUNCATE 将清空整张表且不可恢复')
    if (kw === 'delete' && !words.includes('where')) return $t('DELETE 没有 WHERE 条件，将删除全表数据')
    if (kw === 'update' && !words.includes('where')) return $t('UPDATE 没有 WHERE 条件，将更新全表数据')
  }
  return null
}
export const assetReadonly = (asset) =>
  asset?.extra?.config?.readonly === true || asset?.extra?.readonly === true
export async function dbExecute(asset, sql, opts = {}) {
  if (assetReadonly(asset) && isWriteSql(sql)) {
    throw new Error($t('该连接已开启只读模式，已拦截写语句。如需写入，请在连接配置中关闭「只读模式」后重试'))
  }
  if (!opts.skipDangerConfirm) {
    const danger = dangerousSql(sql)
    if (danger && (await guardSettings()).confirmDangerous) {
      if (!confirm($t('危险语句确认：{0}。\n\n{1}\n\n确定执行吗？', [danger, String(sql).trim().slice(0, 300)]))) {
        throw new Error($t('已取消执行危险语句'))
      }
    }
  }
  const run = () => invoke('db_execute', { asset, sql })
  const results = isWriteSql(sql) && !opts.skipGuard
    ? await guardedWrite({ asset, entrypoint: opts.entrypoint || 'sql',
        action: '执行写入 SQL', title: $t('写入 SQL · {0}', [asset?.name || '']),
        detail: String(sql).trim().slice(0, 300), kind: 'query' }, run)
    : await run()
  const truncated = Array.isArray(results) ? results.find(r => r?.truncated) : null
  if (truncated) {
    const limit = truncated.row_limit || 1000
    dispatchEvent(new CustomEvent('lmdesk:toast', {
      detail: $t('结果已按单次查询行数上限截断为 {0} 行，可在设置 → 数据库中调整上限', [limit]),
    }))
  }
  return results
}
export const assetUpdate = (asset) => invoke('asset_update', { asset })
export const dbTablePage = (asset, schema, table, page, pageSize) => invoke('db_table_page', { asset, schema: schema || null, table, page, pageSize })
export const redisScan = (asset, pattern, cursor, count) => invoke('redis_scan', { asset, pattern, cursor, count })
export const redisGet = (asset, key) => invoke('redis_get', { asset, key })
export const redisSet = (asset, key, value) => guardedWrite({ asset, entrypoint: 'redis', action: '覆盖 Redis 数据', title: $t('Redis 写入 · {0}', [key]), detail: key }, () => invoke('redis_set', { asset, key, value }))
export const redisDelete = (asset, key) => guardedWrite({ asset, entrypoint: 'redis', action: '删除 Redis 键', title: $t('Redis 删除 · {0}', [key]), detail: key }, () => invoke('redis_delete', { asset, key }))
export const redisTtl = (asset, key) => invoke('redis_ttl', { asset, key })
/* ---- SSH MFA 登录时输入验证码 ----
   配置 authMode=mfa 且 mfaPrompt 时，连接前弹输入，验证码只注入本次
   asset 克隆的 extra.config.mfaCode（后端真消费），不落盘；会话内
   缓存 50 秒供终端/exec/SFTP 共用（TOTP 窗口内），失败时清缓存重问。 */
const mfaCache = new Map()
export function clearMfaCache(asset) { if (asset?.id) mfaCache.delete(asset.id) }
export function withMfaPrompt(asset) {
  const cfg = asset?.extra?.config || {}
  const mode = cfg.authMode || asset?.extra?.ssh_auth_mode
  const promptOn = cfg.mfaPrompt ?? asset?.extra?.mfa?.prompt
  if (!inTauri || mode !== 'mfa' || !promptOn || cfg.mfaCode) return asset
  const hit = asset.id && mfaCache.get(asset.id)
  let code = hit && Date.now() - hit.at < 50000 ? hit.code : ''
  if (!code) {
    code = (prompt($t('请输入 MFA 一次性验证码（6 位数字）'), '') || '').trim()
    if (!code) throw new Error($t('已取消输入 MFA 验证码，连接未建立'))
    if (asset.id) mfaCache.set(asset.id, { code, at: Date.now() })
  }
  return { ...asset, extra: { ...(asset.extra || {}),
    config: { ...cfg, mfaCode: code },
    mfa: { ...(asset.extra?.mfa || {}), code } } }
}
export const sshExec = (asset, command) => invoke('ssh_exec', { asset: withMfaPrompt(asset), command })
export const sshMetrics = (asset) => invoke('ssh_metrics', { asset: withMfaPrompt(asset) })
export const sshSftpList = (asset, remoteDir) => invoke('ssh_sftp_list', { asset: withMfaPrompt(asset), remoteDir })
export const sshTerminalOpen = (asset, cols, rows) => invoke('ssh_terminal_open', { asset, cols, rows })
export const sshTerminalWrite = (sessionId, data) => invoke('ssh_terminal_write', { sessionId, data })
export const sshTerminalResize = (sessionId, cols, rows) => invoke('ssh_terminal_resize', { sessionId, cols, rows })
export const sshTerminalClose = (sessionId) => invoke('ssh_terminal_close', { sessionId })
// ---- 本地终端真 PTY ----
export const localTerminalOpen = (asset, cols, rows) => invoke('local_terminal_open', { asset, cols, rows })
export const localTerminalWrite = (sessionId, data) => invoke('local_terminal_write', { sessionId, data })
export const localTerminalResize = (sessionId, cols, rows) => invoke('local_terminal_resize', { sessionId, cols, rows })
export const localTerminalClose = (sessionId) => invoke('local_terminal_close', { sessionId })
export const localTerminalOpenDir = (path) => invoke('local_terminal_open_dir', { path })
export async function onLocalTerminalData(handler) {
  if (!inTauri) return () => {}
  const { listen } = await import('@tauri-apps/api/event')
  return listen('local-terminal-data', (e) => handler(e.payload))
}
export const dockerContainers = (asset) => invoke('docker_containers', { asset })
export const dockerImages = (asset) => invoke('docker_images', { asset })
export const dockerContainerAction = (asset, id, action) => guardedWrite({ asset, entrypoint: 'docker', action: `容器操作 ${action}`, title: $t('容器 {0} · {1}', [action, String(id).slice(0, 12)]), detail: `${action} ${id}` }, () => invoke('docker_container_action', { asset, id, action }))
export const dockerContainerLogs = (asset, id, tail) => invoke('docker_container_logs', { asset, id, tail })
export const telnetExec = (asset, command) => invoke('telnet_exec', { asset, command })
export const ftpList = (asset, path) => invoke('ftp_list', { asset, path: path || null })
export const serialPorts = () => invoke('serial_ports')
export const serialSend = (asset, data) => invoke('serial_send', { asset, data })
export async function onTerminalData(handler) {
  if (!inTauri) return () => {}
  const { listen } = await import('@tauri-apps/api/event')
  return listen('ssh-terminal-data', (e) => handler(e.payload))
}
export const settingGet = (key) => invoke('setting_get', { key })
export const settingSet = (key, value) => invoke('setting_set', { key, value })
export const assetExport = () => invoke('asset_export')
export const assetImport = (json) => invoke('asset_import', { json })
export const dockerNetworks = (asset) => invoke('docker_networks', { asset })
export const dockerVolumes = (asset) => invoke('docker_volumes', { asset })
export const dockerImagePull = (asset, image) => invoke('docker_image_pull', { asset, image })
export const dockerImageRemove = (asset, image) => guardedWrite({ asset, entrypoint: 'docker', action: '删除镜像', title: $t('删除镜像 · {0}', [image]), detail: image }, () => invoke('docker_image_remove', { asset, image }))
// ---- 本轮接通：回收站/加密导入导出/实时信息/账号索引/Docker/Redis/传输/设置 ----
export const assetTrashList = () => invoke('asset_trash_list')
export const assetRestore = (id) => invoke('asset_restore', { id })
export const assetPurge = (id) => invoke('asset_purge', { id })
export const assetEmptyTrash = () => invoke('asset_empty_trash')
export const dbRealtimeInfo = (asset) => invoke('db_realtime_info', { asset })
export const dbUsers = (asset) => invoke('db_users', { asset })
export const dbIndexes = (asset, schema, table) => invoke('db_indexes', { asset, schema: schema || null, table: table || null })
export const dockerStats = (asset, id) => invoke('docker_stats', { asset, id })
export const dockerNetworkCreate = (asset, name) => invoke('docker_network_create', { asset, name })
export const dockerNetworkRemove = (asset, id) => guardedWrite({ asset, entrypoint: 'docker', action: '删除网络', title: $t('删除网络 · {0}', [String(id).slice(0, 12)]), detail: id }, () => invoke('docker_network_remove', { asset, id }))
export const dockerVolumeCreate = (asset, name) => invoke('docker_volume_create', { asset, name })
export const dockerVolumeRemove = (asset, name) => guardedWrite({ asset, entrypoint: 'docker', action: '删除数据卷', title: $t('删除数据卷 · {0}', [name]), detail: name }, () => invoke('docker_volume_remove', { asset, name }))
export const dockerExecOpen = (asset, id, cols, rows, shell, user, privileged) => invoke('docker_exec_open', { asset, id, cols, rows, shell: shell || null, user: user || null, privileged: !!privileged })
export const dockerExecWrite = (sessionId, data) => invoke('docker_exec_write', { sessionId, data })
export const dockerExecResize = (sessionId, cols, rows) => invoke('docker_exec_resize', { sessionId, cols, rows })
export const dockerExecClose = (sessionId) => invoke('docker_exec_close', { sessionId })
export const composeRead = (path) => invoke('compose_read', { path })
export const composeWrite = (path, content) => invoke('compose_write', { path, content })
export const composeAction = (path, action) => guardedWrite({ asset: {}, entrypoint: 'docker', action: `Compose ${action}`, title: $t('Compose {0}', [action]), detail: path }, () => invoke('compose_action', { path, action }))
export const composeCancel = (path) => invoke('compose_cancel', { path })
export const redisStreamRange = (asset, key, count) => invoke('redis_stream_range', { asset, key, count })
export const redisExport = (asset, pattern) => invoke('redis_export', { asset, pattern })
export const redisImport = (asset, json) => guardedWrite({ asset, entrypoint: 'redis', action: '导入 Redis 数据', title: $t('Redis 导入 · {0}', [asset?.name || '']) }, () => invoke('redis_import', { asset, json }))
export const localListDir = (path) => invoke('local_list_dir', { path: path || null })
export const localMkdir = (path) => invoke('local_mkdir', { path })
export const localRemove = (path, recursive) => guardedWrite({ asset: {}, entrypoint: 'file', action: '删除本地文件', title: $t('删除文件 · {0}', [path]), detail: path }, () => invoke('local_remove', { path, recursive: !!recursive }))
export const localRename = (from, to) => invoke('local_rename', { from, to })
export const ftpUpload = (asset, localPath, remotePath, transferId) => invoke('ftp_upload', { asset, localPath, remotePath, transferId: transferId || null })
export const ftpDownload = (asset, remotePath, localPath, transferId) => invoke('ftp_download', { asset, remotePath, localPath, transferId: transferId || null })
export const ftpUploadDir = (asset, localPath, remotePath, transferId) => invoke('ftp_upload_dir', { asset, localPath, remotePath, transferId: transferId || null })
export const ftpDownloadDir = (asset, remotePath, localPath, transferId) => invoke('ftp_download_dir', { asset, remotePath, localPath, transferId: transferId || null })
export const ftpMkdir = (asset, remotePath) => invoke('ftp_mkdir', { asset, remotePath })
export const ftpRename = (asset, from, to) => guardedWrite({ asset, entrypoint: 'file', action: '重命名远程文件', title: $t('重命名 · {0}', [from]), detail: `${from} -> ${to}` }, () => invoke('ftp_rename', { asset, from, to }))
export const ftpRemove = (asset, remotePath, isDir, recursive) => guardedWrite({ asset, entrypoint: 'file', action: '删除远程文件', title: $t('删除文件 · {0}', [remotePath]), detail: remotePath }, () => invoke('ftp_remove', { asset, remotePath, isDir, recursive }))
export const sftpUpload = (asset, localPath, remotePath, transferId) => invoke('sftp_upload', { asset, localPath, remotePath, transferId: transferId || null })
export const sftpDownload = (asset, remotePath, localPath, transferId) => invoke('sftp_download', { asset, remotePath, localPath, transferId: transferId || null })
export const sftpUploadDir = (asset, localPath, remotePath, transferId) => invoke('sftp_upload_dir', { asset, localPath, remotePath, transferId: transferId || null })
export const sftpDownloadDir = (asset, remotePath, localPath, transferId) => invoke('sftp_download_dir', { asset, remotePath, localPath, transferId: transferId || null })
export const scpUpload = (asset, localPath, remotePath, transferId) => invoke('scp_upload', { asset, localPath, remotePath, transferId: transferId || null })
export const scpDownload = (asset, remotePath, localPath, recursive, transferId) => invoke('scp_download', { asset, remotePath, localPath, recursive: !!recursive, transferId: transferId || null })
export const transferCancel = (transferId) => invoke('transfer_cancel', { transferId })
export const sftpMkdir = (asset, remotePath) => invoke('sftp_mkdir', { asset, remotePath })
export const sftpRemove = (asset, remotePath) => guardedWrite({ asset, entrypoint: 'file', action: '删除远程文件', title: $t('删除文件 · {0}', [remotePath]), detail: remotePath }, () => invoke('sftp_remove', { asset, remotePath }))
export const sftpRename = (asset, from, to) => guardedWrite({ asset, entrypoint: 'file', action: '重命名远程文件', title: $t('重命名 · {0}', [from]), detail: `${from} -> ${to}` }, () => invoke('sftp_rename', { asset, from, to }))
export const appDataDir = () => invoke('app_data_dir')
export const clearCache = () => invoke('clear_cache')
export const openDataDir = () => invoke('open_data_dir')
export async function onEvent(name, handler) {
  if (!inTauri) return () => {}
  const { listen } = await import('@tauri-apps/api/event')
  return listen(name, (e) => handler(e.payload))
}
// ---- 导入导出 ----
export const dbExportTable = (asset, schema, table, format, path) => invoke('db_export_table', { asset, schema: schema || null, table, format, path })
export const dbExportQuery = (asset, sql, format, path) => invoke('db_export_query', { asset, sql, format, path })
export const dbExportDdl = (asset, schema, table, path) => invoke('db_export_ddl', { asset, schema: schema || null, table: table || null, path })
export const dbImportCsv = (asset, schema, table, path, hasHeader, encoding) => guardedWrite({ asset, entrypoint: 'table', action: '导入 CSV', title: $t('导入 · {0}', [table]), detail: path }, () => invoke('db_import_csv', { asset, schema: schema || null, table, path, hasHeader, encoding: encoding || null }))
export const dbImportSql = (asset, path, encoding) => guardedWrite({ asset, entrypoint: 'sql', action: '导入 SQL 文件', title: $t('导入 SQL · {0}', [asset?.name || '']), detail: path }, () => invoke('db_import_sql', { asset, path, encoding: encoding || null }))
export const dbImportDocuments = (asset, schema, table, path, format, hasHeader, encoding) => guardedWrite({ asset, entrypoint: 'table', action: '导入文档数据', title: $t('导入 · {0}', [table]), detail: path }, () => invoke('db_import_documents', { asset, schema: schema || null, table, path, format, hasHeader: !!hasHeader, encoding: encoding || null }))
// ---- ER 图 / 数据同步 / SSH 隧道 / 查询历史 ----
export const dbSchema = (asset, schema) => invoke('db_schema', { asset, schema: schema || null })
export const dbSyncCompareSchema = (source, target, schema) => invoke('db_sync_compare_schema', { source, target, schema: schema || null })
export const dbSyncCompareData = (source, target, schema, tables, allowFullReplace) =>
  invoke('db_sync_compare_data', { source, target, schema: schema || null, tables, allowFullReplace: !!allowFullReplace })
export const dbSyncExecute = (target, items) => guardedWrite({ asset: target, entrypoint: 'sync', action: '执行同步', title: $t('数据同步 · {0}', [target?.name || '']), detail: $t('{0} 项', [items?.length || 0]) }, () => invoke('db_sync_execute', { target, items }))
export const tunnelList = () => invoke('tunnel_list')
export const tunnelCreate = (config) => invoke('tunnel_create', { config })
export const tunnelUpdate = (config) => invoke('tunnel_update', { config })
export const tunnelDelete = (id) => invoke('tunnel_delete', { id })
export const tunnelStart = (id) => invoke('tunnel_start', { id })
export const tunnelStop = (id) => invoke('tunnel_stop', { id })
export const tunnelStatus = () => invoke('tunnel_status')
export const historyList = (search, assetId, onlyFavorite, limit) =>
  invoke('history_list', { search: search || null, assetId: assetId || null, onlyFavorite: !!onlyFavorite, limit: limit || 200 })
export const historyDelete = (id) => invoke('history_delete', { id })
export const historyClear = (keepFavorites) => invoke('history_clear', { keepFavorites: !!keepFavorites })
export const historySetFavorite = (id, favorite) => invoke('history_set_favorite', { id, favorite: !!favorite })
export const historyCleanup = () => invoke('history_cleanup')
// ---- 连接健康检查 ----
export const assetHealthCheck = (asset) => invoke('asset_health_check', { asset })
export const assetHealthCheckAll = () => invoke('asset_health_check_all')
export const assetHealthList = () => invoke('asset_health_list')
// ---- Docker 全套 / Redis 未知类型 / Mongo 统计校验器 / 最近打开 / 文件操作 ----
export const dockerContainerCommit = (asset, id, repo, tag, comment, author, pause) =>
  invoke('docker_container_commit', { asset, id, repo, tag, comment: comment || '', author: author || '', pause: !!pause })
export const dockerImageTag = (asset, image, repo, tag) => invoke('docker_image_tag', { asset, image, repo, tag })
export const dockerImagePush = (asset, image, auth) => invoke('docker_image_push', { asset, image, auth: auth || null })
export const dockerImageExport = (asset, image, path) => invoke('docker_image_export', { asset, image, path })
export const dockerImageImport = (asset, path) => invoke('docker_image_import', { asset, path })
export const dockerPruneImages = (asset, allUnused) => guardedWrite({ asset, entrypoint: 'docker', action: '清理镜像', title: $t('清理镜像 · {0}', [asset?.name || '']) }, () => invoke('docker_prune_images', { asset, allUnused: !!allUnused }))
export const dockerPruneVolumes = (asset, all) => guardedWrite({ asset, entrypoint: 'docker', action: '清理数据卷', title: $t('清理数据卷 · {0}', [asset?.name || '']) }, () => invoke('docker_prune_volumes', { asset, all: !!all }))
export const dockerContainerCreateStart = (asset, params) => invoke('docker_container_create_start', { asset, params })
export const dockerVolumeBrowse = (asset, name, path) => invoke('docker_volume_browse', { asset, name, path: path || '' })
export const redisInspectUnknown = (asset, key) => invoke('redis_inspect_unknown', { asset, key })
export const redisSetJson = (asset, key, value) => guardedWrite({ asset, entrypoint: 'redis', action: '覆盖 Redis 数据', title: $t('Redis 写入 · {0}', [key]), detail: key }, () => invoke('redis_set_json', { asset, key, value }))
// Redis Blob 格式查看/编辑（text/json/xml/php/msgpack/java/binary，format 空=自动识别）
export const redisGetFormatted = (asset, key, field, format) =>
  invoke('redis_get_formatted', { asset, key, field: field || null, format: format || null })
export const redisSetFormatted = (asset, key, field, format, value) =>
  guardedWrite({ asset, entrypoint: 'redis', action: '覆盖 Redis 数据', title: $t('Redis 写入 · {0}', [key]), detail: key },
    () => invoke('redis_set_formatted', { asset, key, field: field || null, format, value }))
export const mongoCollectionStats = (asset, database) => invoke('mongo_collection_stats', { asset, database })
export const mongoGetValidator = (asset, database, collection) => invoke('mongo_get_validator', { asset, database, collection })
export const mongoSetValidator = (asset, database, collection, validator, level, action) =>
  invoke('mongo_set_validator', { asset, database, collection, validator, level, action })
export const recentRecord = (assetId) => invoke('recent_record', { assetId })
export const recentList = (limit) => invoke('recent_list', { limit: limit || 50 })
export const recentRemove = (assetId) => invoke('recent_remove', { assetId })
export const recentClear = () => invoke('recent_clear')
export const localCopy = (from, to) => invoke('local_copy', { from, to })
export const localCreateFile = (path) => invoke('local_create_file', { path })
export const localChmod = (path, mode, recursive) => invoke('local_chmod', { path, mode, recursive: !!recursive })
export const localCompress = (path, format, level) => invoke('local_compress', { path, format: format || null, level: level ?? null })
export const localDecompress = (path, destDir) => invoke('local_decompress', { path, destDir: destDir || null })
export const remoteFileOp = (asset, op, from, to, mode, recursive, isDir, format, level) =>
  invoke('remote_file_op', { asset, op, from, to: to || null, mode: mode ?? null, recursive: !!recursive, isDir: !!isDir, format: format || null, level: level ?? null })
export const localReadFile = (path) => invoke('local_read_file', { path })
export const localWriteFile = (path, content) => invoke('local_write_file', { path, content })
export const localPathInfo = (path) => invoke('local_path_info', { path })
export const localReveal = (path) => invoke('local_reveal', { path })
export const mongoQuery = (asset, database, collection, filter, sort, limit) => invoke('mongo_query', { asset, database, collection, filter, sort: sort || null, limit: limit || 50 })
export const mongoAggregate = (asset, database, collection, pipeline) => invoke('mongo_aggregate', { asset, database, collection, pipeline })
export const mongoCreateCollection = (asset, database, collection) => invoke('mongo_create_collection', { asset, database, collection })
export const mongoDropCollection = (asset, database, collection) => guardedWrite({ asset, entrypoint: 'sql', action: '删除集合', title: $t('删除集合 · {0}', [collection]), detail: `${database}.${collection}` }, () => invoke('mongo_drop_collection', { asset, database, collection }))
export const mongoRenameCollection = (asset, database, collection, target) => invoke('mongo_rename_collection', { asset, database, collection, target })
export const esCreateIndex = (asset, index) => invoke('es_create_index', { asset, index })
export const esDeleteIndex = (asset, index) => guardedWrite({ asset, entrypoint: 'sql', action: '删除索引', title: $t('删除索引 · {0}', [index]), detail: index }, () => invoke('es_delete_index', { asset, index }))
export const esRenameIndex = (asset, index, target) => invoke('es_rename_index', { asset, index, target })
// ---- 本机服务扫描 ----
export const localServiceScan = () => invoke('local_service_scan')
// ---- 表设计器 ----
export const dbTableDesign = (asset, schema, table) => invoke('db_table_design', { asset, schema: schema || null, table })
export const dbDesignPreview = (kind, original, design) => invoke('db_design_preview', { kind, original: original || null, design })
export const dbDesignApply = (asset, statements) => guardedWrite({ asset, entrypoint: 'table', action: '应用表结构变更', title: $t('表设计器 · {0}', [asset?.name || '']), detail: (statements || []).join('; ').slice(0, 300) }, () => invoke('db_design_apply', { asset, statements }))
export const dbDesignTypes = (kind) => invoke('db_design_types', { kind })
