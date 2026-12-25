<template>
  <!-- RunJournal 运行记录：列表 + 详情（步骤/证据），可手动创建 -->
  <section class="af-sec">
    <h3 class="af-sec-t"><v-icon size="16">mdi-timeline-clock-outline</v-icon>{{ $t('运行记录') }}
      <span class="muted">RunJournal</span>
      <span style="flex:1"></span>
      <button class="lm-btn ghost" :disabled="loading" @click="load">
        <v-icon size="14">mdi-refresh</v-icon>{{ loading ? $t('加载中…') : $t('刷新') }}</button>
    </h3>
    <div class="af-card" style="margin-bottom:12px">
      <div class="af-row">
        <label class="f grow">{{ $t('新建运行记录标题') }}
          <input v-model="newTitle" class="lm-input" :placeholder="$t('例如 排查订单接口变慢')"></label>
        <label class="f">{{ $t('场景') }}
          <input v-model="newScene" class="lm-input" style="width:150px" placeholder="incident"></label>
        <button class="lm-btn primary" :disabled="!newTitle.trim() || creating"
          style="align-self:flex-end" @click="create">
          {{ creating ? $t('创建中…') : $t('创建') }}</button>
      </div>
      <div v-if="createError" class="af-err" role="alert" style="margin-top:8px">{{ createError }}</div>
    </div>
    <div v-if="error" class="af-err" role="alert">{{ $t('运行记录加载失败：{0}', [error]) }}</div>
    <div v-else-if="loading && !items.length" class="af-empty">{{ $t('正在加载运行记录…') }}</div>
    <div v-else-if="!items.length" class="af-empty">{{ $t('暂无运行记录') }}<br>
      <span class="muted">{{ $t('诊断、计划与执行过程会按运行记录留档，可回看步骤与证据') }}</span></div>
    <div v-else class="af-split">
      <div class="af-list">
        <button v-for="r in items" :key="r.id" class="af-item"
          :class="{ on: current?.id === r.id }" @click="open(r)">
          <span class="t"><span v-if="r.status" class="af-sev" :class="r.status">{{ r.status }}</span>
            {{ r.title || r.id }}</span>
          <span class="d">{{ [r.scene, fmtTime(r.createdAtMs)].filter(Boolean).join(' · ') }}</span>
        </button>
      </div>
      <div v-if="current" class="af-card">
        <div class="af-row"><b style="font-size:13px">{{ current.title || current.id }}</b>
          <span v-if="current.status" class="af-sev" :class="current.status">{{ current.status }}</span></div>
        <div class="af-row muted" style="margin-top:8px">
          <span>run: {{ current.id }}</span>
          <span v-if="current.scene">{{ $t('场景') }}: {{ current.scene }}</span>
          <span v-if="current.assetIds.length">asset_ids:
            {{ current.assetIds.join(', ') }}</span>
          <span>{{ $t('创建') }}: {{ fmtTime(current.createdAtMs) }}</span>
          <span>{{ $t('更新') }}: {{ fmtTime(current.updatedAtMs) }}</span>
        </div>
        <div v-if="detailLoading" class="muted" style="margin-top:10px">{{ $t('正在加载详情…') }}</div>
        <div v-if="detailError" class="af-err" role="alert" style="margin-top:10px">
          {{ $t('详情加载失败：{0}', [detailError]) }}</div>
        <p v-if="current.summary" style="margin:10px 0 0;line-height:1.7;color:var(--text-2)">{{ current.summary }}</p>
        <ul v-if="current.summaryInfo?.remainingRisks.length" class="tight">
          <li v-for="(r, i) in current.summaryInfo.remainingRisks" :key="i">
            {{ $t('剩余风险') }}：{{ r }}</li>
        </ul>
        <p v-if="current.diagnosis?.summary" class="muted" style="line-height:1.65">
          {{ $t('诊断') }}：{{ current.diagnosis.summary }}
          <span v-if="current.diagnosis.generatedBy" class="af-sev"
            :class="current.diagnosis.generatedBy === 'rule' ? 'warning' : 'ok'">
            {{ current.diagnosis.generatedBy === 'rule'
              ? $t('规则兜底') : current.diagnosis.generatedBy }}</span></p>
        <h4 class="af-sec-t" style="margin-top:16px">{{ $t('步骤') }}</h4>
        <div v-if="!current.steps.length" class="muted">{{ $t('暂无步骤记录') }}</div>
        <div v-else class="af-tl">
          <div v-for="s in current.steps" :key="s.id" class="af-tl-it">
            <div class="when">{{ fmtTime(s.tsMs) }}
              <span v-if="s.status" class="af-sev" :class="s.status">{{ s.status }}</span></div>
            <div><b>{{ s.title }}</b>
              <span v-if="s.detail" class="muted"> — {{ s.detail }}</span></div>
          </div>
        </div>
        <h4 class="af-sec-t" style="margin-top:16px">{{ $t('证据') }}</h4>
        <div v-if="!current.evidence.length" class="muted">{{ $t('暂无证据引用') }}</div>
        <ul v-else class="tight">
          <li v-for="e in current.evidence" :key="e.id"><b>{{ e.title || e.id }}</b>
            <span v-if="e.status" class="af-sev"
              :class="e.status === 'ok' ? 'ok' : 'warning'">{{ e.status }}</span>
            <span v-if="e.source" class="muted"> {{ e.source }}{{ e.kind
              ? ` / ${e.kind}` : '' }}</span>
            <span v-if="e.detail"> — {{ e.detail }}</span>
            <span class="muted"> · {{ e.id }} · {{ fmtTime(e.collectedAtMs) }}
              <template v-if="e.jumpRef"> · jump_ref: {{ e.jumpRef }}</template>
            </span></li>
        </ul>
        <details style="margin-top:14px">
          <summary class="muted" style="cursor:pointer">{{ $t('原始数据') }}</summary>
          <div class="af-json" style="margin-top:8px">{{ JSON.stringify(current.raw, null, 2) }}</div>
        </details>
      </div>
    </div>
  </section>
</template>
<script setup>
import { onMounted, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { fusionRuns, fusionRunGet, fusionRunCreate, buildContext,
  errText, fmtTime } from '../../api/ai-fusion.js'

const props = defineProps({
  selectedAsset: { type: Object, default: null },
  toast: { type: Function, required: true },
})
const items = ref([]); const current = ref(null)
const loading = ref(false); const error = ref('')
const detailLoading = ref(false); const detailError = ref('')
const newTitle = ref(''); const newScene = ref('incident')
const creating = ref(false); const createError = ref('')
async function load() {
  loading.value = true; error.value = ''
  try {
    items.value = await fusionRuns()
    if (items.value.length && !current.value) current.value = items.value[0]
  } catch (e) { error.value = errText(e); items.value = [] }
  finally { loading.value = false }
}
onMounted(load)
async function open(r) {
  current.value = r; detailError.value = ''; detailLoading.value = true
  try { current.value = await fusionRunGet(r.id) }
  catch (e) { detailError.value = errText(e) }
  finally { detailLoading.value = false }
}
async function create() {
  creating.value = true; createError.value = ''
  try {
    const scene = newScene.value.trim() || 'incident'
    const run = await fusionRunCreate({ title: newTitle.value.trim(),
      context: buildContext({ scene, asset: props.selectedAsset }) })
    newTitle.value = ''
    props.toast($t('运行记录已创建：{0}', [run.id]))
    await load(); current.value = run
  } catch (e) { createError.value = $t('创建失败：{0}', [errText(e)]) }
  finally { creating.value = false }
}
</script>
