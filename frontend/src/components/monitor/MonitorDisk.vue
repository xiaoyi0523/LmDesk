<template>
  <div class="dk">
    <div class="mon-card dk-tools">
      <span class="dk-title"><v-icon size="15">mdi-harddisk</v-icon>{{ $t('磁盘分析') }}
        <span class="mon-chip">{{ source.kind === 'ssh' ? $t('SSH 服务器') : $t('本机') }}</span>
        <span v-if="scan" class="mon-chip ok">{{ scan.engine }}</span>
        <span v-if="mock" class="mon-chip warn">{{ $t('浏览器模拟') }}</span>
        <span v-if="scan && scannedAt" class="mon-chip" :class="{ warn: stale }">
          {{ $t('扫描于 {0}', [fmtClock(scannedAt)]) }}{{ stale ? ' · ' + $t('数据可能已过期') : '' }}</span></span>
      <input v-model="path" class="lm-input dk-path" :placeholder="source.kind === 'ssh' ? '/' : $t('目录路径，如 /home 或 C:\\')"
             @keydown.enter="startScan()">
      <button v-if="!scanning" class="lm-btn primary" @click="startScan()">
        <v-icon size="14">mdi-magnify</v-icon>{{ scan ? $t('重新扫描') : $t('开始扫描') }}</button>
      <button v-else class="lm-btn" :disabled="st.cancelling" @click="cancelScan">
        <v-icon size="14">mdi-stop-circle-outline</v-icon>{{ st.cancelling ? $t('取消中…') : $t('取消') }}</button>
      <span style="flex:1"></span>
      <button class="lm-btn" :disabled="!collector.length" @click="confirmOpen = true">
        <v-icon size="14">mdi-delete-outline</v-icon>
        {{ $t('收集器') }} {{ collector.length }} · {{ fmtBytes(collectorBytes) }}</button>
    </div>

    <div v-if="scanning" class="mon-card dk-progress">
      <span class="dk-spinner"></span>
      <span>{{ $t('扫描中…已扫 {0} 个文件 · {1}', [progress.scanned.toLocaleString(), fmtBytes(progress.bytes)]) }}</span>
      <div class="mon-bar dk-bar"><i :style="{ width: '70%' }"></i></div>
    </div>
    <div v-if="error" class="mon-note dk-err"><v-icon size="14">mdi-alert-circle-outline</v-icon><span>{{ error }}</span></div>

    <template v-if="scan">
      <div class="dk-stats">
        <div class="mon-card dk-stat"><div class="mon-sub">{{ $t('实际占用') }}</div>
          <div class="mon-big">{{ fmtBytes(viewData.totalAllocated) }}</div>
          <div class="mon-sub">{{ $t('逻辑大小') }} {{ fmtBytes(viewData.totalApparent) }}</div></div>
        <div class="mon-card dk-stat"><div class="mon-sub">{{ $t('已扫文件') }}</div>
          <div class="mon-big">{{ viewData.fileCount.toLocaleString() }}</div>
          <div class="mon-sub">{{ atRoot ? scan.elapsedMs + ' ms' : $t('索引下钻，未重新扫描') }}</div></div>
        <div class="mon-card dk-stat"><div class="mon-sub">{{ $t('未读目录') }}</div>
          <div class="mon-big" :class="{ 'mon-heat1': scan.unreadCount }">{{ scan.unreadCount }}</div>
          <div class="mon-sub">{{ scan.unreadCount ? $t('无权限，未计入合计') : $t('全部可读') }}</div></div>
        <div v-if="scan.reconcile" class="mon-card dk-stat"><div class="mon-sub">df {{ $t('已用') }}</div>
          <div class="mon-big">{{ fmtBytes(scan.reconcile.dfUsed) }}</div>
          <div class="mon-sub">{{ $t('差额') }} {{ fmtBytes(Math.max(0, scan.reconcile.dfUsed - scan.totalAllocated)) }}
            · inode {{ inodePct }}%</div></div>
        <div v-if="scan.reconcile?.deletedOpenBytes" class="mon-card dk-stat">
          <div class="mon-sub">{{ $t('已删未释放') }}</div>
          <div class="mon-big mon-heat2">{{ fmtBytes(scan.reconcile.deletedOpenBytes) }}</div>
          <div class="mon-sub">{{ scan.reconcile.deletedOpen[0] || '' }}</div></div>
      </div>

      <div class="dk-crumbs">
        <button class="lm-btn dk-up" :disabled="atRoot || scanning" @click="goParent">
          <v-icon size="14">mdi-arrow-up</v-icon>{{ $t('返回上一级') }}</button>
        <button v-for="(c, i) in crumbs" :key="c.path" class="dk-crumb" @click="goto(c.path)">
          {{ c.name }}<v-icon v-if="i < crumbs.length - 1" size="12">mdi-chevron-right</v-icon></button>
        <span v-if="viewData.hasMore" class="mon-chip warn">{{ $t('仅显示最大 {0} 项（共 {1} 项）', [viewData.children.length, viewData.totalChildren]) }}</span>
        <span style="flex:1"></span>
        <span v-for="[cat, bytes] in viewData.categories.slice(0, 5)" :key="cat" class="mon-chip">
          <i class="dk-dot" :style="{ background: catColor(cat) }"></i>{{ cat }} {{ fmtBytes(bytes) }}</span>
      </div>

      <div class="dk-main">
        <div class="mon-card dk-list">
          <CanvasGrid :columns="cols" :rows="rows" selectable :row-height="32"
            :selected-indexes="selectedIndexes" :active-index="activeIndex"
            :empty-text="$t('暂无数据')" @selection="onSelection" @row-click="onRowClick" @row-dblclick="onRowDbl" />
        </div>
        <div class="mon-card dk-tree">
          <div class="mon-card-h"><v-icon size="14">mdi-chart-tree</v-icon>{{ $t('矩形树图') }}
            <span class="sp"></span><span class="mon-sub">{{ $t('单击看详情，双击下钻') }}</span></div>
          <DiskTreemap :items="viewData.children" :total="viewData.totalAllocated"
            :selected-path="detail?.path || ''" :nav-depth="crumbs.length"
            @select="onTreeSelect" @drill="onTreeDrill" />
          <div class="mon-sub dk-hover">{{ $t('悬停查看，面积=实际占用') }}</div>
        </div>
      </div>
      <div v-if="detail" class="mon-card dk-detail" :key="detail.path">
        <div class="dk-detail-h">
          <v-icon size="16">{{ detail.isDir ? 'mdi-folder-outline' : 'mdi-file-outline' }}</v-icon>
          <span class="dk-detail-name">{{ detail.name }}</span>
          <span class="dk-level" :class="detail.level">{{ levelText(detail.level) }}</span>
          <span class="mon-chip">{{ $t(detail.title || '') }}</span>
          <span style="flex:1"></span>
          <b>{{ fmtBytes(detail.allocated) }}</b>
          <button v-if="detail.isDir" class="lm-btn" @click="goto(detail.path)">{{ $t('进入目录') }}</button>
          <button v-if="detail.level !== 'forbidden'" class="lm-btn"
            @click="toggleCollector(detail)">{{ inCollector(detail) ? $t('移出收集器') : $t('加入收集器') }}</button>
          <button class="lm-btn" :title="$t('清理风险')" @click="aiDisk(detail)">
            <v-icon size="14">mdi-creation-outline</v-icon>{{ $t('清理风险') }}</button>
          <button v-for="a in diskActions" :key="a.key" class="lm-btn"
            :disabled="a.disabled" :title="a.disabled ? $t(a.reason || '') : $t(a.label || '')"
            @click="!a.disabled && dispatchSceneIntent(a.intent)">
            <v-icon size="14">{{ a.icon }}</v-icon>{{ $t(a.label || '') }}</button>
        </div>
        <div class="dk-detail-path">{{ detail.path }}</div>
        <div class="dk-detail-grid">
          <div><div class="mon-sub">{{ $t('这是什么') }}</div><div>{{ $t(detail.what || '') }}</div></div>
          <div><div class="mon-sub">{{ $t('谁产生的') }}</div><div>{{ $t(detail.source || '') }}</div></div>
          <div><div class="mon-sub">{{ $t('清了的影响') }}</div><div>{{ $t(detail.impact || '') }}</div></div>
          <div><div class="mon-sub">{{ $t('建议清理方式') }}</div><div>{{ $t(detail.advice || '') }}</div></div>
        </div>
      </div>
      <div class="mon-card dk-compare">
        <div class="mon-card-h"><v-icon size="14">mdi-chart-line</v-icon>{{ $t('与上次扫描对比') }}
          <span class="sp"></span>
          <span v-if="comparison" class="mon-sub">{{ fmtClock(comparison.prevAt) }} → {{ fmtClock(comparison.curAt) }}</span></div>
        <div v-if="!comparison" class="mon-sub">
          {{ history.length
            ? $t('只有一次真实扫描，暂不可比；同目录再扫一次即可看增长（历史按数据源与根目录保存）')
            : $t('暂无历史扫描；真实扫描会按数据源与根目录保留最近两次，同目录再扫一次即可对比增长') }}</div>
        <template v-else>
          <div class="dk-cmp-total">
            <span>{{ $t('总量') }} {{ fmtBytes(comparison.prevTotal) }} → {{ fmtBytes(comparison.curTotal) }}</span>
            <b :class="comparison.totalDelta > 0 ? 'dk-up' : 'dk-down'">
              {{ comparison.totalDelta > 0 ? '+' : '' }}{{ fmtBytes(comparison.totalDelta) }}</b>
          </div>
          <div v-if="comparison.growth.length" class="dk-cmp-list">
            <div v-for="g in comparison.growth.slice(0, 8)" :key="g.path" class="mon-kv">
              <span class="k dk-path-cell">{{ g.path }}
                <span v-if="g.isNew" class="mon-chip warn">{{ $t('新增') }}</span>
                <span class="mon-sub"> · {{ g.title || g.category }}</span></span>
              <span class="v dk-up">+{{ fmtBytes(g.delta) }}</span>
            </div>
          </div>
          <div v-else class="mon-sub">{{ $t('没有子项增长') }}</div>
          <div class="dk-cand-h">{{ $t('清理候选清单（只列候选，不自动删除；加入收集器后仍需人工确认）') }}</div>
          <div v-if="!comparison.candidates.length" class="mon-sub">{{ $t('暂无清理候选（仅安全等级的大项/增长项入选）') }}</div>
          <div v-for="c in comparison.candidates.slice(0, 10)" :key="c.path" class="mon-kv">
            <span class="k dk-path-cell">{{ c.path }}
              <span class="dk-level" :class="c.level">{{ levelText(c.level) }}</span>
              <span class="mon-sub"> · {{ c.title || c.category }} · {{ c.reason === 'growth' ? $t('增长明显') : $t('体积较大') }}</span></span>
            <span class="v">{{ fmtBytes(c.allocated) }}
              <span v-if="c.delta" class="dk-up">+{{ fmtBytes(c.delta) }}</span>
              <button class="lm-btn" @click="addCandidate(c)">
                {{ inCollector(c) ? $t('已在收集器') : $t('加入收集器') }}</button></span>
          </div>
        </template>
      </div>
      <div v-for="n in scan.notes" :key="n" class="mon-note"><v-icon size="14">mdi-information-outline</v-icon><span>{{ n }}</span></div>
      <div v-if="resultMsg" class="mon-note"><v-icon size="14">mdi-check-circle-outline</v-icon><span>{{ resultMsg }}</span></div>
    </template>
    <div v-else-if="!scanning" class="mon-empty dk-empty">
      <v-icon size="34">mdi-harddisk</v-icon>
      <div>{{ $t('选目录扫描，看空间被什么占了、哪些能清') }}</div>
      <div class="mon-sub">{{ source.kind === 'ssh'
        ? $t('服务器只读采集，不跨文件系统，删除需确认')
        : $t('Windows 整卷走 MFT 直读，Mac/Linux 并行遍历') }}</div>
    </div>

    <div v-if="confirmOpen" class="dk-mask" @click.self="confirmOpen = false">
      <div class="dk-dialog">
        <div class="dk-dialog-t">{{ source.kind === 'ssh' ? $t('确认永久删除（服务器无回收站）') : $t('确认移到回收站') }}</div>
        <div class="dk-dialog-list">
          <template v-for="g in collectorGroups" :key="g.level">
            <div class="dk-group-h"><span class="dk-level" :class="g.level">{{ levelText(g.level) }}</span>
              <span class="mon-sub">{{ g.items.length }} · {{ fmtBytes(g.bytes) }}</span></div>
            <div v-for="c in g.items" :key="c.path" class="mon-kv">
              <span class="k dk-path-cell">{{ c.path }}<span class="mon-sub"> · {{ $t(c.title || '') }}</span></span>
              <span class="v">{{ fmtBytes(c.allocated) }}</span></div>
          </template>
        </div>
        <div class="mon-sub">{{ $t('共 {0} 项，预计释放 {1}；禁删清单内会被后端拒绝', [collector.length, fmtBytes(collectorBytes)]) }}</div>
        <div class="dk-dialog-btns">
          <button class="lm-btn" @click="confirmOpen = false">{{ $t('取消') }}</button>
          <button class="lm-btn primary" :disabled="deleting" @click="doDelete">
            {{ deleting ? $t('删除中…') : $t('确认删除') }}</button>
        </div>
      </div>
    </div>
  </div>
