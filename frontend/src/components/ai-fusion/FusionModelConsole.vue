<template>
  <!-- 模型控制台：模型瓷砖 / 路由行 / 用量指标 / 数据与隐私，靠布局表达 -->
  <section class="mc">
    <div class="bar">
      <template v-if="data">
        <span class="chip" :title="$t('模型分工')">
          <v-icon size="13">mdi-robot-outline</v-icon>{{ data.models.length }}</span>
        <span v-if="data.models.length" class="chip"
          :class="keyReady === data.models.length ? 'ok' : 'warn'" :title="$t('密钥')">
          <v-icon size="13">mdi-key-outline</v-icon>{{ keyReady }}/{{ data.models.length }}</span>
      </template>
      <span class="sp"></span>
      <button class="icon-btn" :title="$t('模型配置')"
        @click="jump({ kind: 'open-settings', settingPage: 'ai-model' }, null, 'model-console')">
        <v-icon size="16">mdi-cog-outline</v-icon></button>
      <button class="icon-btn" :title="$t('刷新')" :disabled="loading" @click="load">
        <v-icon size="16" :class="{ spin: loading }">mdi-refresh</v-icon></button>
    </div>

    <div v-if="error" class="af-err" role="alert">{{ $t('模型控制台加载失败：{0}', [error]) }}</div>
    <div v-else-if="loading && !data" class="af-empty">
      <v-icon size="22" class="spin">mdi-loading</v-icon></div>

    <template v-else-if="data">
      <div v-if="data.modelsNote" class="note" role="alert">
        <v-icon size="15">mdi-alert-outline</v-icon><span>{{ data.modelsNote }}</span></div>

      <div class="block">
        <div class="block-t">{{ $t('模型分工') }}<span class="block-n">{{ data.models.length }}</span></div>
        <div v-if="!data.models.length" class="af-empty">
          <v-icon size="22">mdi-robot-outline</v-icon>{{ $t('暂无模型分工') }}</div>
        <div v-else class="tiles">
          <article v-for="m in data.models" :key="m.id" class="tile">
            <div class="tile-h">
              <span class="m-ico"><v-icon size="18">mdi-robot-outline</v-icon></span>
              <span class="tile-t" :title="m.name || m.id">{{ m.name || m.id }}</span>
              <span class="pill" :class="m.hasApiKey ? 'ok' : 'warn'"
                :title="$t('密钥')">
                <v-icon size="12">mdi-key-outline</v-icon>
                {{ m.hasApiKey ? $t('已配置') : $t('未配置') }}</span>
            </div>
            <div class="chips">
              <span v-if="m.model && m.model !== m.name" class="chip mono" :title="m.model">
                <span class="trunc">{{ m.model }}</span></span>
              <span v-if="m.provider" class="chip mono" :title="m.provider">
                <v-icon size="12">mdi-link-variant</v-icon><span class="trunc">{{ m.provider }}</span></span>
              <span v-if="m.stream" class="chip">{{ $t('流式输出') }}</span>
              <span v-if="m.contextWindow" class="chip">
                {{ $t('上下文') }} {{ fmtNum(m.contextWindow) }}</span>
              <span v-if="m.maxTokens" class="chip">
                {{ $t('输出上限') }} {{ fmtNum(m.maxTokens) }}</span>
            </div>
          </article>
        </div>
      </div>

      <div v-if="data.routing.length" class="block">
        <div class="block-t">{{ $t('模型路由') }}<span class="block-n">{{ data.routing.length }}</span></div>
        <div class="routes">
          <article v-for="(r, i) in data.routing" :key="i" class="route">
            <span class="st-ico" :class="tierTone(r.tier)">
              <v-icon size="16">{{ tierIcon(r.tier) }}</v-icon></span>
            <div class="route-main">
              <div class="route-h">
                <span class="route-t">{{ taskLabel(r.taskKind) }}</span>
                <span class="pill" :class="tierTone(r.tier)">{{ tierLabel(r.tier) }}</span>
                <span v-if="r.modelId" class="chip">
                  <v-icon size="12">mdi-robot-outline</v-icon>{{ modelName(r.modelId) }}</span>
              </div>
              <p v-if="r.reason" class="route-d">{{ r.reason }}</p>
              <div class="chips">
                <span class="chip"><v-icon size="12">mdi-gauge</v-icon>
                  {{ $t('复杂度') }} {{ r.complexity }}</span>
                <span class="chip"><v-icon size="12">mdi-file-check-outline</v-icon>
                  {{ $t('证据') }} {{ r.evidenceCount }}</span>
                <span v-if="r.maxOutputTokens" class="chip">
                  {{ $t('输出上限') }} {{ fmtNum(r.maxOutputTokens) }}</span>
                <span v-if="r.timeoutMs" class="chip">
                  <v-icon size="12">mdi-timer-outline</v-icon>
                  {{ $t('超时') }} {{ fmtTimeout(r.timeoutMs) }}</span>
              </div>
            </div>
          </article>
        </div>
      </div>

      <div class="block">
        <div class="block-t">{{ $t('用量') }}
          <span v-if="data.budgetWindow" class="chip" :title="$t('预算窗口')">
            <v-icon size="12">mdi-clock-outline</v-icon>{{ fmtWindow(data.budgetWindow) }}{{
              data.budget?.windowDay ? ` · ${data.budget.windowDay}` : '' }}</span>
          <span class="sp"></span>
          <button class="icon-btn sm" :title="$t('用量解读')" @click="aiUsage">
            <v-icon size="15">mdi-creation-outline</v-icon></button>
        </div>
        <div class="metrics">
          <div v-for="(u, i) in data.usageRows" :key="u.key" class="metric">
            <div class="metric-v" :class="{ lead: i === 0 }">{{ fmtNum(u.value) }}</div>
            <div class="metric-k">{{ $t(u.key) }}</div>
          </div>
        </div>
        <div v-if="budgetPct !== null" class="budget"
          :title="`${$t('今日已用')} / ${$t('今日预算')}`">
          <div class="budget-track">
            <div class="budget-fill" :class="{ full: budgetPct >= 100 }"
              :style="{ width: `${Math.min(100, budgetPct)}%` }"></div>
          </div>
          <span class="budget-pct">{{ budgetPct }}%</span>
        </div>
        <div v-if="byModel.length" class="bymodel">
          <div v-for="m in byModel" :key="m.modelId" class="bm-row">
            <span class="bm-name" :title="m.modelId">{{ modelName(m.modelId) }}</span>
            <span class="bm-track"><span class="bm-fill" :style="{ width: `${m.pct}%` }"></span></span>
            <span class="bm-v">{{ fmtNum(m.tokens) }} tokens · {{ m.calls }} {{ $t('次') }}</span>
          </div>
        </div>
      </div>

      <div v-if="data.dataScope.length || data.privacy.length" class="split">
        <div v-if="data.dataScope.length" class="panel">
          <div class="block-t"><v-icon size="14">mdi-eye-outline</v-icon>{{ $t('数据范围') }}</div>
          <ul class="icon-list">
            <li v-for="(x, i) in data.dataScope" :key="i">
              <v-icon size="15">mdi-database-outline</v-icon><span>{{ x }}</span></li>
          </ul>
        </div>
        <div v-if="data.privacy.length" class="panel">
          <div class="block-t"><v-icon size="14">mdi-shield-outline</v-icon>{{ $t('隐私策略') }}</div>
          <ul class="icon-list">
            <li v-for="(x, i) in data.privacy" :key="i">
              <v-icon size="15">mdi-shield-check-outline</v-icon><span>{{ x }}</span></li>
          </ul>
        </div>
      </div>
    </template>
  </section>
