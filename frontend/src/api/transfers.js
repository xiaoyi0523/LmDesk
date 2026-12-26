import { reactive } from 'vue'
import { onEvent, transferCancel, assetList,
  sftpUpload, sftpDownload, sftpUploadDir, sftpDownloadDir,
  ftpUpload, ftpDownload, ftpUploadDir, ftpDownloadDir,
  scpUpload, scpDownload } from './tauri.js'
import {
  transferPause as backendPause, transferResume as backendResume,
  transferSetRate as backendSetRate,
  transferCancel2, transferTasksPersisted, transferTaskUpsert,
  transferTasksClearFinished,
} from './remote-ext.js'
import { t as $t } from '../locales/index.js'
import { guardedWrite } from './write-guard.js'
import { basePreview } from '../components/safety/safety.js'
import { targetFingerprint, targetDescriptor, targetLabelOf,
  verifyTargetIdentity } from './target-identity.js'
import { createTransferSnapshot, retargetSnapshot } from './transfer-snapshot.js'
import { decideConflict, compareSameName } from '../components/batch8/ssh-file-features.js'

// 全局文件传输任务（顶栏下载图标的传输面板数据源）
// R07 状态严格区分：running/queued/paused（用户暂停）/interrupted
// （应用重启中断）/cancelled（用户取消）/failed/done。
// 继续/重试复用同一 durable task ID（只递增 attempt），不再生成
// 新任务把原记录留成永远 queued 的幽灵；取消后恢复必须重新确认
// 覆盖目标，重启恢复必须核对连接目标指纹（R08）。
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
    // 运行中偏移节流落盘（串行链 + 单调版本，晚到 running 不覆盖终局）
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

// 持久化到后端唯一任务存储。写入按任务串行排队并带单调
// state_version；关键状态迁移 await 本函数，进度写入也不再
// fire-and-forget 乱序覆盖终局状态（后端 upsert 同样拒绝旧版本）。
function persistTask(task, status) {
  task.persistedStatus = status
  const version = (task._stateVersion = (task._stateVersion || 0) + 1)
  const payload = {
    id: task.transferId,
    direction: task.direction === 'download' ? 'download' : 'upload',
    // P1-1 落盘统一用创建时快照路径，不随面板目录切换漂移
    local_path: task.snapshot?.localPath || task.localPath || task.name || '',
    remote_path: task.snapshot?.remotePath || task.remotePath || '',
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
    target_fingerprint: task.targetFingerprint || '',
    target_label: task.targetLabel || '',
    attempt: task.attempt || 0,
    state_version: version,
  }
  task._persistChain = (task._persistChain || Promise.resolve())
    .then(() => transferTaskUpsert(payload)).catch(() => {})
  return task._persistChain
}

const identityOf = (asset, protocol) => asset
  ? { fingerprint: targetFingerprint(asset, { protocol, database: '' }),
      label: targetLabelOf(targetDescriptor(asset, { protocol, database: '' })) }
  : { fingerprint: '', label: '' }

