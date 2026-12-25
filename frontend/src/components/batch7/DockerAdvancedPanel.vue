<template>
  <div class="docker-adv">
    <div class="head">
      <div class="seg">
        <button v-for="t in tabs" :key="t.key" :class="{ on: tab === t.key }" @click="tab = t.key">
          <v-icon size="15">{{ t.icon }}</v-icon>{{ $t(t.label || '') }}</button>
      </div>
      <span v-if="!real" class="note-chip" :title="$t('Docker 高级管理需要真实 Docker 连接，预览模式不展示模拟数据')">
        <v-icon size="13">mdi-eye-outline</v-icon>{{ $t('浏览器模拟') }}</span>
    </div>
    <div v-if="err" class="banner err"><v-icon size="16">mdi-alert-circle-outline</v-icon><span>{{ err }}</span></div>
    <div v-if="notice" class="banner ok"><v-icon size="16">mdi-check-circle-outline</v-icon><span>{{ notice }}</span></div>
    <div v-if="taskProgress" class="banner prog">
      <v-icon size="16" class="spin">mdi-loading</v-icon>
      <span>{{ $t(taskProgress.phase || '') }} {{ taskProgress.status }}
        {{ taskProgress.total ? taskProgress.current + '/' + taskProgress.total : '' }}</span>
      <span class="bar"><i :style="{ width: Math.max(0, Math.min(100, taskProgress.percent || 0)) + '%' }"></i></span>
      <b v-if="taskProgress.percent >= 0">{{ Math.round(taskProgress.percent) }}%</b>
      <button class="lm-btn ghost" @click="cancelCurrentTask">{{ $t('取消任务') }}</button>
    </div>

    <!-- DOCKER01 Compose 绑定 -->
    <div v-if="tab === 'compose'" class="grid">
      <section class="card">
        <header><span class="tile blue"><v-icon size="17">mdi-link-variant</v-icon></span><h3>Compose</h3></header>
        <div class="field">
          <v-icon size="15">mdi-file-code-outline</v-icon>
          <input v-model="composeFile" class="lm-input mono" :placeholder="$t('Compose 文件路径（本机）')">
        </div>
        <div class="actions">
          <button class="lm-btn primary" :disabled="isBusy('compose_binding') || !composeFile" @click="bindCompose">
            <v-icon size="15">mdi-link-variant-plus</v-icon>{{ $t('绑定到当前 Docker 实例') }}</button>
          <button class="lm-btn" :disabled="isBusy('compose_check') || !binding"
            :title="$t('执行 Compose 前会核对绑定连接，切换到其他 Docker 连接时阻止执行，避免误操作本地服务')"
            @click="checkBinding"><v-icon size="15">mdi-shield-check-outline</v-icon>{{ $t('核对绑定目标') }}</button>
        </div>
      </section>
      <section class="card">
        <header><span class="tile" :class="binding ? 'green' : 'grey'"><v-icon size="17">{{ binding ? 'mdi-check-circle-outline' : 'mdi-link-off' }}</v-icon></span>
          <h3>{{ $t('绑定') }}</h3>
          <span v-if="binding" class="chip ok">{{ binding.services.length }} {{ $t('服务') }}</span></header>
        <div v-if="binding" class="kv">
          <div><span>{{ $t('项目') }}</span><b>{{ binding.binding.project_name || '—' }}</b></div>
          <div><span>{{ $t('执行目标') }}</span><b>{{ binding.binding.target_label }} · {{ binding.binding.asset_name }}</b></div>
          <div class="wide"><span>{{ $t('配置来源') }}</span><b class="mono">{{ binding.binding.compose_file }}</b></div>
          <div class="wide"><span>{{ $t('服务') }}</span>
            <span class="chips"><i v-for="sv in binding.services" :key="sv">{{ sv }}</i><b v-if="!binding.services.length">—</b></span></div>
        </div>
        <div v-else class="empty"><v-icon size="30">mdi-link-off</v-icon><span>{{ $t('未绑定') }}</span></div>
      </section>
    </div>

    <!-- DOCKER02/03 更新与资源限制 -->
    <div v-else-if="tab === 'update'" class="grid">
      <section class="card">
        <header><span class="tile blue"><v-icon size="17">mdi-package-up</v-icon></span><h3>{{ $t('更新镜像') }}</h3>
          <span class="chip warn" :title="$t('更新前保存旧配置，重建后健康检查；失败自动恢复原镜像与配置。数据卷不删除，但新版本迁移过的卷内数据不能自动回滚')">{{ $t('失败自动恢复') }}</span></header>
        <div class="field"><v-icon size="15">mdi-cube-outline</v-icon>
          <input v-model="containerId" class="lm-input" :placeholder="$t('容器 ID 或名称')"></div>
        <div class="field"><v-icon size="15">mdi-layers-outline</v-icon>
          <input v-model="newImage" class="lm-input mono" :placeholder="$t('新镜像（如 nginx:1.25）')"></div>
        <div class="actions">
          <button class="lm-btn" :disabled="isBusy('update_diff') || !real || !containerId || !newImage" @click="updateDiff">
            <v-icon size="15">mdi-compare-horizontal</v-icon>{{ $t('更新前对比') }}</button>
          <button class="lm-btn primary" :disabled="isBusy('update_container') || !real || !containerId || !newImage" @click="updateContainer">
            <v-icon size="15">mdi-sync</v-icon>{{ $t('可恢复更新') }}</button>
        </div>
      </section>
      <section class="card">
        <header><span class="tile purple"><v-icon size="17">mdi-gauge</v-icon></span><h3>{{ $t('资源限制与重启策略') }}</h3></header>
        <div class="tiles">
          <label class="metric"><span><v-icon size="14">mdi-memory</v-icon>{{ $t('内存') }} MB</span>
            <input v-model.number="limits.memoryMb" type="number" class="num-in">
            <small>{{ limits.memoryMb > 0 ? limits.memoryMb + ' MB' : $t('不限') }}</small></label>
          <label class="metric"><span><v-icon size="14">mdi-cpu-64-bit</v-icon>CPU</span>
            <input v-model.number="limits.cpus" type="number" step="0.5" class="num-in">
            <small>{{ limits.cpus > 0 ? limits.cpus + ' ' + $t('核') : $t('不限') }}</small></label>
          <label class="metric"><span><v-icon size="14">mdi-restart</v-icon>{{ $t('重启策略') }}</span>
            <select v-model="limits.restart" class="sel-in">
              <option value="no">{{ $t('不自动重启') }}</option>
              <option value="always">{{ $t('总是重启') }}</option>
              <option value="unless-stopped">{{ $t('除非手动停止') }}</option>
              <option value="on-failure">{{ $t('失败时重启') }}</option>
            </select><small>&nbsp;</small></label>
        </div>
        <div class="actions">
          <button class="lm-btn" :disabled="isBusy('container_snapshot') || !real || !containerId" @click="loadSnapshot">
            <v-icon size="15">mdi-download-outline</v-icon>{{ $t('读取当前值') }}</button>
          <button class="lm-btn primary" :disabled="isBusy('resources_apply') || !real || !containerId" @click="applyLimits">
            <v-icon size="15">mdi-check</v-icon>{{ $t('应用并核对') }}</button>
        </div>
      </section>
      <pre v-if="updateResult" class="log mono span2">{{ updateResult }}</pre>
    </div>

    <!-- DOCKER04 构建与仓库 -->
    <div v-else-if="tab === 'build'" class="grid build">
      <section class="card editor">
        <header><span class="tile blue"><v-icon size="17">mdi-file-code-outline</v-icon></span><h3>Dockerfile</h3>
          <span class="chip">{{ dockerfileLines }} {{ $t('行') }}</span></header>
        <textarea v-model="dockerfile" class="area mono" rows="12" spellcheck="false"
          placeholder="FROM busybox:latest&#10;CMD [&quot;sh&quot;]"></textarea>
      </section>
      <section class="card">
        <header><span class="tile purple"><v-icon size="17">mdi-package-variant-closed</v-icon></span><h3>{{ $t('构建') }}</h3></header>
        <div class="field"><v-icon size="15">mdi-tag-outline</v-icon>
          <input v-model="buildTag" class="lm-input mono" :placeholder="$t('镜像标签（如 myapp:v1）')"></div>
        <div class="actions col">
          <button class="lm-btn primary big" :disabled="isBusy('long:build') || !real || !dockerfile.trim() || !buildTag" @click="buildImage">
            <v-icon size="16">mdi-play</v-icon>{{ $t('构建镜像') }}</button>
          <button class="lm-btn big" :disabled="isBusy('image_digest') || !real || !buildTag" @click="imageDigest">
            <v-icon size="15">mdi-file-search-outline</v-icon>{{ $t('查镜像摘要') }}</button>
        </div>
      </section>
      <pre v-if="buildResult" class="log mono span2">{{ buildResult }}</pre>
    </div>

    <!-- DOCKER05 容器文件与多容器日志 -->
    <div v-else-if="tab === 'files'" class="grid">
      <section class="card">
        <header><span class="tile blue"><v-icon size="17">mdi-folder-outline</v-icon></span><h3>{{ $t('容器文件') }}</h3>
          <span v-if="fileEntries.length" class="chip">{{ fileEntries.length }}</span></header>
        <div class="field"><v-icon size="15">mdi-cube-outline</v-icon>
          <input v-model="fileContainerId" class="lm-input" :placeholder="$t('容器 ID 或名称')"></div>
        <div class="field"><v-icon size="15">mdi-folder-open-outline</v-icon>
          <input v-model="containerPath" class="lm-input mono" :placeholder="$t('容器内绝对路径（如 /etc）')">
          <button class="lm-btn primary" :disabled="isBusy('container_files') || !real || !fileContainerId || !containerPath" @click="listFiles">
            {{ $t('浏览文件') }}</button></div>
        <div class="list">
          <div v-for="e in fileEntries" :key="e.name" class="file-row">
            <span class="ftile" :class="{ dir: e.dir }"><v-icon size="15">{{ e.dir ? 'mdi-folder-outline' : 'mdi-file-outline' }}</v-icon></span>
            <span class="fname mono">{{ e.name }}</span><span class="chip">{{ e.size }} B</span></div>
          <div v-if="!fileEntries.length" class="empty sm"><v-icon size="24">mdi-folder-open-outline</v-icon><span>{{ $t('暂无文件清单') }}</span></div>
        </div>
        <div class="field"><v-icon size="15">mdi-download-outline</v-icon>
          <input v-model="localTar" class="lm-input mono" :placeholder="$t('下载保存为本机 tar 路径')">
          <button class="lm-btn" :disabled="isBusy('container_download') || !real || !localTar" @click="downloadFiles">{{ $t('下载') }}</button></div>
        <div class="field"><v-icon size="15">mdi-upload-outline</v-icon>
          <input v-model="localFile" class="lm-input mono" :placeholder="$t('本机待上传文件路径')">
          <button class="lm-btn" :disabled="isBusy('container_upload') || !real || !localFile" @click="uploadFile">{{ $t('上传到该目录') }}</button></div>
      </section>
      <section class="card">
        <header><span class="tile teal"><v-icon size="17">mdi-text-box-outline</v-icon></span><h3>{{ $t('多容器日志聚合') }}</h3>
          <span v-if="logLines.length" class="chip">{{ logLines.length }} {{ $t('行') }}</span></header>
        <div class="field"><v-icon size="15">mdi-cube-outline</v-icon>
          <input v-model="logContainerIds" class="lm-input mono" :placeholder="$t('容器 ID，多个用逗号分隔')"></div>
        <div class="field"><v-icon size="15">mdi-magnify</v-icon>
          <input v-model="logKeyword" class="lm-input" :placeholder="$t('过滤关键词')">
          <button class="lm-btn primary" :disabled="isBusy('multi_logs') || !real || !logContainerIds" @click="multiLogs">
            {{ $t('聚合日志') }}</button></div>
        <div class="list loglist">
          <div v-for="(l, i) in logLines" :key="i" class="log-row mono">
            <span class="src">{{ shortId(l.source) }}</span><span class="ltime">{{ l.time }}</span><span class="ltext">{{ l.text }}</span></div>
          <div v-if="!logLines.length" class="empty sm"><v-icon size="24">mdi-text-box-outline</v-icon><span>{{ $t('暂无日志') }}</span></div>
        </div>
      </section>
    </div>

    <!-- DOCKER06 数据卷备份恢复 -->
    <div v-else-if="tab === 'volumes'" class="grid">
      <section class="card">
        <header><span class="tile blue"><v-icon size="17">mdi-database-export-outline</v-icon></span><h3>{{ $t('备份') }}</h3></header>
        <div class="field"><v-icon size="15">mdi-harddisk</v-icon>
          <input v-model="volumeName" class="lm-input" :placeholder="$t('数据卷名')"></div>
        <div class="field"><v-icon size="15">mdi-folder-zip-outline</v-icon>
          <input v-model="volumeTar" class="lm-input mono" :placeholder="$t('备份 tar 本机路径')"></div>
        <div class="field"><v-icon size="15">mdi-cube-outline</v-icon>
          <input v-model="helperImage" class="lm-input mono" :placeholder="$t('辅助镜像（默认 busybox:latest，须已存在）')"></div>
        <div class="actions">
          <button class="lm-btn primary big" :disabled="isBusy('long:volume_backup') || !real || !volumeName || !volumeTar" @click="backupVolume">
            <v-icon size="15">mdi-download-outline</v-icon>{{ $t('备份数据卷') }}</button>
        </div>
      </section>
      <section class="card">
        <header><span class="tile green"><v-icon size="17">mdi-database-import-outline</v-icon></span><h3>{{ $t('恢复') }}</h3>
          <span class="chip warn" :title="$t('正在使用的卷会识别并给出一致性说明；数据库类卷建议停写后备份。恢复优先到新卷，原卷不动')">{{ $t('恢复到新卷，原卷不动') }}</span></header>
        <div class="field"><v-icon size="15">mdi-harddisk-plus</v-icon>
          <input v-model="newVolumeName" class="lm-input" :placeholder="$t('恢复到的新卷名（不覆盖现有卷）')"></div>
        <div class="actions col">
          <button class="lm-btn primary big" :disabled="isBusy('long:volume_restore') || !real || !newVolumeName || !volumeTar" @click="restoreVolume">
            <v-icon size="15">mdi-backup-restore</v-icon>{{ $t('恢复到新卷并核对') }}</button>
          <button class="lm-btn big" @click="cleanupHelpers">
            <v-icon size="15">mdi-broom</v-icon>{{ $t('回收遗留 helper 容器') }}</button>
        </div>
      </section>
      <pre v-if="volumeResult" class="log mono span2">{{ volumeResult }}</pre>
    </div>

    <!-- DOCKER07 拓扑关系 -->
    <div v-else-if="tab === 'topology'" class="topo">
      <div class="topo-head">
        <button class="lm-btn primary" :disabled="isBusy('topology') || !real" @click="loadTopology">
          <v-icon size="15">mdi-refresh</v-icon>{{ $t('刷新拓扑') }}</button>
        <span v-if="topologyCount" class="chip">{{ topologyCount }}</span>
      </div>
      <div v-if="topologyCount" class="grid topo-grid">
        <section v-for="(nodes, kind) in topologyGroups" :key="kind" class="card">
          <header><span class="tile" :class="kindTone(kind)"><v-icon size="17">{{ kindIcon(kind) }}</v-icon></span>
            <h3>{{ kindLabel(kind) }}</h3><span class="chip">{{ nodes.length }}</span></header>
          <div class="nodes">
            <button v-for="n in nodes" :key="n.id" class="node" :class="{ on: selectedNode === n.id }" @click="selectNode(n)">
              <b>{{ $t(n.label || '') }}</b><span v-if="n.detail">{{ $t(n.detail || '') }}</span></button>
          </div>
        </section>
      </div>
      <div v-else class="card empty-card"><div class="empty"><v-icon size="30">mdi-sitemap-outline</v-icon><span>{{ $t('暂无拓扑') }}</span></div></div>
      <section v-if="impact.length" class="card">
        <header><span class="tile purple"><v-icon size="17">mdi-graph-outline</v-icon></span><h3>{{ $t('依赖与影响范围') }}</h3>
          <span class="chip">{{ impact.length }}</span></header>
        <div class="nodes">
          <div v-for="line in impact" :key="line" class="impact mono">{{ line }}</div>
        </div>
      </section>
    </div>
  </div>
