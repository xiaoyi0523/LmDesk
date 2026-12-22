<template>
  <div class="docker-adv">
    <div class="seg">
      <button v-for="t in tabs" :key="t.key" :class="{ on: tab === t.key }" @click="tab = t.key">{{ t.label }}</button>
    </div>
    <div v-if="!real" class="muted note">{{ $t('Docker 高级管理需要真实 Docker 连接，预览模式不展示模拟数据') }}</div>
    <div v-if="err" class="err">{{ err }}</div>
    <div v-if="taskProgress" class="tools">
      <span class="muted">{{ taskProgress.phase }} {{ taskProgress.status }}
        {{ taskProgress.percent >= 0 ? Math.round(taskProgress.percent) + '%' : '' }}
        {{ taskProgress.total ? taskProgress.current + '/' + taskProgress.total : '' }}</span>
      <button class="lm-btn" @click="cancelCurrentTask">{{ $t('取消任务') }}</button>
    </div>
    <div v-if="notice" class="notice">{{ notice }}</div>

    <!-- DOCKER01 Compose 绑定 -->
    <template v-if="tab === 'compose'">
      <input v-model="composeFile" class="lm-input" :placeholder="$t('Compose 文件路径（本机）')">
      <button class="lm-btn primary" :disabled="isBusy('compose_binding') || !composeFile" @click="bindCompose">
        {{ $t('绑定到当前 Docker 实例') }}</button>
      <div v-if="binding" class="kv">
        <div><span>{{ $t('项目') }}</span><b>{{ binding.binding.project_name || '—' }}</b></div>
        <div><span>{{ $t('配置来源') }}</span><b class="mono">{{ binding.binding.compose_file }}</b></div>
        <div><span>{{ $t('执行目标') }}</span><b>{{ binding.binding.target_label }} · {{ binding.binding.asset_name }}</b></div>
        <div><span>{{ $t('服务') }}</span><b>{{ binding.services.join('、') || '—' }}</b></div>
      </div>
      <div class="muted small">
        {{ $t('执行 Compose 前会核对绑定连接，切换到其他 Docker 连接时阻止执行，避免误操作本地服务') }}
      </div>
      <button class="lm-btn" :disabled="isBusy('compose_check') || !binding" @click="checkBinding">{{ $t('核对绑定目标') }}</button>
    </template>

    <!-- DOCKER02/03 更新与资源限制 -->
    <template v-else-if="tab === 'update'">
      <input v-model="containerId" class="lm-input" :placeholder="$t('容器 ID 或名称')">
      <input v-model="newImage" class="lm-input" :placeholder="$t('新镜像（如 nginx:1.25）')">
      <div class="tools">
        <button class="lm-btn" :disabled="isBusy('update_diff') || !real || !containerId || !newImage" @click="updateDiff">
          {{ $t('更新前对比') }}</button>
        <button class="lm-btn primary" :disabled="isBusy('update_container') || !real || !containerId || !newImage" @click="updateContainer">
          {{ $t('可恢复更新') }}</button>
      </div>
      <div class="muted small">
        {{ $t('更新前保存旧配置，重建后健康检查；失败自动恢复原镜像与配置。数据卷不删除，但新版本迁移过的卷内数据不能自动回滚') }}
      </div>
      <div class="sec">{{ $t('资源限制与重启策略') }}</div>
      <div class="tools">
        <label>{{ $t('内存 MB（0 不限）') }}<input v-model.number="limits.memoryMb" type="number" class="lm-input num"></label>
        <label>{{ $t('CPU 核（0 不限）') }}<input v-model.number="limits.cpus" type="number" step="0.5" class="lm-input num"></label>
        <select v-model="limits.restart" class="lm-input">
          <option value="no">{{ $t('不自动重启') }}</option>
          <option value="always">{{ $t('总是重启') }}</option>
          <option value="unless-stopped">{{ $t('除非手动停止') }}</option>
          <option value="on-failure">{{ $t('失败时重启') }}</option>
        </select>
        <button class="lm-btn" :disabled="isBusy('container_snapshot') || !real || !containerId" @click="loadSnapshot">{{ $t('读取当前值') }}</button>
        <button class="lm-btn primary" :disabled="isBusy('resources_apply') || !real || !containerId" @click="applyLimits">{{ $t('应用并核对') }}</button>
      </div>
      <div class="muted small">{{ $t('CPU/内存/重启策略热生效无需重建；应用后以 inspect 实际值核对') }}</div>
      <pre v-if="updateResult" class="log mono">{{ updateResult }}</pre>
    </template>

    <!-- DOCKER04 构建与仓库 -->
    <template v-else-if="tab === 'build'">
      <textarea v-model="dockerfile" class="lm-input area mono" rows="8"
        placeholder="FROM busybox:latest&#10;CMD [&quot;sh&quot;]"></textarea>
      <div class="tools">
        <input v-model="buildTag" class="lm-input grow" :placeholder="$t('镜像标签（如 myapp:v1）')">
        <button class="lm-btn primary" :disabled="isBusy('long:build') || !real || !dockerfile.trim() || !buildTag" @click="buildImage">
          {{ $t('构建镜像') }}</button>
        <button class="lm-btn" :disabled="isBusy('image_digest') || !real || !buildTag" @click="imageDigest">{{ $t('查镜像摘要') }}</button>
      </div>
      <div class="muted small">
        {{ $t('私有仓库推送沿用镜像列表的推送入口（带仓库认证）；运行容器对应的镜像摘要可在更新对比中追溯') }}
      </div>
      <pre v-if="buildResult" class="log mono">{{ buildResult }}</pre>
    </template>

    <!-- DOCKER05 容器文件与多容器日志 -->
    <template v-else-if="tab === 'files'">
      <input v-model="fileContainerId" class="lm-input" :placeholder="$t('容器 ID 或名称')">
      <input v-model="containerPath" class="lm-input" :placeholder="$t('容器内绝对路径（如 /etc）')">
      <div class="tools">
        <button class="lm-btn primary" :disabled="isBusy('container_files') || !real || !fileContainerId || !containerPath" @click="listFiles">
          {{ $t('浏览文件') }}</button>
        <input v-model="localTar" class="lm-input grow" :placeholder="$t('下载保存为本机 tar 路径')">
        <button class="lm-btn" :disabled="isBusy('container_download') || !real || !localTar" @click="downloadFiles">{{ $t('下载') }}</button>
      </div>
      <div class="tools">
        <input v-model="localFile" class="lm-input grow" :placeholder="$t('本机待上传文件路径')">
        <button class="lm-btn" :disabled="isBusy('container_upload') || !real || !localFile" @click="uploadFile">{{ $t('上传到该目录') }}</button>
      </div>
      <div class="log mono">
        <div v-for="e in fileEntries" :key="e.name">{{ e.dir ? '📁' : '📄' }} {{ e.name }} <span class="muted">{{ e.size }} B</span></div>
        <div v-if="!fileEntries.length" class="muted">{{ $t('暂无文件清单') }}</div>
      </div>
      <div class="sec">{{ $t('多容器日志聚合') }}</div>
      <input v-model="logContainerIds" class="lm-input" :placeholder="$t('容器 ID，多个用逗号分隔')">
      <div class="tools">
        <input v-model="logKeyword" class="lm-input grow" :placeholder="$t('过滤关键词')">
        <button class="lm-btn primary" :disabled="isBusy('multi_logs') || !real || !logContainerIds" @click="multiLogs">
          {{ $t('聚合日志') }}</button>
      </div>
      <div class="log mono">
        <div v-for="(l, i) in logLines" :key="i">
          <span class="muted">{{ l.time }} [{{ shortId(l.source) }}]</span> {{ l.text }}
        </div>
      </div>
    </template>

    <!-- DOCKER06 数据卷备份恢复 -->
    <template v-else-if="tab === 'volumes'">
      <input v-model="volumeName" class="lm-input" :placeholder="$t('数据卷名')">
      <input v-model="volumeTar" class="lm-input" :placeholder="$t('备份 tar 本机路径')">
      <input v-model="helperImage" class="lm-input" :placeholder="$t('辅助镜像（默认 busybox:latest，须已存在）')">
      <div class="tools">
        <button class="lm-btn primary" :disabled="isBusy('long:volume_backup') || !real || !volumeName || !volumeTar" @click="backupVolume">
          {{ $t('备份数据卷') }}</button>
      </div>
      <input v-model="newVolumeName" class="lm-input" :placeholder="$t('恢复到的新卷名（不覆盖现有卷）')">
      <button class="lm-btn" :disabled="isBusy('long:volume_restore') || !real || !newVolumeName || !volumeTar" @click="restoreVolume">
        {{ $t('恢复到新卷并核对') }}</button>
      <div class="muted small">
        {{ $t('正在使用的卷会识别并给出一致性说明；数据库类卷建议停写后备份。恢复优先到新卷，原卷不动') }}
      </div>
      <button class="lm-btn" @click="cleanupHelpers">{{ $t('回收遗留 helper 容器') }}</button>
      <pre v-if="volumeResult" class="log mono">{{ volumeResult }}</pre>
    </template>

    <!-- DOCKER07 拓扑关系 -->
    <template v-else-if="tab === 'topology'">
      <button class="lm-btn primary" :disabled="isBusy('topology') || !real" @click="loadTopology">{{ $t('刷新拓扑') }}</button>
      <template v-for="(nodes, kind) in topologyGroups" :key="kind">
        <div class="sec">{{ kindLabel(kind) }}</div>
        <div v-for="n in nodes" :key="n.id" class="row-card" :class="{ on: selectedNode === n.id }"
          @click="selectNode(n)">
          <b>{{ n.label }}</b><span class="muted small">{{ n.detail }}</span>
        </div>
      </template>
      <div v-if="impact.length" class="sec">{{ $t('依赖与影响范围') }}</div>
      <div v-for="line in impact" :key="line" class="muted mono small">{{ line }}</div>
    </template>
  </div>
