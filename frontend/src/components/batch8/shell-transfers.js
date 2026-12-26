// ShellView 传输动作（原 ShellView.vue 内联拆出，控制单文件行数）。
// P1-1：任务创建时固定连接/源/目标目录/完整路径快照，执行闭包读
// task.snapshot（失败改目标后重试走新目标）；之后切目录/切连接
// 不改变任务路径，批量下载一次性生成全部路径再逐个执行。
// 第 3 批：上传/下载前同名检测 + 差异弹窗 + 四种冲突策略随快照
// 生效（skip/newer 在 transfers.js 执行层判定，rename 改目标名）。
import { rawOf } from '../../api/real.js'
import { sftpUpload, sftpDownload, sftpUploadDir, sftpDownloadDir,
  scpUpload, scpDownload, localPathInfo, localListDir } from '../../api/tauri.js'
import { startTransfer, transferPanelOpen } from '../../api/transfers.js'
import { uploadSnapshot, downloadSnapshots, joinRemotePath }
  from '../../api/transfer-snapshot.js'
import { loadTransferSettings, saveTransferSettings }
  from '../../api/roadmap-c.js'
import { baseName, pickLocalFile, pickLocalDir, pickDownloadDir,
  mockTransferRun } from '../../api/fileops.js'
import { decideConflict, compareSameName, uniqueSiblingName }
  from './ssh-file-features.js'
import { t as $t } from '../../locales/index.js'

