<template>
  <!-- AI 早报：ai_fusion_overview 真实数据，拿不到如实空态/报错 -->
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
    <div v-else-if="!data || (!data.headline && !data.summary && !data.attention.length && !data.stats.length)"
      class="af-empty">{{ $t('暂无早报数据') }}<br>
      <span class="muted">{{ $t('有告警、任务结果或连接变化后，这里会汇总需要关注的事项') }}</span></div>
    <div v-else class="af-card">
      <div v-if="data.headline" style="font-size:13.5px;font-weight:650">{{ data.headline }}</div>
      <p v-if="data.summary" style="margin:6px 0 0;line-height:1.7;color:var(--text-2)">{{ data.summary }}</p>
      <div v-if="data.stats.length" class="af-row" style="margin-top:10px">
        <span v-for="s in data.stats" :key="s.key" class="af-chip">{{ $t(s.key) }} <b>{{ s.value }}</b></span>
      </div>
      <div v-if="data.attention.length" style="margin-top:12px;display:flex;flex-direction:column;gap:6px">
        <button v-for="it in data.attention" :key="it.id" class="af-item" @click="openAttention(it)">
          <span class="t"><span v-if="it.severity" class="af-sev" :class="it.severity">{{ it.severity }}</span>{{ it.title || it.id }}</span>
          <span v-if="it.detail" class="d">{{ it.detail }}</span>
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
  if (asset) props.ask(it.scene || 'briefing',
    $t('早报里提到「{0}」{1}，请结合这个连接的真实状态分析',
      [it.title, it.detail ? `：${it.detail}` : '']),
    asset, { attention_id: it.id })
  else props.action('incidents')
}
</script>
