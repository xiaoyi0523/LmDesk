// DockerView 面板树/面包屑同步（由 DockerView.vue 内联 emitState 拆出，
// 闭包依赖经 ctx 传入，事件与载荷不变）。
export function emitDockerState({ props, eff, containerList, imageList, volumes, networks,
  tab, mode, containersExpanded, catExpanded, selected, selectedImage, selRow, catMenu,
  dockerMenus, catLabel }) {
    if (!props.asset?.id) return
    const name = eff.value.name
    const rows = []
    rows.push({ key: 'cat-containers', label: 'Containers', icon: 'mdi-cube-outline', color: '#2496ED', depth: 1,
      count: containerList.value.length, countOn: tab.value === 'containers' && mode.value === 'list',
      current: tab.value === 'containers' && mode.value === 'list', hasChildren: true, expanded: containersExpanded.value,
      nav: { dockerCat: 'containers' } })
    if (containersExpanded.value) for (const c of containerList.value) {
      const cid = c.id || c.name
      rows.push({ key: 'cont-' + cid, label: c.name, icon: 'mdi-cube-outline', color: '#2496ED', depth: 2,
        dot: c.state === 'running' ? '#2E9E5B' : c.state === 'paused' ? '#E8B93C' : '#D64545',
        current: mode.value === 'detail' && selected.value?.id === c.id, nav: { dockerContainer: cid } })
    }
    for (const [key, label, icon, count, list] of [
      ['images', 'Images', 'mdi-layers-outline', imageList.value.length, imageList.value],
      ['volumes', 'Volumes', 'mdi-harddisk', volumes.value.length, volumes.value],
      ['networks', 'Networks', 'mdi-lan', networks.value.length, networks.value],
    ]) {
      const expanded = catExpanded[key].value
      rows.push({ key: 'cat-' + key, label, icon, color: '#2496ED', depth: 1, count,
        countOn: tab.value === key && mode.value === 'list', current: tab.value === key && mode.value === 'list',
        hasChildren: true, expanded, menuItems: catMenu, nav: { dockerCat: key } })
      if (!expanded) continue
      if (key === 'images') for (const im of list) {
        const iid = im.id || (im.repo + ':' + im.tag)
        rows.push({ key: 'img-' + iid, label: im.repo + ':' + im.tag, icon: 'mdi-layers-outline', color: '#2496ED', depth: 2,
          current: mode.value === 'image' && (selectedImage.value?.id === im.id || selectedImage.value?.repo + ':' + selectedImage.value?.tag === im.repo + ':' + im.tag),
          menuItems: dockerMenus.images, nav: { dockerImage: iid } })
      } else if (key === 'volumes') for (const v of list) {
        rows.push({ key: 'vol-' + v.name, label: v.name, icon: 'mdi-harddisk', color: '#2496ED', depth: 2,
          current: tab.value === 'volumes' && mode.value === 'list' && selRow.value?.name === v.name,
          menuItems: dockerMenus.volumes, nav: { dockerVolume: v.name } })
      } else for (const n of list) {
        const nid = n.id || n.name
        rows.push({ key: 'net-' + nid, label: n.name, icon: 'mdi-lan', color: '#2496ED', depth: 2,
          current: tab.value === 'networks' && mode.value === 'list' && (selRow.value?.id === n.id || selRow.value?.name === n.name),
          menuItems: dockerMenus.networks, nav: { dockerNetwork: nid } })
      }
    }
    const label = mode.value === 'detail' && selected.value ? selected.value.name
      : mode.value === 'image' && selectedImage.value ? selectedImage.value.repo + ':' + selectedImage.value.tag : null
    dispatchEvent(new CustomEvent('lmdesk:db-state', { detail: {
      assetId: props.asset.id, backToList: true, treeRows: rows,
      breadcrumb: [{ icon: 'mdi-docker', label: name },
        mode.value === 'detail' && selected.value ? { icon: 'mdi-cube-outline', label: selected.value.name }
        : mode.value === 'image' && selectedImage.value ? { icon: 'mdi-layers-outline', label: selectedImage.value.repo + ':' + selectedImage.value.tag }
        : { icon: 'mdi-cube-outline', label: catLabel[tab.value] || 'Containers' }],
      tabLabel: label, tabHidden: mode.value === 'list',
    } }))
}