// deps: getAsset()/getName()/isReal()/getFilePath()/getEntries() 取创建
// 瞬间状态；flash(msg)；refresh()；mockAdd(name, dir)；
// confirmConflict(info)=>{policy,remember}|null 差异弹窗。
export function createShellTransfers(deps) {
  const { getAsset, getName, isReal, getFilePath, flash, refresh, mockAdd,
    getEntries, confirmConflict } = deps
  async function runTransfer(name_, direction, realRun, mockTotal, meta = {}) {
    transferPanelOpen.open = true
    const ts = loadTransferSettings()
    const assetSnap = getAsset(), isRealSnap = isReal()
    return startTransfer({ name: name_, assetName: assetSnap?.name || getName(),
      direction, asset: assetSnap, ...meta,
      concurrency: ts.concurrency, maxAutoRetries: ts.maxAutoRetries,
      run: (tid, t) => isRealSnap ? realRun(tid, t)
        : mockTransferRun(mockTotal)(tid, t) })
  }
  const metaOf = (snapshot) => ({ protocol: snapshot.protocol,
    localPath: snapshot.localPath, remotePath: snapshot.remotePath, snapshot })

  // 同名冲突决策：无同名返回 null；有同名按默认/弹窗策略返回
  // { policy, targetName, snapshot 冲突字段 }，用户取消返回 'cancelled'。
  async function resolveConflict({ name, sourcePath, targetPath,
    source, target, existingNames }) {
    if (!target) return null
    const settings = loadTransferSettings()
    let policy = settings.conflictPolicy
    if (!settings.conflictPolicyRemember && confirmConflict) {
      const picked = await confirmConflict({ name, sourcePath, targetPath,
        source, target, defaultPolicy: policy })
      if (!picked) return 'cancelled'
      policy = picked.policy
      if (picked.remember) {
        saveTransferSettings({ ...settings, conflictPolicy: policy,
          conflictPolicyRemember: true })
      }
    }
    const decision = decideConflict(policy, compareSameName(source, target))
    return {
      policy,
      targetName: decision.action === 'rename'
        ? uniqueSiblingName(name, existingNames) : name,
      snapshot: {
        conflictPolicy: policy, conflictExists: true,
        sourceBytes: source?.bytes ?? null,
        targetBytes: target?.bytes ?? null,
        sourceMtimeUnix: source?.mtimeUnix ?? null,
        targetMtimeUnix: target?.mtimeUnix ?? null,
      },
    }
  }
  const entryMeta = (e) => e ? { bytes: e.bytes ?? e.size ?? null,
    mtimeUnix: e.mtimeUnix ?? e.mtime_unix ?? e.modified_unix
      ?? e.modified ?? null } : null
  async function localMeta(path, override) {
    if (override) return override
    if (!isReal() || !path) return { bytes: null, mtimeUnix: null }
    try {
      const info = await localPathInfo(path)
      return { bytes: info.size ?? null,
        mtimeUnix: info.modified_unix ?? null }
    } catch { return { bytes: null, mtimeUnix: null } }
  }

  async function downloadItems(items, localDirOverride = '') {
    if (!items.length) return
    let localDir = localDirOverride
    if (!localDir) {
      const picked = await pickDownloadDir()
      if (picked.cancelled) return
      if (picked.preview) {
        for (const f of items) {
          const conflict = await resolveConflict({
            name: f.name, sourcePath: f.path || joinRemotePath(getFilePath(), f.name),
            targetPath: f.name, source: entryMeta(f),
            target: null, existingNames: new Set() })
          if (conflict === 'cancelled') { flash($t('已取消下载 {0}', [f.name])); continue }
          await runTransfer(f.name, 'download', null, f.bytes || 8 * 1024 * 1024)
        }
        flash($t('浏览器预览无法选择本地保存目录，已模拟下载（桌面版可选目录真下载）'))
        return
      }
      localDir = picked.path
    }
    // 本地同名检测（真模式列目标目录；查不到按无同名，不编造）
    let localEntries = []
    if (isReal()) {
      try { localEntries = await localListDir(localDir) || [] } catch { /* 忽略 */ }
    }
    const raw = rawOf(getAsset())
    const conflictByName = {}
    for (const f of items) {
      const existing = localEntries.find((e) => e.name === f.name && !e.is_dir)
      const conflict = await resolveConflict({
        name: f.name,
        sourcePath: f.path || joinRemotePath(getFilePath(), f.name),
        targetPath: localDir + '/' + f.name,
        source: entryMeta(f),
        target: existing ? entryMeta({ bytes: existing.size,
          mtimeUnix: existing.modified }) : null,
        existingNames: new Set(localEntries.map((e) => e.name)),
      })
      if (conflict === 'cancelled') { flash($t('已取消下载 {0}', [f.name])); return }
      if (conflict) conflictByName[f.name] = conflict
    }
    const plans = downloadSnapshots(items, { assetId: getAsset()?.id,
      assetName: getAsset()?.name || getName(),
      localDir, remoteDir: getFilePath(),
      conflictFor: (f) => conflictByName[f.name] || null })
    for (const { item: f, snapshot } of plans) {
      const task = await runTransfer(f.name, 'download',
        (tid, t) => f.dir
          ? sftpDownloadDir(raw, t.snapshot.remotePath, t.snapshot.localPath, tid)
          : sftpDownload(raw, t.snapshot.remotePath, t.snapshot.localPath, tid),
        f.bytes, metaOf(snapshot))
      flash(task.status === 'done' && task.error ? task.error
        : task.status === 'done' ? $t('已下载 {0} 到 {1}', [f.name, snapshot.localDir])
        : task.status === 'cancelled' ? $t('已取消下载 {0}', [f.name])
        : $t('下载失败 {0}：{1}', [f.name, task.error]))
    }
    refresh()
  }

  async function uploadPicked(picked, protocol, runFn, doneMsg,
    localOverride = null) {
    const nm = baseName(picked.path)
    const raw = rawOf(getAsset())
    const entries = getEntries?.() || []
    const existing = entries.find((e) => e.name === nm && !e.dir)
    const conflict = await resolveConflict({
      name: nm, sourcePath: picked.path,
      targetPath: joinRemotePath(getFilePath(), nm),
      source: await localMeta(picked.path, localOverride),
      target: entryMeta(existing),
      existingNames: new Set(entries.map((e) => e.name)),
    })
    if (conflict === 'cancelled') { flash($t('已取消上传 ') + nm); return }
    const snapshot = uploadSnapshot({ assetId: getAsset()?.id,
      assetName: getAsset()?.name || getName(), protocol,
      localPath: picked.path, remoteDir: getFilePath(),
      targetName: conflict?.targetName || '',
      ...(conflict?.snapshot || {}) })
    const task = await runTransfer(nm, 'upload',
      (tid, t) => runFn(raw, t.snapshot.localPath, t.snapshot.remotePath, tid),
      0, metaOf(snapshot))
    flash(task.status === 'done' && task.error ? task.error
      : doneMsg(task, nm))
    if (isReal()) refresh()
    return task
  }
  async function uploadFile() {
    const picked = await pickLocalFile()
    if (picked.cancelled) return
    if (picked.preview) {
      // 模拟上传同样走同名检测/差异弹窗（本地大小时间查不到如实标注）
      const entries = getEntries?.() || []
      const existing = entries.find((e) => e.name === picked.name && !e.dir)
      const conflict = await resolveConflict({
        name: picked.name, sourcePath: picked.name,
        targetPath: joinRemotePath(getFilePath(), picked.name),
        source: { bytes: null, mtimeUnix: null },
        target: entryMeta(existing),
        existingNames: new Set(entries.map((e) => e.name)),
      })
      if (conflict === 'cancelled') { flash($t('已取消上传 ') + picked.name); return }
      const snapshot = uploadSnapshot({ assetId: getAsset()?.id,
        assetName: getAsset()?.name || getName(), protocol: 'sftp',
        localPath: picked.name, remoteDir: getFilePath(),
        targetName: conflict?.targetName || '',
        ...(conflict?.snapshot || {}) })
      const task = await runTransfer(picked.name, 'upload', null, 0,
        metaOf(snapshot))
      if (picked.name && !(task.status === 'done' && task.error))
        mockAdd(conflict?.targetName || picked.name, false)
      flash(task.status === 'done' && task.error ? task.error
        : $t('浏览器预览拿不到本地真实路径，已模拟上传 ') + picked.name
          + $t('（桌面版走文件选择器真上传）'))
      return
    }
    await uploadPicked(picked, 'sftp', sftpUpload, (task, nm) =>
      task.status === 'done' ? $t('上传完成：') + nm
        : task.status === 'cancelled' ? $t('已取消上传 ') + nm
        : $t('上传失败：') + task.error)
  }
  // 双栏本地条目上传（拖拽/按钮）：entry 带完整本地路径与大小时间
  async function uploadLocalEntry(entry) {
    if (!entry || entry.dir) return
    if (!isReal()) {
      const picked = { path: entry.path || entry.name }
      const entries = getEntries?.() || []
      const existing = entries.find((e) => e.name === entry.name && !e.dir)
      const conflict = await resolveConflict({
        name: entry.name, sourcePath: picked.path,
        targetPath: joinRemotePath(getFilePath(), entry.name),
        source: entryMeta(entry), target: entryMeta(existing),
        existingNames: new Set(entries.map((e) => e.name)),
      })
      if (conflict === 'cancelled') { flash($t('已取消上传 ') + entry.name); return }
      const snapshot = uploadSnapshot({ assetId: getAsset()?.id,
        assetName: getAsset()?.name || getName(), protocol: 'sftp',
        localPath: picked.path, remoteDir: getFilePath(),
        targetName: conflict?.targetName || '',
        ...(conflict?.snapshot || {}) })
      const task = await runTransfer(entry.name, 'upload', null,
        entry.bytes || 0, metaOf(snapshot))
      if (!(task.status === 'done' && task.error))
        mockAdd(conflict?.targetName || entry.name, false)
      flash(task.status === 'done' && task.error ? task.error
        : $t('已模拟上传 ') + entry.name)
      return
    }
    await uploadPicked({ path: entry.path }, 'sftp', sftpUpload,
      (task, nm) => task.status === 'done' ? $t('上传完成：') + nm
        : $t('上传失败：') + task.error, entryMeta(entry))
  }
  async function uploadDir() {
    const picked = await pickLocalDir($t('选择要上传的文件夹'))
    if (picked.cancelled) return
    if (picked.preview) {
      await runTransfer(picked.name, 'upload', null)
      if (picked.name) mockAdd(picked.name, true)
      flash($t('浏览器预览拿不到本地真实路径，已模拟上传文件夹 ') + picked.name + $t('（桌面版走目录选择器真上传）'))
      return
    }
    await uploadPicked(picked, 'sftp-dir', sftpUploadDir, (task, nm) =>
      task.status === 'done' ? $t('上传文件夹完成：{0}{1}', [nm, task.result ? $t('（{0} 个文件）', [task.result.files]) : ''])
        : task.status === 'cancelled' ? $t('已取消上传 ') + nm
        : $t('上传失败：') + task.error)
  }
  async function scpDownloadItem(f) {
    if (!f || f.dir) return
    const picked = await pickDownloadDir($t('选择 SCP 下载保存目录'))
    if (picked.cancelled) return
    if (picked.preview) {
      await runTransfer(f.name, 'download', null, f.bytes || 8 * 1024 * 1024)
      flash($t('浏览器预览无法选择本地保存目录，已模拟 SCP 下载（桌面版真执行）'))
      return
    }
    const raw = rawOf(getAsset())
    const [{ snapshot }] = downloadSnapshots([f], { assetId: getAsset()?.id,
      assetName: getAsset()?.name || getName(), localDir: picked.path,
      remoteDir: getFilePath(), protocolBase: 'scp' })
    const task = await runTransfer(f.name, 'download',
      (tid, t) => scpDownload(raw, t.snapshot.remotePath,
        t.snapshot.localPath, false, tid),
      f.bytes, metaOf(snapshot))
    flash(task.status === 'done' ? $t('SCP 下载完成：{0} 到 {1}', [f.name, snapshot.localDir])
      : task.status === 'cancelled' ? $t('已取消 SCP 下载')
      : $t('SCP 下载失败：') + task.error)
  }
  async function scpUploadFile() {
    const picked = await pickLocalFile($t('选择要 SCP 上传的文件'))
    if (picked.cancelled) return
    if (picked.preview) {
      await runTransfer(picked.name, 'upload', null)
      flash($t('浏览器预览拿不到本地真实路径，已模拟 SCP 上传 ') + picked.name + $t('（桌面版真执行）'))
      return
    }
    await uploadPicked(picked, 'scp', scpUpload, (task, nm) =>
      task.status === 'done' ? $t('SCP 上传完成：') + nm
        : task.status === 'cancelled' ? $t('已取消 SCP 上传')
        : $t('SCP 上传失败：') + task.error)
  }
  return { downloadItems, uploadFile, uploadDir, scpDownloadItem,
    scpUploadFile, uploadLocalEntry }
}
