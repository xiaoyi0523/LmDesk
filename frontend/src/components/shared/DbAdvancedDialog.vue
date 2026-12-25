<template>
  <component :is="embedded ? 'div' : LmDialog" v-bind="embedded ? { class: 'adv-embed' } : { title: $t('数据库高级功能'), width: 980 }" @close="$emit('close')">
    <div class="adv">
      <div class="row muted">
        <span class="lm-tag"><v-icon size="12">mdi-database-outline</v-icon>{{ asset?.name || $t('当前连接') }}</span>
        <span v-if="database" class="lm-tag">{{ database }}</span>
        <span v-if="dialect" class="lm-tag">{{ dialect }}</span>
        <span v-if="isMock" class="lm-tag mock">{{ $t('浏览器预览：示例数据，写操作不真正执行') }}</span>
      </div>
      <div v-if="!hideTabs" class="adv-tabs">
        <button v-for="tab in TABS" :key="tab.key" class="adv-tab"
          :class="{ on: activeTab === tab.key }" @click="switchTab(tab.key)">
          <v-icon size="13">{{ tab.icon }}</v-icon>{{ tab.label }}</button>
      </div>
      <div v-if="error" class="lm-msg warn">{{ error }}</div>
      <div v-if="notice" class="lm-msg">{{ notice }}</div>

      <!-- 查找引用与重命名 -->
      <template v-if="activeTab === 'rename'">
        <div class="row">
          <select v-model="targetKind" class="lm-input w110">
            <option value="table">{{ $t('表') }}</option>
            <option value="field">{{ $t('字段') }}</option>
          </select>
          <input v-model="targetTable" class="lm-input w170" list="adv-tables"
            :placeholder="$t('目标表名')">
          <datalist id="adv-tables"><option v-for="t in tables" :key="t.name" :value="t.name" /></datalist>
          <input v-if="targetKind === 'field'" v-model="targetField" class="lm-input w150"
            :placeholder="$t('目标字段名')">
          <v-icon size="14" class="muted">mdi-arrow-right</v-icon>
          <input v-model="newName" class="lm-input w170" :placeholder="$t('新名称（重命名时填）')">
        </div>
        <div class="row">
          <input v-model="renameDir" class="lm-input grow"
            :placeholder="$t('本地 SQL 目录路径（扫描其中的 .sql 文件）')">
          <button class="lm-btn" :disabled="busy" @click="scanFiles">
            <v-icon size="13">mdi-folder-search-outline</v-icon>{{ $t('扫描目录') }}</button>
          <button class="lm-btn" :disabled="busy || !targetName" @click="findRefs(false)">
            <v-icon size="13">mdi-magnify</v-icon>{{ $t('查找引用') }}</button>
          <button class="lm-btn" :disabled="busy || !targetName || !newName.trim()" @click="findRefs(true)">
            <v-icon size="13">mdi-rename-outline</v-icon>{{ $t('预览重命名') }}</button>
        </div>
        <div v-if="sources.length" class="muted hint">
          {{ $t('已扫描 {0} 个 SQL 文件', [sources.length]) }}
          <span v-if="hits.length">{{ $t('，命中 {0} 处引用', [hits.length]) }}</span>
        </div>
        <div v-if="hits.length" class="list-box">
          <div v-for="(h, i) in hits" :key="i" class="hit-row" :class="{ off: !h.checked }">
            <input v-if="renameMode" type="checkbox" v-model="h.checked">
            <span class="mono path" :title="h.path">{{ h.path }}</span>
            <span class="muted">{{ $t('第 {0} 行', [h.line]) }}</span>
            <span class="mono ctx">{{ h.context }}</span>
          </div>
        </div>
        <div v-else-if="searched" class="muted hint">{{ $t('未找到引用') }}</div>
        <div v-if="renameMode && hits.length" class="row foot">
          <span class="muted hint">{{ $t('写回前请确认已勾选项；后端写回时会先备份原文件，取消勾选的命中不改') }}</span>
          <span class="sp"></span>
          <button class="lm-btn primary" :disabled="busy || !checkedHits" @click="applyRename">
            <v-icon size="13">mdi-check</v-icon>{{ $t('确认重命名 {0} 处', [checkedHits]) }}</button>
        </div>
      </template>

      <!-- 依赖分析 -->
      <template v-else-if="activeTab === 'deps'">
        <div v-if="usingSampleObjects" class="lm-msg warn">
          {{ $t('当前连接没有可用的视图/过程源码，使用示例对象演示依赖分析') }}</div>
        <div v-else-if="!objects.some(o => o.ddl)" class="lm-msg warn">
          {{ $t('对象源码（DDL）未加载，依赖关系可能不完整') }}</div>
        <div class="row">
          <span>{{ $t('选择对象') }}</span>
          <select v-model="depName" class="lm-input w220">
            <option v-for="o in effectiveObjects" :key="o.kind + o.name" :value="o.name">
              {{ o.name }}（{{ o.kind }}）</option>
          </select>
          <span class="muted hint">{{ $t('共 {0} 个对象', [effectiveObjects.length]) }}</span>
          <button class="lm-btn ghost sm" :disabled="!depName" @click="aiDeps">
            <v-icon size="13">mdi-creation-outline</v-icon>{{ $t('依赖解读') }}</button>
        </div>
        <div class="deps-grid">
          <div class="deps-col">
            <b><v-icon size="13">mdi-arrow-down</v-icon>{{ $t('它依赖的对象') }}</b>
            <template v-if="depLayers.length">
              <div v-for="layer in depLayers" :key="layer.depth" class="layer">
                <span class="lm-tag">{{ $t('第 {0} 层', [layer.depth]) }}</span>
                <button v-for="n in layer.names" :key="n" class="lm-btn ghost sm"
                  @click="depName = n">{{ n }}</button>
              </div>
            </template>
            <div v-else class="muted hint">{{ $t('无依赖') }}</div>
          </div>
          <div class="deps-col">
            <b><v-icon size="13">mdi-arrow-up</v-icon>{{ $t('受它影响的对象（改它会波及）') }}</b>
            <template v-if="impactLayers.length">
              <div v-for="layer in impactLayers" :key="layer.depth" class="layer">
                <span class="lm-tag">{{ $t('第 {0} 层', [layer.depth]) }}</span>
                <button v-for="n in layer.names" :key="n" class="lm-btn ghost sm"
                  @click="depName = n">{{ n }}</button>
              </div>
            </template>
            <div v-else class="muted hint">{{ $t('没有对象依赖它') }}</div>
          </div>
        </div>
        <b class="sub-head"><v-icon size="13">mdi-link-off</v-icon>{{ $t('失效引用报告') }}</b>
        <div v-if="brokenRefs.length" class="list-box">
          <div v-for="(b, i) in brokenRefs" :key="i" class="hit-row">
            <v-icon size="13" class="warn-icon">mdi-alert-outline</v-icon>
            <span class="mono">{{ b.from }}</span>
            <span class="muted">{{ $t('引用了不存在的') }}</span>
            <span class="mono">{{ b.ref }}</span>
          </div>
        </div>
        <div v-else class="muted hint">{{ $t('未发现失效引用') }}</div>
      </template>

      <!-- 数据库模型 -->
      <template v-else-if="activeTab === 'model'">
        <div class="row">
          <input v-model="modelDir" class="lm-input grow" :placeholder="$t('模型目录路径')">
          <button class="lm-btn" :disabled="busy || !modelDir.trim()" @click="exportModel">
            <v-icon size="13">mdi-database-export-outline</v-icon>{{ $t('导出模型') }}</button>
          <button class="lm-btn" :disabled="busy || !modelDir.trim()" @click="readModel">
            <v-icon size="13">mdi-database-import-outline</v-icon>{{ $t('读取模型') }}</button>
          <button class="lm-btn" :disabled="busy || !modelDir.trim()" @click="diffModel">
            <v-icon size="13">mdi-swap-horizontal</v-icon>{{ $t('与活库对比') }}</button>
        </div>
        <div class="muted hint">{{ $t('导出对象 {0} 个（表/视图/过程，来自当前连接元数据）', [modelObjects.length]) }}</div>
        <div v-if="modelEntries.length" class="list-box">
          <div v-for="(e, i) in modelEntries" :key="i" class="hit-row">
            <span class="lm-tag">{{ e.kind || $t('对象') }}</span>
            <span class="mono grow">{{ e.name }}</span>
            <span v-if="e.detail" class="muted">{{ e.detail }}</span>
          </div>
        </div>
        <pre v-if="modelRaw" class="mono pre-box">{{ modelRaw }}</pre>
        <b class="sub-head"><v-icon size="13">mdi-history</v-icon>{{ $t('模型版本') }}</b>
        <div class="row">
          <input v-model="versionNote" class="lm-input grow" :placeholder="$t('版本说明')">
          <button class="lm-btn" :disabled="busy || !modelDir.trim()" @click="saveVersion">
            <v-icon size="13">mdi-content-save-outline</v-icon>{{ $t('保存版本记录') }}</button>
          <button class="lm-btn ghost" :disabled="busy || !modelDir.trim()" @click="loadVersions">
            <v-icon size="13">mdi-refresh</v-icon>{{ $t('刷新版本列表') }}</button>
        </div>
        <textarea v-model="versionScript" class="mono script-box" spellcheck="false"
          :placeholder="$t('版本脚本（默认拼当前对象 DDL，可改）')"></textarea>
        <div v-if="versions.length" class="list-box">
          <div v-for="(v, i) in versions" :key="i" class="hit-row">
            <span class="lm-tag mono">{{ v.id }}</span>
            <span class="grow">{{ v.note || $t('（无说明）') }}</span>
            <span class="muted">{{ v.at }}</span>
          </div>
        </div>
        <div v-else class="muted hint">{{ $t('暂无版本记录（填目录后刷新）') }}</div>
      </template>

      <!-- Git -->
      <template v-else>
        <div class="row">
          <input v-model="gitDir" class="lm-input grow" :placeholder="$t('Git 仓库目录路径')">
          <button class="lm-btn" :disabled="busy || !gitDir.trim()" @click="refreshGit">
            <v-icon size="13">mdi-refresh</v-icon>{{ $t('刷新状态') }}</button>
          <button class="lm-btn ghost" :disabled="busy || !gitDir.trim()" @click="gitInit">
            <v-icon size="13">mdi-plus</v-icon>{{ $t('初始化仓库') }}</button>
        </div>
        <div class="row">
          <span class="lm-tag"><v-icon size="12">mdi-swap-horizontal</v-icon>{{ currentBranch || $t('未知分支') }}</span>
          <select v-model="selectedBranch" class="lm-input w170">
            <option v-for="b in branches" :key="b" :value="b">{{ b }}</option>
          </select>
          <button class="lm-btn ghost sm" :disabled="busy || !selectedBranch || selectedBranch === currentBranch"
            @click="gitCheckout">{{ $t('切换分支') }}</button>
          <span class="sp"></span>
          <button class="lm-btn ghost sm" :disabled="busy || !gitDir.trim()" @click="gitSync('pull')">
            <v-icon size="12">mdi-download-outline</v-icon>Pull</button>
          <button class="lm-btn ghost sm" :disabled="busy || !gitDir.trim()" @click="gitSync('push')">
            <v-icon size="12">mdi-upload-outline</v-icon>Push</button>
        </div>
        <div v-if="gitFiles.length" class="list-box">
          <div v-for="f in gitFiles" :key="f.path" class="hit-row">
            <input type="checkbox" v-model="f.checked">
            <span class="lm-tag mono">{{ f.status }}</span>
            <button class="link mono grow" :title="$t('查看差异')" @click="showDiff(f)">{{ f.path }}</button>
          </div>
        </div>
        <div v-else class="muted hint">{{ $t('工作区干净或尚未刷新状态') }}</div>
        <pre v-if="diffText" class="mono pre-box">{{ diffText }}</pre>
        <div class="row">
          <input v-model="commitMsg" class="lm-input grow" :placeholder="$t('提交说明')">
          <button class="lm-btn ghost" :disabled="!checkedGitFiles.length" @click="aiGit">
            <v-icon size="13">mdi-creation-outline</v-icon>{{ $t('变更摘要') }}</button>
          <button class="lm-btn primary" :disabled="busy || !commitMsg.trim() || !checkedGitFiles.length"
            @click="gitCommit">
            <v-icon size="13">mdi-check</v-icon>{{ $t('提交 {0} 个文件', [checkedGitFiles.length]) }}</button>
        </div>
        <b class="sub-head"><v-icon size="13">mdi-history</v-icon>{{ $t('提交历史') }}</b>
        <div v-if="gitLog.length" class="list-box">
          <div v-for="(e, i) in gitLog" :key="i" class="hit-row">
            <span class="lm-tag mono">{{ e.hash }}</span>
            <span class="grow">{{ e.message }}</span>
            <span class="muted">{{ e.author }} {{ e.at }}</span>
          </div>
        </div>
        <div v-else class="muted hint">{{ $t('暂无历史（填目录后刷新状态）') }}</div>
      </template>
    </div>
  </component>
