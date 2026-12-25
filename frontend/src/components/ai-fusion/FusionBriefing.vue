<template>
  <!-- AI 早报：headline 即标题，关键数字大格、元信息 chip、待关注事故列表 -->
  <section class="brief">
    <div v-if="error" class="err-row">
      <div class="af-err grow" role="alert">{{ $t('早报加载失败：{0}', [error]) }}</div>
      <button class="icon-btn" :title="$t('刷新')" :disabled="loading" @click="load">
        <v-icon size="16" :class="{ spin: loading }">mdi-refresh</v-icon></button>
    </div>
    <div v-else-if="loading && !data" class="af-empty">
      <v-icon size="22" class="spin">mdi-loading</v-icon>{{ $t('正在汇总今日变化…') }}</div>
    <div v-else-if="!data?.hasData" class="af-empty">
      <v-icon size="22">mdi-weather-sunny</v-icon>{{ $t('暂无早报数据') }}
      <button class="icon-btn" :title="$t('刷新')" :disabled="loading" @click="load">
        <v-icon size="16" :class="{ spin: loading }">mdi-refresh</v-icon></button>
    </div>

    <article v-else class="card">
      <header class="head">
        <h3>{{ data.headline }}</h3>
        <span v-if="data.generatedAtMs" class="chip">
          <v-icon size="12">mdi-clock-outline</v-icon>{{ fmtTime(data.generatedAtMs) }}</span>
        <button class="icon-btn" :title="$t('刷新')" :disabled="loading" @click="load">
          <v-icon size="16" :class="{ spin: loading }">mdi-refresh</v-icon></button>
      </header>
      <p v-if="data.summary" class="lead">{{ data.summary }}</p>

      <div class="metrics">
        <div v-for="m in metrics" :key="m.key" class="metric">
          <div class="m-top">
            <span class="m-val" :class="m.tone">{{ fmtNum(m.value) }}</span>
            <v-icon size="16" class="m-ico">{{ m.icon }}</v-icon>
          </div>
          <div class="m-label">{{ $t(m.key) }}</div>
        </div>
        <div v-if="data.budget" class="metric">
          <div class="m-top">
            <span class="m-val">{{ fmtNum(data.budget.remainingToday) }}</span>
            <v-icon size="16" class="m-ico">mdi-gauge</v-icon>
          </div>
          <div class="m-label">{{ $t('今日 token 预算剩余') }}</div>
          <div class="m-bar"><span :style="{ width: budgetPct + '%' }"></span></div>
          <div class="m-sub">/ {{ fmtNum(data.budget.dailyTokenLimit) }}</div>
        </div>
      </div>

      <div v-if="data.runsByStatus.length || data.scenes.length" class="meta">
        <div v-if="data.runsByStatus.length" class="meta-row">
          <span class="meta-label">{{ $t('运行记录') }}</span>
          <span v-for="r in data.runsByStatus" :key="r.status" class="pill" :class="tone(r.status)">
            {{ statusLabel(r.status) }}<b>{{ r.count }}</b></span>
        </div>
        <div v-if="data.scenes.length" class="meta-row">
          <span class="meta-label">{{ $t('可用场景') }}</span>
          <span v-for="s in data.scenes" :key="s.scene" class="chip"
            :title="$t('{0} 个工具', [s.toolCount])">
            <v-icon size="13">{{ sceneIcon(s.scene) }}</v-icon>{{ sceneLabel(s.scene) }}
            <b>{{ s.toolCount }}</b></span>
        </div>
      </div>

      <div v-if="data.availabilityNotes.length" class="notes">
        <div v-for="(n, i) in data.availabilityNotes" :key="i" class="note">
          <v-icon size="15">mdi-information-outline</v-icon><span>{{ n }}</span>
        </div>
      </div>

      <div v-if="data.incidents.top.length" class="incidents">
        <button v-for="it in data.incidents.top" :key="it.id" class="incident"
          @click="openAttention(it)">
          <span class="st-ico" :class="sev(it.severity).tone">
            <v-icon size="17">{{ sev(it.severity).icon }}</v-icon></span>
          <span class="inc-main">
            <span class="inc-t">{{ it.title || it.id }}
              <span v-if="it.severity" class="pill" :class="sev(it.severity).tone">
                {{ sevLabel(it.severity) }}</span>
            </span>
            <span v-if="it.detail" class="inc-d">{{ it.detail }}</span>
            <span class="chips">
              <span v-if="it.scene" class="chip">
                <v-icon size="12">{{ sceneIcon(it.scene) }}</v-icon>{{ sceneLabel(it.scene) }}</span>
              <span v-if="it.assetName" class="chip">
                <v-icon size="12">mdi-server-network</v-icon>{{ it.assetName }}</span>
              <span v-if="it.count > 1" class="chip">
                <v-icon size="12">mdi-repeat</v-icon>{{ $t('出现 {0} 次', [it.count]) }}</span>
              <span v-for="src in it.sources" :key="src" class="chip">{{ sourceLabel(src) }}</span>
              <span v-if="it.updatedAtMs" class="chip">
                <v-icon size="12">mdi-clock-outline</v-icon>{{ fmtTime(it.updatedAtMs) }}</span>
            </span>
          </span>
          <v-icon size="17" class="inc-go">mdi-chevron-right</v-icon>
        </button>
      </div>
    </article>
  </section>
