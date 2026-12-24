<template>
  <div class="shl">
    <div v-if="loading" class="sc-empty">{{ $t('正在加载…') }}</div>
    <template v-else-if="health">
      <div class="shl-top">
        <div class="shl-score sc-card sc-rise" :style="{'--i':0}">
          <div class="shl-ring" :style="ringStyle"><span>{{ health.score }}</span></div>
          <div>
            <div class="shl-score-t">{{ $t('任务健康分') }}</div>
            <div class="sc-hint">{{ $t('按成功率综合，低于 80 建议排查失败聚类') }}</div>
            <button class="lm-btn" style="margin-top:8px" @click="load">
              <v-icon size="14">mdi-refresh</v-icon>{{ $t('重新评估') }}</button>
          </div>
        </div>
        <div class="shl-clusters sc-card sc-rise" :style="{'--i':1}">
          <div class="sc-section" style="margin:0 0 10px">
            <v-icon size="16">mdi-alert-circle-outline</v-icon>{{ $t('失败聚类') }}</div>
          <div v-if="!health.clusters?.length" class="sc-empty" style="padding:10px">{{ $t('暂无失败') }}</div>
          <div v-for="(c,i) in health.clusters" :key="c.kind" class="shl-cluster sc-rise" :style="{'--i':i}">
            <span class="shl-cluster-l">{{ $t(c.label || '') }}</span>
            <span class="sc-bar" style="flex:1"><i :style="{width:clusterPct(c)+'%',background:'var(--danger)'}"></i></span>
            <b class="mono">{{ c.count }}</b>
          </div>
        </div>
      </div>

      <div class="sc-card shl-heat sc-rise" :style="{'--i':2}">
        <div class="sc-section" style="margin:0 0 4px">
          <v-icon size="16">mdi-chart-bar</v-icon>{{ $t('未来 7 天排期热力图') }}
          <span class="sc-tag">{{ $t('颜色越深越扎堆，建议错峰') }}</span></div>
        <div class="shl-heat-grid">
          <span></span>
          <span v-for="h in 24" :key="h" class="shl-heat-h">{{ (h-1)%6===0 ? h-1 : '' }}</span>
          <template v-for="day in 7" :key="day">
            <span class="shl-heat-d">{{ $t(dayLabel(day-1)) }}</span>
            <span v-for="h in 24" :key="h" class="shl-heat-c"
                  :style="{background:heatColor(day-1,h-1)}"
                  :title="$t('{0} {1}:00 · {2} 个任务', [$t(dayLabel(day-1)), h-1, heatCount(day-1,h-1)])"></span>
          </template>
        </div>
      </div>

      <div class="sc-card shl-table sc-rise" :style="{'--i':3}">
        <div class="sc-section" style="margin:0 0 10px">
          <v-icon size="16">mdi-pulse</v-icon>{{ $t('单任务健康') }}</div>
        <div class="lm-grid-wrap">
          <table class="lm-grid">
            <thead><tr>
              <th>{{ $t('任务') }}</th><th>{{ $t('健康分') }}</th><th>{{ $t('成功率') }}</th>
              <th>{{ $t('平均耗时') }}</th><th>{{ $t('耗时趋势') }}</th><th>{{ $t('最近错误') }}</th>
            </tr></thead>
            <tbody>
              <tr v-for="t in health.tasks" :key="t.id" class="shl-row" @click="emit('open-task', t.id)">
                <td><span class="sc-dot" :style="{background:statusOf(t.last_status).color}"></span> {{ t.name }}
                  <span v-if="!t.enabled" class="sc-tag">{{ $t('已停用') }}</span></td>
                <td><b :style="{color:scoreColor(t.score)}">{{ t.score }}</b></td>
                <td class="mono">{{ Math.round((t.success_rate ?? 1) * 100) }}%</td>
                <td class="mono">{{ fmtDuration(t.avg_ms) }}</td>
                <td><Sparkline :data="t.trend || []" :w="110" :h="26"
                      :color="t.score >= 80 ? '#2E9E5B' : '#D64545'" /></td>
                <td class="shl-err">{{ t.last_error || '—' }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </template>
  </div>
</template>
<script setup>
// 健康子页：综合健康分、失败聚类、未来 7 天排期热力图、单任务健康表。
import { computed, onMounted, ref } from 'vue'
import './schedule.css'
import Sparkline from '../home/Sparkline.vue'
import { scheduleHealth, fmtDuration } from '../../api/schedule.js'
import { statusOf } from './schedule-meta.js'
import { friendlyError } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

const emit = defineEmits(['toast', 'open-task'])
const health = ref(null), loading = ref(true)
const scoreColor = (s) => s >= 90 ? 'var(--success)' : s >= 75 ? 'var(--warning)' : 'var(--danger)'
const ringStyle = computed(() => {
  const s = health.value?.score ?? 0
  return { background: `conic-gradient(${scoreColor(s)} ${s * 3.6}deg, var(--surface-2) 0deg)` }
})
const clusterMax = computed(() => Math.max(1, ...(health.value?.clusters || []).map(c => c.count)))
const clusterPct = (c) => Math.round(c.count / clusterMax.value * 100)
const heatMap = computed(() => {
  const m = new Map()
  for (const cell of health.value?.heatmap || []) m.set(`${cell.day}-${cell.hour}`, cell.count)
  return m
})
const heatMax = computed(() => Math.max(1, ...(health.value?.heatmap || []).map(c => c.count)))
const heatCount = (day, hour) => heatMap.value.get(`${day}-${hour}`) || 0
function heatColor(day, hour) {
  const n = heatCount(day, hour)
  if (!n) return 'var(--surface-2)'
  const alpha = 0.18 + 0.82 * (n / heatMax.value)
  return `rgba(54,113,232,${alpha.toFixed(2)})`
}
function dayLabel(offset) {
  if (offset === 0) return '今天'
  if (offset === 1) return '明天'
  return ['周日', '周一', '周二', '周三', '周四', '周五', '周六'][(new Date().getDay() + offset) % 7]
}
async function load() {
  loading.value = true
  try { health.value = await scheduleHealth() }
  catch (e) { emit('toast', friendlyError(e)) }
  finally { loading.value = false }
}
onMounted(load)
defineExpose({ refresh: load })
</script>
<style scoped>
.shl{height:100%;overflow:auto;padding:14px;display:flex;flex-direction:column;gap:12px}
.shl-top{display:grid;grid-template-columns:minmax(300px,1fr) 1.4fr;gap:12px}
.shl-score{display:flex;align-items:center;gap:16px;padding:16px}
.shl-ring{width:84px;height:84px;border-radius:50%;flex:none;display:flex;align-items:center;
  justify-content:center;transition:background .6s ease}
.shl-ring span{width:64px;height:64px;border-radius:50%;background:var(--surface);
  display:flex;align-items:center;justify-content:center;font-size:24px;font-weight:700;
  font-variant-numeric:tabular-nums}
.shl-score-t{font-size:14px;font-weight:650;margin-bottom:4px}
.shl-clusters{padding:14px 16px}
.shl-cluster{display:flex;align-items:center;gap:10px;padding:5px 0;font-size:12.5px}
.shl-cluster-l{width:110px;flex:none}
.shl-heat{padding:14px 16px}
.shl-heat-grid{display:grid;grid-template-columns:36px repeat(24,1fr);gap:3px;align-items:center}
.shl-heat-h{font-size:10px;color:var(--muted);text-align:center}
.shl-heat-d{font-size:11px;color:var(--muted)}
.shl-heat-c{height:16px;border-radius:3px;transition:transform .15s}
.shl-heat-c:hover{transform:scale(1.25)}
.shl-table{padding:14px 16px}
.shl-row{cursor:pointer}
.shl-err{color:var(--danger);max-width:260px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
</style>
