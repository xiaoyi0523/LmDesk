<template>
  <div class="feed-wrap" :class="{ compact }" tabindex="0" @keydown="onKey">
    <div class="feed-col" :class="{ centered: !expanded && !compact, compact }">
      <header v-if="!compact" class="feed-head">
        <div class="feed-greet">{{ greeting }}</div>
        <div class="feed-headline">
          <span v-if="loading" class="feed-spin"></span>
          {{ summary?.headline || $t('正在分析各连接状态…') }}
          <span v-if="simulated" class="feed-chip warn">{{ $t('浏览器模拟') }}</span>
        </div>
        <div v-if="summary?.accuracy_text" class="feed-accuracy">
          <v-icon size="13">mdi-target</v-icon>{{ summary.accuracy_text }}
        </div>
        <div v-if="summary?.quiet_active" class="feed-quiet">
          <v-icon size="14">mdi-moon-waning-crescent</v-icon>
          <span>{{ summary.quiet_text }} · {{ $t('只推要紧的') }}<template v-if="summary.held_count">，{{ $t('已暂缓 {0} 条', [summary.held_count]) }}</template></span>
          <button class="lm-btn ghost" @click="goQuietSetting">{{ $t('去设置') }}</button>
        </div>
      </header>

      <div v-if="error" class="feed-error">
        <v-icon size="15">mdi-alert-circle-outline</v-icon>{{ error }}
        <button class="lm-btn" @click="refresh(true)">{{ $t('重试') }}</button>
      </div>

      <!-- 右侧边栏形态（聊天时）：与聊天列表同规格的扁平列表，悬停出动作 -->
      <template v-if="compact">
        <div class="side-head">
          <span class="side-title">{{ $t('动态') }}</span>
          <span v-if="items.length" class="side-count">{{ items.length }}</span>
          <span v-if="simulated" class="feed-chip warn">{{ $t('浏览器模拟') }}</span>
          <span style="flex:1"></span>
          <button class="lm-icon-btn" :title="$t('刷新')" @click="refresh(true)">
            <v-icon size="15" :class="{ 'side-spin': loading }">mdi-refresh</v-icon></button>
        </div>
        <div v-if="items.length" class="side-seg" role="tablist">
          <button v-for="f in sideFilters" :key="f.key" class="side-seg-btn"
                  :class="{ on: sideFilter === f.key }" @click="sideFilter = f.key">
            {{ $t(f.label) }}<span class="side-seg-n">{{ f.count }}</span>
          </button>
        </div>
        <div class="side-list">
          <template v-if="loading && !items.length">
            <div v-for="n in 3" :key="n" class="side-skel"><span></span><div><i></i><i></i></div></div>
          </template>
          <article v-for="(it, i) in sideItems" :key="it.id" class="side-row feed-card-item"
                   :class="'lv-' + it.level" :style="{ '--lv': levelColor(it.level), animationDelay: (i * 40) + 'ms' }"
                   tabindex="0"
                   @click="emit('ask', it)" @keydown.enter="emit('ask', it)">
            <span class="side-icon"><v-icon size="16">{{ it.icon || 'mdi-pulse' }}</v-icon></span>
            <div class="side-main">
              <div class="side-card-title">{{ it.title }}</div>
              <div v-if="it.body" class="side-body">{{ it.body }}</div>
              <div v-if="it.prediction" class="side-predict" :title="it.prediction">
                <v-icon size="12">mdi-crystal-ball</v-icon><span>{{ it.prediction }}</span>
                <b v-if="it.confidence">{{ Math.round(it.confidence * 100) }}%</b>
              </div>
              <div class="side-meta">
                <span class="side-lv"><i></i>{{ levelLabel(it.level) }}</span>
                <span v-if="it.metric_value" class="side-metric">{{ it.metric_label }} <b>{{ it.metric_value }}</b></span>
                <Sparkline v-if="it.spark?.length > 1" :data="it.spark" :color="levelColor(it.level)" :w="44" :h="15" />
                <span class="side-time">{{ ago(it.created_at_ms) }}</span>
              </div>
            </div>
            <div class="side-acts">
              <button class="side-act" :title="$t('诊断')" @click.stop="aiCard(it)">
                <v-icon size="14">mdi-creation-outline</v-icon></button>
              <button class="side-act" :title="it.action?.label || $t('查看')" @click.stop="open(it)">
                <v-icon size="15">mdi-chevron-right</v-icon></button>
              <button class="side-act danger" :title="$t('忽略')" @click.stop="dismiss(it)">
                <v-icon size="14">mdi-close</v-icon></button>
            </div>
          </article>
          <div v-if="!loading && !sideItems.length && !error" class="side-empty">
            <v-icon size="26" class="side-empty-ico">mdi-check-circle-outline</v-icon>
            <div>{{ $t('一切正常') }}</div>
          </div>
        </div>
      </template>

      <!-- 层叠卡堆 -->
      <template v-if="items.length && !expanded && !compact">
        <div class="deck" :class="{ entered }">
          <article v-for="(it, i) in items" :key="it.id" class="deck-card feed-card-item"
                   :class="['lv-' + it.level, { front: i === active, leaving: it.id === leavingId }]"
                   :style="cardStyle(it, i)"
                   @pointerdown="i === active && dragStart($event)"
                   @click="i > active && i <= active + 2 && go(i)">
            <div class="deck-inner">
              <div class="deck-top">
                <div class="feed-icon"><v-icon size="22">{{ it.icon || 'mdi-pulse' }}</v-icon></div>
                <span class="feed-level">{{ levelLabel(it.level) }}</span>
                <span class="feed-time">{{ ago(it.created_at_ms) }}</span>
              </div>
              <div class="deck-title">{{ it.title }}</div>
              <div class="deck-body">{{ it.body }}</div>
              <div class="deck-mid">
                <div v-if="it.metric_value" class="deck-metric">
                  <span>{{ it.metric_label }}</span><b>{{ it.metric_value }}</b>
                </div>
                <Sparkline v-if="it.spark?.length > 1" :data="it.spark" :color="levelColor(it.level)" :w="210" :h="46" />
              </div>
              <div v-if="it.prediction || it.evidence" class="feed-predict">
                <div v-if="it.prediction" class="feed-predict-main">
                  <v-icon size="14">mdi-crystal-ball</v-icon><span>{{ it.prediction }}</span>
                  <span v-if="it.confidence" class="feed-conf">{{ Math.round(it.confidence * 100) }}%</span>
                </div>
                <div v-if="it.evidence" class="feed-evidence">{{ it.evidence }}</div>
                <div v-if="it.accuracy" class="feed-evidence feed-acc">
                  <v-icon size="12">mdi-target</v-icon>{{ it.accuracy }}
                </div>
              </div>
              <div class="deck-foot">
                <button class="feed-ignore" :title="$t('忽略这类动态一段时间')" @click.stop="dismiss(it)">{{ $t('忽略') }}</button>
                <button class="lm-btn feed-quick" :title="$t('诊断')" @click.stop="aiCard(it)">
                  <v-icon size="13">mdi-creation-outline</v-icon>{{ $t('诊断') }}</button>
                <span style="flex:1"></span>
                <AlertNextSteps v-if="it.incident" :incident="it.incident" manage @click.stop />
                <FailureNextSteps v-else-if="failureRun(it)" :run="failureRun(it)"
                  :recent-runs="failureRecent(it)" @retry="dispatchSceneIntent" @click.stop />
                <template v-else>
                  <ConnFailureNextSteps v-if="it.kind === 'offline' && assetOf(it)"
                    :asset="assetOf(it)" :error="it.body" @click.stop />
                  <button v-if="predNext(it)" class="lm-btn feed-quick"
                          @click.stop="goPred(it)">
                    <v-icon size="13">{{ predNext(it).icon }}</v-icon>{{ $t(predNext(it).label) }}
                  </button>
                  <template v-for="b in orderedBtns(it)" :key="b.key">
                    <button v-if="b.key === 'quick'" class="lm-btn feed-quick"
                            :class="{ danger: it.quick.danger, primary: b.primary }"
                            :disabled="quickBusy === it.id" @click.stop="quick(it)">
                      <v-icon size="13">mdi-lightning-bolt-outline</v-icon>{{ quickBusy === it.id ? $t('处理中…') : it.quick.label }}
                    </button>
                    <button v-else class="lm-btn feed-act" :class="{ primary: b.primary }"
                            @click.stop="open(it)">
                      {{ it.action?.label || $t('查看') }}<v-icon size="13">mdi-chevron-right</v-icon>
                    </button>
                  </template>
                  <span v-if="feedBasis(it)" class="feed-basis">{{ $t(feedBasis(it)) }}</span>
                </template>
              </div>
            </div>
          </article>
        </div>

        <div class="deck-ctl">
          <button class="deck-nav" :disabled="active === 0" :title="$t('上一条')" @click="go(active - 1)">
            <v-icon size="17">mdi-chevron-left</v-icon>
          </button>
          <div class="deck-dots">
            <button v-for="(it, i) in items" :key="it.id" class="deck-dot" :title="it.title"
                    :class="{ on: i === active }" :style="i === active ? { background: levelColor(it.level) } : null"
                    @click="go(i)"></button>
          </div>
          <span class="deck-count">{{ active + 1 }} / {{ items.length }}</span>
          <button class="deck-nav" :disabled="active >= items.length - 1" :title="$t('下一条')" @click="go(active + 1)">
            <v-icon size="17">mdi-chevron-right</v-icon>
          </button>
          <span style="flex:1"></span>
          <span class="deck-hint">{{ $t('拖动卡片或用方向键切换') }}</span>
          <button class="lm-btn" @click="expanded = true">
            <v-icon size="14">mdi-view-agenda-outline</v-icon>{{ $t('展开全部') }}
          </button>
        </div>
      </template>

      <!-- 展开成流 -->
      <template v-if="items.length && expanded && !compact">
        <div class="flow-bar">
          <span class="deck-count">{{ items.length }}</span>
          <span style="flex:1"></span>
          <button class="lm-btn" @click="expanded = false">
            <v-icon size="14">mdi-layers-outline</v-icon>{{ $t('收起') }}
          </button>
        </div>
        <TransitionGroup name="flow-card" tag="div" class="feed-list">
          <article v-for="(it, i) in items" :key="it.id" class="flow-card feed-card-item"
                   :class="'lv-' + it.level" :style="{ '--lv': levelColor(it.level), transitionDelay: (i * 45) + 'ms' }"
                   @click="collapseTo(i)">
            <div class="feed-icon"><v-icon size="19">{{ it.icon || 'mdi-pulse' }}</v-icon></div>
            <div class="feed-main">
              <div class="feed-title-row">
                <span class="feed-title">{{ it.title }}</span>
                <span class="feed-level">{{ levelLabel(it.level) }}</span>
                <span class="feed-time">{{ ago(it.created_at_ms) }}</span>
              </div>
              <div class="feed-body">{{ it.body }}</div>
              <div v-if="it.prediction" class="feed-predict-main small">
                <v-icon size="13">mdi-crystal-ball</v-icon><span>{{ it.prediction }}</span>
              </div>
              <div v-if="it.evidence" class="feed-evidence">{{ it.evidence }}</div>
              <div v-if="it.accuracy" class="feed-evidence feed-acc">
                <v-icon size="12">mdi-target</v-icon>{{ it.accuracy }}
              </div>
              <div class="feed-foot">
                <span v-if="it.metric_value" class="feed-metric">{{ it.metric_label }} <b>{{ it.metric_value }}</b></span>
                <span style="flex:1"></span>
                <button class="feed-ignore" @click.stop="dismiss(it)">{{ $t('忽略') }}</button>
                <button class="lm-btn feed-quick" :title="$t('诊断')" @click.stop="aiCard(it)">
                  <v-icon size="13">mdi-creation-outline</v-icon>{{ $t('诊断') }}</button>
                <AlertNextSteps v-if="it.incident" :incident="it.incident" manage @click.stop />
                <FailureNextSteps v-else-if="failureRun(it)" :run="failureRun(it)"
                  :recent-runs="failureRecent(it)" @retry="dispatchSceneIntent" @click.stop />
                <template v-else>
                  <ConnFailureNextSteps v-if="it.kind === 'offline' && assetOf(it)"
                    :asset="assetOf(it)" :error="it.body" @click.stop />
                  <button v-if="predNext(it)" class="lm-btn feed-quick"
                          @click.stop="goPred(it)">
                    <v-icon size="13">{{ predNext(it).icon }}</v-icon>{{ $t(predNext(it).label) }}
                  </button>
                  <template v-for="b in orderedBtns(it)" :key="b.key">
                    <button v-if="b.key === 'quick'" class="lm-btn feed-quick"
                            :class="{ danger: it.quick.danger, primary: b.primary }"
                            :disabled="quickBusy === it.id" @click.stop="quick(it)">
                      <v-icon size="13">mdi-lightning-bolt-outline</v-icon>{{ quickBusy === it.id ? $t('处理中…') : it.quick.label }}
                    </button>
                    <button v-else class="lm-btn feed-act" :class="{ primary: b.primary }"
                            @click.stop="open(it)">
                      {{ it.action?.label || $t('查看') }}<v-icon size="13">mdi-chevron-right</v-icon>
                    </button>
                  </template>
                  <span v-if="feedBasis(it)" class="feed-basis">{{ $t(feedBasis(it)) }}</span>
                </template>
              </div>
            </div>
            <Sparkline v-if="it.spark?.length > 1" :data="it.spark" :color="levelColor(it.level)" />
          </article>
        </TransitionGroup>
      </template>

      <div v-if="!compact && !loading && !items.length && !error" class="feed-empty">
        <v-icon size="34">mdi-check-circle-outline</v-icon>
        <div>{{ $t('一切正常') }}</div>
        <div class="feed-empty-sub">{{ $t('连接、磁盘、任务都没有需要留意的，动态会随使用慢慢学你的习惯') }}</div>
      </div>
    </div>
  </div>
