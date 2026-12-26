import { t as $t } from '../locales/index.js'
import { readSettingsBlob } from '../utils/storage.js'
import { invoke, inTauriEnv } from './invoke.js'
import { guardedWrite } from './write-guard.js'
import { basePreview, sqlPreview, syncPreview, classifyCommand }
  from '../components/safety/safety.js'
import { confirmTerminalCommand } from '../components/safety/safety-runtime.js'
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

export const unlockStore = (masterPassword, remember) => invoke('unlock_store', { masterPassword, remember: !!remember })
export const tryAutoUnlock = () => invoke('try_auto_unlock')
export const rememberUnlockStatus = () => invoke('remember_unlock_status')
export const clearRememberUnlock = () => invoke('clear_remember_unlock')
export const storeStatus = () => invoke('store_status')
export const storeReset = () => invoke('store_reset')
export const assetList = (search) => invoke('asset_list', { search: search || null })
export const assetCreate = (asset) => invoke('asset_create', { asset })
export const assetDelete = (id, asset = {}, opts = {}) => guardedWrite(
  riskMeta(asset, 'file', '删除连接', $t('删除连接 · {0}', [asset?.name || id]), String(id),
    'connection_delete',
    previewOf(asset, $t('把连接「{0}」移入回收站（可在回收站恢复）', [asset?.name || id]),
      [{ field: $t('连接'), before: asset?.name || String(id), after: null }],
      { estimatedRows: 1, deleteCount: 1, filter: String(id) }),
    { recoverySupport: 'snapshot_restore' }),
  () => invoke('asset_delete', { id }), { skipPreview: !!opts.skipPreview })
export const dbTestConnection = (asset) => invoke('db_test_connection', { asset })
export const dbMetadata = (asset) => invoke('db_metadata', { asset })
// 元数据懒加载分层（全量 dbMetadata 保留给 MCP/同步/搜索）
export const dbListDatabases = (asset, force) => invoke('db_list_databases', { asset, force: !!force })
export const dbListTables = (asset, database, schema, force) =>
  invoke('db_list_tables', { asset, database: database || null, schema: schema || null, force: !!force })
export const dbListColumns = (asset, database, schema, table) =>
  invoke('db_list_columns', { asset, database: database || null, schema: schema || null, table })
// 全局搜索：后端对全部已保存数据库连接搜库名/表/视图（并发/超时/上限在后端）
export const globalSearch = (keyword, limit, requestId) =>
  invoke('global_search', { keyword, limit: limit ?? null, requestId: requestId ?? null })
// P10 新输入/关闭时取消旧搜索，后端停止 fanout 不再建新连接
export const globalSearchCancel = (requestId) =>
  requestId ? invoke('global_search_cancel', { requestId }).catch(() => false) : Promise.resolve(false)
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
    else raw = readSettingsBlob()[CONFIRM_DANGEROUS_KEY]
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
const READ_KEYWORDS = new Set(['select', 'show', 'describe', 'desc', 'explain', 'values', 'table', 'use',
  // Redis 只读命令（经 dbExecute 发）：不算写、不弹变更预览
  'get', 'hgetall', 'hget', 'lrange', 'smembers', 'zrange', 'type', 'ttl', 'info',
  'scan', 'keys', 'exists', 'xrange', 'llen', 'scard', 'zcard', 'hlen', 'ping'])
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
  // databaseLock（R07）：显式锁定目标库，后端改连接库执行；
  // 与 opts.database（变更预览展示用）分开，避免旧调用被悄悄切库。
  const run = () => invoke('db_execute', { asset, sql, database: opts.databaseLock || null })
  // SAFE02/03/06：写语句执行前弹变更预览（目标/摘要/删除数/预计影响，
  // 未知不显零）；危险语句原因并入预览摘要，不再单独 confirm。
  // 整批已确认的内部调用传 skipPreview，仍过生产守卫与审计。
  const danger = (!opts.skipDangerConfirm && isWriteSql(sql)
    && (await guardSettings()).confirmDangerous) ? dangerousSql(sql) : null
  const verb = (String(sql).trim().match(/^[a-zA-Z]+/) || [''])[0].toUpperCase()
  const riskAction = opts.riskAction || (verb === 'DROP' ? 'drop_object'
    : verb === 'TRUNCATE' ? 'truncate' : verb === 'DELETE' ? 'delete_rows'
    : opts.entrypoint === 'table' ? 'table_edit'
    : opts.entrypoint === 'redis' ? 'redis_overwrite' : 'sql_write')
  const preview = opts.preview || sqlPreview(asset, sql, {
    database: opts.database, schema: opts.schema, table: opts.table,
    summary: [danger, opts.summary].filter(Boolean).join('；') || undefined,
    changes: opts.changes, deleteCount: opts.deleteCount,
    estimatedRows: opts.estimatedRows,
  })
  const results = isWriteSql(sql) && !opts.skipGuard
    ? await guardedWrite({ asset, entrypoint: opts.entrypoint || 'sql',
        action: opts.action || '执行写入 SQL',
        title: $t('写入 SQL · {0}', [asset?.name || '']),
        detail: String(sql).trim().slice(0, 300), kind: 'query',
        riskAction, preview, getCurrentPreview: opts.getCurrentPreview,
        snapshot: opts.snapshot, recoverySupport: opts.recoverySupport,
        database: opts.database }, run,
      { skipPreview: !!opts.skipPreview, skipSnapshot: !!opts.skipSnapshot })
    : await run()
  const truncated = Array.isArray(results) ? results.find(r => r?.truncated) : null
  if (truncated) {
    // P03：字节预算/单字段预览截断与行数截断分开提示；预览值不可当原值更新
    const detail = truncated.byte_truncated
      ? $t('结果已按总字节预算截断，仅显示前一部分；大字段为预览，不可当原值更新')
      : truncated.truncated_cells
        ? $t('有 {0} 个大字段仅显示预览（超过 64KiB 已截断），不可当原值更新', [truncated.truncated_cells])
        : $t('结果已按单次查询行数上限截断为 {0} 行，可在设置 → 数据库中调整上限', [truncated.row_limit || 1000])
    dispatchEvent(new CustomEvent('lmdesk:toast', { detail }))
  }
  return results
}
export const assetUpdate = (asset) => invoke('asset_update', { asset })
export const dbTablePage = (asset, schema, table, page, pageSize, force = false) => invoke('db_table_page', { asset, schema: schema || null, table, page, pageSize, force })