</template>
<script setup>
import { computed, onMounted, ref } from 'vue'
import { fusionOverview, errText, fmtTime } from '../../api/ai-fusion.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  assets: { type: Array, default: () => [] },
  ask: { type: Function, required: true },
  action: { type: Function, required: true },
})
const data = ref(null); const error = ref(''); const loading = ref(false)
async function load() {
  loading.value = true; error.value = ''
  try { data.value = await fusionOverview() }
  catch (e) { error.value = errText(e); data.value = null }
  finally { loading.value = false }
}
onMounted(load)
defineExpose({ load })
function openAttention(it) {
  const asset = props.assets.find(a => String(a.id) === String(it.assetId))
  if (asset) props.ask(it.scene || 'incident',
    $t('早报里提到「{0}」{1}，请结合这个连接的真实状态分析',
      [it.title, it.detail ? `：${it.detail}` : '']),
    asset, { incident_id: it.id })
  else props.action('incidents')
}

const fmtNum = (v) => Number(v || 0).toLocaleString()
const STAT_META = {
  '未关闭事故': ['mdi-bell-outline', (v) => (v > 0 ? 'warn' : '')],
  '严重事故': ['mdi-alert-octagon-outline', (v) => (v > 0 ? 'bad' : '')],
  '24 小时原始事件': ['mdi-chart-bar', () => ''],
  '去重合并': ['mdi-format-list-checks', () => ''],
  '知识条目': ['mdi-book-open-variant-outline', () => ''],
  '已配置模型': ['mdi-brain', () => ''],
}
const metrics = computed(() => (data.value?.stats || []).map((s) => ({
  ...s,
  icon: STAT_META[s.key]?.[0] || 'mdi-chart-bar',
  tone: STAT_META[s.key]?.[1](s.value) || '',
})))
const budgetPct = computed(() => {
  const b = data.value?.budget
  if (!b?.dailyTokenLimit) return 0
  return Math.min(100, Math.round((b.usedToday / b.dailyTokenLimit) * 100))
})

const SCENES = { incident: ['事故', 'mdi-bell-outline'], database: ['数据库', 'mdi-database-outline'],
  disk: ['磁盘', 'mdi-harddisk'], docker: ['Docker', 'mdi-docker'], redis: ['Redis', 'mdi-leaf'],
  terminal: ['终端', 'mdi-console'], automation: ['自动化', 'mdi-clock-outline'],
  deploy: ['部署', 'mdi-upload-network-outline'] }
const sceneLabel = (s) => (s ? $t(SCENES[s]?.[0] || s) : '')
const sceneIcon = (s) => SCENES[s]?.[1] || 'mdi-creation-outline'

const STATUS = {
  completed: ['已完成', 'ok'], success: ['已完成', 'ok'], ok: ['已完成', 'ok'],
  done: ['已完成', 'ok'], running: ['进行中', 'run'], in_progress: ['进行中', 'run'],
  waiting_approval: ['待审批', 'warn'], pending: ['待处理', 'warn'],
  created: ['新建', 'mute'], failed: ['失败', 'bad'], error: ['失败', 'bad'],
  cancelled: ['已取消', 'mute'], canceled: ['已取消', 'mute'],
}
const statusLabel = (s) => (STATUS[s] ? $t(STATUS[s][0]) : (s || '—'))
const tone = (s) => (STATUS[s] ? STATUS[s][1] : 'mute')

const SEVERITY = {
  critical: ['严重', 'bad', 'mdi-alert-octagon-outline'],
  high: ['重要', 'bad', 'mdi-alert-outline'],
  error: ['失败', 'bad', 'mdi-alert-outline'], failed: ['失败', 'bad', 'mdi-alert-outline'],
  warning: ['警告', 'warn', 'mdi-alert-outline'], warn: ['警告', 'warn', 'mdi-alert-outline'],
  medium: ['警告', 'warn', 'mdi-alert-outline'],
  info: ['信息', 'mute', 'mdi-information-outline'], low: ['信息', 'mute', 'mdi-information-outline'],
  ok: ['正常', 'ok', 'mdi-check'], success: ['正常', 'ok', 'mdi-check'],
  completed: ['正常', 'ok', 'mdi-check'],
}
const sev = (s) => ({ tone: SEVERITY[s]?.[1] || 'mute', icon: SEVERITY[s]?.[2] || 'mdi-circle-outline' })
const sevLabel = (s) => (SEVERITY[s] ? $t(SEVERITY[s][0]) : s)