</template>
<script setup>
import { ref, computed, reactive } from 'vue'
import { isReal } from '../../api/real.js'
import { dockerRoadmap, groupTopology } from '../../api/roadmap-c.js'
import { dockerLongTask, dockerTaskCancel, onDockerTaskProgress, dockerCleanupHelpers } from '../../api/remote-ext.js'
import { rawOf } from '../../api/real.js'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ asset: { type: Object, default: null } })
const real = computed(() => isReal(props.asset))
const tab = ref('compose'), err = ref(''), notice = ref('')
// 每操作独立 busy：一个长任务不锁死其他操作
const busyOps = reactive(new Set())
const busy = computed(() => false)
const isBusy = (op) => busyOps.has(op)
const taskProgress = ref(null)
let currentTaskId = null
const tabs = computed(() => [
  { key: 'compose', label: 'Compose' }, { key: 'update', label: $t('更新与限额') },
  { key: 'build', label: $t('构建') }, { key: 'files', label: $t('文件与日志') },
  { key: 'volumes', label: $t('数据卷') }, { key: 'topology', label: $t('拓扑') },
])
async function call(action, payload = {}) {
  if (busyOps.has(action)) throw new Error('该操作正在执行')
  busyOps.add(action); err.value = ''
  try { return await dockerRoadmap(props.asset, action, payload) }
  catch (e) { err.value = String(e?.message || e); throw e }
  finally { busyOps.delete(action) }
}
// 长任务（构建/卷备份恢复）：统一进度 + 可取消
async function longTask(kind, payload) {
  const op = 'long:' + kind
  if (busyOps.has(op)) throw new Error('该操作正在执行')
  busyOps.add(op); err.value = ''
  const taskId = kind + '-' + Date.now()
  currentTaskId = taskId
  const unlisten = await onDockerTaskProgress((p) => {
    if (p.task_id === taskId) taskProgress.value = p.progress
  })
  try {
    return await dockerLongTask(rawOf(props.asset), taskId, kind, payload)
  } catch (e) { err.value = String(e?.message || e); throw e }
  finally {
    busyOps.delete(op); currentTaskId = null; taskProgress.value = null; unlisten?.()
  }
}
async function cancelCurrentTask() {
  if (currentTaskId) await dockerTaskCancel(currentTaskId)
}
async function cleanupHelpers() {
  const n = await call('cleanup_helpers').catch(() => null)
  if (n !== null && n !== undefined) notice.value = $t('已回收 {0} 个遗留 helper 容器', [n])
}
const shortId = id => String(id || '').slice(0, 12)

