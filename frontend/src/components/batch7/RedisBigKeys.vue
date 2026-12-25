<template>
  <LmDialog v-model="open" :title="$t('大 key 分析') + ' · db' + db" :width="880">
    <div class="bk-tools">
      <div class="search-wrap">
        <v-icon size="14" class="search-ico">mdi-magnify</v-icon>
        <input v-model="pattern" class="lm-input search mono" :placeholder="$t('模式匹配,例:*xxx*')"
               :disabled="running" @keyup.enter="start">
      </div>
      <span class="muted">{{ $t('显示前') }}</span>
      <select v-model.number="topN" class="lm-input topn" :disabled="running">
        <option :value="50">50</option>
        <option :value="100">100</option>
        <option :value="200">200</option>
      </select>
      <span class="muted">{{ $t('个') }}</span>
      <span class="spacer"></span>
      <button v-if="!running" class="lm-btn primary" @click="start">
        <v-icon size="14">mdi-play</v-icon>{{ scanned ? $t('重新分析') : $t('开始分析') }}
      </button>
      <button v-else class="lm-btn" @click="cancel">
        <v-icon size="14">mdi-stop</v-icon>{{ $t('取消') }}
      </button>
    </div>

    <div class="bk-progress">
      <div class="lm-progress" :class="{ indeterminate: running && !total }">
        <i :style="{ width: pct + '%' }"></i>
      </div>
      <div class="bk-status">
        <span v-if="running" class="spin"><v-icon size="13">mdi-loading mdi-spin</v-icon></span>
        <span>{{ statusText }}</span>
        <span v-if="unknownCount" class="muted">· {{ $t('{0} 个 key 内存未知（MEMORY USAGE 不可用）', [unknownCount]) }}</span>
        <span v-if="!real && scanned" class="muted">· {{ $t('浏览器模拟') }}</span>
      </div>
    </div>

    <div v-if="err" class="err">{{ err }}</div>

    <div class="bk-stats" v-if="rows.length">
      <div class="stat"><span class="stat-val">{{ fmtBytes(topSum) }}</span><span class="muted">{{ $t('前 {0} 个合计', [rows.length]) }}</span></div>
      <div class="stat"><span class="stat-val">{{ fmtBytes(rows[0]?.memory) }}</span><span class="muted">{{ $t('最大 key') }}</span></div>
      <div class="stat"><span class="stat-val">{{ scanned }}</span><span class="muted">{{ $t('已扫描 key') }}</span></div>
      <div class="stat"><span class="stat-val">{{ typeSummary }}</span><span class="muted">{{ $t('类型分布') }}</span></div>
    </div>

    <div class="grid-wrap">
      <table class="lm-grid">
        <thead>
          <tr>
            <th class="rank">#</th>
            <th>{{ $t('键') }}</th>
            <th class="w-type">{{ $t('类型') }}</th>
            <th class="w-mem">{{ $t('内存') }}</th>
            <th class="w-len">{{ $t('元素数') }}</th>
            <th class="w-ttl">TTL</th>
            <th class="w-act"></th>
          </tr>
        </thead>
        <TransitionGroup tag="tbody" name="bk-row">
          <tr v-for="(r, i) in rows" :key="r.key" class="bk-tr"
              :title="$t('点击查看该 key')" @click="$emit('open-key', r)">
            <td class="rank muted">{{ i + 1 }}</td>
            <td class="key-cell mono">{{ r.key }}</td>
            <td><span class="type-chip" :style="{ background: chip(r.type)[0], color: chip(r.type)[1] }">{{ r.type }}</span></td>
            <td class="mem-cell">
              <span class="mono">{{ r.memory == null ? $t('未知') : fmtBytes(r.memory) }}</span>
              <span class="mem-bar"><i :style="{ width: barPct(r) + '%' }"></i></span>
            </td>
            <td class="mono">{{ r.length == null ? '-' : r.length }}</td>
            <td class="mono">{{ ttlText(r.ttl) }}</td>
            <td class="act-cell" @click.stop>
              <button v-for="a in redisBigKeyActions({ asset, db, row: r })"
                :key="a.key" class="lm-icon-btn sm" :title="$t(a.label)"
                @click="bigKeyAction(r, a)">
                <v-icon size="15">{{ a.icon }}</v-icon>
              </button>
              <button class="lm-icon-btn sm" :title="$t('大 key 动作')" @click.stop="aiBig(r)">
                <v-icon size="15">mdi-creation-outline</v-icon></button>
              <button class="lm-icon-btn sm danger" :title="$t('删除')" @click.stop="$emit('delete-key', r.key)">
                <v-icon size="15">mdi-delete-outline</v-icon>
              </button>
            </td>
          </tr>
          <tr v-if="!rows.length" key="__empty">
            <td colspan="7" class="empty">{{ running ? $t('正在扫描…') : scanned ? $t('暂无数据') : $t('点「开始分析」分批扫描当前数据库，按内存大小排序') }}</td>
          </tr>
        </TransitionGroup>
      </table>
    </div>
    <div class="muted small bk-hint">{{ $t('SCAN 分批扫描不阻塞数据库；内存为 MEMORY USAGE（含键名与结构开销）') }}</div>
  </LmDialog>
