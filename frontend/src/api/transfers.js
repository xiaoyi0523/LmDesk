import { reactive } from 'vue'
import { onEvent, transferCancel, assetList,
  sftpUpload, sftpDownload, sftpUploadDir, sftpDownloadDir,
  ftpUpload, ftpDownload, ftpUploadDir, ftpDownloadDir,
  scpUpload, scpDownload } from './tauri.js'
import {
  transferPause as backendPause, transferResume as backendResume,
  transferSetRate as backendSetRate, transferSetGlobalRate,
  transferCancel2, transferTasksPersisted, transferTaskUpsert,
  transferTasksClearFinished,
} from './remote-ext.js'
import { t as $t } from '../locales/index.js'
import { guardedWrite } from './write-guard.js'
import { basePreview } from '../components/safety/safety.js'

// 全局文件传输任务（顶栏下载图标的传输面板数据源）
// 状态对齐参考实现五页签：running 进行中 / queued 队列中 / paused 已暂停 / failed 失败 / done 已完成
// 每任务生成 transferId 传给后端命令，进度事件按 transfer_id 归属，取消走 transfer_cancel 真中止。
export const transferTasks = reactive([])
export const transferPanelOpen = reactive({ open: false })
let seq = 0
let listening = false
let current = null // 无 transfer_id 的旧事件兜底归属（最近启动的任务）
const runningSet = new Set() // FILE02 并发控制：同时运行任务集合

async function ensureListener() {
  if (listening) return
  listening = true
  await onEvent('transfer-progress', (p) => {
    const tid = p?.transfer_id ?? p?.transferId ?? null
    const task = tid
      ? transferTasks.find(t => t.transferId === tid)
      : current
    if (!task || task.status !== 'running') return
    const now = Date.now()
    const dt = (now - task._lastAt) / 1000
    if (dt > 0.2) {
      task.speed = Math.max(0, (p.transferred - task._lastBytes) / dt)
      task._lastAt = now
      task._lastBytes = p.transferred
    }
    task.transferred = p.transferred
    if (p.total) task.total = p.total
    // FILE-01：运行中偏移节流落盘，应用被杀后重启能看到已确认进度
    if (now - (task._lastPersistAt || 0) > 2000) {
      task._lastPersistAt = now
      persistTask(task, 'running')
    }
  })
}

function bytesOf(result) {
  if (typeof result === 'number') return result
  if (result && typeof result === 'object') return result.bytes ?? result.total ?? 0
  return 0
}

