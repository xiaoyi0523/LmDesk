<template>
  <div class="rh-panel">
    <div class="rh-sec">
      <div class="rh-sec-h"><v-icon size="15">mdi-folder-multiple-outline</v-icon>{{ $t('项目工作空间') }}
        <span class="sp"></span>
        <span class="rh-sub">{{ $t('连接以引用方式加入多项目，不复制凭据；删项目不删连接') }}</span>
      </div>
      <div class="rh-toolbar">
        <input v-model="newProjectName" class="lm-input mid" :placeholder="$t('新项目名')" style="width:160px">
        <button class="lm-btn primary" @click="addProject">{{ $t('新建项目') }}</button>
        <div class="lm-seg">
          <button v-for="p in store.projects" :key="p.id" :class="{ on: currentId === p.id }"
                  @click="currentId = p.id">{{ p.name }}</button>
        </div>
        <button class="lm-btn" @click="exportStore">{{ $t('导出') }}</button>
        <label class="lm-btn">{{ $t('导入') }}
          <input type="file" accept=".json" hidden @change="importStore"></label>
        <button v-if="current" class="lm-btn danger" @click="deleteProject">{{ $t('删除项目（只移除关联）') }}</button>
      </div>
      <div v-if="error" class="rh-note" style="margin-top:8px">{{ error }}</div>
    </div>

    <template v-if="current">
      <div class="rh-sec">
        <div class="rh-sec-h"><v-icon size="15">mdi-link-variant</v-icon>{{ current.name }} · {{ $t('连接引用') }}</div>
        <div class="rh-toolbar">
          <select v-model="linkDraft.asset_id" class="lm-input">
            <option value="">{{ $t('选择连接') }}</option>
            <option v-for="a in assets" :key="a.id" :value="a.id">{{ a.name }}（{{ a.kind }}）</option>
          </select>
          <select v-model="linkDraft.env" class="lm-input">
            <option>{{ $t('生产') }}</option><option>{{ $t('预发') }}</option><option>{{ $t('测试') }}</option><option>{{ $t('开发') }}</option>
          </select>
          <input v-model="linkDraft.role" class="lm-input" :placeholder="$t('角色（主库/从库/API 服务器）')" style="width:190px">
          <button class="lm-btn primary" :disabled="!linkDraft.asset_id" @click="link">{{ $t('引用连接') }}</button>
        </div>
        <div v-if="resolved.length" class="lm-grid-wrap" style="margin-top:8px">
          <table class="lm-grid">
            <thead><tr><th>{{ $t('连接') }}</th><th>{{ $t('环境') }}</th><th>{{ $t('角色') }}</th><th>{{ $t('最新目标') }}</th><th></th></tr></thead>
            <tbody>
              <tr v-for="r in resolved" :key="r.asset_id + r.env">
                <td>{{ r.asset ? r.asset.name : r.asset_id }}</td>
                <td><span class="rh-tag">{{ r.env }}</span></td>
                <td>{{ r.role }}</td>
                <td class="rh-mono">{{ r.target_label }}</td>
                <td><button class="lm-btn" @click="unlink(r)">{{ $t('移除引用') }}</button></td>
              </tr>
            </tbody>
          </table>
        </div>
        <div v-else class="rh-empty">{{ $t('该项目尚未引用连接') }}</div>
      </div>

      <div class="rh-grid">
        <div class="rh-sec">
          <div class="rh-sec-h"><v-icon size="15">mdi-restore</v-icon>{{ $t('会话恢复') }}
            <span class="sp"></span><span class="rh-sub">{{ $t('恢复不自动重跑命令') }}</span>
          </div>
          <div class="rh-row">
            <button class="lm-btn" @click="saveSession">{{ $t('保存当前标签/草稿/布局') }}</button>
            <button class="lm-btn primary" @click="restore">{{ $t('恢复上次会话') }}</button>
          </div>
          <div v-if="restorePlan">
            <div v-for="t in restorePlan.tabs" :key="t.tab.id" class="rh-kv">
              <span class="k">{{ $t(t.tab.title || '') }}（{{ t.tab.kind }}）</span>
              <span class="v">
                <span v-if="t.reconnect_available" class="rh-tag ok">{{ $t('可重连') }}</span>
                <span v-else class="rh-tag warn">{{ $t('连接已不存在，仅恢复草稿') }}</span>
                <button v-if="t.reconnect_available" class="lm-btn" @click="$emit('reconnect', t.tab)">{{ $t('重连') }}</button>
              </span>
            </div>
            <div v-if="restorePlan.tabs.some((t) => t.tab.sql_draft)" class="rh-sub">
              {{ $t('SQL 草稿已恢复到编辑器（未执行）') }}
            </div>
          </div>
        </div>

        <div class="rh-sec">
          <div class="rh-sec-h"><v-icon size="15">mdi-graph-outline</v-icon>{{ $t('显式关联') }}</div>
          <div class="rh-toolbar">
            <select v-model="relDraft.kind" class="lm-input">
              <option value="database_host">{{ $t('数据库 → 宿主机') }}</option>
              <option value="container_service">{{ $t('容器 → 服务/宿主机') }}</option>
              <option value="backup_target">{{ $t('备份 → 目标') }}</option>
            </select>
            <input v-model="relDraft.from_id" class="lm-input mid" :placeholder="$t('来源 id')">
            <input v-model="relDraft.to_id" class="lm-input mid" :placeholder="$t('目标 id')">
            <button class="lm-btn primary" :disabled="!relDraft.from_id || !relDraft.to_id" @click="addRelation">{{ $t('添加关联') }}</button>
          </div>
          <div v-for="(r, i) in store.relations" :key="i" class="rh-kv">
            <span class="k">{{ relationLabel(r.kind) }}</span>
            <span class="v rh-mono">{{ r.from_id }} → {{ r.to_id }}
              <button class="lm-btn ghost" @click="deleteRelation(r)">{{ $t('删除') }}</button></span>
          </div>
          <div class="rh-toolbar" style="margin-top:8px">
            <input v-model="jumpDbId" class="lm-input" :placeholder="$t('慢查询的数据库连接 id')" style="width:170px">
            <button class="lm-btn" :disabled="!jumpDbId" @click="jump">{{ $t('从慢查询跳转') }}</button>
          </div>
          <div v-if="jumpResult" class="rh-sub">
            {{ $t('宿主机') }}：{{ jumpResult.host_asset_ids.join(', ') || $t('无关联') }} ·
            {{ $t('容器日志') }}：{{ jumpResult.container_ids.join(', ') || $t('无关联') }} ·
            {{ $t('时间窗') }} {{ fmtTime(jumpResult.window_from_ms) }} ~ {{ fmtTime(jumpResult.window_to_ms) }}
            <button class="lm-btn" @click="$emit('jump', jumpResult)">{{ $t('打开同时段指标与日志') }}</button>
          </div>
        </div>
      </div>

      <div class="rh-sec">
        <div class="rh-sec-h"><v-icon size="15">mdi-magnify</v-icon>{{ $t('项目内搜索') }}
          <span class="sp"></span><span class="rh-sub">{{ $t('连接/表/脚本/文档/任务，结果带项目与环境') }}</span>
        </div>
        <div class="rh-toolbar">
          <input v-model="query" class="lm-input wide" :placeholder="$t('搜索关键词')" @input="search">
          <label class="rh-label"><input v-model="onlyCurrent" type="checkbox" @change="search"> {{ $t('仅当前项目') }}</label>
        </div>
        <div v-if="hits.length" class="lm-grid-wrap" style="margin-top:8px">
          <table class="lm-grid">
            <thead><tr><th>{{ $t('结果') }}</th><th>{{ $t('类型') }}</th><th>{{ $t('项目') }}</th><th>{{ $t('环境') }}</th><th>{{ $t('收藏') }}</th></tr></thead>
            <tbody>
              <tr v-for="h in hits" :key="h.item.id">
                <td>{{ $t(h.item.title || '') }}</td>
                <td>{{ kindLabel(h.item.kind) }}</td>
                <td>{{ h.item.project_name }}</td>
                <td><span class="rh-tag">{{ h.item.env || '-' }}</span></td>
                <td><button class="lm-btn ghost" @click="toggleFavorite(h.item.id)">{{ h.favorite ? '★' : '☆' }}</button></td>
              </tr>
            </tbody>
          </table>
        </div>
        <div v-else-if="query" class="rh-empty">{{ $t('无匹配结果') }}</div>
      </div>
    </template>
    <div v-else class="rh-sec"><div class="rh-empty">{{ $t('新建或选择一个项目开始') }}</div></div>
  </div>