</template>

<script setup>
import { ref, computed, watch, onUnmounted } from 'vue'
import LmDialog from '../shared/LmDialog.vue'
import { redisBigKeysChunk } from '../../api/remote-ext.js'
import { friendlyError } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
import { redisBigKeyActions } from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

const props = defineProps({
  modelValue: Boolean,
  real: Boolean,
  db: { type: Number, default: 0 },
  rawAsset: { type: Function, required: true },
  mockKeys: { type: Array, default: () => [] },
  asset: { type: Object, default: null },
})
const emit = defineEmits(['update:modelValue', 'open-key', 'delete-key'])
// 阶段 2 大 key 页：打开键/建清理归档草稿/问 AI
// 原位 AI：大 key 归档/清理草稿只复制不执行
function aiBig(r) {
  runAiAction('redis.bigkey', { title: $t('大 key 动作'), asset: props.asset,
    objectName: r.key, row: r, evidence: [{ label: $t('内存'), value: fmtBytes(r.memory) }],
    applyLabel: $t('复制草稿'), onApply: t => navigator.clipboard?.writeText(t || '') })
}
function bigKeyAction(r, a) {
  if (a.key === 'open-key') { emit('open-key', r); return }
  if (a.intent) dispatchSceneIntent(a.intent)
}
const open = computed({
  get: () => props.modelValue,
  set: (v) => emit('update:modelValue', v),
})

const typeChip = { string: ['#E3EEFC', '#3671E8'], hash: ['#F0E6FA', '#8E44AD'], list: ['#FBE7E7', '#D64545'], set: ['#E2F4E9', '#2E9E5B'], zset: ['#FBF0DC', '#C47B12'], stream: ['#E3EEFC', '#3671E8'], none: ['#EEE', '#999'] }
const chip = (t) => typeChip[t] || typeChip.none

const pattern = ref('*')
const topN = ref(100)
const running = ref(false)
const rows = ref([])
const scanned = ref(0)
const total = ref(0)
const unknownCount = ref(0)
const err = ref('')
const finished = ref(false)
const cancelled = ref(false)
let runToken = 0

const pct = computed(() => {
  if (finished.value && !cancelled.value) return 100
  if (!total.value) return running.value ? 8 : 0
  return Math.min(100, Math.round(scanned.value / total.value * 100))
})
const statusText = computed(() => {
  if (running.value) return $t('已扫描 {0}{1} 个 key…', [scanned.value, total.value ? ' / ' + total.value : ''])
  if (cancelled.value) return $t('已取消 · 已扫描 {0} 个 key，以下为已扫部分的结果', [scanned.value])
  if (finished.value) return $t('分析完成 · 共扫描 {0} 个 key', [scanned.value])
  return $t('尚未开始')
})
const topSum = computed(() => rows.value.reduce((s, r) => s + (r.memory || 0), 0))
const typeSummary = computed(() => {
  const m = {}
  for (const r of rows.value) m[r.type] = (m[r.type] || 0) + 1
  return Object.entries(m).sort((a, b) => b[1] - a[1]).map(([t, n]) => t + ' ' + n).join(' · ') || '-'
})
const maxMemory = computed(() => rows.value[0]?.memory || 0)
const barPct = (r) => (r.memory && maxMemory.value) ? Math.max(2, Math.round(r.memory / maxMemory.value * 100)) : 0

const fmtBytes = (n) => n == null || isNaN(n) ? '-' : n < 1024 ? n + ' B' : n < 1048576 ? (n / 1024).toFixed(1) + ' KB' : n < 1073741824 ? (n / 1048576).toFixed(1) + ' MB' : (n / 1073741824).toFixed(2) + ' GB'
function ttlText(ttl) {
  if (ttl == null) return $t('未知')
  if (ttl === -2) return $t('不存在')
  if (ttl === -1) return $t('永久')
  if (ttl < 60) return ttl + $t(' 秒')
  if (ttl < 3600) return Math.floor(ttl / 60) + $t(' 分')
  if (ttl < 86400) return Math.floor(ttl / 3600) + $t(' 时')
  return Math.floor(ttl / 86400) + $t(' 天')
}
function merge(items) {
  const map = new Map(rows.value.map(r => [r.key, r]))
  for (const it of items) {
    if (it.memory == null) unknownCount.value++
    map.set(it.key, it)
  }
  rows.value = [...map.values()]
    .sort((a, b) => (b.memory ?? -1) - (a.memory ?? -1) || a.key.localeCompare(b.key))
    .slice(0, topN.value)
}
const sleep = (ms) => new Promise(r => setTimeout(r, ms))