// ---- SAFE02/03/06 入口接线辅助 ----
function previewOf(asset, summary, changes = [], extra = {}) {
  return basePreview(asset || {}, { summary, changes, filter: summary, ...extra })
}
function riskMeta(asset, entrypoint, action, title, detail, riskAction, preview, extra = {}) {
  return { asset: asset || {}, entrypoint, action, title, detail, riskAction, preview, ...extra }
}
async function redisBefore(asset, key) {
  try {
    const v = await invoke('redis_get', { asset, key })
    return { existed: v !== null && v !== undefined, before: v ?? null, known: true }
  } catch { return { existed: false, before: null, known: false } }
}
/** Redis 覆盖/删除：先取旧值做预览前后值 + 写前快照（可恢复） */
async function redisGuarded(asset, key, after, run, opts = {}) {
  const { existed, before, known } = opts.before !== undefined
    ? { existed: opts.before !== null, before: opts.before, known: true }
    : await redisBefore(asset, key)
  const build = () => previewOf(asset,
    after === null ? $t('删除 Redis 键 {0}', [key]) : $t('覆盖 Redis 键 {0}', [key]),
    [{ field: key, before: known ? before : $t('（旧值读取失败，未知）'), after }],
    { database: asset?.database || '', table: key, estimatedRows: 1,
      deleteCount: after === null ? 1 : 0, filter: `${key}=${after ?? ''}` })
  return guardedWrite(riskMeta(asset, 'redis',
    after === null ? '删除 Redis 键' : '覆盖 Redis 数据',
    $t('Redis {0} · {1}', [after === null ? $t('删除') : $t('写入'), key]), key,
    'redis_overwrite', build(), {
      getCurrentPreview: build,
      recoverySupport: known ? 'snapshot_restore' : 'unsupported',
      snapshot: { kind: 'redis-string', key, database: asset?.database || '',
        before, after, existed, recoverable: known,
        note: known ? '' : $t('旧值读取失败，未保存快照，无法自动恢复') },
    }), run, { skipPreview: !!opts.skipPreview, skipSnapshot: !!opts.skipSnapshot })
}

export const redisScan = (asset, pattern, cursor, count) => invoke('redis_scan', { asset, pattern, cursor, count })
export const redisGet = (asset, key) => invoke('redis_get', { asset, key })
export const redisSet = (asset, key, value, opts = {}) => redisGuarded(asset, key, value, () => invoke('redis_set', { asset, key, value }), opts)
export const redisDelete = (asset, key, opts = {}) => redisGuarded(asset, key, null, () => invoke('redis_delete', { asset, key }), opts)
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
export async function sshExec(asset, command, opts = {}) {
  // SAFE03：可分类的危险/写命令走统一确认+守卫审计，只读直通
  const { level } = classifyCommand(command)
  const run = () => invoke('ssh_exec', { asset: withMfaPrompt(asset), command })
  if (level === 'read' || opts.skipGuard) return run()
  return guardedWrite(riskMeta(asset, 'terminal', '终端命令',
    $t('终端命令 · {0}', [asset?.name || '']), String(command).slice(0, 300),
    'terminal_command',
    previewOf(asset, $t('{0}：{1}', [level === 'dangerous' ? $t('危险命令') : $t('写命令'),
      String(command).slice(0, 220)]),
      [{ field: $t('命令'), before: null, after: String(command).slice(0, 300) }],
      { filter: String(command) }),
    { recoverySupport: 'unsupported' }), run, { skipPreview: !!opts.skipPreview })
}
export const sshMetrics = (asset) => invoke('ssh_metrics', { asset: withMfaPrompt(asset) })
export const sshSftpList = (asset, remoteDir) => invoke('ssh_sftp_list', { asset: withMfaPrompt(asset), remoteDir })
export const sshTerminalOpen = (asset, cols, rows, clientSessionId) => invoke('ssh_terminal_open', { asset, cols, rows, clientSessionId })
export const sshTerminalWrite = (sessionId, data) => invoke('ssh_terminal_write', { sessionId, data })
export const sshTerminalResize = (sessionId, cols, rows) => invoke('ssh_terminal_resize', { sessionId, cols, rows })
export const sshTerminalClose = (sessionId) => invoke('ssh_terminal_close', { sessionId })
// ---- 本地终端真 PTY ----
export const localTerminalOpen = (asset, cols, rows, clientSessionId) => invoke('local_terminal_open', { asset, cols, rows, clientSessionId })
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
export const dockerContainerAction = (asset, id, action, opts = {}) => {
  const destructive = ['remove', 'rm', 'delete'].includes(action)
  const risky = destructive || ['stop', 'kill', 'restart'].includes(action)
  const run = () => invoke('docker_container_action', { asset, id, action })
  if (!risky && !opts.requireConfirm) {
    return guardedWrite({ asset, entrypoint: 'docker', action: $t("容器操作 {0}", [action]),
      title: $t('容器 {0} · {1}', [action, String(id).slice(0, 12)]), detail: `${action} ${id}` }, run)
  }
  return guardedWrite(riskMeta(asset, 'docker', $t("容器操作 {0}", [action]),
    $t('容器 {0} · {1}', [action, String(id).slice(0, 12)]), `${action} ${id}`,
    destructive ? 'container_delete' : 'container_stop',
    previewOf(asset, $t('{0}容器 {1}', [action, String(id).slice(0, 12)]),
      [{ field: $t('容器'), before: String(id).slice(0, 12), after: destructive ? null : action }],
      { table: String(id).slice(0, 12), estimatedRows: 1, deleteCount: destructive ? 1 : 0 }),
    { recoverySupport: 'unsupported',
      snapshot: destructive ? { kind: 'unsupported', recoverable: false,
        note: $t('容器删除不可自动恢复（镜像与卷不在删除范围内时可重建）') } : null }),
    run, { skipPreview: !!opts.skipPreview })
}
export const dockerContainerLogs = (asset, id, tail) => invoke('docker_container_logs', { asset, id, tail })
export async function telnetExec(asset, command, opts = {}) {
  const { level } = classifyCommand(command)
  const run = () => invoke('telnet_exec', { asset, command })
  if (level === 'read' || opts.skipGuard) return run()
  if (!opts.skipPreview && !(await confirmTerminalCommand(asset, command))) {
    throw new Error($t('已取消，未写入'))
  }
  return run()
}
export const ftpList = (asset, path) => invoke('ftp_list', { asset, path: path || null })
export const serialPorts = () => invoke('serial_ports')
export const serialSend = (asset, data) => invoke('serial_send', { asset, data })

