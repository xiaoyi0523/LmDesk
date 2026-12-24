<template>
  <div class="admin-panel">
    <div class="seg">
      <button v-for="t in tabs" :key="t.key" :class="{ on: tab === t.key }" @click="tab = t.key">{{ $t(t.label || '') }}</button>
      <button class="lm-btn ghost" :title="$t('打开资源监控')"
        @click="dispatchSceneIntent(serverAdminMonitorIntent(props.asset))">
        <v-icon size="14">mdi-chart-line</v-icon>{{ $t('资源监控') }}</button>
    </div>
    <div v-if="!real" class="muted note">{{ $t('服务器管理需要真实 SSH 连接，预览模式不展示模拟数据') }}</div>
    <div v-if="err" class="err">{{ err }}</div>
    <div v-if="notice" class="notice">{{ notice }}</div>

    <!-- SSH01 概览 + SSH Config 导入预览 -->
    <template v-if="tab === 'overview'">
      <button class="lm-btn primary" :disabled="busy || !real" @click="loadOverview">{{ $t('刷新概览') }}</button>
      <div v-if="overview" class="kv">
        <div><span>{{ $t('主机') }}</span><b>{{ overview.hostname }}<template v-if="overview.fqdn">（{{ overview.fqdn }}）</template></b></div>
        <div><span>{{ $t('系统') }}</span><b>{{ overview.os_name }} · {{ overview.kernel }} · {{ overview.arch }}</b></div>
        <div><span>CPU</span><b>{{ overview.cpu_model }} · {{ overview.cpu_cores }} {{ $t('核') }}</b></div>
        <div><span>{{ $t('内存') }}</span><b>{{ fmtKb(overview.mem_available_kb) }} / {{ fmtKb(overview.mem_total_kb) }}</b></div>
        <div><span>{{ $t('运行时间') }}</span><b>{{ overview.uptime_text || fmtUptime(overview.uptime_secs) }}</b></div>
        <div><span>{{ $t('网卡地址') }}</span><b>{{ overview.addresses.join('、') || '—' }}</b></div>
        <div><span>{{ $t('磁盘') }}</span><b>{{ overview.disk_mount }} {{ fmtKb(overview.disk_used_kb) }} / {{ fmtKb(overview.disk_total_kb) }}</b></div>
        <div><span>{{ $t('服务状态') }}</span><b>{{ overview.system_state || $t('未知') }}<template v-if="overview.failed_units.length"> · {{ $t('失败单元') }} {{ overview.failed_units.join('、') }}</template></b></div>
        <div><span>{{ $t('时区/时间') }}</span><b>{{ overview.timezone }} · {{ overview.server_time }}</b></div>
        <div v-for="n in overview.notes" :key="n" class="muted small">{{ n }}</div>
      </div>
      <div class="sec">{{ $t('导入 SSH Config（预览）') }}</div>
      <textarea v-model="sshConfigText" class="lm-input area" rows="5"
        :placeholder="$t('粘贴 ~/.ssh/config 内容，预览别名、端口、身份文件与冲突项')"></textarea>
      <button class="lm-btn" :disabled="busy || !sshConfigText.trim()" @click="previewSshConfig">{{ $t('预览导入') }}</button>
      <div v-for="h in sshConfigHosts" :key="h.alias" class="row-card">
        <b>{{ h.alias }}</b><span class="muted">{{ h.user ? h.user + '@' : '' }}{{ h.hostname }}:{{ h.port }}</span>
        <span v-if="h.identity_file" class="muted mono">{{ h.identity_file }}</span>
        <span v-if="h.skip_reason" class="warn">{{ h.skip_reason }}</span>
        <span v-for="c in h.conflicts" :key="c" class="warn">{{ c }}</span>
      </div>
    </template>

    <!-- SSH02 systemd -->
    <template v-else-if="tab === 'systemd'">
      <div class="tools">
        <button class="lm-btn primary" :disabled="busy || !real" @click="loadUnits">{{ $t('刷新服务') }}</button>
        <span v-if="platformLabel" class="muted">{{ $t('平台：') }}{{ platformLabel }}</span>
        <input v-model="unitKw" class="lm-input grow" :placeholder="$t('筛选服务')">
      </div>
      <div v-for="u in filteredUnits" :key="u.name" class="row-card">
        <div class="row-main">
          <b class="mono">{{ u.name }}</b>
          <span :class="u.active === 'active' ? 'ok' : u.active === 'failed' ? 'bad' : 'muted'">{{ u.active }}/{{ u.sub }}</span>
          <span class="muted">{{ u.enabled_state }}</span>
        </div>
        <div class="muted small">{{ u.description }}</div>
        <div class="row-actions">
          <button class="lm-btn sm" :disabled="busy" @click="unitAction(u, 'start')">{{ $t('启动') }}</button>
          <button class="lm-btn sm" :disabled="busy" @click="unitAction(u, 'stop')">{{ $t('停止') }}</button>
          <button class="lm-btn sm" :disabled="busy" @click="unitAction(u, 'restart')">{{ $t('重启') }}</button>
          <button class="lm-btn sm" :disabled="busy" @click="unitAction(u, u.enabled_state === 'enabled' ? 'disable' : 'enable')">
            {{ u.enabled_state === 'enabled' ? $t('取消自启') : $t('开机自启') }}</button>
          <button class="lm-btn sm" :disabled="busy" @click="unitLogs(u)">{{ $t('日志') }}</button>
        </div>
      </div>
      <pre v-if="unitLogText" class="log mono">{{ unitLogText }}</pre>
    </template>

    <!-- SSH03 Crontab -->
    <template v-else-if="tab === 'cron'">
      <div class="tools">
        <button class="lm-btn primary" :disabled="busy || !real" @click="loadCron">{{ $t('读取 Crontab') }}</button>
        <span v-if="cron" class="muted">{{ $t('服务器时区') }} {{ cron.timezone }} · {{ cron.server_time }}</span>
      </div>
      <div v-for="(e, i) in cronEntries" :key="i" class="row-card">
        <span class="mono">{{ e.entry.is_env ? e.entry.command : e.entry.schedule + '  ' + e.entry.command }}</span>
        <span v-if="!e.entry.valid" class="bad">{{ e.entry.error }}</span>
        <span v-if="e.next_runs?.length" class="muted small">{{ $t('未来执行') }}：{{ e.next_runs.join('、') }}</span>
      </div>
      <textarea v-model="cronDraft" class="lm-input area mono" rows="8"
        :placeholder="$t('编辑 crontab 内容，保存前先看差异；外部已修改时将阻止覆盖')"></textarea>
      <div class="tools">
        <button class="lm-btn" :disabled="busy || !cron" @click="previewCron">{{ $t('预览差异') }}</button>
        <button class="lm-btn primary" :disabled="busy || !cron" @click="writeCron">{{ $t('保存') }}</button>
      </div>
      <div v-if="cronDiff" class="diff mono">
        <div v-for="l in cronDiff.removed" :key="'r' + l" class="del">- {{ l }}</div>
        <div v-for="l in cronDiff.added" :key="'a' + l" class="add">+ {{ l }}</div>
        <div v-if="!cronDiff.removed.length && !cronDiff.added.length" class="muted">{{ $t('无变化') }}</div>
      </div>
    </template>

    <!-- SSH04 日志追踪 -->
    <template v-else-if="tab === 'logs'">
      <input v-model="logFiles" class="lm-input" :placeholder="$t('日志文件路径，多个用逗号分隔')">
      <div class="tools">
        <input v-model="logKeyword" class="lm-input grow" :placeholder="$t('过滤关键词')">
        <label class="chk"><input type="checkbox" v-model="logOnlyErrors">{{ $t('仅错误') }}</label>
        <button class="lm-btn primary" :disabled="busy || !real" @click="loadLogs">{{ $t('追踪') }}</button>
        <button class="lm-btn" :disabled="busy || !real || !logOffset" @click="resumeLogs">{{ $t('断线续读') }}</button>
      </div>
      <div class="log mono">
        <div v-for="(l, i) in logLines" :key="i">
          <div v-if="l.gap_before" class="gap">⚠ {{ l.gap_before }}</div>
          <span class="muted">[{{ l.host }} {{ l.file }}]</span>
          <span :class="{ bad: l.level === 'error', warn: l.level === 'warn' }">{{ l.text }}</span>
        </div>
        <div v-if="!logLines.length" class="muted">{{ $t('暂无日志') }}</div>
      </div>
    </template>

    <!-- SSH05 tmux -->
    <template v-else-if="tab === 'tmux'">
      <div class="tools">
        <button class="lm-btn primary" :disabled="busy || !real" @click="loadTmux">{{ $t('刷新会话') }}</button>
        <input v-model="tmuxName" class="lm-input grow" :placeholder="$t('新会话名')">
        <button class="lm-btn" :disabled="busy || !tmuxName.trim()" @click="tmuxAction('create')">{{ $t('新建') }}</button>
      </div>
      <div class="muted small">{{ $t('分离只断开客户端、任务继续运行；终止才结束会话。断网后重新连接点「重连」回到原会话') }}</div>
      <div v-for="s in tmuxSessions" :key="s.name" class="row-card">
        <div class="row-main"><b class="mono">{{ s.name }}</b>
          <span class="muted">{{ s.windows }} {{ $t('窗口') }} · {{ s.attached ? $t('已连接') : $t('已分离') }} · {{ s.created }}</span></div>
        <div class="row-actions">
          <button class="lm-btn sm" @click="tmuxAttach(s)">{{ $t('重连') }}</button>
          <button class="lm-btn sm" :disabled="busy" @click="tmuxAction('detach', s.name)">{{ $t('分离') }}</button>
          <button class="lm-btn sm danger" :disabled="busy" @click="tmuxAction('kill', s.name)">{{ $t('终止') }}</button>
        </div>
      </div>
    </template>

    <!-- SSH06 录制 -->
    <template v-else-if="tab === 'recording'">
      <div class="tools">
        <button class="lm-btn" :class="{ primary: !recordingOn }" @click="toggleRecording">
          {{ recordingOn ? $t('停止并保存录制') : $t('开始录制当前终端') }}</button>
        <button class="lm-btn primary" :disabled="busy" @click="loadRecordings">{{ $t('刷新录制') }}</button>
        <label class="chk">{{ $t('保留天数') }}<input v-model.number="retentionDays" type="number" class="lm-input num"></label>
        <button class="lm-btn" :disabled="busy" @click="cleanupRecordings">{{ $t('清理过期') }}</button>
      </div>
      <div class="muted small">{{ $t('录制默认不记录输入，输出中的密码/令牌自动脱敏；导出为 asciicast (.cast) 可回放') }}</div>
      <input v-model="recordingKeyword" class="lm-input" :placeholder="$t('搜索录制内容关键词')">
      <div v-for="r in recordings" :key="r.id" class="row-card">
        <div class="row-main"><b>{{ r.title || r.id }}</b>
          <span class="muted">{{ fmtTime(r.started_at) }} · {{ r.events }} {{ $t('事件') }} · {{ r.bytes }} B</span></div>
        <div class="row-actions">
          <button class="lm-btn sm" :disabled="busy" @click="searchRecording(r)">{{ $t('搜索') }}</button>
          <button class="lm-btn sm" :disabled="busy" @click="exportRecording(r)">{{ $t('导出') }}</button>
        </div>
      </div>
      <pre v-if="recordingHits" class="log mono">{{ recordingHits }}</pre>
    </template>

    <!-- SSH07 脚本库 -->
    <template v-else-if="tab === 'scripts'">
      <div class="tools">
        <button class="lm-btn primary" :disabled="busy" @click="loadScripts">{{ $t('刷新脚本库') }}</button>
        <select v-model="scriptCategory" class="lm-input">
          <option value="">{{ $t('全部分类') }}</option>
          <option v-for="c in scriptCategories" :key="c" :value="c">{{ c }}</option>
        </select>
      </div>
      <div v-for="s in filteredScripts" :key="s.id" class="row-card" @click="selectScript(s)">
        <div class="row-main"><b>{{ s.name }}</b><span class="muted">{{ s.category }} · v{{ s.version }}</span></div>
        <div class="muted small mono">{{ s.content.split('\n')[0] }}</div>
      </div>
      <input v-model="scriptForm.name" class="lm-input" :placeholder="$t('脚本名称')">
      <input v-model="scriptForm.category" class="lm-input" :placeholder="$t('分类')">
      <textarea v-model="scriptForm.content" class="lm-input area mono" rows="6"
        :placeholder="$t('脚本内容占位提示')"></textarea>
      <div v-for="p in scriptForm.params" :key="p.name" class="tools">
        <span class="mono">{{ p.name }}</span>
        <input v-model="scriptValues[p.name]" class="lm-input grow" :type="p.secret ? 'password' : 'text'"
          :placeholder="(p.label || p.name) + (p.required ? ' *' : '')">
      </div>
      <div class="tools">
        <button class="lm-btn" :disabled="busy" @click="saveScript">{{ $t('保存脚本') }}</button>
        <button class="lm-btn" :disabled="busy || !scriptForm.id || !real" @click="previewScript">{{ $t('目标预览') }}</button>
        <label class="chk"><input type="checkbox" v-model="stopOnFailure">{{ $t('失败停止') }}</label>
        <button class="lm-btn primary" :disabled="busy || !scriptForm.id || !real" @click="runScript">{{ $t('在本机连接执行') }}</button>
      </div>
      <pre v-if="scriptResult" class="log mono">{{ scriptResult }}</pre>
    </template>

    <!-- SSH08 软件与诊断 -->
    <template v-else-if="tab === 'diagnose'">
      <button class="lm-btn primary" :disabled="busy || !real" @click="loadSoftware">{{ $t('软件清单与版本') }}</button>
      <input v-model="softwareKw" class="lm-input" :placeholder="$t('筛选软件')">
      <div class="log mono">
        <div v-for="item in filteredSoftware" :key="item.name + item.source">
          {{ item.name }} <span class="muted">{{ item.version }}（{{ $t(item.source || '') }}）</span>
        </div>
      </div>
      <div class="sec">{{ $t('DNS 解析 / 服务连通性（由指定服务器发起）') }}</div>
      <div class="tools">
        <input v-model="diagHost" class="lm-input grow" :placeholder="$t('主机名或 IP')">
        <input v-model.number="diagPort" type="number" class="lm-input num" :placeholder="$t('端口')">
      </div>
      <div class="tools">
        <button class="lm-btn" :disabled="busy || !real || !diagHost.trim()" @click="runDns">DNS</button>
        <button class="lm-btn" :disabled="busy || !real || !diagHost.trim() || !diagPort" @click="runConnectivity">{{ $t('连通性') }}</button>
      </div>
      <pre v-if="diagResult" class="log mono">{{ diagResult }}</pre>
    </template>
  </div>