// run: (transferId, task) => Promise<bytes|{bytes,files?,dirs?}>，真上传/下载命令
// FILE02 选项：concurrency 并发上限（默认 1 保持原串行语义）、
// maxAutoRetries 自动重试上限（默认 0）、retryDelayMs 退避基数。
export async function startTransfer({ name, assetName, direction, run, onTask, concurrency = 1, maxAutoRetries = 0, retryDelayMs = 1000, asset = null, targetPath = '', skipGuard = false, protocol = '', localPath = '', remotePath = '', rateBps = 0, assetId = '', partPath = '', total = 0, transferred = 0 }) {
  await ensureListener()
  const transferId = `lm-${Date.now().toString(36)}-${++seq}-${Math.random().toString(36).slice(2, 8)}`
  const task = reactive({
    id: seq, transferId, name, assetName: assetName || '', direction, // 'upload' | 'download'
    status: 'queued', transferred: transferred || 0, total: total || 0, speed: 0, error: '',
    startedAt: 0, finishedAt: 0, _lastAt: 0, _lastBytes: transferred || 0, _cancelRequested: false,
    control: 'running', attempts: 0, _run: run, _concurrency: concurrency,
    _maxAutoRetries: maxAutoRetries, _retryDelayMs: retryDelayMs, _lastPersistAt: 0,
    // FILE-01/02：连接 id（raw 优先）+ 协议/双路径/半成品/限速全量保留，
    // 重启恢复与重试都靠这份元数据重建执行器，不能只存名称。
    protocol, assetId: assetId || asset?.raw?.id || asset?.id || '',
    localPath, remotePath: remotePath || targetPath,
    rateBps, partPath: partPath || '',
  })
  persistTask(task, 'pending')
  transferTasks.unshift(task)
  onTask?.(task)
  // SAFE03 传输覆盖：执行前统一预览（同名目标将被覆盖，未知不显零）；
  // 取消则任务落 paused 且不传输。resume/retry 传 skipGuard 不重复弹。
  if (!skipGuard) {
    try {
      await guardedWrite({
        asset: asset || {}, entrypoint: 'file',
        action: direction === 'upload' ? '上传文件' : '下载文件',
        title: $t('{0} · {1}', [direction === 'upload' ? $t('上传') : $t('下载'), name]),
        detail: targetPath || name, riskAction: 'transfer_overwrite',
        preview: basePreview(asset || {}, {
          assetName: assetName || asset?.name || '',
          summary: $t('{0} {1}{2}，目标已存在同名文件时将覆盖',
            [direction === 'upload' ? $t('上传') : $t('下载'), name,
             targetPath ? ' -> ' + targetPath : '']),
          changes: [{ field: name, before: targetPath || null, after: name }],
          estimatedRows: null, filter: direction + name + targetPath,
        }),
        recoverySupport: 'unsupported',
        snapshot: { kind: 'unsupported', recoverable: false,
          note: $t('传输覆盖未保存目标旧文件快照，不可自动恢复') },
      }, async () => {})
    } catch (e) {
      task.status = 'paused'; task.control = 'cancelled'
      task.error = String(e?.message || e); task.finishedAt = Date.now()
      persistTask(task, 'cancelled')
      return task
    }
  }
  // 并发上限：等运行中任务数降到上限以下（默认 1 即原串行语义）
  const limit = Math.max(1, Math.min(16, concurrency || 1))
  while (runningSet.size >= limit) await new Promise(r => setTimeout(r, 100))
  if (task._cancelRequested || task.status === 'paused') {
    task.status = 'paused'
    persistTask(task, task.control === 'cancelled' ? 'cancelled' : 'paused')
    return task
  }
  task.status = 'running'
  task._lastPersistAt = Date.now()
  persistTask(task, 'running')
  task.startedAt = Date.now()
  task._lastAt = Date.now()
  current = task
  runningSet.add(task)
  try {
    for (;;) {
      task.attempts++
      try {
        const result = await run(transferId, task)
        if (task._cancelRequested) {
          task.status = 'paused'
          task.error = task.control === 'paused' ? $t('已暂停（可继续）') : $t('已取消')
        } else {
          const bytes = bytesOf(result)
          if (bytes) { task.total = Math.max(task.total, bytes); task.transferred = bytes }
          task.result = result
          task.status = 'done'
          task.control = 'done'
        }
        break
      } catch (e) {
        const msg = String(e?.message || e)
        if (task._cancelRequested || /已取消|cancel/i.test(msg)) {
          task.status = 'paused'
          task.error = task.control === 'paused' ? $t('已暂停（可继续）') : $t('已取消')
          break
        }
        // 自动重试（限制次数 + 指数退避），取消/暂停不重试
        if (task.attempts <= maxAutoRetries) {
          task.error = $t('失败，{0} 秒后自动重试（第 {1} 次）',
            [Math.round(retryDelayMs * 2 ** (task.attempts - 1) / 100) / 10, task.attempts])
          await new Promise(r => setTimeout(r, retryDelayMs * 2 ** (task.attempts - 1)))
          if (task._cancelRequested) { task.status = 'paused'; break }
          continue
        }
        task.status = 'failed'; task.error = msg
        break
      }
    }
  } finally {
    persistTask(task, task.status === 'done' ? 'done'
      : task.status === 'failed' ? 'failed'
      : task.control === 'cancelled' ? 'cancelled' : 'paused')
    task.finishedAt = Date.now()
    task.speed = 0
    runningSet.delete(task)
    if (current === task) current = null
  }
  return task
}

