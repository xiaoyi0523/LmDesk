// DockerView 容器/镜像详情摘要与分区（原 DockerView.vue 内联拆出，逻辑逐字保留）。
import { computed } from 'vue'
import { t as $t } from '../../locales/index.js'

export function useDockerDetail({ selected, selectedImage, real, statsInfo, fmtBytes, relatedCount }) {
  const summaryItems = computed(() => {
    if (!selected.value) return []
    if (real.value) {
      const c = selected.value, r = c.raw || {}
      const nets = Object.entries(r.NetworkSettings?.Networks || {}).map(([n, v]) => n + (v.IPAddress ? ' (' + v.IPAddress + ')' : '')).join(', ')
      const mounts = (r.Mounts || []).map(m => (m.Name || m.Source || '') + ' → ' + (m.Destination || '')).join(', ')
      const labels = Object.entries(r.Labels || {}).map(([k, v]) => k + '=' + v).join(', ')
      return [
        { label: $t('镜像'), value: c.image }, { label: $t('状态'), value: c.state + ' · ' + c.status },
        { label: 'CPU', value: statsInfo.value ? statsInfo.value.cpuPct + '%' : $t('-（趋势页刷新 stats）') },
        { label: $t('内存'), value: statsInfo.value ? fmtBytes(statsInfo.value.memUsed) + ' / ' + fmtBytes(statsInfo.value.memLimit) : '-' },
        { label: $t('网络累计'), value: statsInfo.value ? '↓' + fmtBytes(statsInfo.value.netRx) + ' ↑' + fmtBytes(statsInfo.value.netTx) : '-' },
        { label: $t('创建时间'), value: c.created }, { label: $t('命令'), value: r.Command || '-' },
        { label: $t('网络'), value: nets || '-' }, { label: 'IP', value: c.ip },
        { label: $t('映射端口'), value: c.ports }, { label: $t('挂载'), value: mounts || '-' },
        { label: $t('标签'), value: labels || '-' }, { label: 'Id', value: c.id.slice(0, 12) },
      ]
    }
    return [
    { label: $t('镜像'), value: selected.value.image }, { label: $t('状态'), value: selected.value.state },
    { label: $t('创建时间'), value: selected.value.created }, { label: $t('启动时间'), value: '2026-12-20 08:12:44' },
    { label: $t('网络模式'), value: 'lmdesk-net' }, { label: $t('IP / 网关'), value: selected.value.ip + ' / 172.18.0.1' },
    { label: $t('映射端口'), value: selected.value.ports }, { label: $t('入口命令'), value: '["/docker-entrypoint.sh"]' },
    { label: $t('重启策略'), value: 'unless-stopped' }, { label: $t('特权模式'), value: $t('否') },
    { label: $t('挂载'), value: '/data → mysql-data' }, { label: $t('环境变量'), value: $t('TZ=Asia/Shanghai 等 6 项') },
    { label: $t('标签'), value: 'com.docker.compose.project=lmdesk' }, { label: $t('域名'), value: '-' },
    ]
  })
  const imageSummaryItems = computed(() => {
    const im = selectedImage.value; if (!im) return []
    if (real.value) {
      const r = im.raw || {}
      const labels = Object.entries(r.Labels || {}).map(([k, v]) => k + '=' + v).join(', ')
      return [
        { label: $t('标签'), value: (r.RepoTags || []).join(', ') || '-' },
        { label: $t('摘要'), value: (r.RepoDigests || []).join(', ') || '-' },
        { label: $t('镜像大小'), value: im.size }, { label: $t('创建时间'), value: im.created },
        { label: $t('关联容器'), value: relatedCount(im) }, { label: 'Labels', value: labels || '-' },
      ]
    }
    return [
      { label: $t('入口命令'), value: '["/docker-entrypoint.sh"]' }, { label: $t('数据卷'), value: '/data' },
      { label: $t('镜像层'), value: $t('7 层') }, { label: $t('备注'), value: '-' },
      { label: 'Author', value: '-' }, { label: 'Parent', value: 'sha256:9f31ac…' },
    ]
  })
  const cpuTrend = [12, 18, 15, 26, 22, 34, 28, 41, 36, 30, 24, 38, 44, 32, 27, 21, 29, 35, 25, 19]
  const memTrend = [30, 32, 31, 34, 36, 35, 38, 40, 39, 41, 40, 42, 44, 43, 42, 41, 40, 39, 38, 40]
  const inspectJson = computed(() => !selected.value ? '' : real.value ? JSON.stringify(selected.value.raw || {}, null, 2) : JSON.stringify({
    Id: selected.value.id, Name: '/' + selected.value.name, Image: selected.value.image,
    State: { Status: selected.value.state, Running: selected.value.state === 'running', Pid: 12840 },
    HostConfig: { NetworkMode: 'lmdesk-net', RestartPolicy: { Name: 'unless-stopped' }, Privileged: false },
    NetworkSettings: { IPAddress: selected.value.ip, Gateway: '172.18.0.1', Ports: { '80/tcp': [{ HostPort: '80' }] } },
  }, null, 2))

  const detailLeft = computed(() => {
    const c = selected.value; if (!c) return []
    const r = c.raw || {}
    return [
      { label: $t('内存'), value: real.value ? (statsInfo.value ? fmtBytes(statsInfo.value.memUsed) : '-') : c.mem },
      { label: $t('创建时间'), value: c.created },
      { label: $t('启动时间'), value: real.value ? '-' : '2026-12-20 08:12:44' },
      { label: 'CMD', value: r.Command || '-' },
      { label: $t('网络模式'), value: real.value ? (Object.keys(r.NetworkSettings?.Networks || {}).join(', ') || '-') : 'lmdesk-net' },
    ]
  })
  const detailRight = computed(() => {
    const c = selected.value; if (!c) return []
    return [
      { label: 'CPU', value: real.value ? (statsInfo.value ? statsInfo.value.cpuPct + '%' : '-') : c.cpu },
      { label: $t('镜像'), value: c.image, link: true },
      { label: $t('重启策略'), value: real.value ? '-' : 'unless-stopped' },
      { label: $t('入口命令'), value: real.value ? '-' : '["/docker-entrypoint.sh"]' },
      { label: $t('特权模式'), value: $t('否') },
    ]
  })
  const detailSections = computed(() => {
    const c = selected.value; if (!c) return []
    const r = c.raw || {}
    const mounts = (r.Mounts || []).map(m => (m.Name || m.Source || '') + ' → ' + (m.Destination || '')).join(', ')
    const labels = Object.entries(r.Labels || {}).map(([k, v]) => k + '=' + v).join(', ')
    const nets = Object.entries(r.NetworkSettings?.Networks || {}).map(([n, v]) => n + (v.IPAddress ? ' (' + v.IPAddress + ')' : '')).join(', ')
    return [
      { label: $t('映射端口'), value: c.ports === '-' ? '' : c.ports },
      { label: $t('挂载'), value: real.value ? mounts : '/data → mysql-data' },
      { label: $t('环境变量'), value: real.value ? '' : $t('TZ=Asia/Shanghai 等 6 项') },
      { label: $t('标签'), value: real.value ? labels : 'com.docker.compose.project=lmdesk' },
      { label: $t('网络'), value: real.value ? nets : 'lmdesk-net (' + c.ip + ')' },
    ]
  })
  const imageLeft = computed(() => {
    const im = selectedImage.value; if (!im) return []
    return [
      { label: '-', value: im.size }, { label: $t('创建时间'), value: im.created },
      { label: $t('标签'), value: im.repo + ':' + im.tag }, { label: 'CMD', value: '-' },
      { label: $t('关联容器'), value: relatedCount(im) },
    ]
  })
  const imageRight = computed(() => [
    { label: $t('备注'), value: '-' }, { label: 'Parent', value: real.value ? '-' : 'sha256:9f31ac…' },
    { label: $t('入口命令'), value: real.value ? '-' : '["/docker-entrypoint.sh"]' }, { label: 'Author', value: '-' },
  ])
  const imageSections = computed(() => [
    { label: $t('映射端口'), value: '' }, { label: $t('数据卷'), value: real.value ? '' : '/data' },
    { label: $t('环境变量'), value: '' }, { label: $t('镜像层'), value: real.value ? '' : $t('7 层') },
  ])
  return { summaryItems, imageSummaryItems, cpuTrend, memTrend, inspectJson, detailLeft, detailRight, detailSections, imageLeft, imageRight, imageSections }
}