</template>
<script setup>
import { dispatchSceneIntent } from '../../app-intent.js'
import { serverAdminMonitorIntent } from '../../scene-actions2.js'
import { ref, computed } from 'vue'
import { isReal, rawOf } from '../../api/real.js'
import { sshAdmin } from '../../api/roadmap-c.js'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ asset: { type: Object, default: null } })
const emit = defineEmits(['terminal-command'])
const real = computed(() => isReal(props.asset))
const tab = ref('overview'), busy = ref(false), err = ref(''), notice = ref('')
const tabs = computed(() => [
  { key: 'overview', label: $t('概览') }, { key: 'systemd', label: $t('服务') },
  { key: 'cron', label: 'Crontab' }, { key: 'logs', label: $t('日志') },
  { key: 'tmux', label: 'tmux' }, { key: 'recording', label: $t('录制') },
  { key: 'scripts', label: $t('脚本库') }, { key: 'diagnose', label: $t('诊断') },
])
async function call(action, payload = {}) {
  busy.value = true; err.value = ''; notice.value = ''
  try { return await sshAdmin(props.asset, action, payload) }
  catch (e) { err.value = String(e?.message || e); throw e }
  finally { busy.value = false }
}
const fmtKb = kb => !kb ? '—' : kb >= 1048576 ? (kb / 1048576).toFixed(1) + 'G' : Math.round(kb / 1024) + 'M'
const fmtUptime = sec => {
  const d = Math.floor((sec || 0) / 86400), h = Math.floor((sec || 0) % 86400 / 3600)
  return d ? $t('{0} 天 {1} 小时', [d, h]) : $t('{0} 小时', [h])
}
const fmtTime = ts => ts ? new Date(ts * 1000).toLocaleString('zh-CN', { hour12: false }) : '—'