</template>

<script setup>
// SPACE01-04：多项目引用连接、删项目只移除关联、会话恢复不自动重跑、
// 显式关联与慢查询跳转、项目内统一搜索与收藏。状态经 spaceApply
// （Tauri 走后端校验，浏览器走等价逻辑）并本地持久化。
import { ref, computed, onMounted } from 'vue'
import { loadSpaceStore, spaceApply, resolveRefs } from '../../api/roadmap-d.js'
import { t as $t } from '../../locales/index.js'
import './roadmap-d.css'

const props = defineProps({
  // 连接摘要 [{id,name,kind,host,port,database}]（现读现给，引用显示最新目标）
  assets: { type: Array, default: () => [] },
  // 当前标签快照（保存会话用）[{id,kind,title,asset_id,sql_draft,filter}]
  currentTabs: { type: Array, default: () => [] },
  terminalLayout: { type: String, default: '' },
  // 可搜索项 [{id,kind,title,project_id,project_name,env,asset_id,keywords}]
  searchItems: { type: Array, default: () => [] },
})
const emit = defineEmits(['reconnect', 'jump', 'restored'])

const store = ref({ schema_version: 1, projects: [], refs: [], relations: [], sessions: {}, favorites: [] })
const currentId = ref('')
const newProjectName = ref('')
const error = ref('')
const linkDraft = ref({ asset_id: '', env: $t('生产'), role: '' })
const relDraft = ref({ kind: 'database_host', from_id: '', to_id: '' })
const jumpDbId = ref('')
const jumpResult = ref(null)
const restorePlan = ref(null)
const query = ref('')
const onlyCurrent = ref(true)
const hits = ref([])

