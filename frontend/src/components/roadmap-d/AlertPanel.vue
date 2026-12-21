<template>
  <div class="rd">
    <div class="mon-card">
      <div class="mon-card-h"><v-icon size="15">mdi-bell-alert-outline</v-icon>{{ $t('告警规则') }}
        <span class="sp"></span><span class="mon-sub">{{ $t('短时尖峰不报警，首次异常与恢复各记录一次') }}</span>
      </div>
      <div class="rd-row">
        <input v-model="draft.name" class="rd-input" :placeholder="$t('规则名')" style="width:130px">
        <input v-model="draft.target_id" class="rd-input" :placeholder="$t('目标连接 id')" style="width:130px">
        <select v-model="draft.metric" class="rd-select">
          <option value="cpu_percent">CPU</option>
          <option value="memory_percent">{{ $t('内存') }}</option>
          <option value="disk_percent">{{ $t('磁盘') }}</option>
        </select>
        <label class="mon-sub">{{ $t('阈值') }} <input v-model.number="draft.threshold" type="number" class="rd-input" style="width:64px"></label>
        <label class="mon-sub">{{ $t('持续秒') }} <input v-model.number="draft.duration_secs" type="number" class="rd-input" style="width:64px"></label>
        <label class="mon-sub">{{ $t('恢复阈值') }} <input v-model.number="draft.recovery_threshold" type="number" class="rd-input" style="width:64px"></label>
        <button class="rd-btn primary" @click="addRule">{{ $t('添加规则') }}</button>
        <button class="rd-btn" :disabled="!rules.length" @click="evaluate">{{ $t('按采样评估') }}</button>
      </div>
      <table v-if="rules.length" class="mon-table" style="margin-top:8px">
        <thead><tr><th>{{ $t('规则') }}</th><th>{{ $t('目标') }}</th><th>{{ $t('指标') }}</th>
          <th class="num">{{ $t('阈值') }}</th><th class="num">{{ $t('持续秒') }}</th><th>{{ $t('启用') }}</th><th></th></tr></thead>
        <tbody>
          <tr v-for="r in rules" :key="r.id">
            <td>{{ r.name }}</td><td class="mon-mono">{{ r.target_id }}</td><td>{{ r.metric }}</td>
            <td class="num">{{ r.threshold }}</td><td class="num">{{ r.duration_secs }}</td>
            <td><input v-model="r.enabled" type="checkbox"></td>
            <td><button class="rd-btn danger" @click="rules = rules.filter((x) => x.id !== r.id)">{{ $t('删除') }}</button></td>
          </tr>
        </tbody>
      </table>
      <div v-if="events.length" style="margin-top:8px">
        <div v-for="(e, i) in events" :key="i" class="mon-kv">
          <span class="k"><span class="mon-chip" :class="e.kind === 'firing' ? 'bad' : 'ok'">{{ e.kind === 'firing' ? $t('异常') : $t('恢复') }}</span> {{ e.message }}</span>
          <span class="v">{{ fmtTime(e.ts_ms) }}</span>
        </div>
      </div>
    </div>

    <div class="mon-card">
      <div class="mon-card-h"><v-icon size="15">mdi-alert-outline</v-icon>{{ $t('告警事件') }}
        <span class="sp"></span><span class="mon-sub">{{ incidents.length }} {{ $t('条（已合并重复）') }}</span>
      </div>
      <div v-if="!incidents.length" class="mon-empty">{{ $t('暂无告警事件；服务器离线、容器退出、数据库不可用、慢查询、备份逾期在此区分目标故障/采集失败/权限不足') }}</div>
      <table v-else class="mon-table">
        <thead><tr><th>{{ $t('事件') }}</th><th>{{ $t('级别') }}</th><th>{{ $t('状态') }}</th>
          <th class="num">{{ $t('次数') }}</th><th>{{ $t('最近') }}</th><th>{{ $t('操作') }}</th></tr></thead>
        <tbody>
          <tr v-for="inc in incidents" :key="inc.id">
            <td>{{ inc.title }}<div class="mon-sub">{{ inc.detail }}</div></td>
            <td><span class="mon-chip" :class="inc.severity === 'critical' ? 'bad' : inc.severity === 'warn' ? 'warn' : ''">{{ inc.severity === 'unknown' ? $t('未知') : inc.severity }}</span></td>
            <td>{{ stateLabel(inc) }}</td>
            <td class="num">{{ inc.count }}</td>
            <td class="mon-mono">{{ fmtTime(inc.last_seen_ms) }}</td>
            <td>
              <div class="rd-row">
                <button class="rd-btn" :disabled="inc.state !== 'active'" @click="ack(inc)">{{ $t('确认') }}</button>
                <button class="rd-btn" @click="silence(inc)">{{ $t('静默 1 小时') }}</button>
                <button class="rd-btn" @click="preview(inc)">{{ $t('通知预览') }}</button>
                <button class="rd-btn" @click="showHistory = showHistory === inc.id ? '' : inc.id">{{ $t('回溯') }}</button>
              </div>
              <pre v-if="showHistory === inc.id" class="rd-pre" style="margin-top:6px">{{ inc.history.join('\n') }}</pre>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <div v-if="previewPayload" class="mon-card">
      <div class="mon-card-h"><v-icon size="15">mdi-send-outline</v-icon>{{ $t('发送前预览（已脱敏）') }}
        <span class="sp"></span>
        <select v-model="channel" class="rd-select" @change="preview(previewIncident)">
          <option value="desktop">{{ $t('桌面通知') }}</option>
          <option value="webhook">Webhook</option>
          <option value="feishu">{{ $t('飞书') }}</option>
          <option value="dingtalk">{{ $t('钉钉') }}</option>
          <option value="wecom">{{ $t('企业微信') }}</option>
        </select>
      </div>
      <pre class="rd-pre">{{ JSON.stringify(previewPayload, null, 2) }}</pre>
      <div class="rd-row" style="margin-top:8px">
        <input v-if="channel !== 'desktop'" v-model="webhookUrl" class="rd-input" style="flex:1"
               :placeholder="$t('Webhook 地址（飞书/钉钉/企业微信机器人或自建）')">
        <button class="rd-btn primary" @click="send">{{ $t('确认发送') }}</button>
        <span v-if="sendNote" class="mon-sub">{{ sendNote }}</span>
      </div>
    </div>

    <div class="rd-grid">
      <div class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-certificate-outline</v-icon>{{ $t('证书到期') }}</div>
        <div v-if="!certs.length" class="mon-empty">{{ $t('暂无证书信息') }}</div>
        <div v-for="c in certs" :key="c.name" class="mon-kv">
          <span class="k">{{ c.name }}</span>
          <span class="v"><span class="mon-chip" :class="certClass(c)">{{ certText(c) }}</span></span>
        </div>
      </div>
      <div class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-harddisk</v-icon>{{ $t('磁盘耗尽预测') }}</div>
        <div v-if="!forecast" class="mon-empty">{{ $t('暂无磁盘历史') }}</div>
        <template v-else>
          <div class="mon-kv"><span class="k">{{ $t('状态') }}</span><span class="v">{{ forecast.status }}</span></div>
          <div v-if="forecast.eta_ms" class="mon-kv"><span class="k">{{ $t('预计耗尽') }}</span><span class="v">{{ fmtTime(forecast.eta_ms) }}</span></div>
          <div class="mon-sub">{{ forecast.basis }}</div>
        </template>
      </div>
      <div class="mon-card">
        <div class="mon-card-h"><v-icon size="15">mdi-view-dashboard-outline</v-icon>{{ $t('多主机看板') }}</div>
        <div v-if="!dashboards.length" class="mon-empty">{{ $t('暂无自定义看板') }}</div>
        <div v-for="d in dashboards" :key="d.id">
          <div class="mon-sub" style="font-weight:650;color:var(--text)">{{ d.name }}</div>
          <div v-for="(w, i) in d.widgets" :key="i" class="mon-kv">
            <span class="k">{{ w.host_id }} · {{ w.metric }}</span><span class="v">span {{ w.span }}</span>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup>