const SOURCES = { audit: '审计日志', health: '健康', monitor: '监控', automation: '自动化' }
const sourceLabel = (s) => $t(SOURCES[s] || s)
</script>
<style scoped>
.brief{margin-bottom:28px}
.err-row{display:flex;align-items:flex-start;gap:8px}
.err-row .grow{flex:1;min-width:0}
.card{border:1px solid var(--border-soft);border-radius:14px;padding:22px 24px;background:var(--surface);display:flex;flex-direction:column;gap:18px}
.head{display:flex;align-items:flex-start;gap:10px}
.head h3{flex:1;min-width:0;margin:0;font-size:18px;font-weight:650;line-height:1.45;word-break:break-word}
.lead{margin:-6px 0 0;font-size:13.5px;line-height:1.75;color:var(--muted)}
.icon-btn{flex:none;width:30px;height:30px;border:0;border-radius:7px;background:transparent;color:var(--muted);cursor:pointer;display:inline-flex;align-items:center;justify-content:center}
.icon-btn:hover{background:var(--hover);color:var(--text)}
.icon-btn:disabled{opacity:.55;cursor:not-allowed}
.spin{animation:spin 1s linear infinite}
@keyframes spin{to{transform:rotate(360deg)}}
.metrics{display:grid;grid-template-columns:repeat(auto-fill,minmax(150px,1fr));gap:10px}
.metric{border:1px solid var(--border-soft);border-radius:12px;padding:14px 16px;background:var(--surface-2);display:flex;flex-direction:column;gap:5px}
.m-top{display:flex;align-items:flex-start;justify-content:space-between;gap:8px}
.m-val{font-size:24px;font-weight:650;line-height:1.15;color:var(--text)}
.m-val.warn{color:var(--warning)}
.m-val.bad{color:var(--danger)}
.m-ico{color:var(--muted);opacity:.75;margin-top:2px}
.m-label{font-size:11.5px;color:var(--muted)}
.m-bar{height:5px;border-radius:3px;background:var(--hover);overflow:hidden;margin-top:4px}
.m-bar span{display:block;height:100%;border-radius:3px;background:var(--primary);transition:width .25s}
.m-sub{font-size:11px;color:var(--muted)}
.meta{display:flex;flex-direction:column;gap:9px}
.meta-row{display:flex;align-items:center;flex-wrap:wrap;gap:6px}
.meta-label{flex:none;width:56px;font-size:11.5px;color:var(--muted)}
.chips{display:flex;flex-wrap:wrap;gap:6px}
.pill,.chip{display:inline-flex;align-items:center;gap:5px;padding:3px 10px;border-radius:20px;font-size:11.5px;background:var(--surface-2);color:var(--muted);white-space:nowrap}
.pill{font-weight:600}
.pill b,.chip b{color:var(--text);font-weight:650}
.pill.ok{background:color-mix(in srgb,var(--success) 14%,transparent);color:var(--success)}
.pill.run{background:var(--primary-soft);color:var(--primary)}
.pill.warn{background:color-mix(in srgb,var(--warning) 16%,transparent);color:var(--warning)}
.pill.bad{background:color-mix(in srgb,var(--danger) 14%,transparent);color:var(--danger)}
.notes{display:flex;flex-direction:column;gap:6px;padding:12px 14px;border-radius:10px;background:color-mix(in srgb,var(--warning) 10%,transparent)}
.note{display:flex;gap:8px;align-items:flex-start;line-height:1.65;color:var(--text-2,var(--text))}
.note .v-icon{flex:none;margin-top:2px;color:var(--warning)}
.incidents{display:flex;flex-direction:column;gap:8px;border-top:1px solid var(--border-soft);padding-top:18px}
.incident{display:flex;align-items:center;gap:13px;text-align:left;border:1px solid var(--border-soft);border-radius:12px;padding:14px 16px;background:var(--surface-2);color:var(--text);cursor:pointer;width:100%;transition:border-color .15s,box-shadow .15s,background .15s}
.incident:hover{border-color:var(--border);background:var(--surface);box-shadow:0 4px 16px rgba(20,30,50,.07)}
.incident:focus-visible{outline:2px solid var(--primary);outline-offset:1px}
.st-ico{flex:none;width:36px;height:36px;border-radius:50%;display:inline-flex;align-items:center;justify-content:center;background:var(--hover);color:var(--muted)}
.st-ico.ok{background:color-mix(in srgb,var(--success) 14%,transparent);color:var(--success)}
.st-ico.warn{background:color-mix(in srgb,var(--warning) 16%,transparent);color:var(--warning)}
.st-ico.bad{background:color-mix(in srgb,var(--danger) 14%,transparent);color:var(--danger)}
.inc-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:6px}
.inc-t{display:flex;align-items:center;gap:8px;flex-wrap:wrap;font-weight:600;font-size:13.5px;line-height:1.45}
.inc-d{color:var(--muted);line-height:1.6;word-break:break-word;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.incident .chip{background:var(--surface)}
.inc-go{flex:none;color:var(--muted)}
</style>
