<template>
  <HxDialog v-if="!embedded" ref="dlg" :title="$t('SSH 隧道管理')" :width="980" preview @close="$emit('close')">
    <TunnelBody ref="body" />
    <template #footer><button class="hx-btn" @click="$refs.dlg.close()">{{ $t('关闭') }}</button></template>
  </HxDialog>
  <TunnelBody v-else />
</template>
<script setup>
import { defineComponent, h, ref, reactive, computed, onMounted, onUnmounted } from 'vue'
import HxDialog from './HxDialog.vue'
import HxField from './HxField.vue'
import { inTauriEnv, tunnelList, tunnelCreate, tunnelUpdate, tunnelDelete, tunnelStart, tunnelStop, tunnelStatus } from '../../api/tauri.js'
import { loadAssets, mockTunnels, fmtBytes } from '../../api/tools.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

defineProps({ embedded: { type: Boolean, default: false } })
defineEmits(['close'])
const real = inTauriEnv()
const KINDS = { local: $t('本地转发 (-L)'), remote: $t('远程转发 (-R)'), dynamic: $t('动态 SOCKS5 (-D)') }

const TunnelBody = defineComponent({
  setup() {
    const tunnels = ref([]), statuses = ref({}), sshAssets = ref([])
    const loading = ref(false), err = ref(''), msg = ref('')
    const formOpen = ref(false), editingId = ref(''), formErr = ref(''), saving = ref(false)
    const confirmDel = ref('')
    const form = reactive({ name: '', kind: 'local', ssh_asset_id: '', bind_host: '127.0.0.1',
      bind_port: 13306, target_host: '', target_port: 3306 })
    const sshName = id => $t(sshAssets.value.find(a => String(a.id) === String(id))?.name) || id || '—'
    const statusOf = t => statuses.value[t.id] || { running: false, stats: { bytes_up: 0, bytes_down: 0, connections: 0 } }
    const bindText = t => `${t.bind_host || '127.0.0.1'}:${t.bind_port}`
    const targetText = t => t.kind === 'dynamic' ? $t('SOCKS5 动态代理') : `${t.target_host}:${t.target_port}`

    async function load() {
      loading.value = true; err.value = ''
      try {
        if (!sshAssets.value.length) sshAssets.value = (await loadAssets()).filter(a => a.kind === 'ssh')
        tunnels.value = real ? (await tunnelList() || []) : mockTunnels.list.map(t => ({ ...t }))
        await refreshStatus()
      } catch (e) { err.value = $t('加载隧道失败：') + errText(e) }
      finally { loading.value = false }
    }
    async function refreshStatus() {
      try {
        const list = real ? (await tunnelStatus() || [])
          : Object.values(mockTunnels.status).map(s => {
              if (s.running) { s.stats.bytes_up += 3200; s.stats.bytes_down += 18400 }
              return { ...s, stats: { ...s.stats } }
            })
        statuses.value = Object.fromEntries(list.map(s => [s.id, s]))
      } catch (e) { err.value = $t('刷新隧道状态失败：') + errText(e) }
    }
    let timer = null
    onMounted(() => { load(); timer = setInterval(refreshStatus, 3000) })
    onUnmounted(() => clearInterval(timer))

    function openForm(t) {
      formErr.value = ''; editingId.value = t?.id || ''
      Object.assign(form, t ? { name: t.name, kind: t.kind, ssh_asset_id: String(t.ssh_asset_id),
          bind_host: t.bind_host, bind_port: t.bind_port, target_host: t.target_host || '', target_port: t.target_port || 0 }
        : { name: '', kind: 'local', ssh_asset_id: String(sshAssets.value[0]?.id || ''),
            bind_host: '127.0.0.1', bind_port: 13306, target_host: '', target_port: 3306 })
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
      const dup = tunnels.value.find(t => t.id !== editingId.value && t.bind_port === form.bind_port &&
        (t.bind_host || '127.0.0.1') === (form.bind_host.trim() || '127.0.0.1') && statusOf(t).running)
      if (dup) return $t('绑定地址与运行中的隧道「{0}」冲突', [dup.name])
      return ''
    }
    async function save() {
      formErr.value = validate(); if (formErr.value) return
      saving.value = true
      const config = { id: editingId.value || '', name: form.name.trim(), kind: form.kind,
        ssh_asset_id: form.ssh_asset_id, bind_host: form.bind_host.trim() || '127.0.0.1',
        bind_port: form.bind_port, target_host: form.kind === 'dynamic' ? '' : form.target_host.trim(),
        target_port: form.kind === 'dynamic' ? 0 : form.target_port }
      try {
        if (real) { editingId.value ? await tunnelUpdate(config) : await tunnelCreate(config) }
        else if (editingId.value) Object.assign(mockTunnels.list.find(t => t.id === editingId.value), config)
        else {
          config.id = 'tun-' + Date.now(); mockTunnels.list.push(config)
          mockTunnels.status[config.id] = { id: config.id, running: false, local_addr: null,
            stats: { bytes_up: 0, bytes_down: 0, connections: 0 }, error: null }
        }
        formOpen.value = false; msg.value = real ? $t('已保存') : $t('已保存（浏览器模拟）')
        await load()
      } catch (e) { formErr.value = $t('保存失败：') + errText(e) }
      finally { saving.value = false }
    }
    async function act(t, action) {
      err.value = ''; msg.value = ''
      try {
        if (real) await ({ start: tunnelStart, stop: tunnelStop, delete: tunnelDelete })[action](t.id)
        else if (action === 'delete') {
          mockTunnels.list = mockTunnels.list.filter(x => x.id !== t.id); delete mockTunnels.status[t.id]
        } else {
          const s = mockTunnels.status[t.id]
          s.running = action === 'start'; s.error = null
          s.local_addr = s.running ? bindText(t) : null
          if (s.running) s.stats.connections = 1
        }
        confirmDel.value = ''
        msg.value = { start: $t('隧道「{0}」已启动', [t.name]), stop: $t('隧道「{0}」已停止', [t.name]), delete: $t('隧道「{0}」已删除', [t.name]) }[action] +
          (real ? '' : $t('（浏览器模拟）'))
        await load()
      } catch (e) { err.value = $t('操作失败：') + errText(e); await refreshStatus() }
    }
    const runningCount = computed(() => tunnels.value.filter(t => statusOf(t).running).length)

    return () => h('div', [
      h('div', { style: 'display:flex;gap:8px;align-items:center;margin-bottom:12px;flex-wrap:wrap' }, [
        h('span', { class: 'muted' }, $t('共 {0} 条隧道 · 运行中 {1} 条 · 状态每 3 秒自动刷新', [tunnels.value.length, runningCount.value])),
        h('span', { style: 'flex:1' }),
        h('button', { class: 'hx-btn', onClick: load, disabled: loading.value }, $t('刷新')),
        h('button', { class: 'hx-btn primary', onClick: () => openForm(null) }, $t('＋ 新增隧道')),
      ]),
      err.value ? h('div', { class: 'hx-msg warn', style: 'margin-bottom:10px' }, err.value) : null,
      msg.value ? h('div', { class: 'hx-msg ok', style: 'margin-bottom:10px' }, msg.value) : null,
      !sshAssets.value.length && !loading.value
        ? h('div', { class: 'hx-msg warn', style: 'margin-bottom:10px' }, $t('暂无 SSH 连接，隧道需要绑定一个 SSH 连接，请先在连接列表新建。')) : null,
      h('div', { class: 'hx-grid-wrap', style: 'max-height:420px' }, [
        h('table', { class: 'hx-grid' }, [
          h('thead', [h('tr', [$t('名称'), $t('类型'), $t('绑定'), $t('目标'), $t('SSH 连接'), $t('状态'), $t('流量 ↑/↓'), $t('连接'), $t('操作')]
            .map(x => h('th', x)))]),
          h('tbody', tunnels.value.length ? tunnels.value.map(t => {
            const s = statusOf(t)
            return h('tr', { key: t.id }, [
              h('td', [h('b', t.name), s.error ? h('div', { style: 'color:var(--danger);font-size:11.5px;white-space:normal' }, s.error) : null]),
              h('td', [h('span', { class: 'hx-tag' }, KINDS[t.kind] || t.kind)]),
              h('td', { class: 'mono' }, s.local_addr || bindText(t)),
              h('td', { class: 'mono' }, targetText(t)),
              h('td', sshName(t.ssh_asset_id)),
              h('td', [h('span', { style: `color:${s.running ? 'var(--success)' : 'var(--muted)'}` },
                s.running ? $t('● 运行中') : $t('○ 已停止'))]),
              h('td', { class: 'mono' }, `${fmtBytes(s.stats?.bytes_up)} / ${fmtBytes(s.stats?.bytes_down)}`),
              h('td', String(s.stats?.connections ?? 0)),
              h('td', [
                s.running
                  ? h('button', { class: 'hx-btn ghost', onClick: () => act(t, 'stop') }, $t('停止'))
                  : h('button', { class: 'hx-btn ghost', style: 'color:var(--success)', onClick: () => act(t, 'start') }, $t('启动')),
                h('button', { class: 'hx-btn ghost', onClick: () => openForm(t) }, $t('编辑')),
                confirmDel.value === t.id
                  ? h('button', { class: 'hx-btn danger', onClick: () => act(t, 'delete') }, $t('确认删除'))
                  : h('button', { class: 'hx-btn ghost', style: 'color:var(--danger)',
                      onClick: () => confirmDel.value = t.id }, $t('删除')),
              ]),
            ])
          }) : [h('tr', [h('td', { colspan: 9, class: 'muted', style: 'text-align:center;padding:26px' },
            loading.value ? $t('加载中…') : $t('暂无隧道，点击「新增隧道」创建'))])]),
        ]),
      ]),
      formOpen.value ? h('div', { style: 'margin-top:16px;border:1px solid var(--border-soft);border-radius:8px;padding:14px' }, [
        h('b', { style: 'display:block;margin-bottom:12px' }, editingId.value ? $t('编辑隧道') : $t('新增隧道')),
        h('div', { style: 'display:grid;grid-template-columns:1fr 1fr;gap:0 16px' }, [
          h(HxField, { label: $t('名称'), required: true }, () => h('input', { class: 'hx-input', value: form.name,
            placeholder: $t('如：生产 MySQL 转发'), onInput: e => form.name = e.target.value })),
          h(HxField, { label: $t('类型') }, () => h('select', { class: 'hx-input', value: form.kind,
            onChange: e => form.kind = e.target.value },
            Object.entries(KINDS).map(([v, label]) => h('option', { value: v }, label)))),
          h(HxField, { label: $t('SSH 连接'), required: true }, () => h('select', { class: 'hx-input', value: form.ssh_asset_id,
            onChange: e => form.ssh_asset_id = e.target.value },
            [h('option', { value: '' }, $t('请选择…')),
             ...sshAssets.value.map(a => h('option', { value: String(a.id) }, `${$t(a.name)}${$t('（')}${a.host}:${a.port}${$t('）')}`))])),
          h('div', { style: 'display:grid;grid-template-columns:1fr 110px;gap:10px' }, [
            h(HxField, { label: form.kind === 'remote' ? $t('远程绑定主机') : $t('本地绑定主机') }, () =>
              h('input', { class: 'hx-input mono', value: form.bind_host, onInput: e => form.bind_host = e.target.value })),
            h(HxField, { label: $t('绑定端口'), required: true }, () =>
              h('input', { class: 'hx-input mono', type: 'number', value: form.bind_port,
                onInput: e => form.bind_port = Number(e.target.value) })),
          ]),
          form.kind !== 'dynamic' ? h('div', { style: 'display:grid;grid-template-columns:1fr 110px;gap:10px' }, [
            h(HxField, { label: $t('目标主机'), required: true, hint: form.kind === 'local' ? $t('从 SSH 服务器视角可达的地址') : $t('本机要转发到的地址') }, () =>
              h('input', { class: 'hx-input mono', value: form.target_host, placeholder: '192.168.1.10',
                onInput: e => form.target_host = e.target.value })),
            h(HxField, { label: $t('目标端口'), required: true }, () =>
              h('input', { class: 'hx-input mono', type: 'number', value: form.target_port,
                onInput: e => form.target_port = Number(e.target.value) })),
          ]) : h(HxField, { label: $t('说明') }, () =>
            h('div', { class: 'muted', style: 'font-size:12px;line-height:1.6' },
              $t('启动后本机 {0}:{1} 即为 SOCKS5 代理，流量经 SSH 服务器转发。', [form.bind_host || '127.0.0.1', form.bind_port || '']))),
        ]),
        formErr.value ? h('div', { class: 'hx-msg warn', style: 'margin-bottom:10px' }, formErr.value) : null,
        h('div', { style: 'display:flex;gap:8px;justify-content:flex-end' }, [
          h('button', { class: 'hx-btn', onClick: () => formOpen.value = false }, $t('取消')),
          h('button', { class: 'hx-btn primary', disabled: saving.value, onClick: save },
            saving.value ? $t('保存中…') : $t('保存')),
        ]),
      ]) : null,
    ])
  },
})
</script>