// run: (transferId, task) => Promise<bytes|{bytes,files?,dirs?}>，真上传/下载命令
// FILE02 选项：concurrency 并发上限（默认 1 保持原串行语义）、
// maxAutoRetries 自动重试上限（默认 0）、retryDelayMs 退避基数。
export async function startTransfer({ name, assetName, direction, run, onTask, concurrency = 1, maxAutoRetries = 0, retryDelayMs = 1000, asset = null, targetPath = '', skipGuard = false, protocol = '', localPath = '', remotePath = '', rateBps = 0, assetId = '', partPath = '', total = 0, transferred = 0, snapshot = null }) {
  await ensureListener()
  const transferId = `lm-${Date.now().toString(36)}-${++seq}-${Math.random().toString(36).slice(2, 8)}`
  // P1-1 任务创建时固定连接/源/目标完整路径快照：调用方给了快照就以
  // 快照为准，没给则由散参在创建瞬间构建；执行/重试/审批/恢复/落盘
  // 统一读快照，面板切目录、切连接不再改变本任务的路径。
  const snap = snapshot || createTransferSnapshot({
    assetId: assetId || asset?.raw?.id || asset?.id || '',
    assetName: assetName || asset?.name || '', direction, protocol,
    name, localPath, remotePath: remotePath || (direction === 'upload' ? targetPath : ''),
  })
  protocol = snap.protocol || protocol
  localPath = snap.localPath || localPath
  remotePath = snap.remotePath || remotePath
  targetPath = snap.targetPath || targetPath
  const identity = identityOf(asset, protocol)
  const task = reactive({
    id: seq, transferId, name, assetName: assetName || '', direction,
    status: 'queued', transferred: transferred || 0, total: total || 0, speed: 0, error: '',
    startedAt: 0, finishedAt: 0, _lastAt: 0, _lastBytes: transferred || 0, _cancelRequested: false,
    control: 'running', attempts: 0, attempt: 0, _run: run, _concurrency: concurrency,
    _maxAutoRetries: maxAutoRetries, _retryDelayMs: retryDelayMs, _lastPersistAt: 0,
    _stateVersion: 0, _persistChain: null, _restored: false, _restarting: false,
    persistedStatus: 'pending',
    // FILE-01/02：连接 id + 协议/双路径/半成品/限速 + R08 目标指纹
    // 全量保留，重启恢复与重试靠这份元数据重建并核对目标。
    protocol, assetId: snap.assetId || assetId || asset?.raw?.id || asset?.id || '',
    snapshot: snap,
    localPath, remotePath: remotePath || targetPath,
    rateBps, partPath: partPath || '',
    targetFingerprint: identity.fingerprint, targetLabel: identity.label,
  })
  transferTasks.unshift(task)
  onTask?.(task)
  persistTask(task, 'pending') // 串行链保证先于 running 落盘
  return executeTask(task, run, { asset, targetPath, skipGuard })
}

