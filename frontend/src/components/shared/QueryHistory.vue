<template>
  <div class="qh-root">
    <div class="lm-toolbar qh-toolbar" style="padding-left:0;padding-right:0">
      <v-icon size="16">mdi-history</v-icon><b>{{ $t('查询历史') }}</b>
      <div class="qh-search"><v-icon size="15">mdi-magnify</v-icon>
        <input v-model="search" class="lm-input" :placeholder="$t('搜索 SQL')" @input="debouncedLoad"></div>
      <select v-model="assetFilter" class="lm-input" style="width:auto;min-width:150px" @change="load">
        <option value="">{{ $t('全部连接') }}</option>
        <option v-for="a in assets" :key="a.id" :value="String(a.id)">{{ a.name }}</option>
      </select>
      <label class="qh-check"><input v-model="onlyFavorite" type="checkbox" @change="load">{{ $t('只看收藏') }}</label>
      <input v-model="fromDate" type="date" class="lm-input" style="width:auto" :title="$t('起始日期')" @change="load">
      <span class="muted">~</span>
      <input v-model="toDate" type="date" class="lm-input" style="width:auto" :title="$t('结束日期')" @change="load">
      <button class="lm-icon-btn" :title="$t('刷新')" :disabled="loading" @click="load"><v-icon size="16">mdi-refresh</v-icon></button>
      <span class="sp"></span>
      <span class="muted">{{ $t('已加载 {0} / 共 {1} 条', [rows.length, total]) }}</span>
      <button class="lm-btn ghost" :disabled="!total" @click="exportHistory">
        <v-icon size="14">mdi-download-outline</v-icon>{{ $t('导出') }}</button>
      <button v-if="selected.size" class="lm-btn ghost" style="color:var(--danger)" @click="deleteSelected">
        {{ $t('删除所选 {0} 条', [selected.size]) }}</button>
      <button class="lm-btn ghost" @click="retentionOpen = !retentionOpen">
        <v-icon size="14">mdi-clock-outline</v-icon>{{ $t('保留设置') }}</button>
      <button class="lm-btn ghost" style="color:var(--danger)" :disabled="!rows.length" @click="clearOpen = true">
        <v-icon size="14">mdi-delete-sweep-outline</v-icon>{{ $t('清空') }}</button>
    </div>
    <div v-if="retentionOpen" class="qh-retention">
      <span>{{ $t('历史保留天数：') }}</span>
      <span class="lm-seg">
        <button v-for="d in [7, 30, 90, 180, 365]" :key="d" :class="{ on: retention === String(d) }"
                @click="retention = String(d)">{{ $t('{0} 天', [d]) }}</button>
        <button :class="{ on: retention === '' || retention === '0' }" @click="retention = ''">{{ $t('永久') }}</button>
      </span>
      <span>{{ $t('自定义') }} <input v-model="customDays" type="number" min="1" class="lm-input mono"
          style="width:86px;display:inline-block" :placeholder="$t('天数')"
          @input="retention = customDays ? String(customDays) : retention"> {{ $t('天') }}</span>
      <button class="lm-btn primary" :disabled="retentionSaving" @click="saveRetention">{{ $t('保存') }}</button>
      <button class="lm-btn" :disabled="retentionSaving" @click="cleanupNow">{{ $t('立即清理过期') }}</button>
      <span class="muted">{{ $t('收藏的历史不会被过期清理；0 / 空 = 永久保留') }}</span>
    </div>
    <div v-if="err" class="lm-msg warn" style="margin:10px 0">{{ err }}</div>
    <div v-if="msg" class="lm-msg ok" style="margin:10px 0">{{ msg }}</div>
    <div class="qh-list" @scroll.passive="onListScroll">
      <div v-if="loading" class="qh-state">{{ $t('加载中…') }}</div>
      <div v-else-if="!rows.length" class="qh-state">{{ $t('暂无查询历史') }}{{ search || onlyFavorite || assetFilter ? $t('（当前筛选下）') : '' }}</div>
      <div v-for="r in rows" :key="r.id" class="qh-item" :class="{ open: expandedId === r.id }">
        <div class="qh-row" @click="toggleExpand(r)">
          <input type="checkbox" :checked="selected.has(r.id)" @click.stop="toggleSelect(r)">
          <button class="lm-icon-btn" :title="r.favorite ? $t('取消收藏') : $t('收藏')" @click.stop="toggleFavorite(r)">
            <v-icon size="16" :color="r.favorite ? '#E8B93C' : undefined">{{ r.favorite ? 'mdi-star' : 'mdi-star-outline' }}</v-icon></button>
          <span class="lm-tag">{{ r.kind || 'query' }}</span>
          <span class="qh-asset">{{ r.asset_name || r.asset_id }}</span>
          <span class="qh-sql mono">{{ oneLine(r.sql) }}</span>
          <span class="muted qh-meta">{{ r.duration_ms != null ? r.duration_ms + ' ms' : '' }}</span>
          <span :style="{ color: r.success ? 'var(--success)' : 'var(--danger)' }">{{ r.success ? $t('成功') : $t('失败') }}</span>
          <span class="muted qh-meta">{{ fmtTime(r.created_at) }}</span>
          <v-icon size="15">{{ expandedId === r.id ? 'mdi-chevron-up' : 'mdi-chevron-down' }}</v-icon>
        </div>
        <div v-if="expandedId === r.id" class="qh-detail">
          <pre class="lm-sql mono">{{ r.sql }}</pre>
          <div v-if="r.error" class="lm-msg warn" style="margin-top:8px">{{ r.error }}</div>
          <div v-if="detailLoading[r.id]" class="muted" style="margin-top:8px">{{ $t('正在加载结果详情…') }}</div>
          <template v-if="replay(r)">
            <div class="qh-sec">{{ $t('结果回放') }}<span class="muted" style="font-weight:400">
              · {{ replay(r).rows.length }} {{ $t('行') }}{{ replay(r).truncated ? $t('（仅显示前 100 行）') : '' }}
              {{ replay(r).affected != null ? $t('· 影响 {0} 行', [replay(r).affected]) : '' }}</span></div>
            <div v-if="replay(r).columns.length" class="lm-grid-wrap qh-grid"
                 :style="{ height: 30 + Math.min(replay(r).rows.length, 8) * 30 + 'px' }">
              <CanvasGrid :columns="replayCols(r)" :rows="sortedReplayRows(r)" :extra-row="false"
                :sort-key="replaySort[r.id]?.key" :sort-dir="replaySort[r.id]?.dir || 1"
                :empty-text="$t('无数据行')"
                @sort="e => replaySort[r.id] = { key: e.key, dir: e.dir }"
                @row-contextmenu="(row, i, e) => copyCell(row, e)" />
            </div>
          </template>
          <div v-if="runResult[r.id]" class="lm-msg" :class="{ ok: runResult[r.id].ok, warn: !runResult[r.id].ok }" style="margin-top:8px">
            {{ runResult[r.id].text }}</div>
          <div class="qh-actions">
            <button class="lm-btn" @click="copySql(r)"><v-icon size="14">mdi-content-copy</v-icon>{{ $t('复制 SQL') }}</button>
            <button class="lm-btn" @click="$emit('fill-sql', r.sql, false, r)">{{ $t('填回查询编辑器') }}</button>
            <button class="lm-btn primary" :disabled="runningId === r.id" @click="rerun(r)">
              <v-icon size="14">mdi-play</v-icon>{{ runningId === r.id ? $t('执行中…') : $t('重新执行') }}</button>
            <span style="flex:1"></span>
            <button class="lm-btn ghost" style="color:var(--danger)" @click="remove(r)">
              <v-icon size="14">mdi-delete-outline</v-icon>{{ $t('删除') }}</button>
          </div>
        </div>
      </div>
      <div v-if="loadingMore" class="qh-state">{{ $t('正在加载更多…') }}</div>
      <div v-else-if="rows.length && rows.length >= total" class="qh-state">{{ $t('已加载全部 {0} 条', [total]) }}</div>
    </div>
    <LmDialog v-if="clearOpen" :title="$t('清空查询历史')" :width="420" preview @close="clearOpen = false">
      <p class="muted" style="line-height:1.7">{{ $t('确定清空查询历史吗？此操作不可恢复。') }}</p>
      <label class="qh-check" style="margin-top:10px"><input v-model="keepFavorites" type="checkbox">{{ $t('保留收藏的历史') }}</label>
      <template #footer>
        <button class="lm-btn" @click="clearOpen = false">{{ $t('取消') }}</button>
        <button class="lm-btn danger" @click="clearAll">{{ $t('确定清空') }}</button>
      </template>
    </LmDialog>
  </div>