// ALERT01-04：阈值规则、故障分类事件、确认/静默/合并/回溯、
// 脱敏预览后发送（桌面通知先行，Webhook/飞书/钉钉/企业微信同载荷）、
// 证书到期、磁盘预测、多主机看板。
import { ref, computed } from 'vue'
import { alertEvaluate, alertPreview, desktopNotify, diskForecast, certLevel } from '../../api/roadmap-d.js'
import { t as $t } from '../../locales/index.js'
import '../monitor/monitor.css'
import './roadmap-d.css'

const props = defineProps({
  // 指标采样 [{target_id,metric,ts_ms,value}]
  samples: { type: Array, default: () => [] },
  // 故障观测 [{target_id,target_name,kind,status,ts_ms,detail,value,threshold}]
  observations: { type: Array, default: () => [] },
  // 证书 [{name,not_after_ms}]
  certs: { type: Array, default: () => [] },
  // 磁盘历史 {points:[[ts_ms,used_bytes]],total_bytes}
  diskHistory: { type: Object, default: null },
  dashboards: { type: Array, default: () => [] },
})
const emit = defineEmits(['evaluated', 'incident-changed'])

const rules = ref([])
const events = ref([])
const incidents = ref([])
const draft = ref({ name: '', target_id: '', metric: 'cpu_percent', threshold: 90, duration_secs: 60, recovery_threshold: 80 })
const channel = ref('desktop')
const webhookUrl = ref('')
const previewIncident = ref(null)
const previewPayload = ref(null)
const sendNote = ref('')
const showHistory = ref('')