</template>
<script setup>
import { ref, computed, watch, onMounted } from 'vue'
import LmDialog from './LmDialog.vue'
import { invoke, inTauriEnv } from '../../api/invoke.js'
import { findUsages, applyRenameToText } from '../../utils/sql-refactor.js'
import { buildDepGraph, impactOf, dependenciesOf, findBrokenRefs } from '../../utils/sql-deps.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

const props = defineProps({
  asset: { type: Object, default: null },
  database: { type: String, default: '' },
  tables: { type: Array, default: () => [] },
  objects: { type: Array, default: () => [] },
  dialect: { type: String, default: '' },
  embedded: { type: Boolean, default: false },
  hideTabs: { type: Boolean, default: false },
  initialTab: { type: String, default: 'rename' },
})
defineEmits(['close'])

const TABS = computed(() => [
  { key: 'rename', label: $t('查找引用与重命名'), icon: 'mdi-rename-outline' },
  { key: 'deps', label: $t('依赖分析'), icon: 'mdi-graph-outline' },
  { key: 'model', label: $t('数据库模型'), icon: 'mdi-database-outline' },
  { key: 'git', label: 'Git', icon: 'mdi-github' },
])
const activeTab = ref(props.initialTab || 'rename')
watch(() => props.initialTab, (v) => { if (v) switchTab(v) })
const isMock = !inTauriEnv()
const busy = ref(false), error = ref(''), notice = ref('')