// 持久化到后端唯一任务存储（重启恢复 interrupted；FTP 页与全局面板同一份）
function persistTask(task, status) {
  transferTaskUpsert({
    id: task.transferId,
    direction: task.direction === 'download' ? 'download' : 'upload',
    local_path: task.localPath || task.name || '',
    remote_path: task.remotePath || '',
    status,
    total_bytes: task.total || null,
    transferred_bytes: task.transferred || 0,
    error: task.error || null,
    protocol: task.protocol || '',
    asset_id: task.assetId || '',
    asset_name: task.assetName || '',
    part_path: task.partPath || '',
    rate_bps: task.rateBps || 0,
    created_unix: Math.floor((task.startedAt || Date.now()) / 1000),
    updated_unix: Math.floor(Date.now() / 1000),
  }).catch(() => {})
}

// 真暂停：后端传输在块边界阻塞等待（连接与 .part 保留），不取消不删半成品。
export async function pauseTransfer(task) {
  if (!task || task.status !== 'running') return false
  try {
    const hit = await backendPause(task.transferId)
    if (hit) {
      task.control = 'paused'
      task.status = 'paused'
      task.error = $t('已暂停（连接与半成品保留，可继续）')
      task.speed = 0
      persistTask(task, 'paused')
      return true
    }
  } catch { /* 后端不可用时走旧取消路径 */ }
  task.control = 'paused'
  return cancelTransfer(task, { keepControl: true, askPart: false })
}
// FILE-01 重启恢复执行器：按持久化元数据（asset_id + protocol + 双路径）
// 重建 run。protocol 形如 sftp/ftp/scp，目录传输带 -dir 后缀；
// 旧记录 protocol 为空时按连接 kind 推断（ftp 连接走 FTP，其余 SFTP）。
// 元数据不全（无连接 id 或缺任一路径）返回 null，调用方须如实标注不可续传，
// 不能给一个点了没反应的按钮。deps 可注入以便测试。
const RESTORE_DEPS = { assetList, sftpUpload, sftpDownload, sftpUploadDir, sftpDownloadDir,
  ftpUpload, ftpDownload, ftpUploadDir, ftpDownloadDir, scpUpload, scpDownload }