</template>
<script setup>
// 智能动态首页：居中层叠卡堆，可拖动/方向键/圆点切换，可展开成流。
// 等级用整卡配色与标签表达，不用左侧装饰条。数据来自后端统计学习引擎。
import { ref, computed, onMounted, onUnmounted } from 'vue'
import Sparkline from './Sparkline.vue'
import { feedGenerate, feedFeedback } from '../../api/feed.js'
import AlertNextSteps from '../monitor/AlertNextSteps.vue'
import FailureNextSteps from '../schedule/FailureNextSteps.vue'
import { alertFeedItems, loadAlertCenter } from '../../api/alert-engine.js'
import { runFromFeedItem } from '../../scene-actions.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { scheduleRuns } from '../../api/schedule.js'
import { t as $t } from '../../locales/index.js'
import ConnFailureNextSteps from '../shared/ConnFailureNextSteps.vue'
import { runAiAction } from '../ai-inline/ai-inline.js'
import { loadSceneUsage, recordSceneUsage, orderByUsage, usageBasisText,
  predictionNextStep, settingIntent } from '../../scene-actions2.js'

const props = defineProps({ assets: { type: Array, default: () => [] }, compact: Boolean })
const emit = defineEmits(['open', 'quick', 'ask'])
const items = ref([])
const summary = ref(null)
const loading = ref(true)
const error = ref('')
const simulated = ref(false)
const entered = ref(false)
const active = ref(0)
const expanded = ref(false)
const leavingId = ref(null)
const quickBusy = ref(null)
const sideFilter = ref('all')
const sideItems = computed(() => sideFilter.value === 'all'
  ? items.value : items.value.filter(i => i.level === sideFilter.value))
