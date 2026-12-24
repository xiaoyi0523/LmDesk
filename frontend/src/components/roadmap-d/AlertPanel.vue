<template>
  <div class="rh-panel">
    <div class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-bell-alert-outline</v-icon>{{ $t('告警规则') }}
        <span class="sp"></span><span class="rh-sub">{{ $t('短时尖峰不报警，首次异常与恢复各记录一次') }}</span>
      </div>
      <div class="rh-toolbar">
        <input v-model="draft.name" class="lm-input mid" :placeholder="$t('规则名')">
        <input v-model="draft.target_id" class="lm-input mid" :placeholder="$t('目标连接 id')">
        <select v-model="draft.metric" class="lm-input">
          <option value="cpu">CPU</option>
          <option value="memory">{{ $t('内存') }}</option>
          <option value="disk">{{ $t('磁盘') }}</option>
        </select>
        <label class="rh-label">{{ $t('阈值') }} <input v-model.number="draft.threshold" type="number" class="lm-input narrow"></label>
        <label class="rh-label">{{ $t('持续秒') }} <input v-model.number="draft.duration_secs" type="number" class="lm-input narrow"></label>
        <label class="rh-label">{{ $t('恢复阈值') }} <input v-model.number="draft.recovery_threshold" type="number" class="lm-input narrow"></label>
        <button class="lm-btn primary" @click="addRule">{{ $t('添加规则') }}</button>
        <button class="lm-btn" :disabled="!rules.length" @click="evaluate">{{ $t('按采样评估') }}</button>
      </div>
      <div v-if="rules.length" class="lm-grid-wrap" style="margin-top:8px">
        <table class="lm-grid">
          <thead><tr><th>{{ $t('规则') }}</th><th>{{ $t('目标') }}</th><th>{{ $t('指标') }}</th>
            <th>{{ $t('阈值') }}</th><th>{{ $t('持续秒') }}</th><th>{{ $t('启用') }}</th><th></th></tr></thead>
          <tbody>
            <tr v-for="r in rules" :key="r.id">
              <td>{{ r.name }}</td><td class="rh-mono">{{ r.asset_id }}</td><td>{{ r.metric }}</td>
              <td>{{ r.threshold }}</td><td>{{ r.duration_secs }}</td>
              <td><input v-model="r.enabled" type="checkbox" @change="persist"></td>
              <td><button class="lm-btn danger" @click="rules = rules.filter((x) => x.id !== r.id); persist()">{{ $t('删除') }}</button></td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-if="events.length" style="margin-top:8px">
        <div v-for="(e, i) in events" :key="i" class="rh-kv">
          <span class="k"><span class="rh-tag" :class="e.kind === 'firing' ? 'bad' : 'ok'">{{ e.kind === 'firing' ? $t('异常') : $t('恢复') }}</span> {{ e.message }}</span>
          <span class="v">{{ fmtTime(e.ts_ms) }}</span>
        </div>
      </div>
    </div>

    <div class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-bell-alert-outline</v-icon>{{ $t('告警中心') }}
        <span class="sp"></span><span class="rh-sub">{{ $t('监控常驻采样统一评估，去重/静默/恢复在此') }}</span>
      </div>
      <div v-if="!centerIncidents.length" class="rh-empty">{{ $t('暂无告警；监控采样超阈值持续达标后在此出现，并同步到首页') }}</div>
      <div v-for="inc in centerIncidents" :key="inc.id" class="rh-kv" style="align-items:flex-start">
        <span class="k">
          <span class="rh-tag" :class="inc.state === 'recovered' ? 'ok' : 'bad'">
            {{ inc.state === 'recovered' ? $t('已恢复') : inc.state === 'silenced' ? $t('已静默') : inc.state === 'acked' ? $t('已确认') : $t('告警中') }}</span>
          {{ inc.source_name || inc.source_id }} · {{ metricLabel(inc.metric) }}
          {{ Math.round(inc.value) }}%（{{ $t('阈值') }} {{ inc.threshold }}%，×{{ inc.count }}）
          <div class="rh-sub">{{ inc.rule_name }} · {{ fmtTime(inc.last_at * 1000) }}</div>
          <div><TraceLinks :trace="traceFromIncident(inc)" /></div>
        </span>
        <AlertNextSteps v-if="inc.state !== 'recovered'" :incident="inc" manage />
      </div>
    </div>

    <div class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-alert-outline</v-icon>{{ $t('告警事件') }}
        <span class="sp"></span><span class="rh-sub">{{ incidents.length }} {{ $t('条（已合并重复）') }}</span>
      </div>
      <div v-if="!incidents.length" class="rh-empty">{{ $t('暂无告警事件；服务器离线、容器退出、数据库不可用、慢查询、备份逾期在此区分目标故障/采集失败/权限不足') }}</div>
      <div v-else class="lm-grid-wrap rh-scroll">
        <table class="lm-grid">
          <thead><tr><th>{{ $t('事件') }}</th><th>{{ $t('级别') }}</th><th>{{ $t('状态') }}</th>
            <th>{{ $t('次数') }}</th><th>{{ $t('最近') }}</th><th>{{ $t('操作') }}</th></tr></thead>
          <tbody>
            <tr v-for="inc in incidents" :key="inc.id">
              <td>{{ $t(inc.title || '') }}<div class="rh-sub">{{ $t(inc.detail || '') }}</div></td>
              <td><span class="rh-tag" :class="inc.severity === 'critical' ? 'bad' : inc.severity === 'warn' ? 'warn' : ''">{{ inc.severity === 'unknown' ? $t('未知') : inc.severity }}</span></td>
              <td>{{ stateLabel(inc) }}</td>
              <td>{{ inc.count }}</td>
              <td class="rh-mono">{{ fmtTime(inc.last_seen_ms) }}</td>
              <td>
                <div class="rh-row">
                  <button class="lm-btn" :disabled="inc.state !== 'active'" @click="ack(inc)">{{ $t('确认') }}</button>
                  <button class="lm-btn" @click="silence(inc)">{{ $t('静默 1 小时') }}</button>
                  <button class="lm-btn" @click="preview(inc)">{{ $t('通知预览') }}</button>
                  <button class="lm-btn" @click="showHistory = showHistory === inc.id ? '' : inc.id">{{ $t('回溯') }}</button>
                </div>
                <pre v-if="showHistory === inc.id" class="rh-pre" style="margin-top:6px">{{ inc.history.join('\n') }}</pre>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div v-if="previewPayload" class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-send-outline</v-icon>{{ $t('发送前预览（已脱敏）') }}
        <span class="sp"></span>
        <select v-model="channel" class="lm-input" @change="preview(previewIncident)">
          <option value="desktop">{{ $t('桌面通知') }}</option>
          <option value="webhook">Webhook</option>
          <option value="feishu">{{ $t('飞书') }}</option>
          <option value="dingtalk">{{ $t('钉钉') }}</option>
          <option value="wecom">{{ $t('企业微信') }}</option>
        </select>
      </div>
      <pre class="rh-pre">{{ JSON.stringify(previewPayload, null, 2) }}</pre>
      <div class="rh-toolbar" style="margin-top:8px">
        <input v-if="channel !== 'desktop'" v-model="webhookUrl" class="lm-input wide"
               :placeholder="$t('Webhook 地址（飞书/钉钉/企业微信机器人或自建）')">
        <button class="lm-btn primary" @click="send">{{ $t('确认发送') }}</button>
        <span v-if="sendNote" class="rh-sub">{{ sendNote }}</span>
      </div>
    </div>

    <div class="rh-grid">
      <div class="rh-sec">
        <div class="rh-sec-h"><v-icon size="15">mdi-certificate-outline</v-icon>{{ $t('证书到期') }}</div>
        <div v-if="!certs.length" class="rh-empty">{{ $t('暂无证书信息') }}</div>
        <div v-for="c in certs" :key="c.name" class="rh-kv">
          <span class="k">{{ c.name }}</span>
          <span class="v"><span class="rh-tag" :class="certClass(c)">{{ certText(c) }}</span></span>
        </div>
      </div>
      <div class="rh-sec">
        <div class="rh-sec-h"><v-icon size="15">mdi-harddisk</v-icon>{{ $t('磁盘耗尽预测') }}</div>
        <div v-if="!forecast" class="rh-empty">{{ $t('暂无磁盘历史') }}</div>
        <template v-else>
          <div class="rh-kv"><span class="k">{{ $t('状态') }}</span><span class="v">{{ forecast.status }}</span></div>
          <div v-if="forecast.eta_ms" class="rh-kv"><span class="k">{{ $t('预计耗尽') }}</span><span class="v">{{ fmtTime(forecast.eta_ms) }}</span></div>
          <div class="rh-sub">{{ forecast.basis }}</div>
        </template>
      </div>
      <div class="rh-sec">
        <div class="rh-sec-h"><v-icon size="15">mdi-view-dashboard-outline</v-icon>{{ $t('多主机看板') }}</div>
        <div v-if="!dashboards.length" class="rh-empty">{{ $t('暂无自定义看板') }}</div>
        <div v-for="d in dashboards" :key="d.id">
          <div class="rh-sub" style="font-weight:600;color:var(--text)">{{ d.name }}</div>
          <div v-for="(w, i) in d.widgets" :key="i" class="rh-kv">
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
import { ref, computed, onMounted } from 'vue'
import { alertEvaluate, alertPreview, alertAction, desktopNotify, diskForecast, certLevel } from '../../api/roadmap-d.js'
import { guardGet, guardSet } from '../../api/guard-state.js'
import AlertNextSteps from '../monitor/AlertNextSteps.vue'
import TraceLinks from '../shared/TraceLinks.vue'
import { traceFromIncident } from '../../api/trace-chain.js'
import { alertCenter, loadAlertCenter, saveAlertRules,
  normalizeAlertRule, METRIC_LABEL } from '../../api/alert-engine.js'