export function restoredRunFactory(t, deps = RESTORE_DEPS) {
  const assetId = t?.asset_id || t?.assetId || ''
  const localPath = t?.local_path || t?.localPath || ''
  const remotePath = t?.remote_path || t?.remotePath || ''
  if (!assetId || !localPath || !remotePath) return null
  const proto = String(t?.protocol || '').toLowerCase()
  const isDir = proto.endsWith('-dir')
  const base = proto.replace(/-dir$/, '')
  const direction = t?.direction === 'download' ? 'download' : 'upload'
  return async (transferId) => {
    const assets = (await deps.assetList(null)) || []
    const found = assets.find(a => String(a.id) === String(assetId))
    if (!found) throw new Error($t('原连接已不存在，无法续传，请重新发起传输'))
    const raw = found.raw || found
    const kind = base || (raw.kind === 'ftp' ? 'ftp' : 'sftp')
    const fnName = kind + (direction === 'upload' ? 'Upload' : 'Download') + (isDir ? 'Dir' : '')
    const fn = deps[fnName]
    if (!fn) throw new Error($t('不支持的传输协议：{0}', [proto || kind]))
    if (kind === 'scp' && direction === 'download') return fn(raw, remotePath, localPath, isDir, transferId)
    return direction === 'upload'
      ? fn(raw, localPath, remotePath, transferId)
      : fn(raw, remotePath, localPath, transferId)
  }
}
// 任务自带 run 优先；重启恢复的任务没有 run 时按元数据现建。
function runForTask(task) {
  return task?._run || restoredRunFactory(task)
}
// FILE-02：重试/继续时整份元数据带过去（协议、连接、双路径、半成品、
// 限速、总量与已传偏移），新任务落盘后仍可再次恢复，不越重试越丢。
function restartTask(task, run, markQueued = false) {
  // 继续：原暂停记录置 queued 防重复点继续（新任务才是活任务）；
  // 重试：原失败记录原样保留可查，不动它。
  if (markQueued) {
    task._cancelRequested = false
    task.control = 'running'
    task.status = 'queued'
    task.error = ''
  }
  return startTransfer({
    name: task.name, assetName: task.assetName, direction: task.direction,
    run, concurrency: task._concurrency,
    maxAutoRetries: task._maxAutoRetries, retryDelayMs: task._retryDelayMs,
    skipGuard: true, protocol: task.protocol, assetId: task.assetId,
    localPath: task.localPath, remotePath: task.remotePath,
    rateBps: task.rateBps, partPath: task.partPath,
    total: task.total, transferred: task.transferred,
  })
}
const NO_META_ERROR = () => $t('缺少连接/路径信息，无法自动续传，请重新发起传输')
// 真恢复：解除后端暂停继续同一传输；任务已结束/重启恢复的则重新执行 run（.part 续传）。
export async function resumeTransfer(task) {
  if (!task || task.status !== 'paused') return null
  try {
    const hit = await backendResume(task.transferId)
    if (hit) {
      // 后端已解除暂停：即使本任务没有 run（重启恢复后后端仍有控制柄的
      // 边界情况）也不能再重跑一遍同一目标。
      await ensureListener()
      task._cancelRequested = false
      task.control = 'running'
      task.status = 'running'
      task.error = ''
      task._lastAt = Date.now()
      task._lastBytes = task.transferred || 0
      persistTask(task, 'running')
      return task
    }
  } catch { /* 落到重新执行 */ }
  const run = runForTask(task)
  if (!run) { task.error = NO_META_ERROR(); return null }
  return restartTask(task, run, true)
}
// 单任务限速（字节/秒，0=不限），运行中立即生效并持久化。
export async function setTransferRate(task, rateBps) {
  if (!task) return false
  task.rateBps = Math.max(0, rateBps || 0)
  const persisted = task.status === 'running' ? 'running'
    : task.status === 'done' ? 'done'
    : task.status === 'failed' ? 'failed' : 'paused'
  persistTask(task, persisted)
  try { return !!(await backendSetRate(task.transferId, task.rateBps)) } catch { return false }
}
export async function setGlobalTransferRate(rateBps) {
  try { return await transferSetGlobalRate(Math.max(0, rateBps || 0)) } catch { return 0 }
}
// 启动恢复：把后端持久化任务并入面板（interrupted 显示为可续传暂停），
// 并为每条任务重建执行器（FILE-01）；runFactory/deps 可注入以便测试，
// deps.saved 直接给持久化记录时不再调后端。
export async function restorePersistedTransfers(runFactory = null, deps = null) {
  let saved = deps?.saved
  if (!saved) {
    try { saved = (await transferTasksPersisted()) || [] } catch { return [] }
  }
  await ensureListener()
  const restored = []
  for (const t of saved) {
    if (transferTasks.some(x => x.transferId === t.id)) continue
    const status = t.status === 'done' ? 'done'
      : t.status === 'failed' ? 'failed' : 'paused'
    const run = runFactory ? runFactory(t) : restoredRunFactory(t, deps || RESTORE_DEPS)
    const fullName = (t.direction === 'download' ? t.remote_path : t.local_path) || t.id
    const task = reactive({
      id: ++seq, transferId: t.id,
      name: String(fullName).split(/[\\/]/).filter(Boolean).pop() || t.id,
      assetName: t.asset_name || '', direction: t.direction,
      status, transferred: t.transferred_bytes || 0, total: t.total_bytes || 0,
      speed: 0,
      error: t.status === 'interrupted' ? $t('应用重启中断，可续传')
        : t.error || (t.status === 'cancelled' ? $t('已取消') : ''),
      startedAt: (t.created_unix || 0) * 1000, finishedAt: 0,
      _lastAt: 0, _lastBytes: t.transferred_bytes || 0, _cancelRequested: false,
      _lastPersistAt: 0,
      control: status === 'done' ? 'done' : 'paused', attempts: 0,
      _run: run,
      _concurrency: 1, _maxAutoRetries: 0, _retryDelayMs: 1000,
      protocol: t.protocol || '', assetId: t.asset_id || '',
      localPath: t.local_path || '', remotePath: t.remote_path || '',
      rateBps: t.rate_bps || 0, partPath: t.part_path || '',
      persistedStatus: t.status,
    })
    if (!run && status !== 'done') {
      task.error = task.error ? `${task.error}；${NO_META_ERROR()}` : NO_META_ERROR()
    }
    transferTasks.push(task)
    restored.push(task)
  }
  return restored
}
// FILE-02 手动重试：失败任务重新执行（新任务入列，原失败记录保留可查），
// 元数据整份保留；重启恢复的失败任务无 run 时按元数据重建。
export async function retryTransfer(task) {
  if (!task || task.status !== 'failed') return null
  const run = runForTask(task)
  if (!run) { task.error = NO_META_ERROR(); return null }
  return restartTask(task, run)
}