const sideFilters = computed(() => [
  { key: 'all', label: '全部', count: items.value.length },
  { key: 'critical', label: '要紧', count: items.value.filter(i => i.level === 'critical').length },
  { key: 'warning', label: '留意', count: items.value.filter(i => i.level === 'warning').length },
])
const dragX = ref(0)
let dragging = null
let timer = null

const greeting = computed(() => {
  const h = new Date().getHours()
  if (h < 6) return $t('夜深了')
  if (h < 12) return $t('上午好')
  if (h < 14) return $t('中午好')
  if (h < 19) return $t('下午好')
  return $t('晚上好')
})

function levelLabel(lv) {
  return { critical: $t('要紧'), warning: $t('留意'), info: $t('动态'), habit: $t('习惯') }[lv] || lv
}
function levelColor(lv) {
  return { critical: '#D64545', warning: '#D9930D', info: '#3671E8', habit: '#2E9E5B' }[lv] || '#3671E8'
}
function ago(ms) {
  const s = Math.max(0, (Date.now() - ms) / 1000)
  if (s < 60) return $t('刚刚')
  if (s < 3600) return $t('{0} 分钟前', [Math.floor(s / 60)])
  if (s < 86400) return $t('{0} 小时前', [Math.floor(s / 3600)])
  return $t('{0} 天前', [Math.floor(s / 86400)])
}

