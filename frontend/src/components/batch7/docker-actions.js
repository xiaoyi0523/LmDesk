// DockerView 容器/镜像/网络/数据卷操作与确认弹窗（原 DockerView.vue 内联拆出，逻辑逐字保留）。
import { ref } from 'vue'
import { friendlyError } from '../../utils/errors.js'
import { rawOf } from '../../api/real.js'
import { dockerContainerAction, dockerImagePull, dockerImageRemove, dockerNetworkCreate,
  dockerNetworkRemove, dockerVolumeCreate, dockerVolumeRemove } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'
import { guardedWrite } from '../../api/write-guard.js'
import { dockerLongTask, onDockerTaskProgress } from '../../api/remote-ext.js'
import { basePreview } from '../safety/safety.js'

export function useDockerActions({ props, real, errMsg, busy, notice, checked, containerList, imageList, networks, volumes, selected, selectedImage, loadAll, fail }) {
  const confirmOpen = ref(false); const confirmTitle = ref(''); const confirmText = ref(''); const confirmDanger = ref(false)
  let confirmFn = null
  function ask(title, text, danger, fn) {
    // 真模式删除/停止走统一 ChangePreviewDialog，不再叠本地确认框
    if (real.value) { fn(); return }
    confirmTitle.value = title; confirmText.value = text; confirmDanger.value = danger; confirmFn = fn; confirmOpen.value = true
  }
  function doConfirm() { confirmOpen.value = false; confirmFn && confirmFn() }
  const actionLabel = { start: $t('启动'), stop: $t('停止'), pause: $t('暂停'), unpause: $t('恢复'), restart: $t('重启') }
  function applyAction(c, action) {
    if (action === 'start' || action === 'restart') { c.state = 'running'; c.status = 'Up just now'; if (c.cpu === '0%') c.cpu = '1.8%' }
    else if (action === 'stop') { c.state = 'exited'; c.status = 'Exited (0) just now'; c.cpu = '0%'; c.mem = '0 B' }
    else if (action === 'pause') { c.state = 'paused'; c.status = 'Up (Paused)' }
    else if (action === 'unpause') { c.state = 'running'; c.status = 'Up' }
    notice.value = $t('容器 {0}：{1}（模拟）', [c.name, actionLabel[action]])
  }
  async function realAction(c, action) {
    errMsg.value = ''; busy.value = true
    try {
      await dockerContainerAction(rawOf(props.asset), c.id, action)
      await loadAll()
      notice.value = $t('容器 {0}：{1}', [c.name, action === 'remove' ? $t('删除') : actionLabel[action]])
    } catch (e) { fail(e) } finally { busy.value = false }
  }
  function act(c, action) {
    const run = () => real.value ? realAction(c, action) : applyAction(c, action)
    // 真模式统一变更预览在 dockerContainerAction 内，模拟模式保留本地确认
    if (!real.value && (action === 'stop' || action === 'restart')) ask($t('确认{0}容器', [actionLabel[action]]), $t('确认{0}容器 [{1}] 吗？', [actionLabel[action], c.name]), false, run)
    else run()
  }
  async function batchAction(action) {
    const targets = containerList.value.filter(c => checked.value.has(c.id))
    if (real.value) {
      errMsg.value = ''; busy.value = true; const errs = []
      for (const c of targets) {
        try { await dockerContainerAction(rawOf(props.asset), c.id, action) }
        catch (e) { errs.push(c.name + '：' + friendlyError(e)) }
      }
      checked.value = new Set(); await loadAll(); busy.value = false
      if (errs.length) errMsg.value = $t('错误：') + errs.join('；')
      else notice.value = $t('已批量{0} {1} 个容器', [actionLabel[action], targets.length])
      return
    }
    targets.forEach(c => applyAction(c, action))
    notice.value = $t('已批量{0} {1} 个容器（模拟）', [actionLabel[action], checked.value.size])
  }
  function askRemove(c) {
    if (real.value) { realAction(c, 'remove'); return }
    ask($t('确认删除容器'), $t('确认删除容器[') + c.name + $t(']吗'), true, () => {
      containerList.value = containerList.value.filter(x => x.id !== c.id)
      if (selected.value?.id === c.id) selected.value = null
      notice.value = $t('已删除容器 ') + c.name + $t('（模拟）')
    })
  }
  const pullOpen = ref(false); const pullName = ref(''); const pullRegistry = ref('')
  async function doPull() {
    const name = (pullRegistry.value.trim() ? pullRegistry.value.trim().replace(/\/$/, '') + '/' : '') + pullName.value.trim(); if (!pullName.value.trim()) return
    if (!real.value) { pullOpen.value = false; notice.value = $t('拉取镜像 ') + name + $t('（模拟）'); pullName.value = ''; return }
    errMsg.value = ''; busy.value = true
    const taskId = 'docker-pull-' + Date.now()
    const unlisten = await onDockerTaskProgress((p) => {
      if (p.task_id !== taskId) return
      const pr = p.progress
      notice.value = $t('拉取中 {0} {1} 层 {2}/{3}', [
        pr.percent >= 0 ? Math.round(pr.percent) + '%' : '',
        pr.status || '', pr.layers_done || 0, pr.layers_total || 0])
    })
    try {
      await dockerLongTask(rawOf(props.asset), taskId, 'pull', { image: name })
      pullOpen.value = false; pullName.value = ''
      await loadAll(); notice.value = $t('已拉取镜像 ') + name
    } catch (e) { fail(e) } finally { busy.value = false; unlisten?.() }
  }
  async function repullImage(im) {
    if (!real.value) { notice.value = $t('重新拉取 ') + im.repo + ':' + im.tag + $t('（模拟）'); return }
    if (im.repo === '<none>') { notice.value = $t('无标签镜像没有仓库名，无法重新拉取；可先给它添加标签'); return }
    pullName.value = im.repo + ':' + im.tag; await doPull()
  }
  function removeImage(im) {
    ask($t('确认删除镜像'), $t('确认删除镜像 ') + im.repo + ':' + im.tag + $t(' 吗'), true, async () => {
      if (real.value) {
        errMsg.value = ''; busy.value = true
        try {
          await dockerImageRemove(rawOf(props.asset), im.repo === '<none>' ? im.fullId : im.repo + ':' + im.tag)
          await loadAll(); notice.value = $t('已删除镜像 ') + im.repo + ':' + im.tag
        } catch (e) { fail(e) } finally { busy.value = false }
        return
      }
      imageList.value = imageList.value.filter(x => x.id !== im.id)
      if (selectedImage.value?.id === im.id) selectedImage.value = null
      notice.value = $t('已删除镜像 ') + im.repo + ':' + im.tag + $t('（模拟）')
    })
  }
  function inspectNetwork(n) {
    if (real.value) { notice.value = $t('网络 ') + n.name + '：' + n.driver + ' / ' + n.scope + ' / ' + n.subnet + $t(' / 网关 ') + n.gateway + $t(' / 容器 ') + n.containers; return }
    notice.value = $t('检查网络 ') + n.name + $t('（模拟）')
  }
  const nameDlg = ref({ open: false, kind: 'network', title: '', name: '' })
  async function doCreateNamed() {
    const name = nameDlg.value.name.trim(); if (!name || busy.value) return
    errMsg.value = ''; busy.value = true
    try {
      if (nameDlg.value.kind === 'network') await dockerNetworkCreate(rawOf(props.asset), name)
      else await dockerVolumeCreate(rawOf(props.asset), name)
      nameDlg.value.open = false; nameDlg.value.name = ''
      await loadAll()
      notice.value = $t('已新建') + (nameDlg.value.kind === 'network' ? $t('网络 ') : $t('数据卷 ')) + name
    } catch (e) { fail(e) } finally { busy.value = false }
  }
  function addNetwork() {
    if (real.value) { nameDlg.value = { open: true, kind: 'network', title: $t('新建网络'), name: '' }; return }
    const n = networks.value.length + 1
    networks.value.push({ name: 'net-' + n, id: Math.random().toString(16).slice(2, 14), driver: 'bridge', scope: 'local', subnet: '172.' + (18 + n) + '.0.0/16', gateway: '172.' + (18 + n) + '.0.1', ipv6: false, containers: 0 })
    notice.value = $t('已新建网络 net-') + n + $t('（模拟）')
  }
  function removeNetwork(n) {
    if (real.value) {
      ask($t('确认删除网络'), $t('确认删除网络[') + n.name + $t(']吗'), true, async () => {
        errMsg.value = ''; busy.value = true
        try { await dockerNetworkRemove(rawOf(props.asset), n.fullId || n.id); await loadAll(); notice.value = $t('已删除网络 ') + n.name }
        catch (e) { fail(e) } finally { busy.value = false }
      })
      return
    }
    networks.value = networks.value.filter(x => x.id !== n.id); notice.value = $t('已删除网络 ') + n.name + $t('（模拟）')
  }
  function addVolume() {
    if (real.value) { nameDlg.value = { open: true, kind: 'volume', title: $t('新建数据卷'), name: '' }; return }
    const n = 'vol-' + (volumes.value.length + 1)
    volumes.value.push({ name: n, driver: 'local', mountpoint: '/var/lib/docker/volumes/' + n + '/_data', size: '0 B', containers: '-', created: '2026-12-20' })
    notice.value = $t('已新建数据卷 ') + n + $t('（模拟）')
  }
  function removeVolume(v) {
    if (real.value) {
      ask($t('确认删除数据卷'), $t('确认删除数据卷[') + v.name + $t(']吗（卷内数据一并删除）'), true, async () => {
        errMsg.value = ''; busy.value = true
        try { await dockerVolumeRemove(rawOf(props.asset), v.name); await loadAll(); notice.value = $t('已删除数据卷 ') + v.name }
        catch (e) { fail(e) } finally { busy.value = false }
      })
      return
    }
    volumes.value = volumes.value.filter(x => x.name !== v.name); notice.value = $t('已删除数据卷 ') + v.name + $t('（模拟）')
  }
  return { confirmOpen, confirmTitle, confirmText, confirmDanger, ask, doConfirm, act, batchAction, askRemove, pullOpen, pullName, pullRegistry, doPull, repullImage, removeImage, inspectNetwork, nameDlg, doCreateNamed, addNetwork, removeNetwork, addVolume, removeVolume }
}