async function executeTask(task, run, { asset = null, targetPath = '', skipGuard = false } = {}) {
  const gen = (task._execGen = (task._execGen || 0) + 1)
  // 第 3 批冲突策略真正生效：快照带策略且目标同名存在时，
  // skip / newer(源不更新或时间未知) 直接跳过不执行传输。
  const snap0 = task.snapshot
  if (snap0?.conflictExists && snap0.conflictPolicy) {
    const decision = decideConflict(snap0.conflictPolicy, compareSameName(
      { bytes: snap0.sourceBytes, mtimeUnix: snap0.sourceMtimeUnix },
      { bytes: snap0.targetBytes, mtimeUnix: snap0.targetMtimeUnix }))
    if (decision.action === 'skip') {
      task.status = 'done'; task.control = 'done'
      task.error = decision.reason === 'mtime-unknown'
        ? $t('已跳过：无法确认源文件更新（修改时间未知）')
        : decision.reason === 'source-not-newer'
          ? $t('已跳过：源文件不比目标新')
          : $t('已跳过同名文件（冲突策略：跳过）')
      task.finishedAt = Date.now()
      await persistTask(task, 'done')
      return task
    }
  }
  const { name, assetName, direction } = task
  // SAFE03 传输覆盖：执行前统一预览（同名目标将被覆盖，未知不显零）；
  // 用户在预览取消 = cancelled（与暂停区分），不传输。
  if (!skipGuard) {
    // P1-1 确认窗口展示快照的完整源/目标路径，不只显文件名
    const snap = task.snapshot
    const fullTarget = snap?.targetPath || targetPath || ''
    const fullSource = snap?.sourcePath || ''
    try {
      await guardedWrite({
        asset: asset || {}, entrypoint: 'file',
        action: direction === 'upload' ? '上传文件' : '下载文件',
        title: $t('{0} · {1}', [direction === 'upload' ? $t('上传') : $t('下载'), name]),
        detail: fullTarget || name, riskAction: 'transfer_overwrite',
        preview: basePreview(asset || {}, {
          assetName: assetName || asset?.name || '',
          summary: $t('{0} {1}{2}，目标已存在同名文件时将覆盖',
            [direction === 'upload' ? $t('上传') : $t('下载'),
             fullSource || name,
             fullTarget ? ' -> ' + fullTarget : '']),
          changes: [{ field: name, before: fullTarget || null, after: fullSource || name }],
          estimatedRows: null, filter: direction + name + targetPath,
        }),
        recoverySupport: 'unsupported',
        snapshot: { kind: 'unsupported', recoverable: false,
          note: $t('传输覆盖未保存目标旧文件快照，不可自动恢复') },
      }, async () => {})
    } catch (e) {
      task.status = 'cancelled'; task.control = 'cancelled'
      task.error = String(e?.message || e); task.finishedAt = Date.now()
      await persistTask(task, 'cancelled')
      return task
    }
  }
  // 并发上限：等运行中任务数降到上限以下（默认 1 即原串行语义）；
  // 等待期间被暂停/取消立即退出，不占槽不执行。
  const limit = Math.max(1, Math.min(16, task._concurrency || 1))
  while (runningSet.size >= limit && gen === task._execGen
      && !task._cancelRequested && task.status === 'queued') {
    await new Promise(r => setTimeout(r, 100))
  }
  if (gen !== task._execGen) return task // 已被恢复的新执行器接管
  if (task._cancelRequested || task.status !== 'queued') {
    if (task.status === 'queued') {
      task.status = task.control === 'paused' ? 'paused' : 'cancelled'
    }
    await persistTask(task, task.status)
    return task
  }
  // 检查与占槽之间不能有 await，否则并发任务会同时通过上限检查
  runningSet.add(task)
  task.status = 'running'
  task.control = 'running'
  task.error = ''
  task.finishedAt = 0
  task._lastPersistAt = Date.now()
  task.startedAt = task.startedAt || Date.now()
  task._lastAt = Date.now()
  task._lastBytes = task.transferred || 0
  current = task
  await persistTask(task, 'running')
  const maxAutoRetries = task._maxAutoRetries || 0
  const retryDelayMs = task._retryDelayMs || 1000
  let runAttempts = 0
  try {
    for (;;) {
      task.attempts++; runAttempts++
      try {
        const result = await run(task.transferId, task)
        if (task._cancelRequested) {
          task.status = task.control === 'paused' ? 'paused' : 'cancelled'
          task.error = task.control === 'paused' ? $t('已暂停（可继续）') : $t('已取消')
        } else {
          const bytes = bytesOf(result)
          if (bytes) { task.total = Math.max(task.total, bytes); task.transferred = bytes }
          task.result = result
          task.status = 'done'
          task.control = 'done'
          task.error = ''
        }
        break
      } catch (e) {
        const msg = String(e?.message || e)
        if (task._cancelRequested || /已取消|cancel/i.test(msg)) {
          if (!task._cancelRequested) task.control = 'cancelled'
          task.status = task.control === 'paused' ? 'paused' : 'cancelled'
          task.error = task.control === 'paused' ? $t('已暂停（可继续）') : $t('已取消')
          break
        }
        // 自动重试（限制次数 + 指数退避），取消/暂停不重试
        if (runAttempts <= maxAutoRetries) {
          task.error = $t('失败，{0} 秒后自动重试（第 {1} 次）',
            [Math.round(retryDelayMs * 2 ** (runAttempts - 1) / 100) / 10, runAttempts])
          await new Promise(r => setTimeout(r, retryDelayMs * 2 ** (runAttempts - 1)))
          if (task._cancelRequested) {
            task.status = task.control === 'paused' ? 'paused' : 'cancelled'
            break
          }
          continue
        }
        task.status = 'failed'; task.error = msg
        break
      }
    }
  } finally {
    task.finishedAt = Date.now()
    task.speed = 0
    // 传输真结束（完成/失败）广播，壳层按重要性发系统通知
    if (['done', 'failed'].includes(task.status)
        && typeof dispatchEvent === 'function') {
      dispatchEvent(new CustomEvent('lmdesk:transfer-finished', {
        detail: { id: task.id, status: task.status,
          name: task.name || task.title || task.fileName || '',
          error: task.error || '' } }))
    }
    runningSet.delete(task)
    if (current === task) current = null
    await persistTask(task, task.status)
  }
  return task
}