// 卡堆几何：前卡居中，后卡下移+缩小+微旋露出边缘，已翻过的向左淡出
// 原位 AI：首页卡诊断只读，处理动作走卡上既有按钮
function aiCard(it) {
  runAiAction('home.card', { title: $t('诊断'), objectName: it.title || '', item: it,
    evidence: [{ label: $t('类型'), value: it.kind || it.level || '—' }] })
}
function cardStyle(it, i) {
  const rel = i - active.value
  const base = { '--lv': levelColor(it.level), zIndex: 100 - Math.abs(rel) }
  if (it.id === leavingId.value) {
    return { ...base, transform: 'translateX(115%) rotate(7deg)', opacity: 0 }
  }
  if (rel < 0) {
    return { ...base, transform: `translateX(-46%) translateY(10px) scale(.94) rotate(-4deg)`, opacity: 0, pointerEvents: 'none' }
  }
  if (rel === 0) {
    const dx = dragX.value
    return { ...base, transform: `translateX(${dx}px) rotate(${dx / 42}deg)`, opacity: 1,
             transition: dragging ? 'none' : undefined }
  }
  const d = Math.min(rel, 3)
  return { ...base, opacity: rel > 3 ? 0 : 1, pointerEvents: rel > 2 ? 'none' : 'auto',
           transform: `translateY(${d * 15}px) scale(${1 - d * 0.045}) rotate(${d % 2 ? 1.1 : -1.1}deg)` }
}

function go(i) {
  active.value = Math.max(0, Math.min(items.value.length - 1, i))
}
function collapseTo(i) {
  active.value = i
  expanded.value = false
}
function onKey(e) {
  if (expanded.value || props.compact) return
  if (e.key === 'ArrowRight') { go(active.value + 1); e.preventDefault() }
  if (e.key === 'ArrowLeft') { go(active.value - 1); e.preventDefault() }
}

// 拖动前卡：跟手移动+倾斜，松手过阈值切换，否则弹回
function dragStart(e) {
  if (e.target.closest('button')) return
  dragging = { x0: e.clientX }
  const move = ev => { dragX.value = ev.clientX - dragging.x0 }
  const up = () => {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    const dx = dragX.value
    dragging = null
    dragX.value = 0
    if (dx < -72) go(active.value + 1)
    else if (dx > 72) go(active.value - 1)
  }
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', up)
}