// ---- R02/R03 终端打开代号与有界待处理缓冲 ----
// 每次打开分配递增代号；关闭/卸载/切换资产先使代号失效，await
// 返回后核对，迟到的 listener/session 由调用方立刻解除/关闭，
// 不触发 connected/重连/自动命令。
export function createOpenGuard() {
  let gen = 0
  return {
    begin() { return ++gen },
    invalidate() { gen++ },
    isCurrent(g) { return g === gen },
    current() { return gen },
  }
}
let clientSeq = 0
export function newClientSessionId(prefix = 'term') {
  clientSeq++
  return `${prefix}-${Date.now()}-${clientSeq}-${Math.random().toString(36).slice(2, 8)}`
}
// open 返回前到达的本会话输出缓冲：只收 clientSessionId 匹配的
// 事件，按字节与时间双上限，超限丢最旧并标记 truncated；
// 关闭/失败 clear 后恒为零，其他会话事件永不入缓冲。
export function createPendingBuffer({ maxBytes = 256 * 1024, maxAgeMs = 10_000 } = {}) {
  let items = [] // {data, bytes, at}
  let bytes = 0
  let truncated = false
  const prune = (now) => {
    while (items.length && now - items[0].at > maxAgeMs) {
      bytes -= items[0].bytes; items.shift(); truncated = true
    }
  }
  return {
    push(data, now = Date.now()) {
      prune(now)
      const size = new TextEncoder().encode(String(data ?? '')).length
      if (size > maxBytes) { truncated = true; return false }
      while (bytes + size > maxBytes && items.length) {
        bytes -= items[0].bytes; items.shift(); truncated = true
      }
      items.push({ data, bytes: size, at: now }); bytes += size
      return true
    },
    drain(now = Date.now()) {
      prune(now)
      const out = items.map(i => i.data)
      items = []; bytes = 0
      return out
    },
    clear() { items = []; bytes = 0; truncated = false },
    get size() { return items.length },
    get bytes() { return bytes },
    get truncated() { return truncated },
  }
}

export async function onTerminalData(handler) {
  if (!inTauri) return () => {}
  const { listen } = await import('@tauri-apps/api/event')
  return listen('ssh-terminal-data', (e) => handler(e.payload))
}
export const settingGet = (key) => invoke('setting_get', { key })
export const settingSet = (key, value) => invoke('setting_set', { key, value })
export const assetExport = () => invoke('asset_export')
export const assetImport = (json, password = null, opts = {}) => guardedWrite(
  riskMeta({}, 'file', '导入连接', $t('导入连接'), '',
    'file_replace',
    previewOf({}, $t('导入连接配置（同名连接可能被覆盖）'), [], { estimatedRows: null }),
    { recoverySupport: 'unsupported' }),
  () => invoke('asset_import', { json, password: password || null }), { skipPreview: !!opts.skipPreview })
export const dockerNetworks = (asset) => invoke('docker_networks', { asset })
export const dockerVolumes = (asset) => invoke('docker_volumes', { asset })
export const dockerImagePull = (asset, image) => invoke('docker_image_pull', { asset, image })
export const dockerImageRemove = (asset, image, opts = {}) => guardedWrite(
  riskMeta(asset, 'docker', '删除镜像', $t('删除镜像 · {0}', [String(image).slice(0, 40)]), String(image),
    'docker_delete',
    previewOf(asset, $t('删除镜像 {0}，无法自动恢复', [String(image).slice(0, 60)]),
      [{ field: '删除镜像', before: String(image), after: null }],
      { table: String(image).slice(0, 40), estimatedRows: 1, deleteCount: 1, filter: String(image) }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('删除镜像不可自动恢复') } }),
  () => invoke('docker_image_remove', { asset, image }), { skipPreview: !!opts.skipPreview })
// ---- 本轮接通：回收站/加密导入导出/实时信息/账号索引/Docker/Redis/传输/设置 ----
export const assetTrashList = () => invoke('asset_trash_list')
export const assetRestore = (id) => invoke('asset_restore', { id })
export const assetPurge = (id, asset = {}, opts = {}) => guardedWrite(
  riskMeta(asset, 'file', '彻底删除连接', $t('彻底删除连接 · {0}', [asset?.name || id]), String(id),
    'connection_delete',
    previewOf(asset, $t('彻底删除连接「{0}」，无法恢复', [asset?.name || id]),
      [{ field: $t('连接'), before: asset?.name || String(id), after: null }],
      { estimatedRows: 1, deleteCount: 1, filter: String(id) }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('彻底删除连接不可恢复') } }),
  () => invoke('asset_purge', { id }), { skipPreview: !!opts.skipPreview })
