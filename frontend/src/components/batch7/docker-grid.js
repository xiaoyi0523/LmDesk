// DockerView Canvas 列表网格列定义（参考实现 AdvancedTable row-height 35 / 表头 30；
// 原 DockerView.vue 内联拆出，数值逐字保留）。
import { computed } from 'vue'
import { t as $t } from '../../locales/index.js'
import { isAbnormalContainer } from '../ai-inline/ai-rules.js'

export function useDockerGrid({ sorted, tab, filteredContainers, filteredImages, filteredVolumes, filteredNetworks, checked, selectedImage, selRow, relatedCount, openMenu, ctxActionImage, rowClick, openContainerDetail, openImageDetail, openVolumeBrowse, inspectNetwork, diagnoseContainer }) {
  const STATE_CHIP = { running: ['#E2F4E9', '#2E9E5B'], exited: ['#FBE7E7', '#D64545'],
    paused: ['#FBF0DC', '#C47B12'], restarting: ['#E3EEFC', '#3671E8'], created: ['#E3EEFC', '#3671E8'] }
  const greyChip = t => t === '-' || t == null ? { text: '-', muted: true }
    : { text: t, chip: { bg: 'rgba(120,120,120,.14)', fg: 'var(--text-2)', h: 22, pad: 8 } }
  const dockerGridRows = computed(() => sorted(
    tab.value === 'containers' ? filteredContainers.value
    : tab.value === 'images' ? filteredImages.value
    : tab.value === 'volumes' ? filteredVolumes.value : filteredNetworks.value))
  const dockerSelIdx = computed(() => dockerGridRows.value.map((r, i) =>
    (tab.value === 'containers' ? checked.value.has(r.id)
     : tab.value === 'images' ? selectedImage.value === r : selRow.value === r) ? i : -1).filter(i => i >= 0))
  const dockerGridCols = computed(() => {
    if (tab.value === 'containers') return [
      { key: 'name', title: $t('名称'), width: 180 },
      { key: 'id', title: 'Id', width: 150, mono: true, format: c => ({ text: c.id.slice(0, 10) + '…', muted: true, icons: [{ name: 'mdi-content-copy', size: 13 }] }) },
      { key: 'image', title: $t('镜像'), width: 190, align: 'center', mono: true, format: c => ({ text: c.image, underline: true }) },
      { key: 'cpu', align: 'center', title: 'CPU', width: 80, mono: true },
      { key: 'mem', title: $t('内存'), width: 90, mono: true },
      { key: 'state', title: $t('状态'), width: 110, align: 'center', format: c => { const ch = STATE_CHIP[c.state] || ['#EEE', '#999']
          return { text: c.state, chip: { bg: ch[0], fg: ch[1], h: 22, pad: 10, mono: false } } } },
      { key: 'ip', title: 'IP', width: 130, align: 'center', sortable: false, format: c => greyChip(c.ip) },
      { key: 'ports', title: $t('端口'), width: 170, align: 'center', sortable: false, format: c => greyChip(c.ports === '-' ? '-' : (c.ports.includes('/') ? c.ports : 'tcp/' + c.ports)) },
      { key: 'status', title: $t('运行状态'), width: 190, sortable: false, format: c => ({ text: c.status, muted: true, icons: isAbnormalContainer(c) ? [{ name: 'mdi-creation-outline', size: 14 }] : [] }) },
      { key: 'created', title: $t('创建时间'), width: 150, sortable: false, mono: true, format: c => ({ text: c.created, muted: true }) },
      { key: 'op', title: $t('操作'), width: 60, sortable: false, format: () => ({ text: '', icons: [{ name: 'mdi-dots-horizontal', size: 15 }] }) },
    ]
    if (tab.value === 'images') return [
      { key: 'repo', title: $t('名称'), mono: true, bold: true, format: im => ({ text: im.repo + ':' + im.tag, bold: true }) },
      { key: 'id', title: 'Id', mono: true, format: im => ({ text: 'sha256:' + (im.fullId || im.id).replace(/^sha256:/, '').slice(0, 26) + '…', muted: true }) },
      { key: 'containers', title: $t('容器'), width: 180, format: im => ({ text: relatedCount(im), muted: true }) },
      { key: 'size', title: $t('镜像大小'), width: 170, mono: true },
      { key: 'created', title: $t('创建时间'), width: 180, sortable: false, mono: true, format: im => ({ text: im.created, muted: true }) },
    ]
    if (tab.value === 'volumes') return [
      { key: 'name', title: $t('名称'), bold: true },
      { key: 'mountpoint', title: $t('挂载点'), mono: true, format: v => ({ text: v.mountpoint, muted: true, icons: [{ name: 'mdi-content-copy', size: 13 }] }) },
      { key: 'containers', title: $t('容器'), width: 150, format: v => ({ text: String(v.containers), muted: true }) },
      { key: 'scope', title: 'Scope', width: 150, format: v => ({ text: v.scope || 'local' }) },
      { key: 'driver', title: 'Driver', width: 170 },
      { key: 'created', title: $t('创建时间'), width: 180, sortable: false, mono: true, format: v => ({ text: v.created, muted: true }) },
    ]
    return [
      { key: 'name', title: $t('名称'), bold: true },
      { key: 'id', title: 'Id', mono: true, format: n => ({ text: (n.fullId || n.id).slice(0, 34) + '…', muted: true }) },
      { key: 'containers', title: $t('容器'), width: 150, format: n => ({ text: String(n.containers), muted: true }) },
      { key: 'driver', title: 'Driver', width: 150 },
      { key: 'scope', title: 'Scope', width: 150 },
      { key: 'ipv6', title: $t('开启IPV6'), width: 140, sortable: false, format: n => ({ text: n.ipv6 ? $t('是') : $t('否') }) },
      { key: 'created', title: $t('创建时间'), width: 180, sortable: false, mono: true, format: n => ({ text: n.created || '-', muted: true }) },
    ]
  })
  function onDockerRowClick(r, i, e, ci) {
    if (tab.value === 'containers' && ci === 10) { openMenu(e, 'containers', r); return }
    if (tab.value === 'containers' && ci === 8 && isAbnormalContainer(r)) { diagnoseContainer?.(r); return }
    if (tab.value === 'containers' && ci === 2) { ctxActionImage(r); return }
    rowClick(e, tab.value, r)
  }
  function onDockerRowDblClick(r) {
    if (tab.value === 'containers') openContainerDetail(r)
    else if (tab.value === 'images') openImageDetail(r)
    else if (tab.value === 'volumes') openVolumeBrowse(r)
    else inspectNetwork(r)
  }
  return { dockerGridRows, dockerSelIdx, dockerGridCols, onDockerRowClick, onDockerRowDblClick }
}