</template>
<script setup>
// 磁盘分析子页：本机/SSH 同页，左 CanvasGrid 列表 + 右 Canvas 矩形树图联动，
// 分类着色、收集器攒清单统一确认删除（本地回收站/SSH 永久删）。
import { ref, computed, onMounted, onUnmounted, onActivated, onDeactivated } from 'vue'
import CanvasGrid from '../shared/CanvasGrid.vue'
import DiskTreemap from './DiskTreemap.vue'
import { invoke, inTauriEnv } from '../../api/invoke.js'
import { fmtBytes, fmtClock } from '../../api/monitor.js'
import { diskScanState, runDiskScan, bindDiskScanProgress, isScanStale, beginCancelDiskScan,
  scanComparison, isPathWithin, parentWithinRoot, crumbsFor,
  applyDiskView, currentDiskView } from '../../api/disk-scan-store.js'
import { t as $t } from '../../locales/index.js'
import { diskDirActions } from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { openInspector } from '../ai-inline/ai-inline.js'
import { diskRisk } from '../ai-inline/ai-rules.js'

const props = defineProps({ source: { type: Object, required: true } })
// 状态活在 disk-scan-store（按源缓存）：切子页签/外层标签页回来，
// 扫描结果、进行中进度、收集器、选中详情都保留，不重新分析。
const st = computed(() => diskScanState(props.source))
const field = (key) => computed({
  get: () => st.value[key],
  set: (v) => { st.value[key] = v },
})
const path = field('path')
const scan = field('scan')
const scanning = field('scanning')
const progress = field('progress')
const error = field('error')
const mock = field('mock')
const collector = field('collector')
const resultMsg = field('resultMsg')
const activeIndex = field('activeIndex')
const detail = field('detail')
// 阶段 2 磁盘三角：文件浏览器打开/建清理任务草稿/终端排查 prefill
const diskActions = computed(() => detail.value
  ? diskDirActions({ source: props.source, path: detail.value.path,
      level: detail.value.level, asset: props.source.asset }) : [])