// DOCKER01
const composeFile = ref(''), binding = ref(null)
async function bindCompose() {
  binding.value = await call('compose_binding', { compose_file: composeFile.value }).catch(() => null)
  if (binding.value) notice.value = $t('已绑定到 {0}', [binding.value.binding.target_label])
}
async function checkBinding() {
  const r = await call('compose_check', { binding: binding.value.binding }).catch(() => null)
  if (r) notice.value = $t('绑定核对通过：{0}', [r.target_label])
}
// DOCKER02/03
const containerId = ref(''), newImage = ref(''), updateResult = ref('')
const limits = ref({ memoryMb: 0, cpus: 0, restart: 'unless-stopped' })
async function updateDiff() {
  const r = await call('update_diff', { id: containerId.value, new_image: newImage.value }).catch(() => null)
  updateResult.value = r ? JSON.stringify(r, null, 2) : ''
}
async function updateContainer() {
  if (!confirm($t('将以新镜像重建容器，健康检查失败自动恢复旧容器。确定更新吗？'))) return
  const r = await call('update_container',
    { id: containerId.value, new_image: newImage.value, health_wait_secs: 30 }).catch(() => null)
  updateResult.value = r ? JSON.stringify(r, null, 2) : ''
}
async function loadSnapshot() {
  const r = await call('container_snapshot', { id: containerId.value }).catch(() => null)
  if (r) {
    limits.value = {
      memoryMb: Math.round((r.memory_bytes || 0) / 1048576),
      cpus: (r.nano_cpus || 0) / 1e9,
      restart: r.restart_policy || 'no',
    }
    updateResult.value = JSON.stringify(r, null, 2)
  }
}
async function applyLimits() {
  const r = await call('resources_apply', {
    id: containerId.value,
    limits: {
      memory_bytes: Math.round(limits.value.memoryMb * 1048576),
      cpus: Number(limits.value.cpus) || 0,
      cpu_shares: 0,
      restart_policy: limits.value.restart,
    },
  }).catch(() => null)
  updateResult.value = r ? JSON.stringify(r, null, 2) : ''
  if (r) notice.value = r.verified ? $t('资源限制已生效并核对一致') : $t('已应用，实际值与目标不一致请看详情')
}
// DOCKER04
const dockerfile = ref('FROM busybox:latest\nCMD ["sh"]\n'), buildTag = ref(''), buildResult = ref('')
async function buildImage() {
  const r = await longTask('build', { dockerfile: dockerfile.value, tag: buildTag.value }).catch(() => null)
  buildResult.value = r ? `${r.log}\n镜像 ID: ${r.image_id}` : ''
}
async function imageDigest() {
  const r = await call('image_digest', { image: buildTag.value }).catch(() => null)
  buildResult.value = r ? JSON.stringify(r, null, 2) : ''
}
// DOCKER05
const fileContainerId = ref(''), containerPath = ref('/etc'), localTar = ref(''), localFile = ref('')
const fileEntries = ref([]), logContainerIds = ref(''), logKeyword = ref(''), logLines = ref([])
async function listFiles() {
  const r = await call('container_files', { id: fileContainerId.value, path: containerPath.value }).catch(() => null)
  fileEntries.value = r?.entries || []
}
async function downloadFiles() {
  const r = await call('container_download',
    { id: fileContainerId.value, path: containerPath.value, local_tar: localTar.value }).catch(() => null)
  if (r) notice.value = $t('已下载 {0} 字节到 {1}', [r.bytes, localTar.value])
}
async function uploadFile() {
  const r = await call('container_upload',
    { id: fileContainerId.value, local_file: localFile.value, container_dir: containerPath.value }).catch(() => null)
  if (r) { notice.value = $t('已上传 {0} 字节', [r.bytes]); listFiles() }
}
async function multiLogs() {
  const ids = logContainerIds.value.split(',').map(s => s.trim()).filter(Boolean)
  logLines.value = await call('multi_logs', { ids, tail: '200', keyword: logKeyword.value }).catch(() => [])
}
// DOCKER06
const volumeName = ref(''), volumeTar = ref(''), helperImage = ref(''), newVolumeName = ref('')
const volumeResult = ref('')
async function backupVolume() {
  const r = await longTask('volume_backup', {
    volume: volumeName.value, path: volumeTar.value, helper_image: helperImage.value,
  }).catch(() => null)
  volumeResult.value = r ? JSON.stringify(r, null, 2) : ''
}
async function restoreVolume() {
  const r = await longTask('volume_restore', {
    path: volumeTar.value, volume: newVolumeName.value, helper_image: helperImage.value,
  }).catch(() => null)
  volumeResult.value = r ? JSON.stringify(r, null, 2) : ''
}
// DOCKER07
const graph = ref(null), selectedNode = ref(''), impact = ref([])
const topologyGroups = computed(() => groupTopology(graph.value))
const kindLabel = kind => ({
  container: $t('容器'), compose_service: $t('Compose 服务'), port: $t('端口'),
  network: $t('网络'), volume: $t('数据卷'), bind: $t('绑定挂载'),
}[kind] || kind)
async function loadTopology() {
  graph.value = await call('topology').catch(() => null)
  impact.value = []
}
async function selectNode(node) {
  selectedNode.value = node.id
  const r = await call('topology_impact', { graph: graph.value, node_id: node.id }).catch(() => null)
  impact.value = r?.impact || []
}
</script>
<style scoped>
.docker-adv{display:flex;flex-direction:column;gap:8px;font-size:12px;padding:10px}
.seg{display:flex;flex-wrap:wrap;gap:4px}
.seg button{padding:4px 10px;border:1px solid var(--border-soft);border-radius:6px;background:var(--surface);color:var(--muted);cursor:pointer}
.seg button.on{background:var(--primary);color:#fff;border-color:var(--primary)}
.tools{display:flex;align-items:center;gap:6px;flex-wrap:wrap}
.grow{flex:1;min-width:120px}
.num{width:86px}
.area{width:100%;resize:vertical;padding:6px 8px}
.kv{display:flex;flex-direction:column;gap:4px}
.kv>div{display:flex;gap:8px}
.kv span{width:72px;color:var(--muted);flex:none}
.kv b{font-weight:550;word-break:break-all}
.sec{font-weight:650;margin-top:6px}
.row-card{border:1px solid var(--border-soft);border-radius:8px;padding:7px 9px;display:flex;gap:8px;align-items:center;cursor:pointer}
.row-card.on{border-color:var(--primary)}
.log{max-height:300px;overflow:auto;background:var(--surface-2);border-radius:8px;padding:8px;white-space:pre-wrap;word-break:break-all;font-size:11px}
.err{color:var(--danger);word-break:break-all}
.notice{color:#2E9E5B}
.note{padding:6px 0}
.small{font-size:11px}
.mono{font-family:ui-monospace,Menlo,Consolas,monospace}
</style>