const SAMPLE_SOURCES = [
  { path: 'queries/orders.sql', text: 'SELECT o.id, o.user_id, u.username\nFROM orders o\nJOIN users u ON u.id = o.user_id\nWHERE o.status = 1;' },
  { path: 'queries/report.sql', text: 'SELECT user_id, COUNT(*) AS n FROM orders GROUP BY user_id;' },
]
const SAMPLE_OBJECTS = [
  { kind: 'table', name: 'users', ddl: 'CREATE TABLE users (id bigint, username varchar(64));' },
  { kind: 'table', name: 'orders', ddl: 'CREATE TABLE orders (id bigint, user_id bigint, amount decimal(12,2));' },
  { kind: 'view', name: 'v_order_users', ddl: 'CREATE VIEW v_order_users AS SELECT o.id, u.username FROM orders o JOIN users u ON u.id = o.user_id;' },
  { kind: 'view', name: 'v_daily', ddl: 'CREATE VIEW v_daily AS SELECT * FROM v_order_users JOIN missing_table m ON m.id = v_order_users.id;' },
]

// 后端返回形状归一化：数组 / {files|entries|items|versions|...:[...]} / 字符串
const asList = (res, keys = []) => {
  if (Array.isArray(res)) return res
  for (const k of [...keys, 'files', 'entries', 'items', 'list', 'results']) {
    if (Array.isArray(res?.[k])) return res[k]
  }
  return res == null ? [] : [res]
}
async function call(cmd, args, mockValue) {
  if (isMock) return typeof mockValue === 'function' ? mockValue() : mockValue
  return invoke(cmd, args)
}
async function run(fn) {
  busy.value = true; error.value = ''; notice.value = ''
  try { await fn() } catch (e) { error.value = errText(e) } finally { busy.value = false }
}
const mockNote = () => { if (isMock) notice.value = (notice.value ? notice.value + ' · ' : '') + $t('浏览器预览示例，未真正执行写操作') }

