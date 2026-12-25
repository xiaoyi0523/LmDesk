<template>
  <!-- 运行记录：筛选 + 列表/详情，状态与层级靠布局表达 -->
  <section class="runs">
    <div class="bar">
      <div class="seg" role="tablist">
        <button v-for="f in filters" :key="f.key" class="seg-it"
          :class="{ on: filter === f.key }" @click="filter = f.key">
          {{ f.label }}<span v-if="f.count" class="seg-n">{{ f.count }}</span>
        </button>
      </div>
      <span class="sp"></span>
      <button class="icon-btn" :title="$t('刷新')" :disabled="loading" @click="load">
        <v-icon size="16" :class="{ spin: loading }">mdi-refresh</v-icon></button>
      <button class="lm-btn primary" @click="creatingOpen = !creatingOpen">
        <v-icon size="15">mdi-plus</v-icon>{{ $t('新建') }}</button>
    </div>

    <form v-if="creatingOpen" class="create" @submit.prevent="create">
      <input v-model="newTitle" class="lm-input grow" autofocus
        :placeholder="$t('新建运行记录标题')">
      <select v-model="newScene" class="lm-input scene" :title="$t('场景')">
        <option v-for="s in sceneOptions" :key="s" :value="s">{{ sceneLabel(s) }}</option>
      </select>
      <button class="lm-btn primary" :disabled="!newTitle.trim() || creating">
        {{ creating ? $t('创建中…') : $t('创建') }}</button>
    </form>
    <div v-if="createError" class="af-err" role="alert">{{ createError }}</div>
    <div v-if="error" class="af-err" role="alert">{{ $t('运行记录加载失败：{0}', [error]) }}</div>

    <div v-else-if="loading && !items.length" class="af-empty">
      <v-icon size="22" class="spin">mdi-loading</v-icon></div>
    <div v-else-if="!shown.length" class="af-empty">
      <v-icon size="22">mdi-timeline-clock-outline</v-icon>{{ $t('暂无运行记录') }}</div>

    <div v-else class="split">
      <div class="list">
        <button v-for="r in shown" :key="r.id" class="item"
          :class="{ on: current?.id === r.id }" @click="open(r)">
          <span class="st-ico" :class="tone(r.status)">
            <v-icon size="16">{{ statusIcon(r.status) }}</v-icon></span>
          <span class="item-main">
            <span class="item-t">{{ r.title || r.id }}</span>
            <span class="item-d">{{ sceneLabel(r.scene) }} · {{ fmtTime(r.createdAtMs) }}</span>
          </span>
        </button>
      </div>

      <article v-if="current" class="detail">
        <header class="d-head">
          <span class="st-ico lg" :class="tone(current.status)">
            <v-icon size="20">{{ statusIcon(current.status) }}</v-icon></span>
          <div class="d-title">
            <h3>{{ current.title || current.id }}</h3>
            <div class="chips">
              <span class="pill" :class="tone(current.status)">{{ statusLabel(current.status) }}</span>
              <span v-if="current.scene" class="chip">{{ sceneLabel(current.scene) }}</span>
              <span class="chip"><v-icon size="12">mdi-clock-outline</v-icon>{{ fmtTime(current.createdAtMs) }}</span>
              <span v-if="duration" class="chip"><v-icon size="12">mdi-timer-outline</v-icon>{{ duration }}</span>
              <span v-if="current.assetIds.length" class="chip">
                <v-icon size="12">mdi-link-variant</v-icon>{{ current.assetIds.length }}</span>
            </div>
          </div>
        </header>

        <div v-if="detailLoading" class="muted pad">{{ $t('正在加载详情…') }}</div>
        <div v-if="detailError" class="af-err" role="alert">
          {{ $t('详情加载失败：{0}', [detailError]) }}</div>

        <p v-if="current.summary" class="lead">{{ current.summary }}</p>
        <p v-if="diagSummary" class="lead diag">
          <v-icon size="15">mdi-creation-outline</v-icon><span>{{ diagSummary }}</span></p>
        <div v-for="(r, i) in risks" :key="i" class="risk">
          <v-icon size="15">mdi-alert-outline</v-icon><span>{{ r }}</span></div>

        <div v-if="current.steps.length" class="block">
          <div class="block-t">{{ $t('步骤') }}<span class="block-n">{{ current.steps.length }}</span></div>
          <ol class="tl">
            <li v-for="s in current.steps" :key="s.id" class="tl-it">
              <span class="tl-dot" :class="tone(s.status)">
                <v-icon size="12">{{ statusIcon(s.status) }}</v-icon></span>
              <div class="tl-main">
                <div class="tl-t">{{ s.title }}</div>
                <div v-if="s.detail" class="tl-d">{{ s.detail }}</div>
              </div>
              <time class="tl-when">{{ fmtTime(s.tsMs) }}</time>
            </li>
          </ol>
        </div>

        <div v-if="current.evidence.length" class="block">
          <div class="block-t">{{ $t('证据') }}<span class="block-n">{{ current.evidence.length }}</span></div>
          <div class="ev-grid">
            <div v-for="e in current.evidence" :key="e.id" class="ev">
              <v-icon size="16" class="ev-ico">mdi-file-check-outline</v-icon>
              <div class="ev-main">
                <div class="ev-t">{{ e.title || e.id }}</div>
                <div v-if="e.source || e.collectedAtMs" class="ev-d">
                  {{ [e.source, fmtTime(e.collectedAtMs)].filter(Boolean).join(' · ') }}</div>
              </div>
            </div>
          </div>
        </div>

        <div class="d-foot">
          <button class="raw-btn" :class="{ on: rawOpen }" :title="$t('原始数据')"
            @click="rawOpen = !rawOpen"><v-icon size="15">mdi-code-json</v-icon></button>
        </div>
        <div v-if="rawOpen" class="af-json">{{ JSON.stringify(current.raw, null, 2) }}</div>
      </article>
    </div>
  </section>