const scannedAt = computed(() => st.value.scannedAt)
const history = computed(() => st.value.history || [])
const comparison = computed(() => scanComparison(st.value))
// 清理候选只进收集器清单，删除仍走收集器人工确认，绝不自动删
// 选中目录：风险分级（后端 level 为准）+ 历史增长（无历史如实标注）
// + 清理草稿清单；应用只加入收集器，删除走收集器确认（审批）
function aiDisk(d) {
  const risk = diskRisk(d.path, fmtBytes(d.allocated))
  const findings = [{ level: d.level === 'safe' ? 'ok'
      : d.level === 'forbidden' ? 'bad' : 'warn',
    text: $t('安全等级：{0}', [levelText(d.level)]) }, ...risk.findings]
  if (d.impact) findings.push({ level: 'info', text: $t(d.impact) })
  const g = comparison.value?.growth.find(x => x.path === d.path)
  if (g) findings.push({ level: 'warn',
    text: $t('与上次扫描比增长 {0}', [fmtBytes(g.delta)]) })
  else findings.push({ level: 'info', text: comparison.value
    ? $t('与上次扫描比未见该目录增长') : $t('暂无历史扫描，增长原因未知') })
  const cands = (comparison.value?.candidates || [])
    .filter(c => c.level === 'safe')
  const draftItems = [...(d.level !== 'forbidden' ? [d] : []),
    ...cands.filter(c => c.path !== d.path)]
  openInspector({ title: '清理风险', objectName: d.path,
    asset: props.source.asset || null, selection: d.path,
    evidence: [{ label: $t('实际占用'), value: fmtBytes(d.allocated) },
      { label: $t('这是什么'), value: $t(d.title || '') }],
    result: { findings, draft: draftItems.length ? {
      before: $t('收集器现有 {0} 项', [collector.value.length]),
      after: draftItems.map(c => c.path + ' · ' + fmtBytes(c.allocated)).join('\n'),
      label: $t('清理草稿清单') } : null },
    applyLabel: $t('加入收集器'),
    onApply: draftItems.length ? () => {
      for (const c of draftItems) addCandidate(c)
    } : null })
}
function addCandidate(c) {
  if (inCollector(c)) return
  const full = (viewData.value?.children || []).find(x => x.path === c.path)
    || (scan.value?.children || []).find(x => x.path === c.path)
  collector.value = [...collector.value, full || c]
}
const confirmOpen = ref(false)
const deleting = ref(false)
// 过期提示随时间走：挂载/激活时每 30 秒刷新一次「现在」
const now = ref(Date.now())
let nowTimer = null
const stale = computed(() => isScanStale(st.value, now.value))
function startNowTimer() {
  now.value = Date.now()
  if (!nowTimer) nowTimer = setInterval(() => { now.value = Date.now() }, 30000)
}
function stopNowTimer() { clearInterval(nowTimer); nowTimer = null }