// ---- 查找引用与重命名 ----
const targetKind = ref('table'), targetTable = ref(''), targetField = ref('')
const newName = ref(''), renameDir = ref('')
const sources = ref([]), hits = ref([]), searched = ref(false), renameMode = ref(false)
const targetName = computed(() => targetKind.value === 'field'
  ? targetField.value.trim() : targetTable.value.trim())
const checkedHits = computed(() => hits.value.filter(h => h.checked).length)

async function scanFiles() {
  await run(async () => {
    const res = await call('sql_files_scan', { dir: renameDir.value.trim() }, SAMPLE_SOURCES)
    sources.value = asList(res).map(f => ({
      path: String(f.path || f.name || ''),
      text: String(f.text ?? f.content ?? ''),
    })).filter(f => f.path)
    notice.value = $t('已扫描 {0} 个 SQL 文件', [sources.value.length])
  })
}
async function findRefs(rename) {
  renameMode.value = rename
  if (!sources.value.length) await scanFiles()
  if (!sources.value.length) return
  await run(async () => {
    const target = { kind: targetKind.value === 'field' ? 'column' : 'table',
      name: targetName.value, qualifier: targetTable.value.trim() || undefined }
    const raw = findUsages(
      sources.value.map(f => ({ id: f.path, label: f.path, text: f.text })), target) || []
    const byPath = new Map(sources.value.map(s => [s.path, s.text]))
    hits.value = asList(raw).map(h => {
      const path = String(h.path || h.file || h.sourceId || h.label || h.source || '')
      const start = Number(h.start ?? h.offset ?? 0)
      const text = byPath.get(path) || ''
      const line = h.line ?? text.slice(0, start).split('\n').length
      const context = h.context || h.snippet
        || (text.split('\n')[line - 1] || '').trim()
      return { ...h, path, start, end: Number(h.end ?? start + targetName.value.length),
        line, context, checked: true }
    })
    searched.value = true
    notice.value = hits.value.length
      ? $t('命中 {0} 处引用', [hits.value.length]) : $t('未找到引用')
  })
}
async function applyRename() {
  if (!confirm($t('确认把 {0} 处引用重命名为「{1}」并写回文件？后端写回前会备份原文件。',
    [checkedHits.value, newName.value.trim()]))) return
  await run(async () => {
    const byPath = new Map()
    for (const h of hits.value.filter(x => x.checked)) {
      if (!byPath.has(h.path)) byPath.set(h.path, [])
      byPath.get(h.path).push(h)
    }
    const edits = []
    for (const [path, fileHits] of byPath) {
      const src = sources.value.find(s => s.path === path)
      if (!src) continue
      const out = applyRenameToText(src.text, fileHits, newName.value.trim())
      edits.push({ path, text: typeof out === 'string' ? out : out?.text ?? src.text })
    }
    if (isMock) {
      for (const e of edits) {
        const src = sources.value.find(s => s.path === e.path)
        if (src) src.text = e.text
      }
      mockNote()
    } else {
      await invoke('sql_files_apply', { edits })
      notice.value = $t('已写回 {0} 个文件（原文件已备份）', [edits.length])
    }
    hits.value = []; searched.value = false; renameMode.value = false
  })
}