</template>
<script setup>
import { computed, onMounted, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { fusionModelConsole, errText } from '../../api/ai-fusion.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

defineProps({ jump: { type: Function, required: true } })
const data = ref(null); const error = ref(''); const loading = ref(false)

// 英文枚举 → 中文（复用已有键）；未知值原样显示，不编造
const TASKS = { classify: '分类', short_explain: '解释', diagnose: '诊断',
  plan: '计划', summarize: '摘要', title: '标题', root_cause: '原因' }
const taskLabel = (k) => (TASKS[k] ? $t(TASKS[k]) : (k || '—'))
const TIERS = {
  rule: ['规则', 'warn', 'mdi-format-list-numbered'],
  light: ['基础', 'run', 'mdi-lightning-bolt-outline'],
  strong: ['高级', 'ok', 'mdi-brain'],
}
const tierLabel = (t) => (TIERS[t] ? $t(TIERS[t][0]) : (t || '—'))
const tierTone = (t) => (TIERS[t] ? TIERS[t][1] : 'mute')
const tierIcon = (t) => (TIERS[t] ? TIERS[t][2] : 'mdi-circle-outline')
const fmtWindow = (w) => (w === 'day' ? $t('天') : w)

const fmtNum = (v) => {
  const n = Number(v)
  return Number.isFinite(n) ? n.toLocaleString() : (v ?? '—')
}
const fmtTimeout = (ms) => {
  if (ms >= 60000 && ms % 60000 === 0) return `${ms / 60000} ${$t('分钟')}`
  if (ms >= 1000) return `${Math.round(ms / 100) / 10} ${$t('秒')}`
  return `${ms} ms`
}

const keyReady = computed(() =>
  (data.value?.models || []).filter((m) => m.hasApiKey).length)
const modelName = (id) => {
  const m = (data.value?.models || []).find((x) => x.id === id || x.model === id)
  return m ? (m.name || m.model || id) : id
}
const budgetPct = computed(() => {
  const b = data.value?.budget
  if (!b?.dailyTokenLimit) return null
  return Math.round((b.usedToday / b.dailyTokenLimit) * 100)
})
const byModel = computed(() => {
  const rows = [...(data.value?.usage?.todayByModel || [])]
    .sort((a, b) => b.tokens - a.tokens)
  const max = rows[0]?.tokens || 0
  return rows.map((m) => ({ ...m, pct: max ? Math.max(2, (m.tokens / max) * 100) : 0 }))
})

async function load() {
  loading.value = true; error.value = ''
  try { data.value = await fusionModelConsole() }
  catch (e) { error.value = errText(e); data.value = null }
  finally { loading.value = false }
}
function aiUsage() {
  if (!data.value) return
  runAiAction('usage.interpret', { usage: data.value.usage,
    budget: data.value.budget, title: '用量解读', objectName: $t('模型控制台'),
    evidence: data.value.usageRows.map(u => ({ label: $t(u.key), value: u.value })) })
}
onMounted(load)
</script>
<style scoped>
.mc{display:flex;flex-direction:column;gap:24px}
.bar{display:flex;align-items:center;gap:8px}
.sp{flex:1}
.icon-btn{width:30px;height:30px;border:0;border-radius:7px;background:transparent;color:var(--muted);cursor:pointer;display:inline-flex;align-items:center;justify-content:center}
.icon-btn:hover{background:var(--hover);color:var(--text)}
.icon-btn:disabled{opacity:.5;cursor:default}
.icon-btn.sm{width:28px;height:28px}
.spin{animation:spin 1s linear infinite}
@keyframes spin{to{transform:rotate(360deg)}}
.note{display:flex;gap:8px;align-items:flex-start;padding:11px 14px;border-radius:10px;line-height:1.65;background:color-mix(in srgb,var(--warning) 10%,transparent);color:var(--text)}
.note .v-icon{flex:none;margin-top:2px;color:var(--warning)}
.block{display:flex;flex-direction:column;gap:12px}
.block-t{display:flex;align-items:center;gap:7px;font-size:12px;font-weight:650;letter-spacing:.05em;color:var(--muted)}
.block-n{font-weight:400;letter-spacing:0}
.chips{display:flex;flex-wrap:wrap;gap:6px}
.pill,.chip{display:inline-flex;align-items:center;gap:4px;padding:3px 10px;border-radius:20px;font-size:11.5px;background:var(--surface-2);color:var(--muted);max-width:100%}
.pill{font-weight:600;flex:none}
.pill.ok,.chip.ok{background:color-mix(in srgb,var(--success) 14%,transparent);color:var(--success)}
.pill.run{background:var(--primary-soft);color:var(--primary)}
.pill.warn,.chip.warn{background:color-mix(in srgb,var(--warning) 16%,transparent);color:var(--warning)}
.chip.mono{font-family:ui-monospace,Menlo,Consolas,monospace;font-size:11px}
.chip{min-width:0}
.trunc{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;min-width:0}
.tiles{display:grid;grid-template-columns:repeat(auto-fill,minmax(280px,1fr));gap:12px}
.tile{border:1px solid var(--border-soft);border-radius:12px;padding:16px;background:var(--surface);display:flex;flex-direction:column;gap:12px;min-width:0;transition:border-color .15s,box-shadow .15s}
.tile:hover{border-color:var(--border);box-shadow:0 4px 16px rgba(20,30,50,.07)}
.tile-h{display:flex;align-items:center;gap:11px;min-width:0}
.m-ico{flex:none;width:36px;height:36px;border-radius:10px;display:inline-flex;align-items:center;justify-content:center;background:var(--primary-soft);color:var(--primary)}
.tile-t{flex:1;min-width:0;font-weight:600;font-size:13.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.routes{display:flex;flex-direction:column;gap:10px}
.route{display:flex;gap:13px;align-items:flex-start;border:1px solid var(--border-soft);border-radius:12px;padding:15px 16px;background:var(--surface);transition:border-color .15s,box-shadow .15s}
.route:hover{border-color:var(--border);box-shadow:0 4px 16px rgba(20,30,50,.07)}
.st-ico{flex:none;width:32px;height:32px;border-radius:50%;display:inline-flex;align-items:center;justify-content:center;background:var(--hover);color:var(--muted)}
.st-ico.ok{background:color-mix(in srgb,var(--success) 14%,transparent);color:var(--success)}
.st-ico.run{background:var(--primary-soft);color:var(--primary)}
.st-ico.warn{background:color-mix(in srgb,var(--warning) 16%,transparent);color:var(--warning)}
.route-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:8px}
.route-h{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.route-t{font-weight:600;font-size:13px}
.route-d{margin:0;color:var(--muted);line-height:1.65;word-break:break-word}
.metrics{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:12px}
.metric{border:1px solid var(--border-soft);border-radius:12px;padding:16px;background:var(--surface);min-width:0}
.metric-v{font-size:24px;font-weight:650;line-height:1.2;word-break:break-all}
.metric-v.lead{color:var(--primary)}
.metric-k{color:var(--muted);font-size:11.5px;margin-top:5px}
.budget{display:flex;align-items:center;gap:12px}
.budget-track{flex:1;height:6px;border-radius:3px;background:var(--hover);overflow:hidden}
.budget-fill{height:100%;border-radius:3px;background:var(--primary);transition:width .25s}
.budget-fill.full{background:var(--warning)}
.budget-pct{color:var(--muted);font-size:11.5px;flex:none}
.bymodel{display:flex;flex-direction:column;gap:10px;padding:4px 2px 0}
.bm-row{display:flex;align-items:center;gap:12px}
.bm-name{flex:none;width:150px;font-weight:550;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.bm-track{flex:1;min-width:60px;height:8px;border-radius:4px;background:var(--hover);overflow:hidden}
.bm-fill{display:block;height:100%;border-radius:4px;background:var(--primary)}
.bm-v{flex:none;color:var(--muted);font-size:11.5px;white-space:nowrap}
.split{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:12px;align-items:start}
.panel{border:1px solid var(--border-soft);border-radius:12px;padding:16px;background:var(--surface);display:flex;flex-direction:column;gap:12px;min-width:0}
.icon-list{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:11px}
.icon-list li{display:flex;gap:10px;align-items:flex-start;line-height:1.65;word-break:break-word}
.icon-list .v-icon{flex:none;margin-top:2px;color:var(--primary)}
</style>