// 真取消：队列中直接阻止执行；进行中调后端 transfer_cancel 中止
// （后端在下一块边界停并清理半成品，原命令以「传输已取消」报错，
// startTransfer 据此落到已暂停页签）。浏览器预览无后端时置标志位，
// 模拟 run 轮询 task._cancelRequested 自行中止。
export async function cancelTransfer(task, opts = {}) {
  if (!task || !['queued', 'running', 'paused'].includes(task.status)) return false
  task._cancelRequested = true
  if (!opts.keepControl) task.control = 'cancelled'
  const label = task.control === 'paused' ? $t('已暂停（可继续）') : $t('已取消')
  if (task.status === 'queued') { task.status = 'paused'; task.error = label; return true }
  // 取消时询问半成品去留（默认保留可续传）
  let deletePart = !!opts.deletePart
  if (opts.askPart !== false && task.control === 'cancelled' && typeof window !== 'undefined') {
    deletePart = window.confirm($t('同时删除半成品文件（.part）？\n确定=删除，取消=保留以便续传'))
  }
  let hit = false
  try { hit = !!(await transferCancel2(task.transferId, deletePart)) } catch {
    try { hit = !!(await transferCancel(task.transferId)) } catch { /* 后端已结束/不可用 */ }
  }
  persistTask(task, task.control === 'cancelled' ? 'cancelled' : 'paused')
  // 立即给用户反馈；run 的最终结果在 startTransfer 里仍按取消/暂停落位
  task.status = 'paused'; task.error = label; task.speed = 0
  return hit
}
// FILE-03：只清已完成/失败；暂停（含重启中断、已取消待续传）必须保留，
// 与后端 TransferQueue::clear_finished 口径一致。
export function clearFinishedTransfers() {
  for (let i = transferTasks.length - 1; i >= 0; i--) {
    if (['done', 'failed'].includes(transferTasks[i].status)) transferTasks.splice(i, 1)
  }
  transferTasksClearFinished().catch(() => {})
}
export function fmtSize(n) {
  if (!n) return '0 B'
  const u = ['B', 'KB', 'MB', 'GB']; let i = 0
  while (n >= 1024 && i < 3) { n /= 1024; i++ }
  return n.toFixed(i ? 1 : 0) + ' ' + u[i]
}
if (typeof window !== 'undefined') window.__transfers = { transferTasks, startTransfer, cancelTransfer, pauseTransfer, resumeTransfer, retryTransfer, restorePersistedTransfers, clearFinishedTransfers }