// ---- 依赖分析 ----
const usingSampleObjects = computed(() =>
  !props.objects.length || (isMock && !props.objects.some(o => o.ddl)))
const effectiveObjects = computed(() =>
  usingSampleObjects.value ? SAMPLE_OBJECTS : props.objects)
const depName = ref('')
const depGraph = computed(() => {
  try { return buildDepGraph(effectiveObjects.value) } catch { return null }
})
const toLayers = (raw) => {
  const layers = new Map()
  for (const item of asList(raw)) {
    const name = typeof item === 'string' ? item : item?.name || item?.object
    if (!name || name === depName.value) continue
    const depth = Number(item?.depth ?? item?.level ?? 1) || 1
    if (!layers.has(depth)) layers.set(depth, [])
    if (!layers.get(depth).includes(name)) layers.get(depth).push(name)
  }
  return [...layers.entries()].sort((a, b) => a[0] - b[0])
    .map(([depth, names]) => ({ depth, names }))
}
const depLayers = computed(() => {
  if (!depGraph.value || !depName.value) return []
  try { return toLayers(dependenciesOf(depGraph.value, depName.value)) } catch { return [] }
})
const impactLayers = computed(() => {
  if (!depGraph.value || !depName.value) return []
  try { return toLayers(impactOf(depGraph.value, depName.value)) } catch { return [] }
})
const brokenRefs = computed(() => {
  try {
    const known = [...props.tables.map(t => t.name),
      ...effectiveObjects.value.map(o => o.name)]
    return asList(findBrokenRefs(effectiveObjects.value, known)).map(b => ({
      from: String(b.from || b.object || b.source || b.name || ''),
      ref: String(b.ref || b.missing || b.table || b.target || b.reference || ''),
    })).filter(b => b.from || b.ref)
  } catch { return [] }
})

