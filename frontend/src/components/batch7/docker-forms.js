// DockerView 表单弹窗：提交镜像/标签/推送/导出导入/创建容器、清理、数据卷浏览
// （原 DockerView.vue 内联拆出，逻辑逐字保留）。
import { ref } from 'vue'
import { friendlyError } from '../../utils/errors.js'
import { rawOf } from '../../api/real.js'
import { dockerContainerCommit, dockerImageTag, dockerImagePush, dockerImageExport, dockerImageImport,
  dockerPruneImages, dockerPruneVolumes, dockerContainerCreateStart, dockerVolumeBrowse } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'

export function useDockerForms({ props, real, errMsg, busy, notice, selected, selectedImage, loadAll, fail, sim, fmtBytes, tab }) {
  const pruneOpen = ref(false); const pruneVolOpen = ref(false); const pruneVolAll = ref(false)
  const composeOpen = ref(false)
  const formDlg = ref({ open: false, kind: '', title: '', repo: '', tag: '', comment: '', author: '', pause: true,
    image: '', server: '', username: '', password: '', path: '', name: '', ports: '', env: '', volumes: '', command: '', restart: 'no' })
  const volDlg = ref({ open: false, name: '', path: '', mountpoint: '', via: '', entries: [], err: '', loading: false })
  function openForm(kind, title, patch = {}) {
    formDlg.value = { ...formDlg.value, open: true, kind, title, repo: '', tag: '', comment: '', author: '',
      image: '', server: '', username: '', password: '', path: '', name: '', ports: '', env: '', volumes: '', command: '', restart: 'no', ...patch }
  }
  function openCommit() {
    if (!selected.value) return
    openForm('commit', $t('保存容器为镜像 · ') + selected.value.name,
      { repo: selected.value.name, tag: 'latest', pause: true })
  }
  function openTag() {
    const im = selectedImage.value; if (!im) return
    openForm('tag', $t('添加新标签 · ') + im.repo + ':' + im.tag, { repo: im.repo === '<none>' ? '' : im.repo, tag: '' })
  }
  function openPush(im) {
    openForm('push', $t('推送镜像'), { image: im.repo === '<none>' ? im.fullId : im.repo + ':' + im.tag })
  }
  function openExport(im) {
    formDlg.value.targetImage = im
    openForm('export', $t('导出镜像 · ') + im.repo + ':' + im.tag,
      { path: (im.repo === '<none>' ? 'image' : im.repo.split('/').pop()) + '-' + im.tag + '.tar' })
    formDlg.value.targetImage = im
  }
  function openImport() { openForm('import', $t('导入镜像（docker load）'), { path: '' }) }
  function openCreateContainer(im) {
    openForm('create', $t('以镜像启动容器'), { image: im.repo === '<none>' ? im.fullId : im.repo + ':' + im.tag })
  }
  async function pickTarPath() {
    if (!real.value) { notice.value = $t('浏览器模拟：请直接填写路径'); return }
    try {
      const dlg = await import('@tauri-apps/plugin-dialog')
      const p = formDlg.value.kind === 'export'
        ? await dlg.save({ defaultPath: formDlg.value.path, filters: [{ name: 'Tar', extensions: ['tar'] }] })
        : await dlg.open({ multiple: false, filters: [{ name: 'Tar', extensions: ['tar'] }] })
      if (p) formDlg.value.path = p
    } catch (e) { fail(e) }
  }
  function splitCommand(text) {
    const out = []; let cur = '', quote = null
    for (const ch of text.trim()) {
      if (quote) { if (ch === quote) quote = null; else cur += ch }
      else if (ch === '"' || ch === "'") quote = ch
      else if (/\s/.test(ch)) { if (cur) { out.push(cur); cur = '' } }
      else cur += ch
    }
    if (cur) out.push(cur)
    return out
  }
  const lines = (t) => t.split('\n').map(x => x.trim()).filter(Boolean)
  async function submitFormDlg() {
    const d = formDlg.value
    if (!real.value) { d.open = false; sim(d.title); return }
    errMsg.value = ''; busy.value = true
    try {
      const raw = rawOf(props.asset)
      if (d.kind === 'commit') {
        const r = await dockerContainerCommit(raw, selected.value.id, d.repo.trim(), d.tag.trim(), d.comment, d.author, d.pause)
        notice.value = $t('已保存为镜像 ') + (r?.image || d.repo + ':' + d.tag)
      } else if (d.kind === 'tag') {
        const im = selectedImage.value
        await dockerImageTag(raw, im.repo === '<none>' ? im.fullId : im.repo + ':' + im.tag, d.repo.trim(), d.tag.trim())
        notice.value = $t('已添加标签 ') + d.repo.trim() + ':' + (d.tag.trim() || 'latest')
      } else if (d.kind === 'push') {
        const auth = d.username.trim() ? { username: d.username.trim(), password: d.password,
          server_address: d.server.trim() || null, email: null, identity_token: null } : null
        const r = await dockerImagePush(raw, d.image.trim(), auth)
        notice.value = $t('推送完成 ') + d.image.trim() + (r?.status ? ' · ' + r.status : '')
        d.password = ''
      } else if (d.kind === 'export') {
        const im = d.targetImage
        const n = await dockerImageExport(raw, im.repo === '<none>' ? im.fullId : im.repo + ':' + im.tag, d.path.trim())
        notice.value = $t('已导出镜像到 ') + d.path.trim() + '（' + fmtBytes(n) + '）'
      } else if (d.kind === 'import') {
        const r = await dockerImageImport(raw, d.path.trim())
        notice.value = $t('导入完成') + (r?.stream ? ' · ' + String(r.stream).trim() : '')
      } else if (d.kind === 'create') {
        const r = await dockerContainerCreateStart(raw, {
          image: d.image.trim(), name: d.name.trim() || null,
          ports: lines(d.ports), env: lines(d.env), volumes: lines(d.volumes),
          command: splitCommand(d.command), restart_policy: d.restart,
        })
        notice.value = $t('容器已创建并启动 ') + String(r?.id || '').slice(0, 12)
        tab.value = 'containers'
      }
      d.open = false
      await loadAll()
    } catch (e) { fail(e) } finally { busy.value = false }
  }
  async function doPruneImages() {
    if (!real.value) { pruneOpen.value = false; sim($t('清除未使用镜像')); return }
    errMsg.value = ''; busy.value = true
    try {
      const r = await dockerPruneImages(rawOf(props.asset), true)
      pruneOpen.value = false
      notice.value = $t('已清除未使用镜像 ') + (r?.ImagesDeleted?.length || 0) + $t(' 个，释放 ') + fmtBytes(r?.SpaceReclaimed || 0)
      await loadAll()
    } catch (e) { fail(e) } finally { busy.value = false }
  }
  async function doPruneVolumes() {
    if (!real.value) { pruneVolOpen.value = false; sim($t('清除未使用数据卷')); return }
    errMsg.value = ''; busy.value = true
    try {
      const r = await dockerPruneVolumes(rawOf(props.asset), pruneVolAll.value)
      pruneVolOpen.value = false
      notice.value = $t('已清除未使用数据卷 ') + (r?.VolumesDeleted?.length || 0) + $t(' 个，释放 ') + fmtBytes(r?.SpaceReclaimed || 0)
      await loadAll()
    } catch (e) { fail(e) } finally { busy.value = false }
  }
  async function browseVolume(path) {
    volDlg.value.path = path; volDlg.value.err = ''
    if (!real.value) {
      volDlg.value.entries = path
        ? [{ name: 'data.db', dir: false, size: 1048576 }, { name: 'wal', dir: true, size: null }]
        : [{ name: 'mysql', dir: true, size: null }, { name: 'ibdata1', dir: false, size: 125829120 }, { name: 'auto.cnf', dir: false, size: 56 }]
      volDlg.value.via = $t('模拟')
      return
    }
    volDlg.value.loading = true
    try {
      const r = await dockerVolumeBrowse(rawOf(props.asset), volDlg.value.name, path)
      volDlg.value.entries = r?.entries || []
      volDlg.value.mountpoint = r?.mountpoint || ''
      volDlg.value.via = r?.via || ''
    } catch (e) { volDlg.value.err = friendlyError(e); volDlg.value.entries = [] }
    finally { volDlg.value.loading = false }
  }
  function openVolumeBrowse(v) {
    volDlg.value = { open: true, name: v.name, path: '', mountpoint: v.mountpoint || '', via: '', entries: [], err: '', loading: false }
    browseVolume('')
  }
  return { pruneOpen, pruneVolOpen, pruneVolAll, composeOpen, formDlg, volDlg, openCommit, openTag, openPush, openExport, openImport, openCreateContainer, pickTarPath, submitFormDlg, doPruneImages, doPruneVolumes, browseVolume, openVolumeBrowse }
}