import { t as $t } from '../../locales/index.js'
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
const draft = ref({ name: '', target_id: '', metric: 'cpu', threshold: 90, duration_secs: 60, recovery_threshold: 80 })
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

const centerIncidents = computed(() => alertCenter.incidents)
const metricLabel = (m) => $t(METRIC_LABEL[m] || m)
async function persist() {
  // 规则写共享告警引擎存储：监控常驻采样/自动化触发器同一份阈值
  saveAlertRules(rules.value)
  rules.value = alertCenter.rules
  await guardSet('alert_state', { rules: rules.value, events: events.value,
    incidents: incidents.value }).catch((e) => { sendNote.value = String(e?.message || e) })
}
onMounted(async () => {
  loadAlertCenter()
  const saved = await guardGet('alert_state', null).catch(() => null)
  if (saved) {
    events.value = saved.events || []
    incidents.value = saved.incidents || []
    // 存量规则（cpu_percent/target_id 旧形状）迁移进共享存储
    if (!alertCenter.rules.length && saved.rules?.length)
      saveAlertRules(saved.rules)
  }
  rules.value = alertCenter.rules
  const cfg = await guardGet('webhook_config', null).catch(() => null)
  if (cfg?.url) webhookUrl.value = cfg.url
})
async function addRule() {
  // 缺字段必须给校验提示，不能静默无反应（全功能测试问题 1）
  const toast = (msg) => dispatchEvent(new CustomEvent('lmdesk:toast', { detail: msg }))
  if (!draft.value.name.trim()) { toast($t('请填写规则名')); return }
  if (!draft.value.target_id.trim()) { toast($t('请填写目标连接 id')); return }
  rules.value = [...rules.value, normalizeAlertRule({
    id: `rule-${Date.now()}`, name: draft.value.name,
    asset_id: draft.value.target_id, metric: draft.value.metric,
    threshold: draft.value.threshold,
    duration_secs: draft.value.duration_secs,
    recovery_threshold: draft.value.recovery_threshold,
    silence_secs: 1800, enabled: true,
  })]
  await persist()
}
async function evaluate() {
  const result = await alertEvaluate(rules.value, props.samples, props.observations)
  events.value = result.events
  incidents.value = result.incidents
  await persist()
  emit('evaluated', result)
}
async function ack(inc) {
  await alertAction(inc, 'ack').catch((e) => { sendNote.value = String(e?.message || e) })
  inc.state = 'acked'
  inc.history.push(`acked@${Date.now()}`)
  await persist()
  emit('incident-changed', inc)
}
async function silence(inc) {
  await alertAction(inc, 'silence').catch((e) => { sendNote.value = String(e?.message || e) })
  inc.state = 'silenced'
  inc.silenced_until_ms = Date.now() + 3600000
  inc.history.push(`silenced_until@${inc.silenced_until_ms}`)
  await persist()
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
    // 配置加密落库，后端签名/重试/SSRF 校验发送（22），前端不直连
    const prev = await guardGet('webhook_config', {}).catch(() => ({}))
    await guardSet('webhook_config', { ...prev, url: webhookUrl.value.trim() })
    const r = await alertAction(inc, 'notify')
    sendNote.value = r?.webhook?.ok ? $t('已发送')
      : `${$t('发送失败')}：${r?.webhook?.error || r?.webhook?.skipped || ''}`
  } catch (e) {
    sendNote.value = `${$t('发送失败')}：${e?.message || e}`
  }
}
</script>