// 真暂停：后端传输在块边界阻塞等待（连接与 .part 保留），不取消不删半成品。
// 排队中任务直接落 paused，executeTask 等待循环见状态变化即退出。
export async function pauseTransfer(task) {
  if (!task) return false
  if (task.status === 'queued') {
    task.control = 'paused'
    task._cancelRequested = true
    task.status = 'paused'
    task.error = $t('已暂停（可继续）')
    await persistTask(task, 'paused')
    return true
  }
  if (task.status !== 'running') return false
  try {
    const hit = await backendPause(task.transferId)
    if (hit) {
      task.control = 'paused'
      task.status = 'paused'
      task.error = $t('已暂停（连接与半成品保留，可继续）')
      task.speed = 0
      await persistTask(task, 'paused')
      return true
    }
  } catch { /* 后端不可用时走旧取消路径 */ }
  task.control = 'paused'
  return cancelTransfer(task, { keepControl: true, askPart: false })
}
// FILE-01 重启恢复执行器：按持久化元数据（asset_id + protocol + 双路径）
// 重建 run。protocol 形如 sftp/ftp/scp，目录传输带 -dir 后缀；
// 旧记录 protocol 为空时按连接 kind 推断（ftp 连接走 FTP，其余 SFTP）。
// R08：执行前核对当前连接与保存时目标指纹，连接被改指向另一台
// 机器时拒绝执行（恢复入口确认后会先重定指纹）；旧记录无指纹
// 同样拒绝静默执行，必须经恢复入口向用户核对当前目标。
// 元数据不全返回 null，调用方须如实标注不可续传。deps 可注入以便测试。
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
    const found = assets.find(a => String(a.id) === String(assetId)
      || String(a.raw?.id) === String(assetId))
    if (!found) throw new Error($t('原连接已不存在，无法续传，请重新发起传输'))
    const saved = t?.target_fingerprint || t?.targetFingerprint || ''
    const check = verifyTargetIdentity(saved, found,
      { protocol: proto, database: '' })
    if (!check.ok) {
      throw new Error(check.legacy
        ? $t('该任务未记录目标指纹，无法核对连接目标，已拒绝静默续传，请在传输面板确认当前目标后恢复')
        : $t('连接目标已变更（原 {0}，现 {1}），已拒绝续传，请确认目标后恢复',
            [t?.target_label || t?.targetLabel || '', targetLabelOf(check.descriptor)]))
    }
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
// 任务自带 run 优先；重启恢复的任务按当前元数据（含确认后重定的
// 指纹）现建执行器，不用恢复时捕获的旧闭包。
function runForTask(task, opts = {}) {
  if (task?._restored) return restoredRunFactory(task, opts.deps || RESTORE_DEPS)
  return task?._run || restoredRunFactory(task, opts.deps || RESTORE_DEPS)
}
const NO_META_ERROR = () => $t('缺少连接/路径信息，无法自动续传，请重新发起传输')

// R07/R08 恢复/重试前核对：
// - 用户已取消的任务恢复前必须重新确认覆盖目标；
// - 重启恢复的任务核对连接目标指纹，指纹缺失（旧记录）/目标已
//   变更/无法核对时必须向用户展示当前目标并确认，确认后重定指纹；
// - 同会话内暂停/失败任务的 run 闭包冻结原连接，无需重复确认。
// opts.confirm(msg)=>bool 可注入；无确认通道时拒绝静默执行。
async function prepareRestart(task, opts = {}) {
  const wasCancelled = task.status === 'cancelled'
  let needConfirm = wasCancelled
  let reason = wasCancelled ? $t('该任务此前已被取消') : ''
  let found = null
  let currentLabel = task.targetLabel || ''
  if (task._restored && task.assetId) {
    try {
      const assets = (await (opts.assetList || assetList)(null)) || []
      found = assets.find(a => String(a.id) === String(task.assetId)
        || String(a.raw?.id) === String(task.assetId)) || null
      if (!found) { task.error = $t('原连接已不存在，无法续传，请重新发起传输'); return false }
      const check = verifyTargetIdentity(task.targetFingerprint, found,
        { protocol: task.protocol || '', database: '' })
      currentLabel = targetLabelOf(check.descriptor)
      if (!check.ok) {
        needConfirm = true
        reason = check.legacy
          ? $t('该任务未记录目标指纹，无法核对连接是否仍指向原目标')
          : $t('连接目标已变更（原 {0}，现 {1}）', [task.targetLabel || '', currentLabel])
      }
    } catch {
      needConfirm = true
      reason = $t('无法核对当前连接目标')
    }
  }
  if (needConfirm) {
    // P1-1 恢复确认展示快照完整源 -> 目标路径
    const snap = task.snapshot
    const route = snap?.sourcePath && snap?.targetPath
      ? `${snap.sourcePath} -> ${snap.targetPath}`
      : (task.remotePath || task.localPath || task.name)
    const msg = $t('{0}。恢复将继续传输并可能覆盖目标文件：{1} {2}。确定恢复吗？',
      [reason, currentLabel, route])
    const confirmFn = opts.confirm
      || (typeof window !== 'undefined' ? (m) => window.confirm(m) : null)
    if (!confirmFn || !(await confirmFn(msg))) {
      task.error = $t('未确认恢复目标，已取消恢复')
      return false
    }
    if (found) {
      const identity = identityOf(found, task.protocol || '')
      task.targetFingerprint = identity.fingerprint
      task.targetLabel = identity.label
    }
  }
  return true
}