</template>
<script setup>
import { ref, reactive, onMounted } from 'vue'
import LmDialog from './LmDialog.vue'
import CanvasGrid from './CanvasGrid.vue'
import { inTauriEnv, invoke, dbExecute, historyGet, historyDelete, historyClear, historySetFavorite, historyCleanup } from '../../api/tauri.js'
import { copyMasked } from '../safety/safety-runtime.js'
import { fmtCell } from '../../api/real.js'
import { loadAssets, DB_KINDS, mockHistory, getSetting, setSetting, fmtTime } from '../../api/tools.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ asset: { type: Object, default: null },
  rerunMode: { type: String, default: 'direct' } }) // fill=填回当前视图执行；direct=直接对原连接执行
const emit = defineEmits(['fill-sql'])
const real = inTauriEnv()
const rows = ref([]), assets = ref([]), loading = ref(false), err = ref(''), msg = ref('')
const total = ref(0), loadingMore = ref(false), fromDate = ref(''), toDate = ref('')
const selected = ref(new Set())
const PAGE = 100
const search = ref(''), assetFilter = ref(props.asset ? String(props.asset.raw?.id ?? props.asset.id) : '')
const onlyFavorite = ref(false), expandedId = ref(''), runningId = ref('')
const runResult = reactive({})
const detailCache = reactive({}), detailLoading = reactive({})
const clearOpen = ref(false), keepFavorites = ref(true)
const retentionOpen = ref(false), retention = ref(''), customDays = ref(''), retentionSaving = ref(false)
const oneLine = s => String(s || '').replace(/\s+/g, ' ').trim()
let mockRows = mockHistory