// SSH01
const overview = ref(null), sshConfigText = ref(''), sshConfigHosts = ref([])
async function loadOverview() { overview.value = await call('overview').catch(() => null) }
async function previewSshConfig() {
  sshConfigHosts.value = await call('ssh_config_preview', { text: sshConfigText.value, existing: [] }).catch(() => [])
}
// SSH02
const units = ref([]), unitKw = ref(''), unitLogText = ref(''), platformLabel = ref('')
const filteredUnits = computed(() => units.value.filter(u => !unitKw.value || u.name.includes(unitKw.value)))
async function loadUnits() {
  const r = await call('systemd_list').catch(() => null)
  if (Array.isArray(r)) { units.value = r; return }
  units.value = r?.units || []
  platformLabel.value = r?.platform_label || ''
}
async function unitAction(u, op) {
  const r = await call('systemd_action', { unit: u.name, op }).catch(() => null)
  if (r) { units.value = r.units || []; platformLabel.value = r.platform_label || platformLabel.value; notice.value = $t('{0} {1} 完成，状态已重新读取', [u.name, op]) }
}
async function unitLogs(u) {
  const r = await call('systemd_logs', { unit: u.name, lines: 200 }).catch(() => null)
  unitLogText.value = r ? (r.text || r.stderr || '') : ''
}
// SSH03
const cron = ref(null), cronDraft = ref(''), cronDiff = ref(null)
const cronEntries = computed(() => cron.value?.entries || [])
async function loadCron() {
  cron.value = await call('cron_read').catch(() => null)
  if (cron.value) cronDraft.value = cron.value.content
}
async function previewCron() {
  cronDiff.value = await call('cron_preview',
    { old: cron.value.content, new: cronDraft.value, server_time: cron.value.server_time }).catch(() => null)
}
async function writeCron() {
  const r = await call('cron_write', { old: cron.value.content, new: cronDraft.value }).catch(() => null)
  if (r) { cron.value = r; cronDraft.value = r.content; cronDiff.value = null; notice.value = $t('Crontab 已保存') }
}
// SSH04
const logFiles = ref('/var/log/syslog'), logKeyword = ref(''), logOnlyErrors = ref(false)
const logLines = ref([]), logOffset = ref(0)
async function loadLogs() {
  const files = logFiles.value.split(',').map(s => s.trim()).filter(Boolean)
  logLines.value = await call('log_tail',
    { files, lines: 200, keyword: logKeyword.value, only_errors: logOnlyErrors.value, context: 2 }).catch(() => [])
}
async function resumeLogs() {
  const file = logFiles.value.split(',')[0].trim()
  const r = await call('log_resume', { file, offset: logOffset.value, lines: 200 }).catch(() => null)
  if (r) { logLines.value = [...logLines.value, ...r.lines]; logOffset.value = r.next_offset }
}
// SSH05
const tmuxSessions = ref([]), tmuxName = ref('')
async function loadTmux() { tmuxSessions.value = await call('tmux_list').catch(() => []) }
async function tmuxAction(op, name = tmuxName.value.trim()) {
  const r = await call('tmux_action', { op, name }).catch(() => null)
  if (Array.isArray(r)) tmuxSessions.value = r
}
async function tmuxAttach(s) {
  const r = await call('tmux_action', { op: 'attach', name: s.name }).catch(() => null)
  if (r?.terminal_command) emit('terminal-command', r.terminal_command)
}
// SSH06
const recordings = ref([]), retentionDays = ref(30), recordingKeyword = ref(''), recordingHits = ref('')
const recordingOn = ref(false)
async function toggleRecording() {
  if (!recordingOn.value) {
    window.__lmRecording = { active: true, startedAt: Date.now(), events: [] }
    recordingOn.value = true
    notice.value = $t('录制中（仅输出，输入不记录）')
    return
  }
  const rec = window.__lmRecording
  window.__lmRecording = null
  recordingOn.value = false
  const r = await call('recording_save', {
    title: props.asset?.name || 'SSH', cols: 80, rows: 24,
    record_input: false, events: rec?.events || [],
  }).catch(() => null)
  if (r) { notice.value = $t('录制已保存：{0}（{1} 事件）', [r.path, r.events]); loadRecordings() }
}
async function loadRecordings() { recordings.value = await call('recording_list').catch(() => []) }
async function cleanupRecordings() {
  const r = await call('recording_cleanup', { retention_days: retentionDays.value }).catch(() => null)
  if (r) { notice.value = $t('已清理 {0} 个过期录制', [r.removed]); loadRecordings() }
}
async function searchRecording(r) {
  const res = await call('recording_search', { id: r.id, keyword: recordingKeyword.value }).catch(() => null)
  recordingHits.value = res ? res.hits.map(h => `[${h.at_secs.toFixed(1)}s] ${h.text}`).join('') : ''
}
async function exportRecording(r) {
  const path = prompt($t('导出到本机路径'), r.id)
  if (!path) return
  const res = await call('recording_export', { id: r.id, path }).catch(() => null)
  if (res) notice.value = $t('已导出到 {0}', [res.path])
}
// SSH07
const scripts = ref([]), scriptCategories = ref([]), scriptCategory = ref('')
const scriptForm = ref({ id: '', name: '', category: '', content: '', version: 0, params: [] })
const scriptValues = ref({}), scriptResult = ref(''), stopOnFailure = ref(true)
const filteredScripts = computed(() =>
  scripts.value.filter(s => !scriptCategory.value || s.category === scriptCategory.value))