export const assetEmptyTrash = (count = null, opts = {}) => guardedWrite(
  riskMeta({}, 'file', '清空连接回收站', $t('清空连接回收站'), '',
    'connection_delete',
    previewOf({}, $t('清空回收站全部连接，无法恢复'), [],
      { estimatedRows: count, deleteCount: count }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('清空回收站不可恢复') } }),
  () => invoke('asset_empty_trash'), { skipPreview: !!opts.skipPreview })
export const dbRealtimeInfo = (asset) => invoke('db_realtime_info', { asset })
export const dbUsers = (asset) => invoke('db_users', { asset })
export const dbIndexes = (asset, schema, table) => invoke('db_indexes', { asset, schema: schema || null, table: table || null })
export const dockerStats = (asset, id) => invoke('docker_stats', { asset, id })
export const dockerNetworkCreate = (asset, name) => invoke('docker_network_create', { asset, name })
export const dockerNetworkRemove = (asset, id, opts = {}) => guardedWrite(
  riskMeta(asset, 'docker', '删除网络', $t('删除网络 · {0}', [String(id).slice(0, 40)]), String(id),
    'docker_delete',
    previewOf(asset, $t('删除网络 {0}，无法自动恢复', [String(id).slice(0, 60)]),
      [{ field: '删除网络', before: String(id), after: null }],
      { table: String(id).slice(0, 40), estimatedRows: 1, deleteCount: 1, filter: String(id) }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('删除网络不可自动恢复') } }),
  () => invoke('docker_network_remove', { asset, id }), { skipPreview: !!opts.skipPreview })
export const dockerVolumeCreate = (asset, name) => invoke('docker_volume_create', { asset, name })
export const dockerVolumeRemove = (asset, name, opts = {}) => guardedWrite(
  riskMeta(asset, 'docker', '删除数据卷', $t('删除数据卷 · {0}', [String(name).slice(0, 40)]), String(name),
    'docker_delete',
    previewOf(asset, $t('删除数据卷 {0}，无法自动恢复', [String(name).slice(0, 60)]),
      [{ field: '删除数据卷', before: String(name), after: null }],
      { table: String(name).slice(0, 40), estimatedRows: 1, deleteCount: 1, filter: String(name) }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('删除数据卷不可自动恢复') } }),
  () => invoke('docker_volume_remove', { asset, name }), { skipPreview: !!opts.skipPreview })
export const dockerExecOpen = (asset, id, cols, rows, shell, user, privileged) => invoke('docker_exec_open', { asset, id, cols, rows, shell: shell || null, user: user || null, privileged: !!privileged })
export const dockerExecWrite = (sessionId, data) => invoke('docker_exec_write', { sessionId, data })
export const dockerExecResize = (sessionId, cols, rows) => invoke('docker_exec_resize', { sessionId, cols, rows })
export const dockerExecClose = (sessionId) => invoke('docker_exec_close', { sessionId })
export const composeRead = (path) => invoke('compose_read', { path })
export const composeWrite = (path, content, opts = {}) => localWriteFile(path, content, opts)
export const composeAction = (path, action, opts = {}) => {
  const destructive = /down|remove|rm|stop|kill/.test(action)
  const run = () => invoke('compose_action', { path, action, options: opts.options || null, asset: opts.asset || null })
  if (!destructive) return guardedWrite({ asset: {}, entrypoint: 'docker',
    action: `Compose ${action}`, title: $t('Compose {0}', [action]), detail: path }, run)
  return guardedWrite(riskMeta({}, 'docker', `Compose ${action}`,
    $t('Compose {0}', [action]), path, 'container_stop',
    previewOf({}, $t('Compose {0}：{1}', [action, path]),
      [{ field: 'Compose', before: path, after: action }], { estimatedRows: null, filter: path + action }),
    { recoverySupport: 'unsupported' }), run, { skipPreview: !!opts.skipPreview })
}
export const composeCancel = (path) => invoke('compose_cancel', { path })
export const redisStreamRange = (asset, key, count) => invoke('redis_stream_range', { asset, key, count })
export const redisExport = (asset, pattern) => invoke('redis_export', { asset, pattern })
export async function redisImport(asset, json, opts = {}) {
  let keys = []
  try {
    const parsed = typeof json === 'string' ? JSON.parse(json) : json
    keys = Array.isArray(parsed) ? parsed.map(x => x?.key).filter(Boolean)
      : Object.keys(parsed || {})
  } catch { /* 解析失败由后端报错，预览按未知 */ }
  const before = {}
  for (const k of keys.slice(0, 50)) before[k] = (await redisBefore(asset, k)).before
  return guardedWrite(riskMeta(asset, 'redis', '导入 Redis 数据',
    $t('Redis 导入 · {0}', [asset?.name || '']), $t('{0} 个键', [keys.length]),
    'redis_overwrite',
    previewOf(asset, $t('导入并覆盖 {0} 个 Redis 键', [keys.length || $t('未知数量')]),
      keys.slice(0, 30).map(k => ({ field: k, before: before[k] ?? null, after: $t('导入值') })),
      { database: asset?.database || '', estimatedRows: keys.length || null,
        filter: keys.join(',') }),
    { recoverySupport: keys.length && keys.length <= 50 ? 'snapshot_restore' : 'unsupported',
      snapshot: { kind: 'redis-import', database: asset?.database || '', keys,
        before, after: null, recoverable: keys.length > 0 && keys.length <= 50,
        note: keys.length > 50 ? $t('键数超过 50，快照未保存全部旧值，无法自动恢复') : '' } }),
    () => invoke('redis_import', { asset, json }), { skipPreview: !!opts.skipPreview })
}
export const localListDir = (path) => invoke('local_list_dir', { path: path || null })
export const localMkdir = (path) => invoke('local_mkdir', { path })
export const localRemove = (path, recursive, opts = {}) => guardedWrite(
  riskMeta({}, 'file', '删除本地文件', $t('删除文件 · {0}', [path]), path, 'file_delete',
    previewOf({}, $t('删除本地{0} {1}，无法自动恢复', [recursive ? $t('目录（递归）') : $t('文件'), path]),
      [{ field: $t('路径'), before: path, after: null }],
      { estimatedRows: null, deleteCount: null, filter: path }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('本地文件删除不可自动恢复') } }),
  () => invoke('local_remove', { path, recursive: !!recursive }),
  { skipPreview: !!opts.skipPreview })