const CAT_COLORS = {
  '构建产物': '#7C5CD6', '日志': '#D9534F', '缓存': '#D98A1F', '临时/转储': '#E0B341',
  '回收站': '#999999', 'Docker': '#2496ED', '大文件/媒体': '#2EA36B', '备份': '#3671E8',
  '系统/数据库（禁删）': '#B03A3A', '其他': '#8A94A6',
}
const catColor = (c) => CAT_COLORS[c] || '#8A94A6'
const LEVEL_TEXT = { safe: '可放心清', caution: '谨慎', forbidden: '禁删', unknown: '未识别' }
const levelText = (l) => $t(LEVEL_TEXT[l] || '未识别')
const LEVEL_COLOR = { safe: '#2EA36B', caution: '#D98A1F', forbidden: '#D9534F', unknown: '#8A94A6' }
const inCollector = (d) => collector.value.some(c => c.path === d.path)
function toggleCollector(d) {
  collector.value = inCollector(d) ? collector.value.filter(c => c.path !== d.path) : [...collector.value, d]
}
const collectorGroups = computed(() => ['safe', 'caution', 'unknown', 'forbidden']
  .map(level => {
    const items = collector.value.filter(c => (c.level || 'unknown') === level)
    return { level, items, bytes: items.reduce((s, c) => s + c.allocated, 0) }
  }).filter(g => g.items.length))