// ---- 数据库模型 ----
const modelDir = ref(''), modelEntries = ref([]), modelRaw = ref('')
const versionNote = ref(''), versionScript = ref(''), versions = ref([])
const modelObjects = computed(() => props.objects.length ? props.objects : SAMPLE_OBJECTS)
const entryOf = (e) => typeof e === 'string'
  ? { kind: '', name: e, detail: '' }
  : { kind: e.kind || e.type || e.change || e.status || '',
      name: e.name || e.path || e.object || JSON.stringify(e),
      detail: e.detail || e.message || '' }
async function exportModel() {
  await run(async () => {
    const res = await call('db_model_export', { dir: modelDir.value.trim(),
      dialect: props.dialect, database: props.database, objects: modelObjects.value },
      { files: modelObjects.value.map(o => ({ kind: o.kind, name: o.name })) })
    modelEntries.value = asList(res).map(entryOf)
    modelRaw.value = ''
    notice.value = $t('模型已导出到 {0}（{1} 个对象）', [modelDir.value.trim(), modelObjects.value.length])
    mockNote()
  })
}
async function readModel() {
  await run(async () => {
    const res = await call('db_model_read', { dir: modelDir.value.trim() },
      { objects: SAMPLE_OBJECTS.map(o => ({ kind: o.kind, name: o.name })) })
    const list = asList(res, ['objects'])
    if (list.length && typeof list[0] === 'object') {
      modelEntries.value = list.map(entryOf); modelRaw.value = ''
    } else {
      modelEntries.value = []
      modelRaw.value = typeof res === 'string' ? res : JSON.stringify(res, null, 2)
    }
    notice.value = $t('已读取模型目录 {0}', [modelDir.value.trim()])
  })
}
async function diffModel() {
  await run(async () => {
    const res = await call('db_model_diff',
      { dir: modelDir.value.trim(), objects: modelObjects.value },
      [{ kind: 'changed', name: 'orders', detail: $t('示例：字段 amount 类型不同') },
       { kind: 'added', name: 'v_order_users', detail: $t('示例：活库新增') }])
    modelEntries.value = asList(res, ['diff', 'changes']).map(entryOf)
    modelRaw.value = ''
    notice.value = modelEntries.value.length
      ? $t('与活库有 {0} 处差异', [modelEntries.value.length])
      : $t('模型与活库一致，无差异')
  })
}
async function saveVersion() {
  await run(async () => {
    await call('db_model_version_save', { dir: modelDir.value.trim(),
      note: versionNote.value.trim(), script: versionScript.value },
      { ok: true })
    await loadVersions()
    notice.value = $t('版本记录已保存')
    mockNote()
  })
}
async function loadVersions() {
  await run(async () => {
    const res = await call('db_model_versions', { dir: modelDir.value.trim() },
      [{ id: 'v2', note: $t('示例：加订单视图'), at: '2026-12-25 10:00' },
       { id: 'v1', note: $t('示例：初始模型'), at: '2026-12-24 10:00' }])
    versions.value = asList(res, ['versions']).map(v => ({
      id: String(v.id || v.version || v.name || ''),
      note: v.note || v.message || '',
      at: v.at || v.time || v.created_at || '',
    }))
  })
}