export const localRename = (from, to, opts = {}) => guardedWrite(
  riskMeta({}, 'file', '重命名本地文件', $t('重命名 · {0}', [from]), `${from} -> ${to}`,
    'file_rename',
    previewOf({}, $t('重命名 {0} 为 {1}（目标已存在时可能覆盖）', [from, to]),
      [{ field: $t('路径'), before: from, after: to }], { estimatedRows: 1, filter: from + '->' + to }),
    { recoverySupport: 'snapshot_restore',
      snapshot: { kind: 'rename', scope: 'local', from, to, before: from, after: to } }),
  () => invoke('local_rename', { from, to }), { skipPreview: !!opts.skipPreview })
export const ftpUpload = (asset, localPath, remotePath, transferId) => invoke('ftp_upload', { asset, localPath, remotePath, transferId: transferId || null })
export const ftpDownload = (asset, remotePath, localPath, transferId) => invoke('ftp_download', { asset, remotePath, localPath, transferId: transferId || null })
export const ftpUploadDir = (asset, localPath, remotePath, transferId) => invoke('ftp_upload_dir', { asset, localPath, remotePath, transferId: transferId || null })
export const ftpDownloadDir = (asset, remotePath, localPath, transferId) => invoke('ftp_download_dir', { asset, remotePath, localPath, transferId: transferId || null })
export const ftpMkdir = (asset, remotePath) => invoke('ftp_mkdir', { asset, remotePath })
export const ftpRename = (asset, from, to, opts = {}) => guardedWrite(
  riskMeta(asset, 'file', '重命名远程文件', $t('重命名 · {0}', [from]), `${from} -> ${to}`,
    'file_rename',
    previewOf(asset, $t('重命名 {0} 为 {1}（目标已存在时可能覆盖）', [from, to]),
      [{ field: $t('路径'), before: from, after: to }], { estimatedRows: 1, filter: from + '->' + to }),
    { recoverySupport: 'snapshot_restore',
      snapshot: { kind: 'rename', scope: 'ftp', from, to, before: from, after: to } }),
  () => invoke('ftp_rename', { asset, from, to }), { skipPreview: !!opts.skipPreview })
export const ftpRemove = (asset, remotePath, isDir, recursive, opts = {}) => guardedWrite(
  riskMeta(asset, 'file', '删除远程文件', $t('删除文件 · {0}', [remotePath]), remotePath, 'file_delete',
    previewOf(asset, $t('删除远程{0} {1}，无法自动恢复', [isDir ? $t('目录') : $t('文件'), remotePath]),
      [{ field: $t('路径'), before: remotePath, after: null }],
      { estimatedRows: null, deleteCount: null, filter: remotePath }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('远程文件删除不可自动恢复') } }),
  () => invoke('ftp_remove', { asset, remotePath, isDir, recursive }),
  { skipPreview: !!opts.skipPreview })
export const sftpUpload = (asset, localPath, remotePath, transferId) => invoke('sftp_upload', { asset, localPath, remotePath, transferId: transferId || null })
export const sftpDownload = (asset, remotePath, localPath, transferId) => invoke('sftp_download', { asset, remotePath, localPath, transferId: transferId || null })
export const sftpUploadDir = (asset, localPath, remotePath, transferId) => invoke('sftp_upload_dir', { asset, localPath, remotePath, transferId: transferId || null })
export const sftpDownloadDir = (asset, remotePath, localPath, transferId) => invoke('sftp_download_dir', { asset, remotePath, localPath, transferId: transferId || null })
export const scpUpload = (asset, localPath, remotePath, transferId) => invoke('scp_upload', { asset, localPath, remotePath, transferId: transferId || null })
export const scpDownload = (asset, remotePath, localPath, recursive, transferId) => invoke('scp_download', { asset, remotePath, localPath, recursive: !!recursive, transferId: transferId || null })
export const transferCancel = (transferId) => invoke('transfer_cancel', { transferId })
export const sftpMkdir = (asset, remotePath) => invoke('sftp_mkdir', { asset, remotePath })
export const sftpRemove = (asset, remotePath, opts = {}) => guardedWrite(
  riskMeta(asset, 'file', '删除远程文件', $t('删除文件 · {0}', [remotePath]), remotePath, 'file_delete',
    previewOf(asset, $t('删除远程文件 {0}，无法自动恢复', [remotePath]),
      [{ field: $t('路径'), before: remotePath, after: null }],
      { estimatedRows: null, deleteCount: null, filter: remotePath }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('远程文件删除不可自动恢复') } }),
  () => invoke('sftp_remove', { asset, remotePath }), { skipPreview: !!opts.skipPreview })
export const sftpRename = (asset, from, to, opts = {}) => guardedWrite(
  riskMeta(asset, 'file', '重命名远程文件', $t('重命名 · {0}', [from]), `${from} -> ${to}`,
    'file_rename',
    previewOf(asset, $t('重命名 {0} 为 {1}（目标已存在时可能覆盖）', [from, to]),
      [{ field: $t('路径'), before: from, after: to }], { estimatedRows: 1, filter: from + '->' + to }),
    { recoverySupport: 'snapshot_restore',
      snapshot: { kind: 'rename', scope: 'sftp', from, to, before: from, after: to } }),
  () => invoke('sftp_rename', { asset, from, to }), { skipPreview: !!opts.skipPreview })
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
export const dbImportCsv = (asset, schema, table, path, hasHeader, encoding, opts = {}) => guardedWrite(
  riskMeta(asset, 'table', '导入 CSV', $t('导入 · {0}', [table]), path, 'table_edit',
    previewOf(asset, $t('从 {0} 导入 CSV 到表 {1}', [path, table]),
      [{ field: table, before: null, after: path }],
      { database: asset?.database || '', schema: schema || '', table, estimatedRows: null, filter: path + table }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('批量导入不可自动恢复，请先备份目标表') } }),
  () => invoke('db_import_csv', { asset, schema: schema || null, table, path, hasHeader, encoding: encoding || null }),
  { skipPreview: !!opts.skipPreview })
