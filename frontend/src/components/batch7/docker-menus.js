// DockerView 右键菜单定义与动作分发（原 DockerView.vue 内联拆出，逻辑逐字保留）。
// 菜单在 setup 时构建，$t 求值时机不变。
import { t as $t } from '../../locales/index.js'
import { dockerContainerActions } from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'

export function useDockerMenus({ asset, logs, ctxMenu, selected, selectedImage, tab, mode, imageList, refreshAll, openContainerDetail, openCommit, openLog, openConsole, renameDlg, act, batchOrOne, askRemove, composeOpen, openCreateContainer, openTag, openPush, repullImage, pullOpen, openExport, openImport, removeImage, addVolume, openVolumeBrowse, pruneVolOpen, removeVolume, addNetwork, inspectNetwork, removeNetwork, rowClick }) {
  const CONTAINER_MENU = [
    { label: $t('操作'), disabled: true }, { sep: true },
    { label: $t('刷新'), icon: 'mdi-refresh', hotkey: 'F5', action: 'refresh' },
    { label: $t('容器详情'), icon: 'mdi-information-outline', hotkey: 'Enter', action: 'detail' },
    { label: $t('镜像'), icon: 'mdi-layers-outline', hotkey: 'Ctrl+Shift+I', action: 'image' },
    { label: $t('保存为镜像'), icon: 'mdi-content-save-outline', action: 'commit' },
    { label: $t('容器日志'), icon: 'mdi-text-box-outline', hotkey: 'Ctrl+Shift+L', action: 'log' },
    { label: $t('容器控制台'), icon: 'mdi-console', hotkey: 'Ctrl+Shift+T', action: 'console' },
    { label: $t('重命名'), icon: 'mdi-pencil-outline', hotkey: 'F2', action: 'rename' },
    { label: $t('暂停'), icon: 'mdi-pause', hotkey: 'Ctrl+Shift+E', action: 'pause' },
    { label: $t('重启'), icon: 'mdi-restart', hotkey: 'Ctrl+Shift+R', action: 'restart' },
    { label: $t('启动'), icon: 'mdi-play', hotkey: 'Ctrl+Shift+Q', action: 'start' },
    { label: $t('停止'), icon: 'mdi-stop', hotkey: 'Ctrl+Shift+W', action: 'stop' },
    { label: $t('删除'), icon: 'mdi-delete-outline', hotkey: 'Backspace', action: 'remove' },
    { sep: true },
    { label: $t('编辑Docker-Compose文件'), icon: 'mdi-file-code-outline', action: 'compose' },
  ]
  const IMAGE_MENU = [
    { label: $t('操作'), disabled: true }, { sep: true },
    { label: $t('刷新'), icon: 'mdi-refresh', action: 'refresh' },
    { label: $t('启动容器'), icon: 'mdi-play', action: 'create' },
    { label: $t('添加新标签'), icon: 'mdi-tag-outline', action: 'tag' },
    { label: 'Push', icon: 'mdi-upload-box-outline', action: 'push' },
    { label: 'Pull', icon: 'mdi-download-box-outline', action: 'pull' },
    { label: $t('导出镜像'), icon: 'mdi-export', action: 'export' },
    { label: $t('导入镜像'), icon: 'mdi-import', action: 'import' },
    { label: $t('删除'), icon: 'mdi-delete-outline', action: 'removeImage' },
  ]
  const VOLUME_MENU = [
    { label: $t('操作'), disabled: true }, { sep: true },
    { label: $t('刷新'), icon: 'mdi-refresh', action: 'refresh' },
    { label: $t('新建数据卷'), icon: 'mdi-plus', action: 'addVolume' },
    { label: $t('浏览文件'), icon: 'mdi-folder-outline', action: 'browse' },
    { label: $t('清除未使用'), icon: 'mdi-broom', action: 'pruneVolumes' },
    { label: $t('删除'), icon: 'mdi-delete-outline', action: 'removeVolume' },
  ]
  const NETWORK_MENU = [
    { label: $t('操作'), disabled: true }, { sep: true },
    { label: $t('刷新'), icon: 'mdi-refresh', action: 'refresh' },
    { label: $t('新建网络'), icon: 'mdi-plus', action: 'addNetwork' },
    { label: $t('检查'), icon: 'mdi-magnify', action: 'inspectNetwork' },
    { label: $t('删除'), icon: 'mdi-delete-outline', action: 'removeNetwork' },
  ]
  function openMenu(e, kind, row) {
    if (row) rowClick(e, kind, row)
    let items = kind === 'containers' ? CONTAINER_MENU : kind === 'images' ? IMAGE_MENU : kind === 'volumes' ? VOLUME_MENU : NETWORK_MENU
    if (kind === 'containers' && row) {
      // 阶段 2 Docker 互跳：打开监控高亮/问 AI 分析日志/建重启清理草稿
      const acts = dockerContainerActions({ asset, container: row,
        logs: selected.value?.id === row.id ? (logs?.value || []).join('\n') : '' })
      items = [...items, { sep: true }, ...acts.map(a => ({
        label: $t(a.label), icon: a.icon || 'mdi-link-variant',
        action: 'scene:' + a.key }))]
    }
    ctxMenu.value = { x: Math.min(e.clientX, innerWidth - 280), y: Math.min(e.clientY, innerHeight - 560), kind, row, items }
  }
  function ctxAction(action) {
    const row = ctxMenu.value?.row; ctxMenu.value = null
    if (action.startsWith('scene:')) {
      const found = dockerContainerActions({ asset,
        container: row || selected.value,
        logs: (logs?.value || []).join('\n') })
        .find(a => a.key === action.slice(6))
      if (found?.intent) dispatchSceneIntent(found.intent)
      return
    }
    const c = selected.value, im = selectedImage.value
    switch (action) {
      case 'refresh': refreshAll(); break
      case 'detail': if (c) openContainerDetail(c); break
      case 'image': if (c) { tab.value = 'images'; selectedImage.value = imageList.value.find(i => i.repo + ':' + i.tag === c.image) || null; mode.value = 'list' } break
      case 'commit': openCommit(); break
      case 'log': if (c) { mode.value = 'detail'; openLog(c) } break
      case 'console': if (c) { mode.value = 'detail'; openConsole(c) } break
      case 'rename': if (c) renameDlg.value = { open: true, name: c.name }; break
      case 'pause': if (c) act(c, c.state === 'paused' ? 'unpause' : 'pause'); break
      case 'restart': case 'start': case 'stop': batchOrOne(action); break
      case 'remove': if (c) askRemove(c); break
      case 'compose': composeOpen.value = true; break
      case 'create': if (im) openCreateContainer(im); break
      case 'tag': openTag(); break
      case 'push': if (im) openPush(im); break
      case 'pull': if (im) repullImage(im); else pullOpen.value = true; break
      case 'export': if (im) openExport(im); break
      case 'import': openImport(); break
      case 'removeImage': if (im) removeImage(im); break
      case 'addVolume': addVolume(); break
      case 'browse': if (row) openVolumeBrowse(row); break
      case 'pruneVolumes': pruneVolOpen.value = true; break
      case 'removeVolume': if (row) removeVolume(row); break
      case 'addNetwork': addNetwork(); break
      case 'inspectNetwork': if (row) inspectNetwork(row); break
      case 'removeNetwork': if (row) removeNetwork(row); break
    }
  }
  // 树节点右键与列表右键共用同一份菜单定义（全功能测试问题 3）
  return { openMenu, ctxAction, menus: { containers: CONTAINER_MENU, images: IMAGE_MENU,
    volumes: VOLUME_MENU, networks: NETWORK_MENU } }
}
