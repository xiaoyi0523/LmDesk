// DockerView 数据映射与全量加载：容器/镜像/网络/数据卷原始对象转视图模型
// （原 DockerView.vue 内联拆出，逻辑逐字保留）。
import { rawOf } from '../../api/real.js'
import { dockerContainers, dockerImages, dockerNetworks, dockerVolumes } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'

export function useDockerData({ props, real, busy, errMsg, containerList, imageList, networks, volumes, selected, selectedImage }) {
  const fmtBytes = (n) => n == null || isNaN(n) || n < 0 ? '-' : n < 1024 ? n + ' B' : n < 1048576 ? (n / 1024).toFixed(1) + ' KB' : n < 1073741824 ? (n / 1048576).toFixed(1) + ' MB' : (n / 1073741824).toFixed(2) + ' GB'
  const fmtTime = (v) => {
    if (!v) return '-'
    const d = typeof v === 'number' ? new Date(v * 1000) : new Date(v)
    return isNaN(d) ? String(v) : d.toLocaleString('zh-CN', { hour12: false })
  }
  function mapContainer(c) {
    const ports = [...new Set((c.Ports || []).map(p => p.PublicPort ? p.PublicPort + ':' + p.PrivatePort + '/' + (p.Type || 'tcp') : p.PrivatePort + '/' + (p.Type || 'tcp')))]
    const nets = Object.values(c.NetworkSettings?.Networks || {})
    return {
      id: c.Id || '', name: (c.Names?.[0] || c.Id?.slice(0, 12) || '-').replace(/^\//, ''),
      image: c.Image || '-', state: typeof c.State === 'string' ? c.State : (c.State?.Status || '-'),
      status: c.Status || '-', ports: ports.join(', ') || '-', ip: nets.find(n => n.IPAddress)?.IPAddress || '-',
      cpu: '-', mem: '-', created: fmtTime(c.Created), raw: c,
    }
  }
  function mapImage(im) {
    const ref = (im.RepoTags || []).find(t => t && t !== '<none>:<none>') || (im.RepoDigests?.[0]) || '<none>:<none>'
    const at = ref.indexOf('@'); const namePart = at >= 0 ? ref.slice(0, at) : ref
    const colon = namePart.lastIndexOf(':'); const slash = namePart.lastIndexOf('/')
    const repo = colon > slash ? namePart.slice(0, colon) : namePart
    const tag = at >= 0 ? ref.slice(at + 1, at + 19) : colon > slash ? namePart.slice(colon + 1) : 'latest'
    return { repo, tag, id: String(im.Id || '').replace(/^sha256:/, '').slice(0, 12), fullId: im.Id || '', size: fmtBytes(im.Size), created: fmtTime(im.Created).slice(0, 10), raw: im }
  }
  function mapNetwork(n) {
    const cfg = n.IPAM?.Config?.[0] || {}
    return { name: n.Name || '-', id: String(n.Id || '').slice(0, 12), fullId: n.Id || '', driver: n.Driver || '-', scope: n.Scope || '-',
      subnet: cfg.Subnet || '-', gateway: cfg.Gateway || '-', ipv6: !!n.EnableIPv6,
      containers: Object.keys(n.Containers || {}).length, raw: n }
  }
  function mapVolume(v) {
    return { name: v.Name || '-', driver: v.Driver || '-', mountpoint: v.Mountpoint || '-',
      size: fmtBytes(v.UsageData?.Size), containers: v.UsageData?.RefCount ?? '-', created: fmtTime(v.CreatedAt).slice(0, 10), raw: v }
  }
  async function loadAll(keepSelection = true) {
    if (!real.value) return
    busy.value = true; errMsg.value = ''
    const raw = rawOf(props.asset)
    const [cs, ims, ns, vs] = await Promise.allSettled([dockerContainers(raw), dockerImages(raw), dockerNetworks(raw), dockerVolumes(raw)])
    const errs = []
    if (cs.status === 'fulfilled') containerList.value = (Array.isArray(cs.value) ? cs.value : []).map(mapContainer)
    else { containerList.value = []; errs.push($t('容器：') + (cs.reason?.message || cs.reason)) }
    if (ims.status === 'fulfilled') imageList.value = (Array.isArray(ims.value) ? ims.value : []).map(mapImage)
    else { imageList.value = []; errs.push($t('镜像：') + (ims.reason?.message || ims.reason)) }
    if (ns.status === 'fulfilled') networks.value = (Array.isArray(ns.value) ? ns.value : []).map(mapNetwork)
    else { networks.value = []; errs.push($t('网络：') + (ns.reason?.message || ns.reason)) }
    if (vs.status === 'fulfilled') {
      const list = Array.isArray(vs.value) ? vs.value : (vs.value?.Volumes || [])
      volumes.value = list.map(mapVolume)
    } else { volumes.value = []; errs.push($t('数据卷：') + (vs.reason?.message || vs.reason)) }
    if (keepSelection && selected.value) selected.value = containerList.value.find(c => c.id === selected.value.id) || null
    if (selectedImage.value) selectedImage.value = imageList.value.find(i => i.fullId === selectedImage.value.fullId) || null
    busy.value = false
    if (errs.length) errMsg.value = $t('错误：') + errs.join('；')
  }
  return { fmtBytes, fmtTime, loadAll }
}