const collectorBytes = computed(() => collector.value.reduce((s, c) => s + c.allocated, 0))
const inodePct = computed(() => {
  const r = scan.value?.reconcile
  return r?.inodeTotal ? Math.round(r.inodeUsed / r.inodeTotal * 100) : 0
})
const scanRoot = computed(() => st.value.scanRoot || scan.value?.root || '')
const currentPath = computed(() => st.value.currentPath || scanRoot.value)
const atRoot = computed(() => !currentPath.value || currentPath.value === scanRoot.value)
const viewData = computed(() => currentDiskView(st.value)
  || { totalAllocated: 0, totalApparent: 0, fileCount: 0, children: [], categories: [] })
const crumbs = computed(() => crumbsFor(scanRoot.value, currentPath.value))
const rows = computed(() => (viewData.value.children || []).map(c => ({
  ...c,
  nameCell: (c.isDir ? '📁 ' : '') + c.name,
  allocText: fmtBytes(c.allocated),
  pct: viewData.value.totalAllocated ? (c.allocated / viewData.value.totalAllocated * 100).toFixed(1) + '%' : '—',
  mtimeText: c.mtime ? new Date(c.mtime * 1000).toLocaleDateString() : '—',
  levelText: levelText(c.level),
})))
const cols = computed(() => [
  { key: 'nameCell', label: $t('名称'), width: 185 },
  { key: 'allocText', label: $t('实际占用'), width: 92, align: 'right' },
  { key: 'pct', label: $t('占比'), width: 64, align: 'right' },
  { key: 'title', label: $t('这是什么'), width: 132 },
  { key: 'levelText', label: $t('安全等级'), width: 92,
    format: r => ({ text: r.levelText, chip: { bg: 'var(--surface-2)', fg: LEVEL_COLOR[r.level] || LEVEL_COLOR.unknown, mono: false } }) },
  { key: 'mtimeText', label: $t('修改时间'), width: 92 },
])
const selectedIndexes = computed(() => {
  const set = new Set(collector.value.map(c => c.path))
  return rows.value.map((r, i) => set.has(r.path) ? i : -1).filter(i => i >= 0)
})

function onSelection(indexes) {
  const picked = indexes.map(i => rows.value[i]).filter(r => r && r.level !== 'forbidden')
  const others = collector.value.filter(c => !rows.value.some(r => r.path === c.path))
  collector.value = [...others, ...picked]
}
function onRowClick(row, index) { activeIndex.value = index; detail.value = row }
function onRowDbl(row) { if (row?.isDir) goto(row.path) }
// 下钻/面包屑/返回上级：目标在扫描根目录内只查目录索引一级子项，
// 不重扫磁盘、不动历史对比；根目录外才作为新根目录真扫描。
async function goto(p) {
  if (scan.value && isPathWithin(scanRoot.value, p)) return navigate(p)
  path.value = p
  return startScan(p)
}
function goParent() {
  const parent = parentWithinRoot(scanRoot.value, currentPath.value)
  if (parent) return navigate(parent)
}
async function navigate(p, retried = false) {
  if (p === currentPath.value) return
  const cached = st.value.viewCache?.[p]
  if (cached) { applyDiskView(st.value, cached); return }
  if (!inTauriEnv() || mock.value) { applyDiskView(st.value, mockView(p)); return }
  try {
    const view = await invoke('disk_index_children', {
      sourceId: props.source.id || 'local',
      indexId: st.value.indexId, path: p,
    })
    applyDiskView(st.value, view)
  } catch (e) {
    const msg = String(e?.message || e)
    // 索引失效（被新扫描替换/后端重启）：重扫根目录后重试一次下钻
    if (!retried && msg.includes('失效') && scanRoot.value) {
      await startScan(scanRoot.value, p)
      return
    }
    error.value = msg
  }
}