</template>
<script setup>
import { computed, onMounted, ref } from 'vue'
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
const filter = ref('all'); const creatingOpen = ref(false); const rawOpen = ref(false)
const newTitle = ref(''); const newScene = ref('incident')
const creating = ref(false); const createError = ref('')

const sceneOptions = ['incident', 'database', 'disk', 'docker', 'redis', 'terminal', 'automation']
const SCENES = { incident: '事故', database: '数据库', disk: '磁盘', docker: 'Docker',
  redis: 'Redis', terminal: '终端', automation: '自动化', deploy: '部署' }
const sceneLabel = (s) => (s ? $t(SCENES[s] || s) : '')

const STATUS = {
  completed: ['已完成', 'ok', 'mdi-check'], success: ['已完成', 'ok', 'mdi-check'],
  ok: ['已完成', 'ok', 'mdi-check'], done: ['已完成', 'ok', 'mdi-check'],
  running: ['进行中', 'run', 'mdi-loading'], in_progress: ['进行中', 'run', 'mdi-loading'],
  waiting_approval: ['待审批', 'warn', 'mdi-account-clock-outline'],
  pending: ['待处理', 'warn', 'mdi-clock-outline'],
  failed: ['失败', 'bad', 'mdi-close'], error: ['失败', 'bad', 'mdi-close'],
  cancelled: ['已取消', 'mute', 'mdi-cancel'], canceled: ['已取消', 'mute', 'mdi-cancel'],
}
const statusLabel = (s) => (STATUS[s] ? $t(STATUS[s][0]) : (s || '—'))
const tone = (s) => (STATUS[s] ? STATUS[s][1] : 'mute')
const statusIcon = (s) => (STATUS[s] ? STATUS[s][2] : 'mdi-circle-outline')

const bucket = (s) => ({ ok: 'done', run: 'active', warn: 'approval', bad: 'failed' }[tone(s)] || 'other')
const filters = computed(() => [
  { key: 'all', label: $t('全部'), count: items.value.length },
  { key: 'active', label: $t('进行中'), count: items.value.filter((r) => bucket(r.status) === 'active').length },
  { key: 'approval', label: $t('待审批'), count: items.value.filter((r) => bucket(r.status) === 'approval').length },
  { key: 'done', label: $t('已完成'), count: items.value.filter((r) => bucket(r.status) === 'done').length },
  { key: 'failed', label: $t('失败'), count: items.value.filter((r) => bucket(r.status) === 'failed').length },
])
const shown = computed(() => (filter.value === 'all'
  ? items.value : items.value.filter((r) => bucket(r.status) === filter.value)))