async function loadScripts() {
  const r = await call('script_list').catch(() => null)
  if (r) { scripts.value = r.scripts; scriptCategories.value = r.categories }
}
function selectScript(s) {
  scriptForm.value = JSON.parse(JSON.stringify(s))
  scriptValues.value = Object.fromEntries((s.params || []).map(p => [p.name, p.default || '']))
}
async function saveScript() {
  // 从占位符自动提取参数声明
  const names = [...scriptForm.value.content.matchAll(/\{\{(\w+)\}\}/g)].map(m => m[1])
  const known = new Map((scriptForm.value.params || []).map(p => [p.name, p]))
  scriptForm.value.params = [...new Set(names)].map(name =>
    known.get(name) || { name, label: name, default: '', required: true, secret: /pass|token|secret/i.test(name) })
  const saved = await call('script_upsert', { entry: scriptForm.value }).catch(() => null)
  if (saved) { selectScript(saved); notice.value = $t('脚本已保存（v{0}）', [saved.version]); loadScripts() }
}
async function previewScript() {
  const r = await call('script_preview',
    { id: scriptForm.value.id, values: scriptValues.value, targets: [rawOf(props.asset)] }).catch(() => null)
  scriptResult.value = r ? JSON.stringify(r, null, 2) : ''
}
async function runScript() {
  const r = await call('script_run', {
    id: scriptForm.value.id, values: scriptValues.value, targets: [rawOf(props.asset)],
    batch_size: 1, stop_on_failure: stopOnFailure.value,
  }).catch(() => null)
  scriptResult.value = r
    ? r.results.map(x => $t("{0} 退出码 {1} [{2}]\n{3}{4}", [x.host, x.exit_code ?? '—', x.status, x.stdout, x.stderr])).join('\n')
    : ''
}
// SSH08
const software = ref([]), softwareKw = ref(''), diagHost = ref(''), diagPort = ref(443), diagResult = ref('')
const filteredSoftware = computed(() =>
  software.value.filter(i => !softwareKw.value || i.name.includes(softwareKw.value)).slice(0, 200))