// ---- Git ----
const gitDir = ref(''), gitFiles = ref([]), diffText = ref('')
const commitMsg = ref(''), gitLog = ref([]), branches = ref([])
const currentBranch = ref(''), selectedBranch = ref('')
const checkedGitFiles = computed(() => gitFiles.value.filter(f => f.checked))
const SAMPLE_GIT_FILES = [
  { path: 'model/orders.sql', status: 'M' },
  { path: 'queries/report.sql', status: '??' },
]
async function refreshGit() {
  await run(async () => {
    const status = await call('git_status', { dir: gitDir.value.trim() },
      { branch: 'main', files: SAMPLE_GIT_FILES })
    gitFiles.value = asList(status).map(f => typeof f === 'string'
      ? { path: f, status: 'M', checked: true }
      : { path: String(f.path || f.name || ''),
          status: String(f.status || f.state || 'M'), checked: true })
      .filter(f => f.path)
    if (status?.branch) currentBranch.value = status.branch
    const br = await call('git_branches', { dir: gitDir.value.trim() },
      { current: 'main', branches: ['main', 'dev'] })
    branches.value = asList(br, ['branches']).map(b =>
      typeof b === 'string' ? b : b.name).filter(Boolean)
    currentBranch.value = br?.current || currentBranch.value || branches.value[0] || ''
    selectedBranch.value = currentBranch.value
    const log = await call('git_log', { dir: gitDir.value.trim() },
      [{ hash: 'a1b2c3d', message: $t('示例：导出订单模型'), author: 'dev', at: '2026-12-25' },
       { hash: 'e4f5g6h', message: $t('示例：初始提交'), author: 'dev', at: '2026-12-24' }])
    gitLog.value = asList(log, ['commits', 'log']).map(e => typeof e === 'string'
      ? { hash: '', message: e, author: '', at: '' }
      : { hash: String(e.hash || e.id || '').slice(0, 8),
          message: e.message || e.subject || '',
          author: e.author || '', at: e.at || e.date || e.time || '' })
    notice.value = $t('Git 状态已刷新：{0} 个变更文件', [gitFiles.value.length])
  })
}
async function showDiff(f) {
  await run(async () => {
    const res = await call('git_diff', { dir: gitDir.value.trim(), path: f.path },
      `--- a/${f.path}\n+++ b/${f.path}\n@@ ${$t('示例差异')} @@\n- amount decimal(10,2)\n+ amount decimal(12,2)`)
    diffText.value = typeof res === 'string' ? res : res?.diff || JSON.stringify(res, null, 2)
  })
}
// 原位 AI：依赖解读只读；变更摘要草稿只填提交说明，提交仍走原按钮
function aiDeps() {
  runAiAction('deps.node', { title: $t('依赖解读'), asset: props.asset,
    objectName: depName.value, name: depName.value, depLayers: depLayers.value,
    impactLayers: impactLayers.value, brokenRefs: brokenRefs.value,
    evidence: [{ label: $t('对象'), value: depName.value }] })
}
function aiGit() {
  runAiAction('git.summary', { title: $t('变更摘要'), asset: props.asset,
    objectName: currentBranch.value, files: checkedGitFiles.value,
    diffText: diffText.value,
    evidence: [{ label: $t('文件'), value: checkedGitFiles.value.length }],
    applyLabel: $t('填入提交说明'), onApply: text => { commitMsg.value = text || '' } })
}
async function gitCommit() {
  await run(async () => {
    await call('git_commit', { dir: gitDir.value.trim(),
      message: commitMsg.value.trim(),
      paths: checkedGitFiles.value.map(f => f.path) }, { ok: true })
    const n = checkedGitFiles.value.length
    commitMsg.value = ''
    if (!isMock) await refreshGit()
    notice.value = $t('已提交 {0} 个文件', [n])
    mockNote()
  })
}
async function gitCheckout() {
  if (!confirm($t('切换到分支「{0}」？未提交改动可能受影响。', [selectedBranch.value]))) return
  await run(async () => {
    await call('git_checkout', { dir: gitDir.value.trim(), branch: selectedBranch.value }, { ok: true })
    currentBranch.value = selectedBranch.value
    notice.value = $t('已切换到分支 {0}', [selectedBranch.value])
    mockNote()
  })
}
async function gitSync(kind) {
  const label = kind === 'push' ? 'Push' : 'Pull'
  if (!confirm($t('确认执行 git {0}（目录 {1}）？', [label, gitDir.value.trim()]))) return
  await run(async () => {
    await call(kind === 'push' ? 'git_push' : 'git_pull', { dir: gitDir.value.trim() }, { ok: true })
    if (!isMock) await refreshGit()
    notice.value = $t('git {0} 完成', [label])
    mockNote()
  })
}
async function gitInit() {
  if (!confirm($t('在 {0} 初始化 Git 仓库？', [gitDir.value.trim()]))) return
  await run(async () => {
    await call('git_init', { dir: gitDir.value.trim() }, { ok: true })
    notice.value = $t('Git 仓库已初始化')
    mockNote()
  })
}