// R07：同一 durable task ID 继续/重试，只递增 attempt，不生成新记录。
async function restartTask(task, run, opts = {}) {
  if (!(await prepareRestart(task, opts))) return null
  task.attempt = (task.attempt || 0) + 1
  task._cancelRequested = false
  task.control = 'running'
  task.status = 'queued'
  task.error = ''
  task.finishedAt = 0
  task._run = run
  persistTask(task, 'pending')
  return executeTask(task, run, { skipGuard: true })
}
// 真恢复：paused 且后端仍有控制柄时解除暂停继续同一传输；
// interrupted/cancelled/已结束的重新执行 run（.part 续传）。
export async function resumeTransfer(task, opts = {}) {
  if (!task || task._restarting
      || !['paused', 'interrupted', 'cancelled'].includes(task.status)) return null
  task._restarting = true
  try {
    if (task.status === 'paused' && !task._restored) {
      try {
        const hit = await backendResume(task.transferId)
        if (hit) {
          await ensureListener()
          task._cancelRequested = false
          task.control = 'running'
          task.status = 'running'
          task.error = ''
          task.finishedAt = 0
          task._lastAt = Date.now()
          task._lastBytes = task.transferred || 0
          await persistTask(task, 'running')
          return task
        }
      } catch { /* 落到重新执行 */ }
    }
    const run = runForTask(task, opts)
    if (!run) { task.error = NO_META_ERROR(); return null }
    return await restartTask(task, run, opts)
  } finally { task._restarting = false }
}
// 单任务限速（字节/秒，0=不限），运行中立即生效并持久化。
export async function setTransferRate(task, rateBps) {
  if (!task) return false
  task.rateBps = Math.max(0, rateBps || 0)
  const persisted = task.status === 'queued' ? 'pending' : task.status
  await persistTask(task, persisted)
  try { return !!(await backendSetRate(task.transferId, task.rateBps)) } catch { return false }
}
// 启动恢复：把后端持久化任务并入面板，状态原样区分
// （cancelled 不再伪装 paused、interrupted 单独展示），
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
    const status = ['done', 'failed', 'cancelled', 'interrupted', 'paused']
      .includes(t.status) ? t.status
      : 'interrupted' // pending/running/verifying 落盘后重启 = 中断
    const run = runFactory ? runFactory(t) : restoredRunFactory(t, deps || RESTORE_DEPS)
    const fullName = (t.direction === 'download' ? t.remote_path : t.local_path) || t.id
    const task = reactive({
      id: ++seq, transferId: t.id,
      name: String(fullName).split(/[\\/]/).filter(Boolean).pop() || t.id,
      assetName: t.asset_name || '', direction: t.direction,
      status, transferred: t.transferred_bytes || 0, total: t.total_bytes || 0,
      speed: 0,
      error: status === 'interrupted' ? $t('应用重启中断，可续传')
        : status === 'cancelled' ? $t('已取消')
        : t.error || '',
      startedAt: (t.created_unix || 0) * 1000,
      finishedAt: ['done', 'failed', 'cancelled'].includes(status)
        ? (t.updated_unix || 0) * 1000 : 0,
      _lastAt: 0, _lastBytes: t.transferred_bytes || 0, _cancelRequested: false,
      _lastPersistAt: 0, _stateVersion: t.state_version || 0,
      _persistChain: null, _restored: true, _restarting: false,
      control: status === 'done' ? 'done' : status,
      attempts: 0, attempt: t.attempt || 0,
      _run: run,
      _concurrency: 1, _maxAutoRetries: 0, _retryDelayMs: 1000,
      protocol: t.protocol || '', assetId: t.asset_id || '',
      // P1-1 重启恢复的任务同样持冻结快照（源/目标完整路径）
      snapshot: createTransferSnapshot({
        assetId: t.asset_id || '', assetName: t.asset_name || '',
        direction: t.direction, protocol: t.protocol || '',
        localPath: t.local_path || '', remotePath: t.remote_path || '',
      }),
      localPath: t.local_path || '', remotePath: t.remote_path || '',
      rateBps: t.rate_bps || 0, partPath: t.part_path || '',
      targetFingerprint: t.target_fingerprint || '',
      targetLabel: t.target_label || '',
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
// FILE-02 手动重试：同一任务 ID 重新执行（attempt+1），元数据整份
// 保留；重启恢复的失败任务按元数据重建并核对目标指纹。
export async function retryTransfer(task, opts = {}) {
  if (!task || task._restarting || task.status !== 'failed') return null
  task._restarting = true
  try {
    const run = runForTask(task, opts)
    if (!run) { task.error = NO_META_ERROR(); return null }
    return await restartTask(task, run, opts)
  } finally { task._restarting = false }
}

// 第 3 批失败任务改目标重试：更新快照目标路径后同 ID 重试。
// 会话内任务的 run 闭包须读 task.snapshot（shell-transfers 已如此），
// 重启恢复任务按新元数据重建执行器。
export async function retargetAndRetryTransfer(task, newTargetPath, opts = {}) {
  if (!task || task.status !== 'failed' || !newTargetPath) return null
  task.snapshot = retargetSnapshot(task.snapshot, newTargetPath)
  if (task.direction === 'download') task.localPath = newTargetPath
  else task.remotePath = newTargetPath
  task.error = ''
  await persistTask(task, 'failed')
  return retryTransfer(task, opts)
}

// 真取消：队列中直接阻止执行；进行中调后端 transfer_cancel 中止。
// 取消落 cancelled（与暂停区分）；keepControl 时为暂停语义落 paused。
export async function cancelTransfer(task, opts = {}) {
  if (!task || !['queued', 'running', 'paused', 'interrupted'].includes(task.status))
    return false
  task._cancelRequested = true
  if (!opts.keepControl) task.control = 'cancelled'
  const paused = task.control === 'paused'
  const label = paused ? $t('已暂停（可继续）') : $t('已取消')
  if (task.status === 'queued' || task.status === 'interrupted') {
    task.status = paused ? 'paused' : 'cancelled'
    task.error = label
    task.finishedAt = Date.now()
    await persistTask(task, task.status)
    return true
  }
  // 取消时询问半成品去留（默认保留可续传）
  let deletePart = !!opts.deletePart
  if (opts.askPart !== false && !paused && typeof window !== 'undefined') {
    deletePart = window.confirm($t('同时删除半成品文件（.part）？\n确定=删除，取消=保留以便续传'))
  }
  let hit = false
  try { hit = !!(await transferCancel2(task.transferId, deletePart)) } catch {
    try { hit = !!(await transferCancel(task.transferId)) } catch { /* 后端已结束/不可用 */ }
  }
  // 立即给用户反馈；run 的最终结果在 executeTask 里仍按取消/暂停落位
  task.status = paused ? 'paused' : 'cancelled'
  task.error = label; task.speed = 0; task.finishedAt = Date.now()
  await persistTask(task, task.status)
  return hit
}
// 清理终局任务：done/failed/cancelled 可清；paused/interrupted
// 必须保留（可续传），与后端 TransferQueue::clear_finished 一致。
export function clearFinishedTransfers() {
  for (let i = transferTasks.length - 1; i >= 0; i--) {
    if (['done', 'failed', 'cancelled'].includes(transferTasks[i].status))
      transferTasks.splice(i, 1)
  }
  transferTasksClearFinished().catch(() => {})
}
export function fmtSize(n) {
  if (!n) return '0 B'
  const u = ['B', 'KB', 'MB', 'GB']; let i = 0
  while (n >= 1024 && i < 3) { n /= 1024; i++ }
  return n.toFixed(i ? 1 : 0) + ' ' + u[i]
}
if (typeof window !== 'undefined') window.__transfers = { transferTasks, startTransfer, cancelTransfer, pauseTransfer, resumeTransfer, retryTransfer, retargetAndRetryTransfer, restorePersistedTransfers, clearFinishedTransfers }