export const dbImportSql = (asset, path, encoding, opts = {}) => guardedWrite(
  riskMeta(asset, 'sql', '导入 SQL 文件', $t('导入 SQL · {0}', [asset?.name || '']), path, 'sql_write',
    previewOf(asset, $t('执行 SQL 文件 {0}（含删除/覆盖语句时不可恢复）', [path]),
      [{ field: $t('文件'), before: null, after: path }],
      { database: asset?.database || '', estimatedRows: null, deleteCount: null, filter: path }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('SQL 文件导入不可自动恢复，请先备份') } }),
  () => invoke('db_import_sql', { asset, path, encoding: encoding || null }),
  { skipPreview: !!opts.skipPreview })
export const dbImportDocuments = (asset, schema, table, path, format, hasHeader, encoding, opts = {}) => guardedWrite(
  riskMeta(asset, 'table', '导入文档数据', $t('导入 · {0}', [table]), path, 'table_edit',
    previewOf(asset, $t('从 {0} 导入文档到 {1}', [path, table]),
      [{ field: table, before: null, after: path }],
      { database: asset?.database || '', schema: schema || '', table, estimatedRows: null, filter: path + table }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('批量导入不可自动恢复，请先备份目标集合') } }),
  () => invoke('db_import_documents', { asset, schema: schema || null, table, path, format, hasHeader: !!hasHeader, encoding: encoding || null }),
  { skipPreview: !!opts.skipPreview })
// ---- ER 图 / 数据同步 / SSH 隧道 / 查询历史 ----
// database（R07 目标锁定）：与 schema 一起显式传，扫描不再靠连接默认库猜
export const dbSchema = (asset, schema, database) =>
  invoke('db_schema', { asset, schema: schema || null, database: database || null })
export const dbSyncCompareSchema = (source, target, schema) => invoke('db_sync_compare_schema', { source, target, schema: schema || null })
export const dbSyncCompareData = (source, target, schema, tables, allowFullReplace) =>
  invoke('db_sync_compare_data', { source, target, schema: schema || null, tables, allowFullReplace: !!allowFullReplace })
export const dbSyncExecute = (target, items, opts = {}) => {
  const build = () => syncPreview(target, items, opts.schema || '')
  const destructive = (items || []).some(i =>
    /drop|delete|full_replace/.test(String(i.category || i.action || '')))
  return guardedWrite(riskMeta(target, 'sync', '执行同步',
    $t('数据同步 · {0}', [target?.name || '']), $t('{0} 项', [items?.length || 0]),
    'sync', build(), {
      getCurrentPreview: opts.getCurrentPreview || build,
      recoverySupport: 'unsupported',
      snapshot: { kind: 'sync', database: opts.schema || target?.database || '',
        items: (items || []).map(i => ({ id: i.id, category: i.category || i.action || '',
          table: i.table || '', description: i.description || '', sql: i.sql || '' })),
        before: null, after: $t('{0} 项已同步', [items?.length || 0]),
        recoverable: false,
        note: destructive
          ? $t('同步含删除/整表覆盖，旧数据未逐行快照，不可自动恢复；执行前请备份目标库')
          : $t('同步变更未逐行保存旧值，不可自动恢复；可重新对比后反向同步') },
    }), () => invoke('db_sync_execute', { target, items }),
    { skipPreview: !!opts.skipPreview })
}
export const tunnelList = () => invoke('tunnel_list')
export const tunnelCreate = (config) => invoke('tunnel_create', { config })
export const tunnelUpdate = (config) => invoke('tunnel_update', { config })
export const tunnelDelete = (id, opts = {}) => guardedWrite(
  riskMeta({}, 'terminal', '删除隧道', $t('删除隧道 · {0}', [id]), String(id), 'connection_delete',
    previewOf({}, $t('删除隧道 {0}', [id]),
      [{ field: $t('隧道'), before: String(id), after: null }],
      { estimatedRows: 1, deleteCount: 1, filter: String(id) }),
    { recoverySupport: 'unsupported' }),
  () => invoke('tunnel_delete', { id }), { skipPreview: !!opts.skipPreview })
export const tunnelStart = (id) => invoke('tunnel_start', { id })
export const tunnelStop = (id) => invoke('tunnel_stop', { id })
export const tunnelStatus = () => invoke('tunnel_status')
export const historyList = (search, assetId, onlyFavorite, limit) =>
  invoke('history_list', { search: search || null, assetId: assetId || null, onlyFavorite: !!onlyFavorite, limit: limit || 200 })
export const historyGet = (id) => invoke('history_get', { id })
export const historyDelete = (id) => invoke('history_delete', { id })
export const historyClear = (keepFavorites, opts = {}) => guardedWrite(
  riskMeta({}, 'sql', '清空查询历史', $t('清空查询历史'), '', 'file_delete',
    previewOf({}, keepFavorites ? $t('清空查询历史（保留收藏）') : $t('清空全部查询历史'),
      [], { estimatedRows: null, deleteCount: null }),
    { recoverySupport: 'unsupported' }),
  () => invoke('history_clear', { keepFavorites: !!keepFavorites }),
  { skipPreview: !!opts.skipPreview })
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
export const dockerPruneImages = (asset, allUnused, opts = {}) => guardedWrite(
  riskMeta(asset, 'docker', '清理镜像', $t('清理镜像 · {0}', [asset?.name || '']), '',
    'docker_delete',
    previewOf(asset, $t('清理镜像（未使用对象将被删除，无法自动恢复）'), [],
      { estimatedRows: null, deleteCount: null, filter: 'dockerPruneImages' + !!allUnused }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('清理镜像不可自动恢复') } }),
  () => invoke('docker_prune_images', { asset, allUnused: !!allUnused }), { skipPreview: !!opts.skipPreview })