async function refresh(manual = false) {
  if (loading.value && manual) return
  loading.value = true
  error.value = ''
  try {
    const r = await feedGenerate()
    // 告警中心事件合并进首页动态（去重：告警卡 id 独立命名空间）
    loadAlertCenter()
    const alerts = alertFeedItems()
    const rest = (r?.items || []).filter(i => !alerts.some(a => a.id === i.id))
    items.value = [...alerts, ...rest]
    loadFailureRuns()
    summary.value = r?.summary || null
    simulated.value = !!r?.simulated
    go(active.value)
  } catch (e) {
    error.value = String(e?.message || e)
  } finally {
    loading.value = false
  }
}

async function dismiss(it) {
  const remove = () => {
    items.value = items.value.filter(i => i.id !== it.id)
    leavingId.value = null
    go(active.value)
  }
  if (!expanded.value && items.value[active.value]?.id === it.id) {
    leavingId.value = it.id // 前卡飞出后再移除，后卡顺势顶上
    setTimeout(remove, 380)
  } else {
    remove()
  }
  try { await feedFeedback(it, 'dismiss') } catch { /* 忽略失败不回滚 UI */ }
}
function open(it) {
  recordSceneUsage('feed:open'); usage.value = loadSceneUsage()
  feedFeedback(it, 'click').catch(() => {})
  emit('open', it)
}
// 阶段 3 动态学习：quick/open 按使用习惯排序（常用者靠前并作主按钮），
// 预测卡带推荐下一步，离线卡同连接失败四按钮，设置深链直达安静时段
const usage = ref(loadSceneUsage())
function orderedBtns(it) {
  const btns = []
  if (it.quick?.label) btns.push({ key: 'quick', usageKey: 'feed:quick',
    label: it.quick.label })
  btns.push({ key: 'open', usageKey: 'feed:open',
    label: it.action?.label || $t('查看') })
  const ordered = orderByUsage(btns, usage.value, b => b.usageKey)
  return ordered.map((b, i) => ({ ...b, primary: i === 0 }))
}
function feedBasis(it) {
  return usageBasisText(orderedBtns(it), usage.value, b => b.usageKey)
}
const assetOf = (it) => props.assets.find(a =>
  String(a.id) === String(it.asset_id)) || null
// 离线卡已有排查四按钮（含终端排查），不再叠「推荐：终端排查」
const predNext = (it) => (it.kind === 'offline' && assetOf(it))
  ? null : predictionNextStep(it, props.assets)
function goPred(it) {
  const next = predNext(it)
  if (!next) return
  recordSceneUsage('feed:pred'); usage.value = loadSceneUsage()
  dispatchSceneIntent(next.intent)
}
function goQuietSetting() {
  dispatchSceneIntent(settingIntent({ page: 'general', row: '安静时段' }))
}
// 一键处理：安全动作 App 直接执行，危险动作 App 走统一确认；完成后刷新动态
async function quick(it) {
  if (quickBusy.value) return
  recordSceneUsage('feed:quick'); usage.value = loadSceneUsage()
  quickBusy.value = it.id
  feedFeedback(it, 'click').catch(() => {})
  try {
    await new Promise(resolve => emit('quick', it, resolve))
    await refresh()
  } finally {
    quickBusy.value = null
  }
}

// 失败卡四按钮需要真运行记录：按任务拉最近运行补齐 run/最近三次
const failureRuns = ref({})
const isFailureItem = (it) => it.quick?.kind === 'retry-task'
  || String(it.id || '').startsWith('task-failed:')
