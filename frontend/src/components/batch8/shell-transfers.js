// ShellView 传输动作（原 ShellView.vue 内联拆出，控制单文件行数）。
// P1-1：任务创建时固定连接/源/目标目录/完整路径快照，执行闭包只捕获
// 快照与 raw 连接对象；之后切目录/切连接不改变任务路径，批量下载
// 一次性生成全部路径再逐个执行；重试/审批/恢复统一用同一快照
// （transfers.js 侧落盘与确认窗同源）。
import { rawOf } from '../../api/real.js'
import { sftpUpload, sftpDownload, sftpUploadDir, sftpDownloadDir,
  scpUpload, scpDownload } from '../../api/tauri.js'
import { startTransfer, transferPanelOpen } from '../../api/transfers.js'
import { uploadSnapshot, downloadSnapshots } from '../../api/transfer-snapshot.js'
import { loadTransferSettings } from '../../api/roadmap-c.js'
import { baseName, pickLocalFile, pickLocalDir, pickDownloadDir,
  mockTransferRun } from '../../api/fileops.js'
import { t as $t } from '../../locales/index.js'

// deps: getAsset()/getName()/isReal()/getFilePath() 取创建瞬间状态；
// flash(msg) 提示；refresh() 上传后刷新当前目录；
// mockAdd(name, dir) 浏览器预览模拟上传后把条目加进模拟列表。
export function createShellTransfers(deps) {
  const { getAsset, getName, isReal, getFilePath, flash, refresh, mockAdd } = deps
  async function runTransfer(name_, direction, realRun, mockTotal, meta = {}) {
    transferPanelOpen.open = true
    const ts = loadTransferSettings()
    const assetSnap = getAsset(), isRealSnap = isReal()
    return startTransfer({ name: name_, assetName: assetSnap?.name || getName(),
      direction, asset: assetSnap, ...meta,
      concurrency: ts.concurrency, maxAutoRetries: ts.maxAutoRetries,
      run: (tid, t) => isRealSnap ? realRun(tid) : mockTransferRun(mockTotal)(tid, t) })
  }
  const metaOf = (snapshot) => ({ protocol: snapshot.protocol,
    localPath: snapshot.localPath, remotePath: snapshot.remotePath, snapshot })
  async function downloadItems(items) {
    if (!items.length) return
    const picked = await pickDownloadDir()
    if (picked.cancelled) return
    if (picked.preview) { // 浏览器预览无法选本地目录落盘
      for (const f of items) await runTransfer(f.name, 'download', null, f.bytes || 8 * 1024 * 1024)
      flash($t('浏览器预览无法选择本地保存目录，已模拟下载（桌面版可选目录真下载）'))
      return
    }
    const raw = rawOf(getAsset())
    const plans = downloadSnapshots(items, { assetId: getAsset()?.id,
      assetName: getAsset()?.name || getName(),
      localDir: picked.path, remoteDir: getFilePath() })
    for (const { item: f, snapshot } of plans) {
      const task = await runTransfer(f.name, 'download',
        tid => f.dir ? sftpDownloadDir(raw, snapshot.remotePath, snapshot.localPath, tid)
          : sftpDownload(raw, snapshot.remotePath, snapshot.localPath, tid),
        f.bytes, metaOf(snapshot))
      flash(task.status === 'done' ? $t('已下载 {0} 到 {1}', [f.name, snapshot.localDir])
        : task.status === 'cancelled' ? $t('已取消下载 {0}', [f.name])
        : $t('下载失败 {0}：{1}', [f.name, task.error]))
    }
  }
  async function uploadPicked(picked, protocol, runFn, doneMsg) {
    const nm = baseName(picked.path)
    const raw = rawOf(getAsset())
    const snapshot = uploadSnapshot({ assetId: getAsset()?.id,
      assetName: getAsset()?.name || getName(), protocol,
      localPath: picked.path, remoteDir: getFilePath() })
    const task = await runTransfer(nm, 'upload',
      tid => runFn(raw, snapshot.localPath, snapshot.remotePath, tid), 0, metaOf(snapshot))
    flash(doneMsg(task, nm))
    if (isReal()) refresh()
  }
  async function uploadFile() {
    const picked = await pickLocalFile()
    if (picked.cancelled) return
    if (picked.preview) {
      await runTransfer(picked.name, 'upload', null)
      if (picked.name) mockAdd(picked.name, false)
      flash($t('浏览器预览拿不到本地真实路径，已模拟上传 ') + picked.name + $t('（桌面版走文件选择器真上传）'))
      return
    }
    await uploadPicked(picked, 'sftp', sftpUpload, (task, nm) =>
      task.status === 'done' ? $t('上传完成：') + nm
        : task.status === 'cancelled' ? $t('已取消上传 ') + nm
        : $t('上传失败：') + task.error)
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
      tid => scpDownload(raw, snapshot.remotePath, snapshot.localPath, false, tid),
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
  return { downloadItems, uploadFile, uploadDir, scpDownloadItem, scpUploadFile }
}