async function startScan(targetRoot, stayPath) {
  // 手动刷新：输入框没改就重扫原根目录并停留在当前目录；
  // 输入了新路径则以新路径为根目录扫描。已在跑时复用在途扫描。
  const rootToScan = targetRoot
    || (scan.value && path.value === currentPath.value ? scanRoot.value : path.value)
  const stay = stayPath || (rootToScan === scanRoot.value ? currentPath.value : '')
  const result = await runDiskScan(props.source, async (_onProgress, scanId) => {
    if (!inTauriEnv()) {
      mock.value = true
      await new Promise(r => setTimeout(r, 500))
      return mockScan(rootToScan || '/home/user')
    }
    mock.value = false
    return props.source.kind === 'ssh'
      ? await invoke('disk_scan_ssh', { asset: props.source.asset,
          path: rootToScan || '/', sourceId: props.source.id || 'ssh', scanId })
      : await invoke('disk_scan_local', { path: rootToScan || defaultPath(),
          sourceId: props.source.id || 'local', scanId })
  }, { persist: inTauriEnv() })
  if (result && stay && stay !== result.root && isPathWithin(result.root, stay))
    await navigate(stay, true)
  return result
}
function defaultPath() {
  return navigator.platform?.startsWith('Win') ? 'C:\\' : '/'
}
async function cancelScan() {
  // M01：按 sourceId+scanId 精确取消本源本次扫描（SSH 远端关流），
  // 不影响其他源在途扫描
  const target = beginCancelDiskScan(props.source)
  if (target && inTauriEnv())
    await invoke('disk_scan_cancel', target).catch(() => {})
}
async function doDelete() {
  deleting.value = true
  try {
    const paths = collector.value.map(c => c.path)
    const results = !inTauriEnv()
      ? paths.map(p => ({ path: p, ok: true, error: '' }))
      : props.source.kind === 'ssh'
        ? await invoke('disk_delete_ssh', { asset: props.source.asset, paths })
        : await invoke('disk_delete_local', { paths })
    const ok = results.filter(r => r.ok).length
    const failed = results.filter(r => !r.ok)
    resultMsg.value = $t('已删除 {0}/{1} 项', [ok, results.length])
      + (failed.length ? ' · ' + failed.map(f => f.path + ': ' + f.error).join('；') : '')
    collector.value = collector.value.filter(c => failed.some(f => f.path === c.path))
    confirmOpen.value = false
    if (ok) startScan(scanRoot.value, currentPath.value) // 文件已变化，重扫根目录刷新索引
  } catch (e) { error.value = String(e?.message || e) }
  deleting.value = false
}

function onTreeSelect(item) {
  detail.value = item
  activeIndex.value = rows.value.findIndex(r => r.path === item.path)
}
function onTreeDrill(item) { goto(item.path) }