</template>
<script setup>
import { ref, computed, reactive } from 'vue'
import { isReal } from '../../api/real.js'
import { dockerRoadmap, groupTopology } from '../../api/roadmap-c.js'
import { dockerLongTask, dockerTaskCancel, onDockerTaskProgress } from '../../api/remote-ext.js'
import { rawOf } from '../../api/real.js'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ asset: { type: Object, default: null } })
const real = computed(() => isReal(props.asset))
const tab = ref('compose'), err = ref(''), notice = ref('')
// 每操作独立 busy：一个长任务不锁死其他操作
const busyOps = reactive(new Set())
const isBusy = (op) => busyOps.has(op)
const taskProgress = ref(null)
let currentTaskId = null
const tabs = computed(() => [
  { key: 'compose', label: 'Compose', icon: 'mdi-layers-outline' },
  { key: 'update', label: $t('更新与限额'), icon: 'mdi-sync' },
  { key: 'build', label: $t('构建'), icon: 'mdi-package-variant-closed' },
  { key: 'files', label: $t('文件与日志'), icon: 'mdi-folder-outline' },
  { key: 'volumes', label: $t('数据卷'), icon: 'mdi-harddisk' },
  { key: 'topology', label: $t('拓扑'), icon: 'mdi-sitemap-outline' },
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
const dockerfileLines = computed(() => dockerfile.value.split('\n').filter(l => l.trim()).length)
async function buildImage() {
  const r = await longTask('build', { dockerfile: dockerfile.value, tag: buildTag.value }).catch(() => null)
  buildResult.value = r ? $t("{0}\n镜像 ID: {1}", [r.log, r.image_id]) : ''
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
const topologyCount = computed(() => Object.values(topologyGroups.value).reduce((a, n) => a + n.length, 0))
const kindIcon = kind => ({
  container: 'mdi-cube-outline', compose_service: 'mdi-layers-outline', port: 'mdi-connection',
  network: 'mdi-lan', volume: 'mdi-harddisk', bind: 'mdi-folder-network',
}[kind] || 'mdi-cube-outline')
const kindTone = kind => ({
  container: 'blue', compose_service: 'purple', port: 'teal',
  network: 'green', volume: 'orange', bind: 'grey',
}[kind] || 'grey')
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
.docker-adv{flex:1;display:flex;flex-direction:column;gap:14px;font-size:12.5px;padding:16px;overflow:auto;min-height:0}
.head{display:flex;align-items:center;gap:10px;flex-wrap:wrap}
.seg{display:flex;gap:2px;flex-wrap:wrap;padding:3px;border-radius:9px;background:var(--surface-2);border:1px solid var(--border-soft)}
.seg button{display:inline-flex;align-items:center;gap:5px;height:27px;padding:0 12px;border:0;border-radius:6px;background:transparent;color:var(--muted);font-size:12.5px;cursor:pointer;transition:background .15s,color .15s}
.seg button:hover{color:var(--text)}
.seg button.on{background:var(--surface);color:var(--text);font-weight:600;box-shadow:0 1px 4px rgba(20,30,50,.10)}
.note-chip{display:inline-flex;align-items:center;gap:5px;background:rgba(217,147,13,.12);color:var(--warning);border-radius:100px;padding:5px 13px;font-size:11.5px;font-weight:550;cursor:help}
.banner{display:flex;align-items:center;gap:9px;border-radius:12px;padding:11px 15px;font-size:12.5px;word-break:break-all}
.banner.err{background:rgba(214,69,69,.08);color:var(--danger);border:1px solid rgba(214,69,69,.25)}
.banner.ok{background:rgba(46,158,91,.08);color:var(--success);border:1px solid rgba(46,158,91,.25)}
.banner.prog{background:var(--surface);border:1px solid var(--border-soft)}
.banner .bar{flex:1;height:6px;border-radius:100px;background:var(--surface-2);overflow:hidden}
.banner .bar i{display:block;height:100%;border-radius:100px;background:var(--primary);transition:width .25s}
.spin{animation:adv-spin 1s linear infinite}
@keyframes adv-spin{to{transform:rotate(360deg)}}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(420px,1fr));gap:14px;align-items:start}
.grid.build{grid-template-columns:minmax(480px,1.6fr) minmax(300px,1fr)}
.span2{grid-column:1/-1}
.card{background:var(--surface);border:1px solid var(--border-soft);border-radius:14px;padding:16px;display:flex;flex-direction:column;gap:12px;min-width:0}
.card header{display:flex;align-items:center;gap:10px}
.card h3{font-size:14px;font-weight:650;margin:0;flex:1;min-width:0}
.tile{flex:none;width:34px;height:34px;border-radius:10px;display:flex;align-items:center;justify-content:center;background:var(--surface-2);color:var(--muted)}
.tile.blue{background:rgba(54,113,232,.12);color:#3671E8}
.tile.green{background:rgba(46,158,91,.12);color:#2E9E5B}
.tile.purple{background:rgba(124,77,190,.12);color:#7C4DBE}
.tile.teal{background:rgba(46,158,139,.12);color:#2E9E8B}
.tile.orange{background:rgba(232,161,60,.14);color:#C47B12}
.tile.grey{background:var(--surface-2);color:var(--muted)}
.chip{flex:none;display:inline-flex;align-items:center;height:22px;padding:0 10px;border-radius:100px;background:var(--surface-2);color:var(--muted);font-size:11px;font-weight:600;white-space:nowrap}
.chip.ok{background:rgba(46,158,91,.12);color:var(--success)}
.chip.warn{background:rgba(217,147,13,.12);color:var(--warning);cursor:help}
.field{display:flex;align-items:center;gap:9px;background:var(--surface-2);border:1px solid transparent;border-radius:12px;padding:5px 6px 5px 13px;transition:border-color .15s,background-color .15s}
.field:focus-within{border-color:var(--primary);background:var(--surface)}
.field>.v-icon{flex:none;color:var(--muted)}
.field .lm-input{flex:1;min-width:0;height:30px;border:none;background:transparent;padding:0 2px;font-size:12.5px}
.field .lm-input:focus{outline:none;box-shadow:none}
.field .lm-btn{flex:none;border-radius:9px;height:30px;padding:0 15px}
.actions{display:flex;gap:8px;flex-wrap:wrap;margin-top:auto}
.actions.col{flex-direction:column;align-items:stretch}
.actions .lm-btn{display:inline-flex;align-items:center;justify-content:center;gap:6px;border-radius:10px;height:34px;padding:0 18px;font-weight:550}
.actions .lm-btn.big{height:38px}
.kv{display:grid;grid-template-columns:1fr 1fr;gap:10px}
.kv>div{display:flex;flex-direction:column;gap:5px;background:var(--surface-2);border-radius:11px;padding:11px 13px;min-width:0}
.kv>div.wide{grid-column:1/-1}
.kv span{color:var(--muted);font-size:11px}
.kv b{font-weight:600;word-break:break-all;font-size:13px}
.chips{display:flex;flex-wrap:wrap;gap:6px}
.chips i{font-style:normal;background:var(--surface);border:1px solid var(--border-soft);border-radius:100px;padding:2px 11px;font-size:11.5px;color:var(--text)}
.empty{display:flex;flex-direction:column;align-items:center;justify-content:center;gap:9px;padding:30px 12px;color:var(--muted);border:1.5px dashed var(--border-soft);border-radius:12px;font-size:12.5px}
.empty.sm{padding:20px 12px;border:none}
.tiles{display:grid;grid-template-columns:repeat(3,1fr);gap:10px}
.metric{display:flex;flex-direction:column;gap:4px;background:var(--surface-2);border-radius:12px;padding:12px 14px;min-width:0}
.metric>span{display:inline-flex;align-items:center;gap:5px;color:var(--muted);font-size:11.5px;font-weight:550}
.metric small{color:var(--muted);font-size:11px}
.num-in{width:100%;border:none;background:transparent;font-size:24px;font-weight:700;color:var(--text);padding:2px 0;min-width:0}
.num-in:focus{outline:none}
.sel-in{width:100%;border:none;background:transparent;font-size:14px;font-weight:650;color:var(--text);padding:7px 0 6px;cursor:pointer;min-width:0}
.sel-in:focus{outline:none}
.editor .area{width:100%;resize:vertical;border:1px solid var(--border-soft);border-radius:12px;background:var(--editor);color:var(--text);padding:14px 16px;font-size:12.5px;line-height:1.7;min-height:240px}
.editor .area:focus{outline:none;border-color:var(--primary)}
.list{display:flex;flex-direction:column;gap:2px;background:var(--surface-2);border-radius:12px;padding:7px;max-height:280px;overflow:auto}
.file-row{display:flex;align-items:center;gap:10px;padding:5px 8px;border-radius:9px}
.file-row:hover{background:var(--hover)}
.ftile{flex:none;width:28px;height:28px;border-radius:8px;display:flex;align-items:center;justify-content:center;background:var(--surface);color:var(--muted)}
.ftile.dir{color:#2496ED}
.fname{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:12px}
.loglist{gap:0}
.log-row{display:flex;gap:9px;align-items:baseline;padding:4px 8px;border-radius:8px;font-size:11.5px;line-height:1.6}
.log-row:hover{background:var(--hover)}
.src{flex:none;background:var(--surface);border:1px solid var(--border-soft);border-radius:100px;padding:0 8px;font-size:10.5px;color:var(--muted)}
.ltime{flex:none;color:var(--muted);font-size:11px}
.ltext{word-break:break-all;min-width:0}
.log{max-height:320px;overflow:auto;background:var(--surface);border:1px solid var(--border-soft);border-radius:14px;padding:14px 16px;white-space:pre-wrap;word-break:break-all;font-size:11.5px;line-height:1.65;margin:0}
.topo{display:flex;flex-direction:column;gap:14px}
.topo-head{display:flex;align-items:center;gap:10px}
.topo-head .lm-btn{display:inline-flex;align-items:center;gap:6px;border-radius:10px;height:34px;padding:0 18px;font-weight:550}
.topo-grid{grid-template-columns:repeat(auto-fill,minmax(320px,1fr))}
.nodes{display:flex;flex-direction:column;gap:6px}
.node{display:flex;align-items:center;gap:10px;text-align:left;background:var(--surface-2);border:1px solid transparent;border-radius:11px;padding:10px 13px;cursor:pointer;color:var(--text);min-width:0;transition:border-color .15s,background-color .15s}
.node:hover{border-color:var(--primary)}
.node.on{border-color:var(--primary);background:var(--primary-soft)}
.node b{font-weight:600;font-size:12.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.node span{margin-left:auto;color:var(--muted);font-size:11px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:55%}
.impact{background:var(--surface-2);border-radius:11px;padding:10px 13px;font-size:11.5px;word-break:break-all}
.mono{font-family:ui-monospace,Menlo,Consolas,monospace}
</style>