export const dockerPruneVolumes = (asset, all, opts = {}) => guardedWrite(
  riskMeta(asset, 'docker', '清理数据卷', $t('清理数据卷 · {0}', [asset?.name || '']), '',
    'docker_delete',
    previewOf(asset, $t('清理数据卷（未使用对象将被删除，无法自动恢复）'), [],
      { estimatedRows: null, deleteCount: null, filter: 'dockerPruneVolumes' + !!all }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('清理数据卷不可自动恢复') } }),
  () => invoke('docker_prune_volumes', { asset, all: !!all }), { skipPreview: !!opts.skipPreview })
export const dockerContainerCreateStart = (asset, params) => invoke('docker_container_create_start', { asset, params })
export const dockerVolumeBrowse = (asset, name, path) => invoke('docker_volume_browse', { asset, name, path: path || '' })
export const redisInspectUnknown = (asset, key) => invoke('redis_inspect_unknown', { asset, key })
export const redisSetJson = (asset, key, value, opts = {}) => redisGuarded(asset, key, typeof value === 'string' ? value : JSON.stringify(value), () => invoke('redis_set_json', { asset, key, value }), opts)
// Redis Blob 格式查看/编辑（text/json/xml/php/msgpack/java/binary，format 空=自动识别）
export const redisGetFormatted = (asset, key, field, format) =>
  invoke('redis_get_formatted', { asset, key, field: field || null, format: format || null })
export const redisSetFormatted = (asset, key, field, format, value, opts = {}) =>
  redisGuarded(asset, key, typeof value === 'string' ? value : JSON.stringify(value),
    () => invoke('redis_set_formatted', { asset, key, field: field || null, format, value }), opts)
export const mongoCollectionStats = (asset, database) => invoke('mongo_collection_stats', { asset, database })
export const mongoGetValidator = (asset, database, collection) => invoke('mongo_get_validator', { asset, database, collection })
export const mongoSetValidator = (asset, database, collection, validator, level, action, opts = {}) =>
  guardedWrite(riskMeta(asset, 'sql', '修改集合校验器',
    $t('校验器 · {0}', [collection]), `${database}.${collection}`, 'table_edit',
    previewOf(asset, $t('修改集合 {0}.{1} 的校验器', [database, collection]),
      [{ field: collection, before: null, after: String(validator).slice(0, 240) }],
      { database, table: collection, estimatedRows: null, filter: database + collection }),
    { recoverySupport: 'unsupported' }),
    () => invoke('mongo_set_validator', { asset, database, collection, validator, level, action }),
    { skipPreview: !!opts.skipPreview })
export const recentRecord = (assetId) => invoke('recent_record', { assetId })
export const recentList = (limit) => invoke('recent_list', { limit: limit || 50 })
export const recentRemove = (assetId) => invoke('recent_remove', { assetId })
export const recentClear = () => invoke('recent_clear')
export const localCopy = (from, to, opts = {}) => guardedWrite(
  riskMeta({}, 'file', '复制本地文件', $t('复制 · {0}', [from]), `${from} -> ${to}`, 'file_replace',
    previewOf({}, $t('复制 {0} 到 {1}（目标已存在时将覆盖）', [from, to]),
      [{ field: $t('路径'), before: to, after: from }], { estimatedRows: null, filter: from + '->' + to }),
    { recoverySupport: 'unsupported' }),
  () => invoke('local_copy', { from, to }), { skipPreview: !!opts.skipPreview })
export const localCreateFile = (path) => invoke('local_create_file', { path })
export const localChmod = (path, mode, recursive, opts = {}) => guardedWrite(
  riskMeta({}, 'file', '修改本地权限', $t('修改权限 · {0}', [path]), `${path} ${mode}`, 'file_replace',
    previewOf({}, $t('修改 {0} 权限为 {1}{2}', [path, mode, recursive ? $t('（递归）') : '']),
      [{ field: $t('权限'), before: null, after: String(mode) }], { estimatedRows: null, filter: path + mode }),
    { recoverySupport: 'unsupported' }),
  () => invoke('local_chmod', { path, mode, recursive: !!recursive }),
  { skipPreview: !!opts.skipPreview })
