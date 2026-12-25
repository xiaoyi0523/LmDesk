<template>
  <!-- AI 早报：ai_fusion_overview 真实计数/事故/预算，拿不到如实空态/报错 -->
  <section class="af-sec">
    <h3 class="af-sec-t"><v-icon size="16">mdi-weather-sunny</v-icon>{{ $t('AI 早报') }}
      <span v-if="data?.generatedAtMs" class="muted">{{ fmtTime(data.generatedAtMs) }}</span>
      <span style="flex:1"></span>
      <button class="lm-btn ghost" :disabled="loading" @click="load">
        <v-icon size="14">mdi-refresh</v-icon>{{ loading ? $t('加载中…') : $t('刷新') }}</button>
    </h3>
    <div v-if="error" class="af-err" role="alert">
      {{ $t('早报加载失败：{0}', [error]) }}
      <div class="muted">{{ $t('后端 ai_fusion_overview 未就绪或无数据时这里如实显示，不生成假早报') }}</div>
    </div>
    <div v-else-if="loading && !data" class="af-empty">{{ $t('正在汇总今日变化…') }}</div>
    <div v-else-if="!data?.hasData" class="af-empty">{{ $t('暂无早报数据') }}<br>
      <span class="muted">{{ $t('有告警、任务结果或连接变化后，这里会汇总需要关注的事项') }}</span></div>
    <div v-else class="af-card">
      <div style="font-size:13.5px;font-weight:650">{{ data.headline }}</div>
      <p style="margin:6px 0 0;line-height:1.7;color:var(--text-2)">{{ data.summary }}</p>
      <div class="af-row" style="margin-top:10px">
        <span v-for="s in data.stats" :key="s.key" class="af-chip">
          {{ $t(s.key) }} <b>{{ s.value }}</b></span>
        <span v-for="r in data.runsByStatus" :key="'run-' + r.status" class="af-chip">
          {{ $t('运行记录') }} {{ r.status }} <b>{{ r.count }}</b></span>
        <span v-if="data.budget" class="af-chip">
          {{ $t('今日 token 预算剩余') }} <b>{{ data.budget.remainingToday }}</b>
          / {{ data.budget.dailyTokenLimit }}</span>
      </div>
      <div v-if="data.scenes.length" class="af-row muted" style="margin-top:8px">
        <span>{{ $t('可用场景') }}：</span>
        <span v-for="s in data.scenes" :key="s.scene" class="af-chip">
          {{ s.scene }} · {{ $t('{0} 个工具', [s.toolCount]) }}</span>
      </div>
      <ul v-if="data.availabilityNotes.length" class="tight" style="margin-top:8px">
        <li v-for="(n, i) in data.availabilityNotes" :key="i">{{ n }}</li>
      </ul>
      <div v-if="data.incidents.top.length"
        style="margin-top:12px;display:flex;flex-direction:column;gap:6px">
        <button v-for="it in data.incidents.top" :key="it.id" class="af-item"
          @click="openAttention(it)">
          <span class="t"><span v-if="it.severity" class="af-sev"
            :class="it.severity">{{ it.severity }}</span>{{ it.title || it.id }}</span>
          <span class="d">{{ [it.detail, it.assetName,
            it.count > 1 ? $t('出现 {0} 次', [it.count]) : '',
            it.sources.join('/'), fmtTime(it.updatedAtMs)]
            .filter(Boolean).join(' · ') }}</span>
        </button>
      </div>
    </div>
  </section>
</template>
<script setup>
import { onMounted, ref } from 'vue'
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
</script>