async function loadSoftware() { software.value = await call('software').catch(() => []) }
async function runDns() {
  const r = await call('dns', { host: diagHost.value.trim() }).catch(() => null)
  diagResult.value = r ? `${r.origin_label}\n${r.detail || r.stderr}` : ''
}
async function runConnectivity() {
  const r = await call('connectivity', { host: diagHost.value.trim(), port: diagPort.value, timeout: 5 }).catch(() => null)
  diagResult.value = r
    ? `${r.origin_label}\n${r.target} ${r.ok ? $t('连通') : $t('不通')} ${r.latency_ms != null ? r.latency_ms + 'ms' : ''}\n${r.detail}`
    : ''
}
</script>
<style scoped>
.admin-panel{display:flex;flex-direction:column;gap:8px;font-size:12px}
.seg{display:flex;flex-wrap:wrap;gap:4px}
.seg button{padding:4px 10px;border:1px solid var(--border-soft);border-radius:6px;background:var(--surface);color:var(--muted);cursor:pointer}
.seg button.on{background:var(--primary);color:#fff;border-color:var(--primary)}
.tools{display:flex;align-items:center;gap:6px;flex-wrap:wrap}
.grow{flex:1;min-width:100px}
.num{width:76px}
.area{width:100%;resize:vertical;padding:6px 8px}
.kv{display:flex;flex-direction:column;gap:4px}
.kv>div{display:flex;gap:8px}
.kv span{width:72px;color:var(--muted);flex:none}
.kv b{font-weight:550;word-break:break-all}
.sec{font-weight:650;margin-top:6px}
.row-card{border:1px solid var(--border-soft);border-radius:8px;padding:7px 9px;display:flex;flex-direction:column;gap:3px}
.row-main{display:flex;gap:8px;align-items:center;flex-wrap:wrap}
.row-actions{display:flex;gap:5px;flex-wrap:wrap}
.lm-btn.sm{height:24px;min-width:0;padding:0 8px;font-size:11px}
.lm-btn.danger{color:var(--danger)}
.log{max-height:300px;overflow:auto;background:var(--surface-2);border-radius:8px;padding:8px;white-space:pre-wrap;word-break:break-all;font-size:11px}
.diff{border:1px solid var(--border-soft);border-radius:8px;padding:8px;font-size:11px}
.diff .del{color:var(--danger)}
.diff .add{color:#2E9E5B}
.err{color:var(--danger);word-break:break-all}
.notice{color:#2E9E5B}
.note{padding:6px 0}
.ok{color:#2E9E5B}.bad{color:var(--danger)}.warn{color:#D9930D}
.gap{color:#D9930D;font-weight:600}
.chk{display:flex;align-items:center;gap:4px;color:var(--muted)}
.small{font-size:11px}
.mono{font-family:ui-monospace,Menlo,Consolas,monospace}
</style>