async function start() {
  if (running.value) return
  const token = ++runToken
  running.value = true
  rows.value = []; scanned.value = 0; total.value = 0
  unknownCount.value = 0; err.value = ''; finished.value = false; cancelled.value = false
  try {
    if (props.real) {
      let cursor = 0
      do {
        const r = await redisBigKeysChunk(props.rawAsset(), pattern.value.trim() || '*', cursor, 200)
        if (token !== runToken) return
        cursor = r.cursor
        total.value = r.total > 0 ? r.total : total.value
        scanned.value += r.scanned
        merge(r.items || [])
        if (cursor !== 0) await sleep(30) // 批间让步，降低对数据库的影响
      } while (cursor !== 0 && token === runToken)
    } else {
      // 浏览器模拟：用现有模拟键分批走同样的进度/排序流程
      const parse = (s) => {
        const m = String(s || '').match(/([\d.]+)\s*(B|KB|MB|GB)/i)
        if (!m) return null
        return Math.round(parseFloat(m[1]) * { B: 1, KB: 1024, MB: 1048576, GB: 1073741824 }[m[2].toUpperCase()])
      }
      const all = props.mockKeys.map(k => ({
        key: k.key, type: k.type, memory: parse(k.size), length: null, ttl: k.ttl,
      }))
      total.value = all.length
      for (let i = 0; i < all.length; i += 4) {
        if (token !== runToken) return
        await sleep(160)
        const batch = all.slice(i, i + 4)
        scanned.value += batch.length
        merge(batch)
      }
    }
    if (token === runToken) finished.value = true
  } catch (e) {
    if (token === runToken) err.value = $t('错误：') + friendlyError(e)
  } finally {
    if (token === runToken) running.value = false
  }
}
function cancel() {
  runToken++
  running.value = false
  cancelled.value = true
}
function removeKey(key) {
  rows.value = rows.value.filter(r => r.key !== key)
}
defineExpose({ removeKey })

watch(open, (v) => { if (!v && running.value) cancel() })
onUnmounted(() => { runToken++ })
</script>

<style scoped>
.bk-tools{display:flex;align-items:center;gap:6px;margin-bottom:10px}
.search-wrap{position:relative;display:flex;align-items:center}
.search-ico{position:absolute;left:7px;color:var(--muted)}
.search{width:220px;height:28px;padding-left:26px;font-size:12px}
.topn{width:auto;height:28px;font-size:12px}
.spacer{flex:1}
.bk-progress{margin-bottom:10px}
.lm-progress.indeterminate i{animation:bk-ind 1.1s var(--ease) infinite}
@keyframes bk-ind{0%{margin-left:0}50%{margin-left:60%}100%{margin-left:0}}
.bk-status{display:flex;align-items:center;gap:6px;margin-top:6px;font-size:12px;color:var(--text-2)}
.spin{display:inline-flex;color:var(--primary)}
.err{color:var(--danger);font-size:12px;margin-bottom:8px;white-space:pre-wrap;word-break:break-all}
.bk-stats{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:10px;margin-bottom:10px}
.stat{display:flex;flex-direction:column;gap:2px;padding:9px 12px;border:1px solid var(--border-soft);border-radius:8px;background:var(--surface-2);animation:bk-in .25s var(--ease) both}
.stat-val{font-size:17px;font-weight:650;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
@keyframes bk-in{from{opacity:0;transform:translateY(4px)}to{opacity:1;transform:none}}
.grid-wrap{border:1px solid var(--border-soft);border-radius:8px;overflow:auto;max-height:52vh;background:var(--surface)}
table.lm-grid{width:100%;border-collapse:collapse;font-size:12.5px}
table.lm-grid th{text-align:left;padding:7px 10px;background:var(--surface-2);color:var(--muted);font-weight:500;position:sticky;top:0;z-index:1;white-space:nowrap}
table.lm-grid td{padding:6.5px 10px;white-space:nowrap;border-top:1px solid var(--border-soft)}
.bk-tr{cursor:pointer}
.bk-tr:hover{background:var(--hover)}
.bk-row-enter-active{transition:opacity .18s var(--ease)} .bk-row-enter-from{opacity:0}
.bk-row-leave-active{transition:opacity .18s var(--ease)}
.bk-row-leave-to{opacity:0}
.bk-row-move{transition:transform .25s var(--ease)}
.rank{width:36px;text-align:right}
.w-type{width:86px}.w-mem{width:170px}.w-len{width:84px}.w-ttl{width:84px}.w-act{width:44px}
.key-cell{max-width:380px;overflow:hidden;text-overflow:ellipsis}
.type-chip{display:inline-flex;align-items:center;height:20px;padding:0 8px;border-radius:4px;font-size:11px;font-family:var(--mono)}
.mem-cell .mem-bar{display:block;height:4px;margin-top:3px;border-radius:2px;background:var(--surface-2);overflow:hidden}
.mem-cell .mem-bar i{display:block;height:100%;background:var(--primary);border-radius:2px;transition:width .25s var(--ease)}
.act-cell{text-align:right}
.lm-icon-btn.sm{width:24px;height:24px;opacity:0;transition:opacity .15s var(--ease),background-color .2s var(--ease),color .2s var(--ease)}
.bk-tr:hover .lm-icon-btn.sm{opacity:1}
.lm-icon-btn.danger{color:var(--danger)}
.empty{text-align:center;color:var(--muted);padding:26px 10px!important}
.small{font-size:11.5px}
.bk-hint{margin-top:8px}
</style>