function mockScan(root) {
  const KB = {
    '构建产物': ['Node 依赖目录', 'npm/yarn/pnpm 安装的项目依赖', 'safe', '前端/Node 项目的第三方依赖包', '删了下次运行需重新 install', '可放心清，项目不用时删掉最省空间'],
    '缓存': ['应用/系统缓存', '各应用运行时生成', 'safe', '临时缓存数据', '删了应用首次打开稍慢', '可放心清，运行中的应用先退出'],
    '日志': ['日志文件', '系统/应用运行记录', 'safe', '运行与错误日志', '删了失去排查记录，不影响运行', '可清旧日志'],
    '大文件/媒体': ['下载目录', '浏览器/下载工具保存的文件', 'caution', '下载来的文件集合', '可能混有重要文件', '逐个确认，安装包优先清'],
    '备份': ['备份文件', '数据库导出/备份工具', 'caution', '数据备份副本', '删了出事时没得恢复', '只留最近几份'],
    '其他': ['未识别文件', '未知', 'unknown', '没匹配到已知规则，无法判断用途', '影响未知', '先打开看看，确认后再决定'],
  }
  const mk = (name, gb, cat, isDir = true) => {
    const [title, source, level, what, impact, advice] = KB[cat] || KB['其他']
    return {
      path: root.replace(/\/$/, '') + '/' + name, name, isDir,
      allocated: gb * 1e9, apparent: gb * 1.05e9, mtime: 1766000000,
      category: cat, title, source, level, what, impact, advice,
      cleanable: level === 'safe', forbidden: level === 'forbidden', hardlinks: 1,
      fileCount: isDir ? Math.round(gb * 4200) : 1,
    }
  }
  const children = [mk('node_modules', 18.4, '构建产物'), mk('Library', 15.2, '其他'),
    mk('.cache', 9.6, '缓存'), mk('Downloads', 7.1, '大文件/媒体'), mk('target', 5.3, '构建产物'),
    mk('logs', 2.8, '日志'), mk('Documents', 1.9, '其他'), mk('backup.sql', 1.2, '备份', false)]
  const total = children.reduce((s, c) => s + c.allocated, 0)
  return {
    root, engine: '并行遍历', indexId: 'mock', indexNodes: 128439, indexComplete: true,
    totalAllocated: total, totalApparent: total * 1.04,
    scanned: 128431, elapsedMs: 1830, children, largest: children,
    categories: [['构建产物', 23.7e9], ['其他', 17.1e9], ['缓存', 9.6e9], ['大文件/媒体', 7.1e9], ['日志', 2.8e9]],
    unread: [], unreadCount: 3, notes: ['3 个目录无权限未读，未计入合计（提权/完全磁盘访问后重扫）'],
    reconcile: props.source.kind === 'ssh'
      ? { dfTotal: 100e9, dfUsed: 78e9, dfAvail: 22e9, inodeTotal: 6553600, inodeUsed: 2100000, deletedOpenBytes: 3.2e9, deletedOpen: ['mysqld(1234) /var/log/mysql.log (deleted)'], checkedDeletedOpen: true }
      : null,
    cancelled: false,
  }
}

// 浏览器模拟的索引下钻：按路径生成确定性的子项，不假装真扫描
function mockView(p) {
  const KB = {
    '构建产物': 'safe', '缓存': 'safe', '日志': 'safe',
    '大文件/媒体': 'caution', '其他': 'unknown',
  }
  let seed = 0
  for (const ch of p) seed = (seed * 31 + ch.charCodeAt(0)) >>> 0
  const rand = () => { seed = (seed * 1103515245 + 12345) >>> 0; return seed / 4294967296 }
  const names = [['src', '其他'], ['node_modules', '构建产物'], ['.cache', '缓存'],
    ['logs', '日志'], ['data', '其他'], ['dist', '构建产物']]
  const base = p.replace(/\/$/, '')
  const children = names.map(([name, cat], i) => {
    const gb = (6 - i) * (0.4 + rand())
    return {
      path: base + '/' + name, name, isDir: true,
      allocated: gb * 1e9, apparent: gb * 1.05e9, mtime: 1766000000,
      category: cat, title: name, source: '未知', level: KB[cat],
      what: '未识别文件', impact: '影响未知', advice: '先打开看看，确认后再决定',
      cleanable: KB[cat] === 'safe', forbidden: false, hardlinks: 1,
      fileCount: Math.round(gb * 4200),
    }
  }).sort((a, b) => b.allocated - a.allocated)
  const total = children.reduce((sum, c) => sum + c.allocated, 0)
  const cats = {}
  for (const c of children) cats[c.category] = (cats[c.category] || 0) + c.allocated
  return {
    root: scanRoot.value, path: p,
    parentPath: parentWithinRoot(scanRoot.value, p),
    totalAllocated: total, totalApparent: total * 1.04,
    fileCount: children.reduce((sum, c) => sum + c.fileCount, 0),
    children,
    categories: Object.entries(cats).sort((a, b) => b[1] - a[1]),
  }
}