export const localCompress = (path, format, level) => invoke('local_compress', { path, format: format || null, level: level ?? null })
export const localDecompress = (path, destDir) => invoke('local_decompress', { path, destDir: destDir || null })
export const remoteFileOp = (asset, op, from, to, mode, recursive, isDir, format, level, opts = {}) => {
  const run = () => invoke('remote_file_op', { asset, op, from, to: to || null,
    mode: mode ?? null, recursive: !!recursive, isDir: !!isDir,
    format: format || null, level: level ?? null })
  if (['size', 'stat', 'list', 'read'].includes(op)) return run()
  const destructive = ['delete', 'remove', 'rm'].includes(op)
  return guardedWrite(riskMeta(asset, 'file', $t("远程文件操作 {0}", [op]),
    $t('远程文件 {0} · {1}', [op, from]), `${op} ${from}${to ? ' -> ' + to : ''}`,
    destructive ? 'file_delete' : op === 'move' ? 'file_rename' : 'file_replace',
    previewOf(asset, $t('远程{0} {1}{2}', [op, from, to ? ' -> ' + to : '']),
      [{ field: $t('路径'), before: from, after: to || null }],
      { estimatedRows: null, deleteCount: destructive ? null : 0, filter: op + from + (to || '') }),
    { recoverySupport: op === 'move' ? 'snapshot_restore' : 'unsupported',
      snapshot: op === 'move'
        ? { kind: 'rename', scope: 'remote', from, to, before: from, after: to }
        : { kind: 'unsupported', recoverable: false,
            note: $t('该远程文件操作不可自动恢复') } }),
    run, { skipPreview: !!opts.skipPreview })
}
export const localReadFile = (path) => invoke('local_read_file', { path })
export async function localWriteFile(path, content, opts = {}) {
  let before = null, existed = false, known = true
  try { before = await invoke('local_read_file', { path }); existed = before !== null && before !== undefined }
  catch { known = false }
  const build = () => previewOf({},
    existed ? $t('替换本地文件 {0}', [path]) : $t('写入本地文件 {0}', [path]),
    [{ field: path, before: known ? String(before ?? '').slice(0, 300) : $t('（旧内容读取失败，未知）'),
       after: String(content ?? '').slice(0, 300) }],
    { estimatedRows: 1, filter: path })
  return guardedWrite(riskMeta({}, 'file', '替换本地文件',
    $t('写入文件 · {0}', [path]), path, 'file_replace', build(), {
      getCurrentPreview: build,
      recoverySupport: known ? 'snapshot_restore' : 'unsupported',
      snapshot: { kind: 'local-file', path, before, after: content, existed,
        recoverable: known,
        note: known ? '' : $t('旧内容读取失败，未保存快照，无法自动恢复') },
    }), () => invoke('local_write_file', { path, content }),
    { skipPreview: !!opts.skipPreview, skipSnapshot: !!opts.skipSnapshot })
}
export const localPathInfo = (path) => invoke('local_path_info', { path })
export const localReveal = (path) => invoke('local_reveal', { path })
export const mongoQuery = (asset, database, collection, filter, sort, limit) => invoke('mongo_query', { asset, database, collection, filter, sort: sort || null, limit: limit || 50 })
export const mongoAggregate = (asset, database, collection, pipeline) => invoke('mongo_aggregate', { asset, database, collection, pipeline })
export const mongoCreateCollection = (asset, database, collection) => invoke('mongo_create_collection', { asset, database, collection })
export const mongoDropCollection = (asset, database, collection, opts = {}) => guardedWrite(
  riskMeta(asset, 'sql', '删除集合', $t('删除集合 · {0}', [collection]),
    `${database}.${collection}`, 'drop_object',
    previewOf(asset, $t('删除集合 {0}.{1}，无法自动恢复', [database, collection]),
      [{ field: collection, before: `${database}.${collection}`, after: null }],
      { database, table: collection, estimatedRows: null, deleteCount: null,
        filter: `${database}.${collection}` }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('删除集合不可自动恢复') } }),
  () => invoke('mongo_drop_collection', { asset, database, collection }),
  { skipPreview: !!opts.skipPreview })
export const mongoRenameCollection = (asset, database, collection, target) => invoke('mongo_rename_collection', { asset, database, collection, target })
export const esCreateIndex = (asset, index) => invoke('es_create_index', { asset, index })
export const esDeleteIndex = (asset, index, opts = {}) => guardedWrite(
  riskMeta(asset, 'sql', '删除索引', $t('删除索引 · {0}', [index]), index, 'drop_object',
    previewOf(asset, $t('删除索引 {0}，无法自动恢复', [index]),
      [{ field: index, before: index, after: null }],
      { table: index, estimatedRows: null, deleteCount: null, filter: index }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false, note: $t('删除索引不可自动恢复') } }),
  () => invoke('es_delete_index', { asset, index }), { skipPreview: !!opts.skipPreview })
export const esRenameIndex = (asset, index, target) => invoke('es_rename_index', { asset, index, target })
// ---- 本机服务扫描 ----
export const localServiceScan = () => invoke('local_service_scan')
// ---- 表设计器 ----
export const dbTableDesign = (asset, schema, table) => invoke('db_table_design', { asset, schema: schema || null, table })
export const dbDesignPreview = (kind, original, design) => invoke('db_design_preview', { kind, original: original || null, design })
export const dbDesignApply = (asset, statements, opts = {}) => guardedWrite(
  riskMeta(asset, 'table', '应用表结构变更', $t('表设计器 · {0}', [asset?.name || '']),
    (statements || []).join('; ').slice(0, 300), 'table_edit',
    previewOf(asset, $t('应用 {0} 条表结构变更', [(statements || []).length]),
      (statements || []).slice(0, 30).map((st, i) =>
        ({ field: $t('语句 {0}', [i + 1]), before: null, after: String(st).slice(0, 200) })),
      { database: asset?.database || '', estimatedRows: null,
        deleteCount: (statements || []).some(st => /drop/i.test(st)) ? null : 0,
        filter: (statements || []).join(';') }),
    { recoverySupport: 'unsupported',
      snapshot: { kind: 'unsupported', recoverable: false,
        note: $t('表结构变更不可自动恢复，请先备份结构') } }),
  () => invoke('db_design_apply', { asset, statements, rollbackStatements: opts.rollbackStatements || null }),
  { skipPreview: !!opts.skipPreview })
export const dbDesignTypes = (kind) => invoke('db_design_types', { kind })

export const dockerRenameContainer = (asset, id, newName, opts = {}) => guardedWrite(
  riskMeta(asset, 'docker', '重命名容器', $t('重命名容器 · {0}', [String(id).slice(0, 12)]),
    `${id} -> ${newName}`, 'file_rename',
    previewOf(asset, $t('把容器 {0} 重命名为 {1}', [String(id).slice(0, 12), newName]),
      [{ field: $t('容器名'), before: String(id).slice(0, 12), after: newName }],
      { estimatedRows: 1, filter: String(id) + newName }),
    { recoverySupport: 'unsupported' }),
  () => invoke('docker_rename_container', { asset, id, newName }),
  { skipPreview: !!opts.skipPreview })