function switchTab(key) {
  activeTab.value = key
  error.value = ''; notice.value = ''
  if (key === 'git' && isMock && !gitFiles.value.length) {
    gitDir.value = gitDir.value || '~/lmdesk-model'
    refreshGit()
  }
  if (key === 'model' && isMock && !versions.value.length) {
    modelDir.value = modelDir.value || '~/lmdesk-model'
    loadVersions()
  }
}
watch(effectiveObjects, (objs) => {
  if (!objs.some(o => o.name === depName.value)) depName.value = objs[0]?.name || ''
}, { immediate: true })
onMounted(() => {
  versionScript.value = modelObjects.value.map(o => o.ddl).filter(Boolean).join('\n\n')
  if (props.tables.length) targetTable.value = props.tables[0].name
})
</script>
<style scoped>
.adv{display:flex;flex-direction:column;gap:9px}
.row{display:flex;align-items:center;gap:7px;flex-wrap:wrap}
.sp{flex:1}.grow{flex:1;min-width:0}
.hint{font-size:11.5px}
.lm-input{height:28px}
.w110{width:110px}.w150{width:150px}.w170{width:170px}.w220{width:220px}
.lm-tag.mock{color:var(--warning)}
.adv-tabs{display:flex;gap:2px;border-bottom:1px solid var(--border-soft, rgba(128,128,128,.25))}
.adv-tab{border:0;background:none;padding:6px 12px;font-size:12.5px;cursor:pointer;
  color:var(--muted);border-bottom:2px solid transparent;display:flex;align-items:center;gap:5px}
.adv-tab.on{color:var(--text);border-bottom-color:var(--primary);font-weight:600}
.list-box{display:flex;flex-direction:column;gap:2px;max-height:240px;overflow:auto;
  border:1px solid var(--border-soft, rgba(128,128,128,.25));border-radius:8px;padding:5px}
.hit-row{display:flex;align-items:center;gap:8px;font-size:12px;padding:3px 5px;border-radius:4px}
.hit-row:hover{background:var(--surface-muted, rgba(128,128,128,.12))}
.hit-row.off{opacity:.45}
.hit-row .path{width:230px;flex:none;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.hit-row .ctx{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.hit-row .link{border:0;background:none;cursor:pointer;color:var(--primary);
  text-align:left;font-size:12px;padding:0}
.warn-icon{color:var(--warning, #e65100)}
.deps-grid{display:grid;grid-template-columns:1fr 1fr;gap:12px}
.deps-col{display:flex;flex-direction:column;gap:6px;font-size:12px}
.layer{display:flex;align-items:center;gap:5px;flex-wrap:wrap}
.sub-head{display:flex;align-items:center;gap:5px;font-size:12.5px;margin-top:2px}
.pre-box{max-height:200px;overflow:auto;border-radius:8px;padding:8px 10px;font-size:11.5px;
  border:1px solid var(--border-soft, rgba(128,128,128,.3));white-space:pre-wrap;word-break:break-all}
.script-box{height:84px;resize:vertical;border-radius:8px;padding:8px 10px;font-size:12px;
  border:1px solid var(--border-soft, rgba(128,128,128,.3));
  background:var(--surface-muted, rgba(128,128,128,.06));color:var(--text)}
.foot{margin-top:2px}
.lm-btn.sm{padding:2px 8px;font-size:12px}
.lm-btn:disabled{opacity:.45;cursor:default}
.adv-embed{flex:1;min-height:0;overflow:auto}
</style>