onMounted(() => {
  bindDiskScanProgress()
  startNowTimer()
  // 只有从没扫过才自动扫；有结果/扫描进行中都直接恢复现场
  if (!scan.value && !scanning.value) startScan()
})
onActivated(startNowTimer)
onDeactivated(stopNowTimer)
onUnmounted(stopNowTimer)
</script>
<style scoped>
.dk{display:flex;flex-direction:column;gap:10px;min-height:0}
.dk-tools{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.dk-title{display:flex;align-items:center;gap:6px;font-size:13px;font-weight:700}
.dk-title .v-icon{color:var(--primary)}
.dk-path{width:300px;height:30px}
.dk-progress{display:flex;align-items:center;gap:10px;font-size:12px}
.dk-bar{flex:1}.dk-bar i{animation:dk-pulse 1.2s var(--ease) infinite alternate}
@keyframes dk-pulse{from{opacity:.45}to{opacity:1}}
.dk-spinner{width:16px;height:16px;border-radius:50%;border:2px solid var(--border-soft);
  border-top-color:var(--primary);animation:dk-spin .8s linear infinite;flex:none}
@keyframes dk-spin{to{transform:rotate(360deg)}}
.dk-err{color:var(--danger)}
.dk-stats{display:grid;grid-template-columns:repeat(auto-fit,minmax(170px,1fr));gap:10px}
.dk-stat{animation:dk-in .3s var(--ease)}
@keyframes dk-in{from{opacity:0;transform:translateY(4px)}to{opacity:1}}
.dk-crumbs{display:flex;align-items:center;gap:4px;flex-wrap:wrap}
.dk-crumb{display:inline-flex;align-items:center;gap:2px;font-size:12px;padding:3px 7px;
  border-radius:6px;color:var(--muted)}
.dk-crumb:hover{background:var(--surface);color:var(--text)}
.dk-up{height:26px;padding:0 10px;font-size:12px}
.dk-up:disabled{opacity:.45;cursor:default}
.dk-dot{width:8px;height:8px;border-radius:2px;display:inline-block}
/* 主区必须有明确高度上限：只有 min-height 时左表虚拟列表的占位高度
   会撑开 Grid，右图 Canvas 跟着变高，虚拟滚动也失效。 */
.dk-main{display:grid;grid-template-columns:minmax(0,1.15fr) minmax(0,1fr);gap:10px;
  height:clamp(420px,52vh,640px);min-height:0}
.dk-list{padding:0;overflow:hidden;display:flex;flex-direction:column;min-height:0;min-width:0}
.dk-list :deep(.cg-wrap){flex:1;height:auto;min-height:0;min-width:0}
.dk-tree{display:flex;flex-direction:column;min-height:0;min-width:0;overflow:hidden}
@media (max-width:900px){
  .dk-main{grid-template-columns:minmax(0,1fr);height:auto}
  .dk-list{height:clamp(320px,45vh,480px)}
  .dk-tree{height:clamp(360px,50vh,520px)}
}
.dk-hover{white-space:nowrap;overflow:hidden;text-overflow:ellipsis;padding-top:6px}
.dk-empty{display:flex;flex-direction:column;align-items:center;gap:8px;padding:60px 20px;text-align:center}
.dk-mask{position:fixed;inset:0;background:rgba(0,0,0,.38);display:flex;align-items:center;
  justify-content:center;z-index:90;animation:dk-fade .15s var(--ease)}
@keyframes dk-fade{from{opacity:0}}
.dk-dialog{background:var(--surface);border-radius:12px;padding:18px;width:min(560px,92vw);
  box-shadow:0 16px 48px rgba(0,0,0,.22);animation:dk-pop .2s var(--ease)}
@keyframes dk-pop{from{opacity:0;transform:scale(.97) translateY(4px)}}
.dk-dialog-t{font-size:14px;font-weight:700;margin-bottom:10px}
.dk-dialog-list{max-height:240px;overflow:auto;margin-bottom:10px}
.dk-path-cell{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:400px}
.dk-dialog-btns{display:flex;justify-content:flex-end;gap:8px;margin-top:14px}
.dk-detail{animation:dk-in .25s var(--ease)}
.dk-detail-h{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.dk-detail-name{font-size:14px;font-weight:700}
.dk-detail-path{font-size:11px;color:var(--muted);margin:6px 0 10px;word-break:break-all}
.dk-detail-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(200px,1fr));gap:12px;font-size:12px;line-height:1.6}
.dk-level{font-size:11px;font-weight:700;padding:2px 9px;border-radius:100px;background:var(--surface-2)}
.dk-level.safe{color:#2EA36B}.dk-level.caution{color:#D98A1F}
.dk-level.forbidden{color:#D9534F}.dk-level.unknown{color:#8A94A6}
.dk-group-h{display:flex;align-items:center;gap:8px;margin:10px 0 4px}
.dk-compare{display:flex;flex-direction:column;gap:6px}
.dk-cmp-total{display:flex;align-items:center;gap:10px;font-size:13px}
.dk-up{color:#D9534F}.dk-down{color:#2EA36B}
.dk-cand-h{font-size:12px;font-weight:700;margin-top:8px}
</style>