const forecast = computed(() => props.diskHistory
  ? diskForecast(props.diskHistory.points, props.diskHistory.total_bytes) : null)

function fmtTime(ms) { return ms ? new Date(ms).toLocaleString() : '' }
function stateLabel(inc) {
  if (inc.state === 'silenced') return `${$t('已静默')}（${$t('至')} ${fmtTime(inc.silenced_until_ms)}）`
  return { active: $t('未处理'), acked: $t('已确认'), resolved: $t('已恢复') }[inc.state] || inc.state
}
function certDays(c) { return Math.floor((c.not_after_ms - Date.now()) / 86400000) }
function certText(c) {
  const d = certDays(c)
  return d < 0 ? `${$t('已过期')} ${-d} ${$t('天')}` : `${d} ${$t('天后到期')}`
}
function certClass(c) {
  return { expired: 'bad', critical: 'bad', warn: 'warn', ok: 'ok' }[certLevel(certDays(c))]
}

function addRule() {
  if (!draft.value.name.trim() || !draft.value.target_id.trim()) return
  rules.value.push({
    id: `rule-${Date.now()}`, ...draft.value,
    recovery_duration_secs: 30, enabled: true,
  })
}
async function evaluate() {
  const result = await alertEvaluate(rules.value, props.samples, props.observations)
  events.value = result.events
  incidents.value = result.incidents
  emit('evaluated', result)
}
function ack(inc) {
  inc.state = 'acked'
  inc.history.push(`acked@${Date.now()}`)
  emit('incident-changed', inc)
}
function silence(inc) {
  inc.state = 'silenced'
  inc.silenced_until_ms = Date.now() + 3600000
  inc.history.push(`silenced_until@${inc.silenced_until_ms}`)
  emit('incident-changed', inc)
}
async function preview(inc) {
  previewIncident.value = inc
  sendNote.value = ''
  previewPayload.value = await alertPreview(channel.value, inc)
}
async function send() {
  const inc = previewIncident.value
  if (!inc || !previewPayload.value) return
  if (channel.value === 'desktop') {
    const ok = await desktopNotify(previewPayload.value.title, previewPayload.value.body)
    sendNote.value = ok ? $t('桌面通知已发送') : $t('桌面通知未获授权，已保留在事件列表')
    return
  }
  if (!webhookUrl.value.trim()) { sendNote.value = $t('请填写 Webhook 地址'); return }
  try {
    const resp = await fetch(webhookUrl.value.trim(), {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(previewPayload.value),
    })
    sendNote.value = resp.ok ? $t('已发送') : `${$t('发送失败')}：HTTP ${resp.status}`
  } catch (e) {
    sendNote.value = `${$t('发送失败')}：${e?.message || e}`
  }
}
</script>