function dateRange(){
  const from = fromDate.value ? Math.floor(new Date(fromDate.value + 'T00:00:00').getTime() / 1000) : null
  const to = toDate.value ? Math.floor(new Date(toDate.value + 'T23:59:59').getTime() / 1000) : null
  return { from, to }
}
function mockFiltered(){
  const { from, to } = dateRange()
  return mockRows.filter(r =>
    (!search.value.trim() || r.sql.toLowerCase().includes(search.value.trim().toLowerCase())) &&
    (!assetFilter.value || String(r.asset_id) === assetFilter.value) &&
    (!onlyFavorite.value || r.favorite) &&
    (!from || r.created_at >= from) && (!to || r.created_at <= to))
}
async function loadPage(offset){
  if (real) {
    const { from, to } = dateRange()
    const res = await invoke('history_page', {
      search: search.value.trim() || null, assetId: assetFilter.value || null,
      onlyFavorite: onlyFavorite.value, fromTs: from, toTs: to, offset, limit: PAGE })
    return { rows: res?.rows || [], total: res?.total ?? (res?.rows?.length || 0) }
  }
  const all = mockFiltered()
  return { rows: all.slice(offset, offset + PAGE), total: all.length }
}
async function load() {
  loading.value = true; err.value = ''; selected.value = new Set()
  try {
    const page = await loadPage(0)
    rows.value = page.rows; total.value = page.total
  } catch (e) { err.value = $t('加载查询历史失败：') + errText(e); rows.value = []; total.value = 0 }
  finally { loading.value = false }
}
async function loadMore(){
  if (loadingMore.value || loading.value || rows.value.length >= total.value) return
  loadingMore.value = true
  try {
    const page = await loadPage(rows.value.length)
    rows.value = [...rows.value, ...page.rows]; total.value = page.total
  } catch (e) { err.value = $t('加载更多失败：') + errText(e) }
  finally { loadingMore.value = false }
}
function onListScroll(e){
  const el = e.target
  if (el.scrollTop + el.clientHeight >= el.scrollHeight - 120) loadMore()
}
function toggleSelect(r){
  const next = new Set(selected.value)
  if (next.has(r.id)) next.delete(r.id); else next.add(r.id)
  selected.value = next
}
async function deleteSelected(){
  const ids = [...selected.value]
  if (!ids.length || !confirm($t('删除所选 {0} 条查询历史？', [ids.length]))) return
  try {
    if (real) await invoke('history_delete_many', { ids })
    else mockRows = mockRows.filter(x => !selected.value.has(x.id))
    msg.value = $t('已删除 {0} 条', [ids.length])
    await load()
  } catch (e) { err.value = $t('批量删除失败：') + errText(e) }
}
async function exportHistory(){
  try {
    if (real) {
      const { save } = await import('@tauri-apps/plugin-dialog')
      const dest = await save({ defaultPath: 'lmdesk-query-history.sql',
        filters: [{ name: 'SQL', extensions: ['sql', 'txt'] }] })
      if (!dest) return
      const { from, to } = dateRange()
      await invoke('history_export', {
        search: search.value.trim() || null, assetId: assetFilter.value || null,
        onlyFavorite: onlyFavorite.value, fromTs: from, toTs: to, dest })
      msg.value = $t('已导出 {0} 条到 {1}', [total.value, dest])
    } else {
      const text = mockFiltered().map(r => `-- ${r.asset_name}\n${r.sql};`).join('\n\n')
      const url = URL.createObjectURL(new Blob([text], { type: 'text/plain' }))
      const a = document.createElement('a'); a.href = url; a.download = 'lmdesk-query-history.sql'; a.click()
      URL.revokeObjectURL(url)
      msg.value = $t('已导出（浏览器模拟下载）')
    }
  } catch (e) { err.value = $t('导出失败：') + errText(e) }
}
let searchTimer = null
function debouncedLoad() { clearTimeout(searchTimer); searchTimer = setTimeout(load, 300) }
onMounted(async () => {
  try { assets.value = (await loadAssets()).filter(a => DB_KINDS.includes(a.kind)) } catch {}
  // 预设连接在模拟列表中按名称对齐 id
  if (props.asset && assetFilter.value && !assets.value.some(a => String(a.id) === assetFilter.value)) {
    const m = assets.value.find(a => a.name === props.asset.name)
    assetFilter.value = m ? String(m.id) : ''
  }
  load()
  try {
    const v = await getSetting('query_history_retention_days')
    retention.value = v == null ? '' : String(v)
    if (retention.value && ![7, 30, 90, 180, 365].includes(Number(retention.value))) customDays.value = retention.value
  } catch {}
})
async function toggleExpand(r) {
  if (expandedId.value === r.id) { expandedId.value = ''; return }
  expandedId.value = r.id
  // P04：列表只回摘要，展开时按 ID 懒加载完整结果（模拟数据自带 result_json）
  if (real && !detailCache[r.id] && r.has_result !== false) {
    detailLoading[r.id] = true
    try { detailCache[r.id] = await historyGet(r.id) } catch { detailCache[r.id] = null }
    finally { detailLoading[r.id] = false }
  }
}
function replay(r) {
  const src = detailCache[r.id] || r
  if (!src.result_json) return null
  let raw = typeof src.result_json === 'string' ? src.result_json : JSON.stringify(src.result_json)
  // C07: 去掉截断标记后再解析；仍失败则返回空并可由 UI 提示
  const marker = '\n...[已截断：结果超过 256KB]'
  const truncatedFlag = raw.includes(marker)
  if (truncatedFlag) raw = raw.slice(0, raw.indexOf(marker)).trimEnd()
  let data
  try { data = JSON.parse(raw) } catch {
    try {
      // 再尝试：标记前可能缺闭合括号，补常见闭合
      data = JSON.parse(raw.replace(/,\s*$/, '') + (raw.trimStart().startsWith('[') ? ']' : '}'))
    } catch { return truncatedFlag ? { columns: [$t('说明')], rows: [[$t('结果过大已截断，无法完整回放')]], truncated: true } : null }
  }
  const set = Array.isArray(data) ? (data.find(s => s?.columns?.length) || data[0]) : data
  if (!set || typeof set !== 'object') return null
  if (Array.isArray(set.columns)) {
    const rowsArr = (set.rows || []).map(row => Array.isArray(row) ? row : set.columns.map(c => row?.[c]))
    return { columns: set.columns, rows: rowsArr, affected: set.affected, truncated: rowsArr.length > 100 }
  }
  if (Array.isArray(data) && data.length && typeof data[0] === 'object') {
    const columns = [...new Set(data.flatMap(o => Object.keys(o || {})))]
    return { columns, rows: data.map(o => columns.map(c => o?.[c])), truncated: data.length > 100 }
  }
  return null
}
/* ---- 结果回放网格（CanvasGrid）：列随结果集生成，排序受控，右键复制整行 ---- */
const replaySort = reactive({})
function replayCols(r) {
  return replay(r).columns.map((c, ci) => ({ key: ci, title: c, mono: true, minWidth: 90,
    format: row => { const v = row[ci]; return v == null ? { text: 'NULL', null: true } : { text: fmtCell(v) } } }))
}
function sortedReplayRows(r) {
  const rowsArr = replay(r).rows.slice(0, 100)
  const st = replaySort[r.id]
  if (!st || st.key === undefined) return rowsArr
  return [...rowsArr].sort((a, b) => {
    const x = a[st.key], y = b[st.key]
    if (x == null && y == null) return 0
    if (x == null) return -st.dir
    if (y == null) return st.dir
    return (typeof x === 'number' && typeof y === 'number' ? x - y
      : String(x).localeCompare(String(y), 'zh', { numeric: true })) * st.dir
  })
}
async function copyCell(row) {
  if (!row) return
  try { await copyMasked(row.map(fmtCell).join('\t')); msg.value = $t('已复制该行') } catch {}
}
async function toggleFavorite(r) {
  const next = !r.favorite
  try {
    if (real) await historySetFavorite(r.id, next)
    r.favorite = next
    if (onlyFavorite.value && !next) rows.value = rows.value.filter(x => x.id !== r.id)
  } catch (e) { err.value = $t('收藏切换失败：') + errText(e) }
}
async function remove(r) {
  try {
    if (real) await historyDelete(r.id)
    else mockRows = mockRows.filter(x => x.id !== r.id)
    rows.value = rows.value.filter(x => x.id !== r.id)
  } catch (e) { err.value = $t('删除失败：') + errText(e) }
}
async function clearAll() {
  clearOpen.value = false
  try {
    if (real) await historyClear(keepFavorites.value)
    else mockRows = keepFavorites.value ? mockRows.filter(r => r.favorite) : []
    msg.value = keepFavorites.value ? $t('已清空（保留收藏）') : $t('已清空全部查询历史')
    await load()
  } catch (e) { err.value = $t('清空失败：') + errText(e) }
}
async function copySql(r) {
  try { await copyMasked(r.sql); msg.value = $t('SQL 已复制') }
  catch { msg.value = $t('复制失败，请手动选择 SQL 复制') }
}
async function rerun(r) {
  if (props.rerunMode === 'fill') { emit('fill-sql', r.sql, true, r); return }
  const asset = assets.value.find(a => String(a.id) === String(r.asset_id) || a.name === r.asset_name)
  if (!real) { runResult[r.id] = { ok: true, text: $t('已重新执行（浏览器模拟，未真正执行）') }; return }
  if (!asset) { runResult[r.id] = { ok: false, text: $t('原连接已不存在，无法直接执行；可复制 SQL 后手动执行') }; return }
  runningId.value = r.id
  const t0 = performance.now()
  try {
    const res = await dbExecute(asset.raw, r.sql)
    const sets = Array.isArray(res) ? res : [res]
    const n = sets.reduce((a, s) => a + (s?.rows?.length || 0), 0)
    const aff = sets.reduce((a, s) => a + (s?.affected || 0), 0)
    runResult[r.id] = { ok: true, text: $t('重新执行成功 · 返回 {0} 行{1} · {2} ms', [n, aff ? $t(' · 影响 {0} 行', [aff]) : '', Math.round(performance.now() - t0)]) }
    load()
  } catch (e) { runResult[r.id] = { ok: false, text: $t('重新执行失败：') + errText(e) } }
  finally { runningId.value = '' }
}
async function saveRetention() {
  retentionSaving.value = true; err.value = ''
  try {
    await setSetting('query_history_retention_days', retention.value || '')
    msg.value = retention.value && retention.value !== '0'
      ? $t('已设置保留 {0} 天，过期且未收藏的历史将被清理', [retention.value]) : $t('已设置永久保留查询历史')
  } catch (e) { err.value = $t('保存保留设置失败：') + errText(e) }
  finally { retentionSaving.value = false }
}
async function cleanupNow() {
  retentionSaving.value = true; err.value = ''
  try {
    if (real) { const n = await historyCleanup(); msg.value = $t('清理完成{0}', [typeof n === 'number' ? $t('，删除 {0} 条过期历史', [n]) : '']) }
    else msg.value = $t('清理完成（浏览器模拟，未真正清理）')
    await load()
  } catch (e) { err.value = $t('清理失败：') + errText(e) }
  finally { retentionSaving.value = false }
}
</script>
<style scoped>
.qh-root{height:100%;min-height:0;display:flex;flex-direction:column}
/* 工具栏控件多会换行，全局 .lm-toolbar 固定 35px 高会让第二行溢出被列表压住 */
.qh-toolbar{height:auto;min-height:35px;flex:none;padding-top:6px;padding-bottom:6px;row-gap:6px}
.qh-search{position:relative;width:210px}.qh-search input{height:28px;padding-left:26px}
.qh-search .v-icon{position:absolute;left:6px;top:6px;color:var(--muted)}
.qh-check{display:inline-flex;align-items:center;gap:6px;cursor:pointer}
.qh-retention{display:flex;align-items:center;gap:12px;flex-wrap:wrap;padding:10px 12px;margin-bottom:4px;
  background:var(--surface-2);border:1px solid var(--border-soft);border-radius:8px}
.qh-list{flex:1;min-height:0;overflow:auto}
.qh-state{text-align:center;color:var(--muted);padding:40px 0}
.qh-item{border-bottom:1px solid var(--border-soft)}
.qh-row{display:flex;align-items:center;gap:9px;padding:7px 6px;cursor:pointer}
.qh-row:hover{background:var(--hover)}
.qh-item.open .qh-row{background:var(--primary-soft)}
.qh-asset{flex:none;font-weight:550}
.qh-sql{flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;color:var(--muted)}
.qh-meta{flex:none;font-size:11.5px}
.qh-detail{padding:4px 10px 14px 44px}
.qh-sec{font-weight:600;margin:12px 0 7px}
.qh-grid{overflow:hidden}
.qh-actions{display:flex;gap:8px;align-items:center;margin-top:12px;flex-wrap:wrap}
</style>
