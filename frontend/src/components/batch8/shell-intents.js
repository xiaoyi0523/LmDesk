// ShellView 场景意图/SSH 动作消费（原 ShellView.vue 内联拆出）。
import { invoke, inTauriEnv } from '../../api/tauri.js'
import { copyText } from '../../api/fileops.js'
import { t as $t } from '../../locales/index.js'

export function createShellIntents(deps) {
  const { getAssetId, termRef, term2Ref, activePane, pop, serverMetricsOn,
    showServer, drawerTab, showFiles, readOnlyFiles, selFiles,
    flash, runCmd, loadFiles } = deps
  const quotePath = (x) => `'${String(x).replace(/'/g, `'\\''`)}'`
  async function prefillTerminal(cmd) {
    const t = activePane.value === 2 ? term2Ref.value : termRef.value
    return !!(await t?.prefillCmd?.(cmd))
  }
  function cliAck(requestId, ok, detail) {
    if (!requestId || !inTauriEnv()) return
    invoke('cli_ack', { requestId, ok: !!ok, detail: detail || '' })
      .catch(() => {})
  }
  function onSshAction(e) {
    if (String(e.detail?.assetId) !== String(getAssetId())) return
    const a = e.detail.action
    if (a === 'broadcast') pop.value = pop.value === 'broadcast' ? '' : 'broadcast'
    else if (a === 'history') pop.value = pop.value === 'history' ? '' : 'history'
    else if (a === 'server') {
      if (!serverMetricsOn.value)
        flash($t('服务器指标已在设置中关闭（通用/基本/服务器指标）'))
      else showServer.value = !showServer.value
    } else if (a === 'quick')
      dispatchEvent(new CustomEvent('lmdesk:open-quick-panel'))
    else if (a === 'cd' && e.detail.path) {
      // SFTP->SSH cd 断链修复：同连接终端预填 cd（只填不执行）
      const cmd = 'cd ' + quotePath(e.detail.path)
      prefillTerminal(cmd).then((done) => {
        if (done) flash($t('已在终端预填 ') + cmd + $t('，回车执行'))
        else copyText(cmd).then((ok) => flash(ok
          ? $t('终端未就绪，命令已复制：') + cmd
          : $t('终端未就绪，命令：') + cmd))
      })
    }
  }
  // 场景意图消费：open-terminal 预填命令 / open-files 定位路径。
  function applyIntent(intent) {
    const cmd = intent.payload?.command
    if (intent.kind === 'open-terminal' && cmd) {
      if (intent.mode === 'confirm-execute') runCmd(cmd)
      else prefillTerminal(cmd).then((done) => {
        cliAck(intent.payload?.cliRequestId, done,
          done ? '' : $t('终端未就绪，命令已复制到剪贴板，未预填'))
        if (!done) copyText(cmd).then(() =>
          flash($t('终端未就绪，命令已复制：') + cmd))
      })
      return true
    }
    if (intent.kind === 'open-files'
      && (intent.target?.path || intent.payload?.path)) {
      showFiles.value = true
      readOnlyFiles.value = !!intent.payload?.readOnly
      const hl = intent.payload?.highlightPath
      loadFiles(intent.target?.path || intent.payload.path, false)
        .then(() => {
          if (hl) selFiles.value = new Set([hl.split('/').pop()])
        })
      return true
    }
    if (intent.kind === 'open-conn' && intent.payload?.openServerAdmin) {
      showServer.value = true; drawerTab.value = 'admin'
      return true
    }
    return false
  }
  function onIntent(e) {
    const intent = e.detail?.intent
    if (!intent || String(intent.target?.assetId) !== String(getAssetId()))
      return
    if (applyIntent(intent)) e.detail.ack?.()
  }
  return { onSshAction, onIntent, applyIntent, prefillTerminal }
}