const current = computed(() => store.value.projects.find((p) => p.id === currentId.value) || null)
const resolved = computed(() => current.value ? resolveRefs(store.value, current.value.id, props.assets) : [])

function fmtTime(ms) { return ms ? new Date(ms).toLocaleString() : '' }
function relationLabel(kind) {
  return { database_host: $t('数据库 → 宿主机'), container_service: $t('容器 → 服务'), backup_target: $t('备份 → 目标') }[kind] || kind
}
function kindLabel(kind) {
  return { connection: $t('连接'), table: $t('表'), script: $t('脚本'), document: $t('文档'), task: $t('任务记录') }[kind] || kind
}
async function apply(op, payload) {
  error.value = ''
  try {
    const r = await spaceApply(store.value, op, payload, props.assets)
    store.value = r.store
    return r.result
  } catch (e) {
    error.value = String(e?.message || e)
    return null
  }
}
async function addProject() {
  if (!newProjectName.value.trim()) return
  const id = `project-${Date.now()}`
  await apply('add_project', { id, name: newProjectName.value.trim(), created_at_ms: Date.now() })
  currentId.value = id
  newProjectName.value = ''
}
async function deleteProject() {
  if (!current.value) return
  if (!window.confirm(`${$t('删除项目')}「${current.value.name}」？${$t('只移除关联，不删除原连接。')}`)) return
  await apply('delete_project', { project_id: current.value.id })
  currentId.value = store.value.projects[0]?.id || ''
  restorePlan.value = null
}
async function link() {
  await apply('link', { project_id: current.value.id, ...linkDraft.value })
}
async function unlink(r) {
  await apply('unlink', { project_id: current.value.id, asset_id: r.asset_id, env: r.env })
}
async function saveSession() {
  await apply('save_session', {
    project_id: current.value.id, tabs: props.currentTabs,
    active_tab_id: props.currentTabs[0]?.id || '',
    terminal_layout: props.terminalLayout, saved_at_ms: Date.now(),
  })
}
async function restore() {
  restorePlan.value = await apply('restore', { project_id: current.value.id })
  if (restorePlan.value) emit('restored', restorePlan.value)
}
async function addRelation() {
  await apply('add_relation', { ...relDraft.value, note: '' })
}
async function jump() {
  jumpResult.value = await apply('jump', {
    database_asset_id: jumpDbId.value, at_ms: Date.now(), window_ms: 300000,
  })
  if (jumpResult.value) emit('jump', jumpResult.value)
}
async function search() {
  hits.value = await apply('search', {
    items: props.searchItems, query: query.value,
    project_id: onlyCurrent.value ? current.value?.id : null,
  }) || []
}
async function toggleFavorite(itemId) {
  await apply('toggle_favorite', { item_id: itemId })
  await search()
}
function exportStore() {
  const blob = new Blob([JSON.stringify(store.value, null, 2)], { type: 'application/json' })
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob); a.download = 'lmdesk-space.json'; a.click()
  URL.revokeObjectURL(a.href)
}
async function importStore(e) {
  try {
    const text = await e.target.files[0].text()
    const parsed = JSON.parse(text)
    const { validateSpaceStore, saveSpaceStore } = await import('../../api/roadmap-d.js')
    store.value = validateSpaceStore(parsed)
    await saveSpaceStore(store.value)
    currentId.value = store.value.projects[0]?.id || ''
  } catch (err) { error.value = String(err?.message || err) }
  e.target.value = ''
}
async function deleteRelation(r) {
  await apply('delete_relation', r)
}
onMounted(async () => {
  try {
    store.value = await loadSpaceStore()
    currentId.value = store.value.projects[0]?.id || ''
  } catch (e) { error.value = String(e?.message || e) }
  search()
})
</script>