const failureRun = (it) => isFailureItem(it) ? failureRuns.value[it.id]?.run : null
const failureRecent = (it) => failureRuns.value[it.id]?.recent || []
async function loadFailureRuns() {
  for (const it of items.value.filter(isFailureItem)) {
    if (failureRuns.value[it.id]) continue
    const base = runFromFeedItem(it)
    try {
      const runs = await scheduleRuns(base.task_id, 4) || []
      const run = runs.find(x => ['failed', 'timeout', 'partial'].includes(x.status))
        || runs[0]
      if (run) failureRuns.value = { ...failureRuns.value, [it.id]: {
        run: { ...run, task_name: run.task_name || base.task_name },
        recent: runs.filter(x => x.id !== run.id).slice(0, 3) } }
    } catch { /* 拉不到运行记录保留一键入口兜底，不编造 */ }
  }
}
const onScheduleFeed = () => refresh()
onMounted(() => {
  refresh()
  requestAnimationFrame(() => setTimeout(() => { entered.value = true }, 30))
  timer = setInterval(() => refresh(), 5 * 60 * 1000)
  // 自动化 feed 通知到达即刷新首页动态（后端事件桥）
  addEventListener('lmdesk:schedule-feed', onScheduleFeed)
})
onUnmounted(() => {
  clearInterval(timer)
  removeEventListener('lmdesk:schedule-feed', onScheduleFeed)
})
</script>
<style scoped>
.feed-wrap{height:100%;overflow-y:auto;display:flex;justify-content:center;padding:28px 20px 40px;outline:none}
.feed-col.centered{margin-top:auto;margin-bottom:auto}
.feed-col{width:660px;max-width:100%;display:flex;flex-direction:column;gap:14px}
.feed-head{padding:6px 2px 2px;animation:feed-in .45s var(--ease) both}
.feed-greet{font-size:24px;font-weight:700;color:var(--text);letter-spacing:.2px}
.feed-headline{margin-top:6px;font-size:13px;color:var(--muted);display:flex;align-items:center;gap:8px}
.feed-chip{font-size:11px;padding:1px 8px;border-radius:100px;background:var(--surface-2);border:1px solid var(--border-soft)}
.feed-chip.warn{color:#D9930D}
.feed-spin{width:13px;height:13px;border-radius:50%;border:2px solid var(--border-soft);border-top-color:var(--primary);animation:feed-rot .7s linear infinite;flex:none}
@keyframes feed-rot{to{transform:rotate(360deg)}}

/* ---- 层叠卡堆 ---- */
.deck{position:relative;height:352px;margin-top:8px;perspective:1200px}
.deck-card{position:absolute;left:50%;top:0;width:580px;max-width:calc(100% - 8px);height:300px;margin-left:-290px;
  border-radius:22px;overflow:hidden;cursor:grab;user-select:none;touch-action:pan-y;
  background:linear-gradient(155deg,color-mix(in srgb,var(--lv) 13%,var(--surface)),var(--surface) 58%);
  border:1px solid color-mix(in srgb,var(--lv) 30%,var(--border-soft));
  box-shadow:0 18px 44px -14px color-mix(in srgb,var(--lv) 42%,transparent),0 4px 14px rgba(0,0,0,.07);
  transition:transform .52s cubic-bezier(.22,1,.36,1),opacity .4s var(--ease),box-shadow .4s var(--ease)}
@media (max-width:640px){.deck-card{margin-left:calc(-50vw + 14px)}}
.deck:not(.entered) .deck-card{opacity:0;transform:translateY(34px) scale(.95) !important}
.deck-card::before{content:'';position:absolute;right:-70px;top:-90px;width:230px;height:230px;border-radius:50%;
  background:radial-gradient(circle,color-mix(in srgb,var(--lv) 26%,transparent),transparent 68%);pointer-events:none}
.deck-card.front{cursor:grab}
.deck-card.front:active{cursor:grabbing}
.deck-inner{position:relative;height:100%;display:flex;flex-direction:column;padding:24px 26px 20px;
  opacity:0;transition:opacity .3s var(--ease)}
.deck-card.front .deck-inner{opacity:1}
.deck-top{display:flex;align-items:center;gap:10px}
.feed-icon{width:44px;height:44px;border-radius:13px;flex:none;display:flex;align-items:center;justify-content:center;
  background:color-mix(in srgb,var(--lv,var(--primary)) 15%,var(--surface));color:var(--lv,var(--primary))}
.feed-level{font-size:11px;font-weight:700;padding:2px 10px;border-radius:100px;
  background:color-mix(in srgb,var(--lv) 15%,var(--surface));color:var(--lv)}
.feed-time{margin-left:auto;font-size:11px;color:var(--muted)}
.deck-title{margin-top:16px;font-size:19px;font-weight:700;line-height:1.4;color:var(--text)}
.deck-body{margin-top:7px;font-size:13px;line-height:1.7;color:var(--text-2);
  display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.deck-mid{flex:1;display:flex;align-items:flex-end;justify-content:space-between;gap:16px;padding-bottom:4px}
.deck-metric{display:flex;flex-direction:column;gap:2px}
.deck-metric span{font-size:11px;color:var(--muted)}
.deck-metric b{font-size:26px;font-weight:700;color:var(--lv);line-height:1.1}
.deck-foot{display:flex;align-items:center;gap:10px;margin-top:12px;flex-wrap:wrap}
.feed-ignore{font-size:12px;color:var(--muted);padding:6px 12px;border-radius:8px;transition:background .2s var(--ease),color .2s var(--ease)}
.feed-ignore:hover{background:var(--hover);color:var(--text)}
.feed-act{display:inline-flex;align-items:center;gap:2px;border-radius:9px;padding:7px 14px}

.deck-ctl{display:flex;align-items:center;gap:10px;padding:2px 6px;animation:feed-in .45s .08s var(--ease) both}
.deck-nav{width:32px;height:32px;border-radius:50%;display:flex;align-items:center;justify-content:center;
  background:var(--surface);border:1px solid var(--border-soft);color:var(--text-2);
  transition:transform .2s var(--ease),opacity .2s var(--ease),border-color .2s var(--ease)}
.deck-nav:hover:not(:disabled){transform:scale(1.08);border-color:var(--border)}
.deck-nav:disabled{opacity:.35}
.deck-dots{display:flex;align-items:center;gap:6px}
.deck-dot{width:7px;height:7px;border-radius:100px;background:var(--border);padding:0;
  transition:width .35s cubic-bezier(.22,1,.36,1),background .3s var(--ease)}
.deck-dot.on{width:22px}
.deck-count{font-size:12px;color:var(--muted);font-variant-numeric:tabular-nums}
.deck-hint{font-size:11px;color:var(--muted)}

/* ---- 展开成流 ---- */
.flow-bar{display:flex;align-items:center;padding:2px 6px;animation:feed-in .35s var(--ease) both}
.feed-list{display:flex;flex-direction:column;gap:12px;position:relative}
.flow-card{position:relative;display:flex;gap:14px;align-items:flex-start;padding:18px 20px;border-radius:18px;cursor:pointer;
  background:linear-gradient(155deg,color-mix(in srgb,var(--lv) 9%,var(--surface)),var(--surface) 55%);
  border:1px solid color-mix(in srgb,var(--lv) 24%,var(--border-soft));
  transition:transform .25s var(--ease),box-shadow .25s var(--ease)}
.flow-card:hover{transform:translateY(-2px);box-shadow:0 10px 26px -10px color-mix(in srgb,var(--lv) 40%,transparent)}
.flow-card .feed-icon{width:40px;height:40px}
.feed-main{flex:1;min-width:0}
.feed-title-row{display:flex;align-items:center;gap:8px}
.feed-title{font-size:14px;font-weight:700;color:var(--text)}
.feed-body{margin-top:5px;font-size:12.5px;line-height:1.65;color:var(--text-2)}
.feed-foot{display:flex;align-items:center;gap:10px;margin-top:11px;flex-wrap:wrap}
.feed-metric{font-size:12px;color:var(--muted)}
.feed-metric b{color:var(--lv);font-size:14px}
.flow-card-enter-active{transition:opacity .45s var(--ease),transform .45s cubic-bezier(.22,1,.36,1)}
.flow-card-enter-from{opacity:0;transform:translateY(18px) scale(.98)}
.flow-card-leave-active{transition:opacity .3s var(--ease),transform .3s var(--ease);position:absolute;left:0;right:0}
.flow-card-leave-to{opacity:0;transform:translateX(56px)}
.flow-card-move{transition:transform .38s var(--ease)}

.feed-error{display:flex;align-items:center;gap:8px;padding:12px 14px;border-radius:12px;
  background:rgba(214,69,69,.08);color:#D64545;font-size:12.5px}
.feed-empty{display:flex;flex-direction:column;align-items:center;gap:8px;padding:56px 20px;color:var(--text);
  font-size:15px;font-weight:700;animation:feed-in .45s var(--ease) both}
.feed-empty .v-icon{color:#2E9E5B}
.feed-empty-sub{font-size:12px;font-weight:400;color:var(--muted);text-align:center;line-height:1.7}
@keyframes feed-in{from{opacity:0;transform:translateY(10px)}to{opacity:1;transform:none}}
.feed-predict{margin-top:10px;padding:10px 12px;border-radius:10px;background:color-mix(in srgb,var(--lv) 8%,transparent)}
.feed-predict-main{display:flex;align-items:center;gap:6px;font-size:12.5px;font-weight:600;color:var(--lv)}
.feed-predict-main.small{margin-top:5px;font-size:12px}
.feed-conf{margin-left:auto;font-size:11px;font-weight:700;padding:2px 8px;border-radius:100px;background:var(--lv);color:#fff}
.feed-accuracy{margin-top:5px;font-size:11.5px;color:var(--muted);display:flex;align-items:center;gap:5px}
.feed-quiet{margin-top:9px;display:flex;align-items:center;gap:7px;padding:8px 12px;border-radius:10px;
  background:color-mix(in srgb,#7C4DBE 10%,var(--surface));color:var(--text-2);font-size:12px;
  animation:feed-in .4s var(--ease) both}
.feed-quick{display:inline-flex;align-items:center;gap:3px;border-radius:9px;padding:7px 12px;
  border:1px solid color-mix(in srgb,var(--lv,var(--primary)) 38%,var(--border-soft));
  color:var(--lv,var(--primary));background:color-mix(in srgb,var(--lv,var(--primary)) 8%,transparent);
  transition:transform .18s var(--ease),background .2s var(--ease)}
.feed-quick:hover:not(:disabled){transform:translateY(-1px)}
.feed-basis{font-size:11px;color:var(--muted)}
.feed-quick.danger{color:#D64545;border-color:rgba(214,69,69,.4);background:rgba(214,69,69,.07)}
.feed-acc{display:flex;align-items:center;gap:4px}
.feed-evidence{margin-top:4px;font-size:11.5px;line-height:1.6;color:var(--muted)}

/* ---- 右侧边栏列表（聊天时动态收起形态）：对齐聊天列表/设置页的扁平规格 ---- */
.feed-wrap.compact{padding:0;justify-content:flex-start}
.feed-col.compact{width:100%;gap:0}
.side-head{position:sticky;top:0;z-index:2;display:flex;align-items:center;gap:7px;
  padding:14px 14px 10px;background:var(--surface)}
.side-title{font-size:13.5px;font-weight:600;color:var(--text)}
.side-count{font-size:11px;font-weight:600;color:var(--muted);background:var(--surface-2);
  border-radius:100px;padding:1px 8px;font-variant-numeric:tabular-nums}
.side-spin{animation:feed-rot .7s linear infinite}
.side-seg{display:flex;gap:2px;margin:0 14px 10px;padding:2px;background:var(--surface-2);border-radius:8px}
.side-seg-btn{flex:1;display:inline-flex;align-items:center;justify-content:center;gap:5px;
  height:26px;border-radius:6px;font-size:12px;color:var(--muted);cursor:pointer;
  transition:background-color .15s var(--ease),color .15s var(--ease),box-shadow .15s var(--ease)}
.side-seg-btn:hover{color:var(--text)}
.side-seg-btn.on{background:var(--surface);color:var(--text);font-weight:600;
  box-shadow:0 1px 4px rgba(0,0,0,.10)}
.side-seg-n{font-size:10.5px;font-weight:400;color:var(--muted);font-variant-numeric:tabular-nums}
.side-list{display:flex;flex-direction:column;gap:2px;padding:0 8px 14px}
.side-row{position:relative;display:flex;gap:10px;align-items:flex-start;padding:10px;
  border-radius:10px;border:1px solid transparent;cursor:pointer;outline:none;
  transition:background-color .15s var(--ease),border-color .15s var(--ease);
  animation:feed-in .35s var(--ease) both}
.side-row:hover,.side-row:focus-visible{background:var(--surface-2)}
.side-row:focus-visible{box-shadow:inset 0 0 0 1.5px var(--primary)}
.side-row.lv-critical{background:color-mix(in srgb,var(--lv) 5%,var(--surface));
  border-color:color-mix(in srgb,var(--lv) 22%,transparent)}
.side-row.lv-critical:hover{background:color-mix(in srgb,var(--lv) 8%,var(--surface))}
.side-icon{width:30px;height:30px;border-radius:8px;flex:none;display:flex;align-items:center;justify-content:center;
  background:color-mix(in srgb,var(--lv) 13%,var(--surface));color:var(--lv)}
.side-main{flex:1;min-width:0}
.side-card-title{font-size:13px;font-weight:600;line-height:1.45;color:var(--text);
  display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.side-body{margin-top:3px;font-size:12px;line-height:1.6;color:var(--muted);
  display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.side-predict{display:flex;align-items:center;gap:5px;overflow:hidden;margin-top:6px;font-size:11.5px;font-weight:600;color:var(--lv)}
.side-predict span{flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.side-predict b{font-size:11px}
.side-meta{display:flex;align-items:center;gap:9px;margin-top:7px;flex-wrap:wrap}
.side-lv{display:inline-flex;align-items:center;gap:5px;white-space:nowrap;font-size:11px;font-weight:600;color:var(--lv)}
.side-lv i{width:6px;height:6px;border-radius:50%;background:var(--lv);flex:none}
.side-metric{font-size:11px;color:var(--muted);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;min-width:0}
.side-metric b{color:var(--text);font-size:12px;font-variant-numeric:tabular-nums}
.side-time{margin-left:auto;font-size:11px;color:var(--muted);white-space:nowrap;font-variant-numeric:tabular-nums}
.side-acts{position:absolute;top:8px;right:8px;display:none;align-items:center;gap:2px;
  padding:2px;border-radius:8px;background:var(--surface);border:1px solid var(--border-soft);
  box-shadow:0 4px 14px rgba(0,0,0,.10)}
.side-row:hover .side-acts,.side-row:focus-visible .side-acts,.side-acts:focus-within{display:inline-flex}
.side-act{width:24px;height:24px;padding:0;border-radius:6px;display:inline-flex;align-items:center;
  justify-content:center;color:var(--muted);cursor:pointer;transition:background-color .15s var(--ease),color .15s var(--ease)}
.side-act:hover{background:var(--hover);color:var(--text)}
.side-act.danger:hover{color:var(--danger)}
.side-skel{display:flex;gap:10px;padding:10px}
.side-skel>span{width:30px;height:30px;border-radius:8px;background:var(--surface-2);flex:none}
.side-skel div{flex:1;display:flex;flex-direction:column;gap:7px;padding-top:2px}
.side-skel i{display:block;height:11px;border-radius:4px;background:var(--surface-2)}
.side-skel i:last-child{width:62%}
.side-empty{display:flex;flex-direction:column;align-items:center;gap:9px;padding:40px 12px;
  font-size:12.5px;color:var(--muted);text-align:center}
.side-empty-ico{color:var(--success);opacity:.75}
</style>
