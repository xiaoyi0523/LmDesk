// DockerView 浏览器模拟列表数据（由 DockerView.vue 内联拆出；真模式为空列表，
// 与原内联一致，返回的已是 ref）。
import { ref } from 'vue'
import { containers, images } from '../../mock/data.js'

export function mockDockerLists(isReal) {
  const extra = {
    'lmdesk-web': { id: 'a1b2c3d4e5f6a1b2c3d4e5f6', ip: '172.18.0.2', status: 'Up 2 days' },
    'order-api': { id: 'b2c3d4e5f6a1b2c3d4e5f6a1', ip: '172.18.0.3', status: 'Up 14 hours' },
    'mysql-main': { id: 'c3d4e5f6a1b2c3d4e5f6a1b2', ip: '172.18.0.4', status: 'Up 10 days (healthy)' },
    'redis-cache': { id: 'd4e5f6a1b2c3d4e5f6a1b2c3', ip: '172.18.0.5', status: 'Up 10 days' },
    'worker-1': { id: 'e5f6a1b2c3d4e5f6a1b2c3d4', ip: '-', status: 'Exited (0) 3 hours ago' },
    'worker-2': { id: 'f6a1b2c3d4e5f6a1b2c3d4e5', ip: '172.18.0.6', status: 'Up 14 hours' },
    'postgres-user': { id: 'a7b8c9d0e1f2a3b4c5d6e7f8', ip: '172.18.0.7', status: 'Up 9 days' },
    'mongo-goods': { id: 'b8c9d0e1f2a3b4c5d6e7f8a9', ip: '172.18.0.8', status: 'Up 8 days' },
    'es-search': { id: 'c9d0e1f2a3b4c5d6e7f8a9b0', ip: '172.18.0.9', status: 'Up 7 days' },
    'clickhouse': { id: 'd0e1f2a3b4c5d6e7f8a9b0c1', ip: '172.18.0.10', status: 'Up 6 days' },
    'minio': { id: 'e1f2a3b4c5d6e7f8a9b0c1d2', ip: '172.18.0.11', status: 'Up 5 days' },
    'prometheus': { id: 'f2a3b4c5d6e7f8a9b0c1d2e3', ip: '172.18.0.12', status: 'Up 4 days' },
    'grafana': { id: 'a3b4c5d6e7f8a9b0c1d2e3f4', ip: '172.18.0.13', status: 'Up 4 days' },
    'jaeger': { id: 'b4c5d6e7f8a9b0c1d2e3f4a5', ip: '-', status: 'Exited (0) 1 day ago' },
    'nginx-edge': { id: 'c5d6e7f8a9b0c1d2e3f4a5b6', ip: '172.18.0.14', status: 'Up 2 days' },
  }
  // 模拟容器必须有唯一 id：左侧树 nav.dockerContainer 靠它定位，缺 id 时 find(undefined) 会命中第一个无 id 项，表现为点了没反应
  const containerList = ref(containers.map((c, i) => ({
    ...c, state: c.status, id: 'mock-ctr-' + (i + 1), ip: '172.18.0.' + (i + 2),
    status: c.status === 'running' ? 'Up' : 'Exited',
    ...extra[c.name],
    // 模拟 inspect 字段（异常退出展示用，浏览器模拟数据）
    raw: c.name === 'worker-1' ? { RestartCount: 3, State: {
      Status: 'exited', ExitCode: 137, OOMKilled: true, Error: '',
      StartedAt: '2026-12-26T08:00:00Z', FinishedAt: '2026-12-26T11:00:00Z' } }
      : undefined,
  })))
  const imageList = ref(isReal ? [] : images.map(i => ({ ...i })).concat([
    { repo: 'order-worker', tag: '2.1.6', id: 'e5f6a1b2c3d4', size: '244 MB', created: '2026-12-19 08:20' },
    { repo: 'postgres', tag: '16-alpine', id: 'f6a1b2c3d4e5', size: '268 MB', created: '2026-11-08 05:46' },
  ]))
  const networks = ref(isReal ? [] : [
    { name: 'bridge', id: 'a1b2c3d4e5f6', driver: 'bridge', scope: 'local', subnet: '172.17.0.0/16', gateway: '172.17.0.1', ipv6: false, containers: 0, created: '2026-12-01 09:00' },
    { name: 'lmdesk-net', id: 'b2c3d4e5f6a1', driver: 'bridge', scope: 'local', subnet: '172.18.0.0/16', gateway: '172.18.0.1', ipv6: false, containers: 4, created: '2026-12-02 09:00' },
    { name: 'host', id: 'c3d4e5f6a1b2', driver: 'host', scope: 'local', subnet: '-', gateway: '-', ipv6: false, containers: 0, created: '2026-12-01 09:00' },
    { name: 'none', id: 'd4e5f6a1b2c3', driver: 'null', scope: 'local', subnet: '-', gateway: '-', ipv6: false, containers: 0, created: '2026-12-01 09:00' },
  ])
  const volumes = ref(isReal ? [] : [
    { name: 'mysql-data', driver: 'local', mountpoint: '/var/lib/docker/volumes/mysql-data/_data', size: '2.4 GB', containers: 'mysql-main', created: '2026-12-10 10:00', scope: 'local' },
    { name: 'redis-data', driver: 'local', mountpoint: '/var/lib/docker/volumes/redis-data/_data', size: '128 MB', containers: 'redis-cache', created: '2026-12-10 10:00', scope: 'local' },
    { name: 'lmdesk-uploads', driver: 'local', mountpoint: '/var/lib/docker/volumes/lmdesk-uploads/_data', size: '856 MB', containers: 'order-api', created: '2026-12-18 10:00', scope: 'local' },
  ])
  return { containerList, imageList, networks, volumes }
}