const risks = computed(() => current.value?.summaryInfo?.remainingRisks || [])
const diagSummary = computed(() => {
  const d = current.value?.diagnosis?.summary
  return d && d !== current.value?.summary ? d : ''
})
const duration = computed(() => {
  const a = current.value?.summaryInfo?.startedAtMs
  const b = current.value?.summaryInfo?.finishedAtMs
  if (!a || !b || b <= a) return ''
  const sec = Math.round((b - a) / 1000)
  return sec < 60 ? `${sec}s` : `${Math.floor(sec / 60)}m ${sec % 60}s`
})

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
  current.value = r; detailError.value = ''; detailLoading.value = true; rawOpen.value = false
  try { current.value = await fusionRunGet(r.id) }
  catch (e) { detailError.value = errText(e) }
  finally { detailLoading.value = false }
}
async function create() {
  creating.value = true; createError.value = ''
  try {
    const run = await fusionRunCreate({ title: newTitle.value.trim(),
      context: buildContext({ scene: newScene.value, asset: props.selectedAsset }) })
    newTitle.value = ''; creatingOpen.value = false; filter.value = 'all'
    props.toast($t('运行记录已创建：{0}', [run.id]))
    await load(); current.value = run
  } catch (e) { createError.value = $t('创建失败：{0}', [errText(e)]) }
  finally { creating.value = false }
}
</script>
<style scoped>
.runs{display:flex;flex-direction:column;gap:14px}
.bar{display:flex;align-items:center;gap:8px}
.sp{flex:1}
.seg{display:flex;gap:2px;padding:3px;border-radius:9px;background:var(--surface-2);border:1px solid var(--border-soft)}
.seg-it{display:inline-flex;align-items:center;gap:6px;height:27px;padding:0 12px;border:0;border-radius:6px;background:transparent;color:var(--muted);font-size:12.5px;cursor:pointer;transition:background .15s,color .15s}
.seg-it:hover{color:var(--text)}
.seg-it.on{background:var(--surface);color:var(--text);font-weight:600;box-shadow:0 1px 4px rgba(20,30,50,.10)}
.seg-n{font-size:11px;color:var(--muted);font-weight:400}
.icon-btn{width:30px;height:30px;border:0;border-radius:7px;background:transparent;color:var(--muted);cursor:pointer;display:inline-flex;align-items:center;justify-content:center}
.icon-btn:hover{background:var(--hover);color:var(--text)}
.spin{animation:spin 1s linear infinite}
@keyframes spin{to{transform:rotate(360deg)}}
.create{display:flex;gap:8px;padding:12px;border:1px solid var(--border-soft);border-radius:12px;background:var(--surface)}
.create .grow{flex:1;min-width:160px}
.create .scene{width:130px}
.split{display:grid;grid-template-columns:minmax(260px,330px) 1fr;gap:16px;align-items:start}
@media (max-width:760px){.split{grid-template-columns:1fr}}
.list{display:flex;flex-direction:column;gap:8px;max-height:62vh;overflow:auto;padding:1px}
.item{display:flex;align-items:center;gap:11px;text-align:left;border:1px solid var(--border-soft);border-radius:12px;padding:13px 14px;background:var(--surface);color:var(--text);cursor:pointer;width:100%;transition:border-color .15s,box-shadow .15s,background .15s}
.item:hover{border-color:var(--border);box-shadow:0 4px 16px rgba(20,30,50,.07)}
.item.on{border-color:var(--primary);background:var(--primary-soft)}
.item-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:3px}
.item-t{font-weight:600;font-size:13px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.item-d{color:var(--muted);font-size:11.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.st-ico{flex:none;width:32px;height:32px;border-radius:50%;display:inline-flex;align-items:center;justify-content:center;background:var(--hover);color:var(--muted)}
.st-ico.lg{width:40px;height:40px}
.st-ico.ok{background:color-mix(in srgb,var(--success) 14%,transparent);color:var(--success)}
.st-ico.run{background:var(--primary-soft);color:var(--primary)}
.st-ico.warn{background:color-mix(in srgb,var(--warning) 16%,transparent);color:var(--warning)}
.st-ico.bad{background:color-mix(in srgb,var(--danger) 14%,transparent);color:var(--danger)}
.detail{border:1px solid var(--border-soft);border-radius:14px;padding:22px 24px;background:var(--surface);display:flex;flex-direction:column;gap:16px;min-width:0}
.d-head{display:flex;gap:14px;align-items:flex-start}
.d-title{flex:1;min-width:0}
.d-title h3{margin:2px 0 9px;font-size:16px;font-weight:650;line-height:1.4;word-break:break-word}
.chips{display:flex;flex-wrap:wrap;gap:6px}
.pill,.chip{display:inline-flex;align-items:center;gap:4px;padding:3px 10px;border-radius:20px;font-size:11.5px;background:var(--surface-2);color:var(--muted)}
.pill{font-weight:600}
.pill.ok{background:color-mix(in srgb,var(--success) 14%,transparent);color:var(--success)}
.pill.run{background:var(--primary-soft);color:var(--primary)}
.pill.warn{background:color-mix(in srgb,var(--warning) 16%,transparent);color:var(--warning)}
.pill.bad{background:color-mix(in srgb,var(--danger) 14%,transparent);color:var(--danger)}
.lead{margin:0;font-size:13.5px;line-height:1.75;color:var(--text-2,var(--text))}
.lead.diag{display:flex;gap:8px;align-items:flex-start;color:var(--muted)}
.lead.diag .v-icon{flex:none;margin-top:3px;color:var(--primary)}
.risk{display:flex;gap:8px;align-items:flex-start;padding:11px 14px;border-radius:10px;line-height:1.65;background:color-mix(in srgb,var(--warning) 10%,transparent);color:var(--text-2,var(--text))}
.risk .v-icon{flex:none;margin-top:2px;color:var(--warning)}
.block{display:flex;flex-direction:column;gap:12px}
.block-t{display:flex;align-items:center;gap:7px;font-size:12px;font-weight:650;letter-spacing:.05em;color:var(--muted)}
.block-n{font-weight:400;letter-spacing:0}
.tl{list-style:none;margin:0;padding:0;display:flex;flex-direction:column}
.tl-it{position:relative;display:flex;gap:12px;padding:0 0 18px}
.tl-it:last-child{padding-bottom:2px}
.tl-it::before{content:'';position:absolute;left:10px;top:24px;bottom:0;width:2px;background:var(--border-soft)}
.tl-it:last-child::before{display:none}
.tl-dot{flex:none;width:22px;height:22px;border-radius:50%;display:inline-flex;align-items:center;justify-content:center;background:var(--hover);color:var(--muted);z-index:1}
.tl-dot.ok{background:color-mix(in srgb,var(--success) 14%,transparent);color:var(--success)}
.tl-dot.run{background:var(--primary-soft);color:var(--primary)}
.tl-dot.warn{background:color-mix(in srgb,var(--warning) 16%,transparent);color:var(--warning)}
.tl-dot.bad{background:color-mix(in srgb,var(--danger) 14%,transparent);color:var(--danger)}
.tl-main{flex:1;min-width:0;padding-top:2px}
.tl-t{font-weight:550;font-size:13px;line-height:1.5}
.tl-d{color:var(--muted);line-height:1.6;margin-top:2px;word-break:break-word}
.tl-when{flex:none;color:var(--muted);font-size:11px;padding-top:4px;white-space:nowrap}
.ev-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(220px,1fr));gap:10px}
.ev{display:flex;gap:10px;align-items:flex-start;border:1px solid var(--border-soft);border-radius:10px;padding:12px 14px;background:var(--surface-2)}
.ev-ico{flex:none;color:var(--primary);margin-top:1px}
.ev-main{flex:1;min-width:0}
.ev-t{font-weight:550;line-height:1.5;word-break:break-word}
.ev-d{color:var(--muted);font-size:11.5px;margin-top:3px;word-break:break-word}
.d-foot{display:flex;justify-content:flex-end}
.raw-btn{width:28px;height:28px;border:0;border-radius:7px;background:transparent;color:var(--muted);cursor:pointer;display:inline-flex;align-items:center;justify-content:center}
.raw-btn:hover,.raw-btn.on{background:var(--hover);color:var(--text)}
.pad{padding:4px 0}
</style>
