import { invoke } from './invoke.js'
import { onEvent } from './tauri.js'

// 远程与容器扩展 API：主机密钥/Agent/SFTP/传输控制/Telnet·串口会话/Docker 长任务
export const hostKeyList = () => invoke('host_key_list')
export const hostKeyTrust = (info, note = '') => invoke('host_key_trust', { info, note })
export const hostKeyRevoke = (host, port) => invoke('host_key_revoke', { host, port })
export const hostKeyImport = (text) => invoke('host_key_import', { text })
export const hostKeyExport = () => invoke('host_key_export')
export const hostKeyProbe = (asset) => invoke('host_key_probe', { asset })

export const sshAgentIdentitiesDetailed = (socket) =>
  invoke('ssh_agent_identities_detailed', { socket: socket || null })
export const sshAgentTestSign = (socket, fingerprint) =>
  invoke('ssh_agent_test_sign', { socket: socket || null, fingerprint: fingerprint || null })

export const sftpStat = (asset, remotePath) => invoke('sftp_stat', { asset, remotePath })
export const sftpChmod = (asset, remotePath, mode) => invoke('sftp_chmod', { asset, remotePath, mode })
export const sftpChown = (asset, remotePath, uid, gid) =>
  invoke('sftp_chown', { asset, remotePath, uid: uid ?? null, gid: gid ?? null })
export const sftpCopy = (asset, from, to) => invoke('sftp_copy', { asset, from, to })
export const compressMulti = (asset, paths, dest, format, level, dirs) =>
  invoke('compress_multi', { asset: asset || null, paths, dest, format: format || null, level: level ?? null, dirs: dirs || null })

export const transferPause = (transferId) => invoke('transfer_pause', { transferId })
export const transferResume = (transferId) => invoke('transfer_resume', { transferId })
export const transferSetRate = (transferId, rateBps) => invoke('transfer_set_rate', { transferId, rateBps })
export const transferSetGlobalRate = (rateBps) => invoke('transfer_set_global_rate', { rateBps })
export const transferCancel2 = (transferId, deletePart) =>
  invoke('transfer_cancel2', { transferId, deletePart: !!deletePart })
export const transferTasksPersisted = () => invoke('transfer_tasks')
export const transferTaskUpsert = (task) => invoke('transfer_task_upsert', { task })
export const transferTaskRemove = (transferId) => invoke('transfer_task_remove', { transferId })
export const transferTasksClearFinished = () => invoke('transfer_tasks_clear_finished')

export const telnetOpen = (asset, charset) => invoke('telnet_open', { asset, charset: charset || null })
export const telnetWrite = (sessionId, data, hex, charset) =>
  invoke('telnet_write', { sessionId, data, hex: !!hex, charset: charset || null })
export const telnetResize = (sessionId, cols, rows) => invoke('telnet_resize', { sessionId, cols, rows })
export const telnetClose = (sessionId) => invoke('telnet_close', { sessionId })
export const onTelnetData = (handler) => onEvent('telnet-data', handler)
export const onTelnetClosed = (handler) => onEvent('telnet-closed', handler)

export const serialOpen = (asset, charset) => invoke('serial_open', { asset, charset: charset || null })
export const serialWrite = (sessionId, data, hex, charset) =>
  invoke('serial_write', { sessionId, data, hex: !!hex, charset: charset || null })
export const serialSetSignals = (sessionId, dtr, rts) =>
  invoke('serial_set_signals', { sessionId, dtr: dtr ?? null, rts: rts ?? null })
export const serialSignals = (sessionId) => invoke('serial_signals', { sessionId })
export const serialClose = (sessionId) => invoke('serial_close', { sessionId })
export const onSerialData = (handler) => onEvent('serial-data', handler)
export const onSerialClosed = (handler) => onEvent('serial-closed', handler)

export const dockerTaskCancel = (taskId) => invoke('docker_task_cancel', { taskId })
export const dockerLongTask = (asset, taskId, kind, payload) =>
  invoke('docker_long_task', { asset, taskId, kind, payload })
export const dockerLogsStream = (asset, taskId, containerId, options) =>
  invoke('docker_logs_stream', { asset, taskId, containerId, options })
export const dockerCleanupHelpers = (asset) => invoke('docker_cleanup_helpers', { asset })
export const onDockerTaskProgress = (handler) => onEvent('docker-task-progress', handler)
export const onDockerLogLine = (handler) => onEvent('docker-log-line', handler)
export const onComposeOutput = (handler) => onEvent('compose-output', handler)
export const onTunnelStatus = (handler) => onEvent('tunnel-status', handler)

export const redisScanMode = (asset, pattern, cursor, mode) =>
  invoke('redis_scan_mode', { asset, pattern, cursor, mode })
export const redisPing = (asset) => invoke('redis_ping', { asset })
export const redisKeyMeta = (asset, key) => invoke('redis_key_meta', { asset, key })
export const redisCollectionPage = (asset, key, cursor, count, pattern) =>
  invoke('redis_collection_page', { asset, key, cursor, count, pattern: pattern || null })
export const redisGetBytes = (asset, key) => invoke('redis_get_bytes', { asset, key })
export const redisSetBytes = (asset, key, base64) => invoke('redis_set_bytes', { asset, key, base64 })
export const redisExportProgress = (asset, pattern, taskId) =>
  invoke('redis_export_progress', { asset, pattern, taskId })
export const redisBigKeysChunk = (asset, pattern, cursor, count) =>
  invoke('redis_big_keys_chunk', { asset, pattern, cursor, count })
export const onRedisExportProgress = (handler) => onEvent('redis-export-progress', handler)

export const ftpListEntries = (asset, path) => invoke('ftp_list_entries', { asset, path: path || null })
