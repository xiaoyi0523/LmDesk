<template>
  <div class="tm-root">
    <div class="lm-toolbar tm-toolbar">
      <v-icon size="16">mdi-lan-connect</v-icon>
      <span class="muted">{{ $t('共 {0} 条隧道 · 运行中 {1} 条 · 状态每 3 秒自动刷新', [tunnels.length, runningCount]) }}</span>
      <span class="sp"></span>
      <button class="lm-icon-btn" :title="$t('刷新')" :disabled="loading" @click="load">
        <v-icon size="16">mdi-refresh</v-icon>
      </button>
      <button class="lm-btn primary" @click="openForm(null)">
        <v-icon size="14">mdi-plus</v-icon>{{ $t('新增隧道') }}
      </button>
    </div>

    <div v-if="err" class="lm-msg warn tm-msg">{{ err }}</div>
    <div v-if="msg" class="lm-msg ok tm-msg">{{ msg }}</div>
    <div v-if="!sshAssets.length && !loading" class="lm-msg warn tm-msg">
      {{ $t('暂无 SSH 连接，隧道需要绑定一个 SSH 连接，请先在连接列表新建。') }}
    </div>

    <div class="lm-grid-wrap tm-grid">
      <table class="lm-grid">
        <thead>
          <tr>
            <th>{{ $t('名称') }}</th>
            <th>{{ $t('类型') }}</th>
            <th>{{ $t('绑定') }}</th>
            <th>{{ $t('目标') }}</th>
            <th>{{ $t('SSH 连接') }}</th>
            <th>{{ $t('状态') }}</th>
            <th>{{ $t('流量 ↑/↓') }}</th>
            <th>{{ $t('连接') }}</th>
            <th>{{ $t('操作') }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-if="!tunnels.length">
            <td colspan="9" class="tm-empty muted">
              {{ loading ? $t('加载中…') : $t('暂无隧道，点击「新增隧道」创建') }}
            </td>
          </tr>
          <tr v-for="t in tunnels" :key="t.id"
            :class="{ 'tm-focus': focusIds.has(t.id) }">
            <td>
              <b>{{ t.name }}</b>
              <div v-if="statusOf(t).error" class="tm-err">{{ statusOf(t).error }}</div>
            </td>
            <td><span class="lm-tag">{{ KINDS[t.kind] || t.kind }}</span></td>
            <td class="mono">{{ statusOf(t).local_addr || bindText(t) }}</td>
            <td class="mono">{{ targetText(t) }}</td>
            <td>{{ sshName(t.ssh_asset_id) }}</td>
            <td>
              <span class="tm-status" :class="statusOf(t).running ? 'on' : 'off'">
                <i class="dot"></i>{{ stateLabel(statusOf(t)) }}
              </span>
              <div v-if="statusOf(t).reconnects" class="muted">{{ $t('重连 {0} 次', [statusOf(t).reconnects]) }}</div>
              <div v-if="statusOf(t).last_error" class="tm-err">{{ statusOf(t).last_error }}</div>
            </td>
            <td class="mono">{{ fmtBytes(statusOf(t).stats?.bytes_up) }} / {{ fmtBytes(statusOf(t).stats?.bytes_down) }}</td>
            <td>{{ statusOf(t).stats?.connections ?? 0 }}</td>
            <td class="tm-ops">
              <button v-if="!statusOf(t).running || statusOf(t).error || statusOf(t).last_error || statusOf(t).reconnects"
                class="lm-icon-btn" :title="$t('诊断')" @click="aiDiagnose(t)">
                <v-icon size="15">mdi-creation-outline</v-icon>
              </button>
              <button v-if="statusOf(t).running" class="lm-btn ghost" @click="act(t, 'stop')">{{ $t('停止') }}</button>
              <button v-else class="lm-btn ghost tm-start" @click="act(t, 'start')">{{ $t('启动') }}</button>
              <button class="lm-btn ghost" @click="openForm(t)">{{ $t('编辑') }}</button>
              <button class="lm-btn ghost" :title="$t('打开 SSH 连接')"
                @click="openSsh(t)">{{ $t('打开 SSH') }}</button>
              <button v-if="viaFocus && focusIds.has(t.id) && statusOf(t).running"
                class="lm-btn primary" @click="openViaTunnel(t)">{{ $t('已运行，打开连接') }}</button>
              <button v-if="confirmDel === t.id" class="lm-btn danger" @click="act(t, 'delete')">{{ $t('确认删除') }}</button>
              <button v-else class="lm-btn ghost tm-del" @click="confirmDel = t.id">{{ $t('删除') }}</button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <LmDialog v-if="formOpen" :title="editingId ? $t('编辑隧道') : $t('新增隧道')" :width="560" preview @close="formOpen = false">
      <div class="tm-form-grid">
        <LmField :label="$t('名称')" required>
          <input v-model="form.name" class="lm-input" :placeholder="$t('如：生产 MySQL 转发')">
        </LmField>
        <LmField :label="$t('类型')">
          <select v-model="form.kind" class="lm-input">
            <option v-for="(label, v) in KINDS" :key="v" :value="v">{{ label }}</option>
          </select>
        </LmField>
        <LmField :label="$t('SSH 连接')" required>
          <select v-model="form.ssh_asset_id" class="lm-input">
            <option value="">{{ $t('请选择…') }}</option>
            <option v-for="a in sshAssets" :key="a.id" :value="String(a.id)">
              {{ $t(a.name) }}{{ $t('（') }}{{ a.host }}:{{ a.port }}{{ $t('）') }}
            </option>
          </select>
        </LmField>
        <div class="tm-port-row">
          <LmField :label="form.kind === 'remote' ? $t('远程绑定主机') : $t('本地绑定主机')">
            <input v-model="form.bind_host" class="lm-input mono">
          </LmField>
          <LmField :label="$t('绑定端口')" required>
            <input v-model.number="form.bind_port" class="lm-input mono" type="number">
          </LmField>
        </div>
        <div v-if="form.kind !== 'dynamic'" class="tm-port-row">
          <LmField :label="$t('目标主机')" required
            :hint="form.kind === 'local' ? $t('从 SSH 服务器视角可达的地址') : $t('本机要转发到的地址')">
            <input v-model="form.target_host" class="lm-input mono" placeholder="192.168.1.10">
          </LmField>
          <LmField :label="$t('目标端口')" required>
            <input v-model.number="form.target_port" class="lm-input mono" type="number">
          </LmField>
        </div>
        <LmField v-else :label="$t('说明')">
          <div class="muted tm-hint">
            {{ $t('启动后本机 {0}:{1} 即为 SOCKS5 代理，流量经 SSH 服务器转发。', [form.bind_host || '127.0.0.1', form.bind_port || '']) }}
          </div>
        </LmField>
      </div>
      <div v-if="formErr" class="lm-msg warn" style="margin-top:8px">{{ formErr }}</div>
      <template #footer>
        <button class="lm-btn" @click="formOpen = false">{{ $t('取消') }}</button>
        <button class="lm-btn primary" :disabled="saving" @click="save">
          {{ saving ? $t('保存中…') : $t('保存') }}
        </button>
      </template>
    </LmDialog>
  </div>
</template>

<script setup>
import { ref, reactive, computed, onMounted, onUnmounted } from 'vue'
import LmDialog from './LmDialog.vue'
import { useActiveInterval } from './use-active-interval.js'
import LmField from './LmField.vue'
import { inTauriEnv, tunnelList, tunnelCreate, tunnelUpdate, tunnelDelete, tunnelStart, tunnelStop, tunnelStatus } from '../../api/tauri.js'
import { loadAssets, mockTunnels, fmtBytes } from '../../api/tools.js'
import { errText } from '../../utils/errors.js'
import { storage } from '../../utils/storage.js'
import { t as $t } from '../../locales/index.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

const real = inTauriEnv()
const KINDS = {
  local: $t('本地转发 (-L)'),
  remote: $t('远程转发 (-R)'),
  dynamic: $t('动态 SOCKS5 (-D)'),
}

const tunnels = ref([])
const statuses = ref({})
const sshAssets = ref([])
const loading = ref(false)
const err = ref('')
const msg = ref('')
const formOpen = ref(false)
const editingId = ref('')
const formErr = ref('')
const saving = ref(false)
const confirmDel = ref('')
const form = reactive({
  name: '', kind: 'local', ssh_asset_id: '',
  bind_host: '127.0.0.1', bind_port: 13306,
  target_host: '', target_port: 3306,
})

const sshName = id => $t(sshAssets.value.find(a => String(a.id) === String(id))?.name) || id || '—'
const statusOf = t => statuses.value[t.id] || { running: false, stats: { bytes_up: 0, bytes_down: 0, connections: 0 } }
const bindText = t => `${t.bind_host || '127.0.0.1'}:${t.bind_port}`
const targetText = t => t.kind === 'dynamic' ? $t('SOCKS5 动态代理') : `${t.target_host}:${t.target_port}`
const runningCount = computed(() => tunnels.value.filter(t => statusOf(t).running).length)
const stateLabel = (st) => ({
  starting: $t('启动中'), running: $t('运行中'), degraded: $t('降级（转发异常）'),
  reconnecting: $t('重连中'), failed: $t('失败'), stopped: $t('已停止'),
}[st.state] || (st.running ? $t('运行中') : $t('已停止')))

async function load() {
  loading.value = true
  err.value = ''
  try {
    if (!sshAssets.value.length) sshAssets.value = (await loadAssets()).filter(a => a.kind === 'ssh')
    tunnels.value = real ? (await tunnelList() || []) : mockTunnels.list.map(t => ({ ...t }))
    await refreshStatus()
  } catch (e) {
    err.value = $t('加载隧道失败：') + errText(e)
  } finally {
    loading.value = false
  }
}

async function refreshStatus() {
  try {
    const list = real
      ? (await tunnelStatus() || [])
      : Object.values(mockTunnels.status).map(s => {
          if (s.running) { s.stats.bytes_up += 3200; s.stats.bytes_down += 18400 }
          return { ...s, stats: { ...s.stats } }
        })
    statuses.value = Object.fromEntries(list.map(s => [s.id, s]))
  } catch (e) {
    err.value = $t('刷新隧道状态失败：') + errText(e)
  }
}

// 阶段 2 隧道互跳：连接右键查看/经隧道打开时定位绑定或目标隧道；
// 无匹配且经隧道打开时预填新建表单（不自动创建/启动）。
const focusIds = ref(new Set()), viaFocus = ref(null)
function applyTunnelFocus() {
  let f = null
  f = storage.read('lmdesk-tunnel-focus', null)
  if (!f || Date.now() - (f.at || 0) > 60000) return
  viaFocus.value = f.viaTunnel ? f : null
  const matched = tunnels.value.filter(t =>
    String(t.ssh_asset_id) === String(f.focusAssetId || f.assetId)
    || (f.host && t.target_host === f.host
      && String(t.target_port) === String(f.port)))
  focusIds.value = new Set(matched.map(t => t.id))
  if (f.viaTunnel && !matched.length) {
    const ssh = sshAssets.value.find(a =>
      String(a.id) === String(f.focusAssetId)) || sshAssets.value[0]
    openForm(null)
    Object.assign(form, {
      name: $t('经隧道访问 {0}', [f.name || f.host || '']),
      ssh_asset_id: String(ssh?.id || ''),
      target_host: f.host || '', target_port: Number(f.port) || 0,
    })
    msg.value = $t('已预填隧道表单，确认后保存并启动')
  } else if (matched.length) {
    msg.value = $t('已定位 {0} 条相关隧道', [matched.length])
  }
}
function aiDiagnose(t) {
  const st = statusOf(t)
  runAiAction('tunnel.diagnose', { status: st, tunnel: t, title: '诊断',
    objectName: t.name, selection: st.error || st.last_error || '',
    evidence: [
      { label: $t('类型'), value: KINDS[t.kind] || t.kind },
      { label: $t('绑定'), value: st.local_addr || bindText(t) },
      { label: $t('目标'), value: targetText(t) },
      { label: 'SSH', value: sshName(t.ssh_asset_id) },
      { label: $t('状态'), value: stateLabel(st) },
    ],
    applyLabel: $t('预填编辑表单'),
    onApply: (after) => {
      const port = Number(String(after).split(':').pop())
      openForm(t)
      if (port > 0) form.bind_port = port
      msg.value = $t('已预填绑定端口，确认后保存并启动')
    } })
}
function openSsh(t) {
  dispatchSceneIntent({ kind: 'open-conn', mode: 'execute',
    source: { module: 'tunnel', label: $t('隧道：{0}', [t.name]) },
    target: { assetId: t.ssh_asset_id }, payload: {} })
}
function openViaTunnel(t) {
  const f = viaFocus.value
  if (f?.focusAssetId) dispatchSceneIntent({ kind: 'open-conn',
    mode: 'execute',
    source: { module: 'tunnel', label: $t('隧道：{0}', [t.name]) },
    target: { assetId: f.focusAssetId }, payload: {} })
}
let unlistenStatus = null
/* P11：隧道状态轮询只在页签激活且应用可见时跑，恢复时立即刷一次 */
useActiveInterval(refreshStatus, 3000, true, { onResume: () => refreshStatus() })
onMounted(async () => {
  await load(); applyTunnelFocus()
  if (real) {
    const { onTunnelStatus } = await import('../../api/remote-ext.js')
    unlistenStatus = await onTunnelStatus((st) => {
      if (st?.id) statuses.value = { ...statuses.value, [st.id]: st }
    }).catch(() => null)
  }
})
onUnmounted(() => { unlistenStatus?.() })

function openForm(t) {
  formErr.value = ''
  editingId.value = t?.id || ''
  Object.assign(form, t
    ? {
        name: t.name, kind: t.kind, ssh_asset_id: String(t.ssh_asset_id),
        bind_host: t.bind_host, bind_port: t.bind_port,
        target_host: t.target_host || '', target_port: t.target_port || 0,
      }
    : {
        name: '', kind: 'local', ssh_asset_id: String(sshAssets.value[0]?.id || ''),
        bind_host: '127.0.0.1', bind_port: 13306, target_host: '', target_port: 3306,
      })
  formOpen.value = true
}

function validate() {
  if (!form.name.trim()) return $t('名称不能为空')
  if (!form.ssh_asset_id) return $t('请选择 SSH 连接（没有时先在连接列表新建 SSH 连接）')
  if (!Number.isInteger(form.bind_port) || form.bind_port < 1 || form.bind_port > 65535) return $t('绑定端口请输入 1–65535')
  if (form.kind !== 'dynamic') {
    if (!form.target_host.trim()) return $t('目标主机不能为空')
    if (!Number.isInteger(form.target_port) || form.target_port < 1 || form.target_port > 65535) return $t('目标端口请输入 1–65535')
  }
  const dup = tunnels.value.find(t => t.id !== editingId.value
    && t.bind_port === form.bind_port
    && (t.bind_host || '127.0.0.1') === (form.bind_host.trim() || '127.0.0.1')
    && statusOf(t).running)
  if (dup) return $t('绑定地址与运行中的隧道「{0}」冲突', [dup.name])
  return ''
}

async function save() {
  formErr.value = validate()
  if (formErr.value) return
  saving.value = true
  const config = {
    id: editingId.value || '',
    name: form.name.trim(),
    kind: form.kind,
    ssh_asset_id: form.ssh_asset_id,
    bind_host: form.bind_host.trim() || '127.0.0.1',
    bind_port: form.bind_port,
    target_host: form.kind === 'dynamic' ? '' : form.target_host.trim(),
    target_port: form.kind === 'dynamic' ? 0 : form.target_port,
  }
  try {
    if (real) {
      editingId.value ? await tunnelUpdate(config) : await tunnelCreate(config)
    } else if (editingId.value) {
      Object.assign(mockTunnels.list.find(t => t.id === editingId.value), config)
    } else {
      config.id = 'tun-' + Date.now()
      mockTunnels.list.push(config)
      mockTunnels.status[config.id] = {
        id: config.id, running: false, local_addr: null,
        stats: { bytes_up: 0, bytes_down: 0, connections: 0 }, error: null,
      }
    }
    formOpen.value = false
    msg.value = real ? $t('已保存') : $t('已保存（浏览器模拟）')
    await load()
  } catch (e) {
    formErr.value = $t('保存失败：') + errText(e)
  } finally {
    saving.value = false
  }
}

async function act(t, action) {
  err.value = ''
  msg.value = ''
  try {
    if (real) await ({ start: tunnelStart, stop: tunnelStop, delete: tunnelDelete })[action](t.id)
    else if (action === 'delete') {
      mockTunnels.list = mockTunnels.list.filter(x => x.id !== t.id)
      delete mockTunnels.status[t.id]
    } else {
      const s = mockTunnels.status[t.id]
      s.running = action === 'start'
      s.error = null
      s.local_addr = s.running ? bindText(t) : null
      if (s.running) s.stats.connections = 1
    }
    confirmDel.value = ''
    msg.value = {
      start: $t('隧道「{0}」已启动', [t.name]),
      stop: $t('隧道「{0}」已停止', [t.name]),
      delete: $t('隧道「{0}」已删除', [t.name]),
    }[action] + (real ? '' : $t('（浏览器模拟）'))
    await load()
  } catch (e) {
    err.value = $t('操作失败：') + errText(e)
    await refreshStatus()
  }
}
</script>

<style scoped>
.tm-root{display:flex;flex-direction:column;min-height:0}
.tm-toolbar{padding-left:0;padding-right:0;border-bottom:none;height:auto;min-height:35px;margin-bottom:8px}
.tm-msg{margin:0 0 8px}
.tm-grid{max-height:420px;border-radius:4px}
.tm-empty{text-align:center;padding:26px !important;height:auto !important;white-space:normal !important}
.tm-err{color:var(--danger);font-size:11.5px;white-space:normal;margin-top:2px;line-height:1.35}
.tm-status{display:inline-flex;align-items:center;gap:5px;font-size:12px}
.tm-status .dot{width:7px;height:7px;border-radius:50%;background:var(--muted);flex:none}
.tm-status.on{color:var(--success)}
.tm-status.on .dot{background:var(--success)}
.tm-status.off{color:var(--muted)}
.tm-ops{display:flex;align-items:center;gap:2px}
.tm-focus{background:var(--hover,rgba(54,113,232,.08))}
.tm-start{color:var(--success)}
.tm-del{color:var(--danger)}
.tm-form-grid{display:grid;grid-template-columns:1fr 1fr;gap:0 16px}
.tm-port-row{display:grid;grid-template-columns:1fr 110px;gap:10px}
.tm-hint{font-size:12px;line-height:1.6;padding-top:4px}
</style>
