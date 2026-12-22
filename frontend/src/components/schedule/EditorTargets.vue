<template>
  <div>
    <div class="sc-section"><v-icon size="16">mdi-target</v-icon>{{ $t('执行目标') }}
      <span class="sc-tag">{{ $t('已选 {0} 个', [spec.targets.length]) }}</span></div>
    <div v-if="spec.targets.length" class="et-selected">
      <span v-for="(t,i) in spec.targets" :key="i" class="et-sel sc-rise" :style="{'--i':i}">
        <v-icon size="13">{{ targetIcon(t.type) }}</v-icon>{{ t.label || t.host || $t(typeLabel(t.type)) }}
        <button class="et-x" :title="$t('移除')" @click="spec.targets.splice(i,1)">
          <v-icon size="12">mdi-close</v-icon></button>
      </span>
    </div>
    <div v-else class="lm-msg warn" style="margin-bottom:12px">{{ $t('尚未选择目标，保存前至少选一个') }}</div>

    <div class="et-tools">
      <div class="sc-search" style="flex:1">
        <v-icon size="15">mdi-magnify</v-icon>
        <input v-model="query" class="lm-input" :placeholder="$t('搜索连接名称 / 主机')">
      </div>
      <select v-model="groupFilter" class="lm-input" style="width:auto">
        <option value="">{{ $t('全部分组') }}</option>
        <option v-for="g in assetGroups" :key="g" :value="g">{{ g }}</option>
      </select>
    </div>
    <div class="et-types">
      <button v-for="t in TARGET_TYPES" :key="t.v" class="sc-chip" :class="{on:typeFilter===t.v}"
              @click="typeFilter = typeFilter===t.v ? '' : t.v">
        <v-icon size="13">{{ t.icon }}</v-icon>{{ $t(t.label) }}</button>
    </div>

    <div class="et-list">
      <label class="et-row" :class="{on:hasLocal}">
        <input type="checkbox" :checked="hasLocal" @change="toggleLocal($event.target.checked)">
        <v-icon size="16" color="var(--primary)">mdi-laptop</v-icon>
        <span class="et-name">{{ $t('本机') }}</span><span class="sc-tag">{{ $t('本地') }}</span>
      </label>
      <template v-for="g in groupedAssets" :key="g.name">
        <div class="et-group">{{ g.name }}</div>
        <label v-for="a in g.assets" :key="a.id" class="et-row" :class="{on:isChecked(a)}">
          <input type="checkbox" :checked="isChecked(a)" @change="toggleAsset(a, $event.target.checked)">
          <v-icon size="16" :color="typeColor[a.type] || '#888'">{{ typeIcon[a.type] || 'mdi-database' }}</v-icon>
          <span class="et-name">{{ a.name }}</span>
          <span class="et-host mono">{{ a.host }}{{ a.port ? ':' + a.port : '' }}</span>
          <span class="sc-tag">{{ a.type }}</span>
        </label>
      </template>
      <div v-if="!groupedAssets.length" class="sc-empty">
        {{ assets.length ? $t('没有匹配的连接') : $t('暂无连接，可在下方手动添加目标') }}
      </div>
    </div>

    <div class="sc-section" style="margin-top:16px"><v-icon size="16">mdi-plus</v-icon>{{ $t('手动添加目标') }}</div>
    <div class="sc-grid3">
      <LmField :label="$t('类型')"><select v-model="manual.type" class="lm-input">
        <option v-for="t in TARGET_TYPES" :key="t.v" :value="t.v">{{ $t(t.label) }}</option></select></LmField>
      <LmField :label="$t('名称')"><input v-model="manual.label" class="lm-input" :placeholder="$t('如：生产服务器')"></LmField>
      <LmField :label="$t('主机')"><input v-model="manual.host" class="lm-input mono" placeholder="192.168.1.10"></LmField>
      <LmField :label="$t('端口')"><input v-model.number="manual.port" type="number" class="lm-input"></LmField>
      <LmField v-if="manual.type==='docker'" :label="$t('容器名/标签')">
        <input v-model="manual.container" class="lm-input mono"></LmField>
    </div>
    <button class="lm-btn" :disabled="!manual.host && manual.type!=='local'" @click="addManual">
      <v-icon size="15">mdi-plus</v-icon>{{ $t('添加目标') }}</button>
    <p class="sc-hint" style="margin-top:10px">
      {{ $t('同一动作在每个目标独立执行、独立记录；命令中可用') }}
      <span class="mono">『target.name』『target.host』『now』『date』</span>
      {{ $t('等模板变量（实际写作双花括号）') }}</p>
  </div>
</template>
<script setup>
// 编辑器-目标：从连接列表多选（分组/类型/搜索筛选）+ 本机 + 手动 host。
import { computed, reactive, ref } from 'vue'
import './schedule.css'
import LmField from '../shared/LmField.vue'
import { typeIcon, typeColor } from '../../mock/data.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ draft: { type: Object, required: true },
  assets: { type: Array, default: () => [] } })
const spec = computed(() => props.draft.payload.spec)
const query = ref(''), groupFilter = ref(''), typeFilter = ref('')
const TARGET_TYPES = [
  { v: 'local', label: '本机', icon: 'mdi-laptop' },
  { v: 'ssh', label: 'SSH 服务器', icon: 'mdi-server-network' },
  { v: 'docker', label: 'Docker 容器', icon: 'mdi-docker' },
  { v: 'db', label: '数据库', icon: 'mdi-database' },
  { v: 'redis', label: 'Redis', icon: 'mdi-database-outline' },
  { v: 'ftp', label: 'FTP', icon: 'mdi-folder-network' },
  { v: 'url', label: 'URL 端点', icon: 'mdi-earth' },
]
const targetIcon = (v) => TARGET_TYPES.find(t => t.v === v)?.icon || 'mdi-target'
const typeLabel = (v) => TARGET_TYPES.find(t => t.v === v)?.label || v
function assetTargetType(a) {
  const kind = String(a.raw?.kind || a.kind || '').toLowerCase()
  if (kind === 'ssh' || a.type === 'SSH') return 'ssh'
  if (kind === 'docker' || a.type === 'Docker') return 'docker'
  if (kind === 'redis' || a.type === 'Redis') return 'redis'
  if (kind === 'ftp' || a.type === 'SFTP') return 'ftp'
  return 'db'
}
const assetGroups = computed(() => [...new Set(props.assets.map(a => a.group || $t('未分组')))])
const groupedAssets = computed(() => {
  const q = query.value.trim().toLowerCase()
  const map = new Map()
  for (const a of props.assets) {
    const group = a.group || $t('未分组')
    if (groupFilter.value && group !== groupFilter.value) continue
    if (typeFilter.value && assetTargetType(a) !== typeFilter.value) continue
    if (q && !`${a.name} ${a.host || ''}`.toLowerCase().includes(q)) continue
    if (!map.has(group)) map.set(group, [])
    map.get(group).push(a)
  }
  return [...map.entries()].map(([name, assets]) => ({ name, assets }))
})
const hasLocal = computed(() => spec.value.targets.some(t => t.type === 'local'))
const isChecked = (a) => spec.value.targets.some(t => String(t.asset_id) === String(a.id))
function toggleLocal(on) {
  if (on) spec.value.targets.unshift({ type: 'local', asset_id: '', label: $t('本机'), host: '', port: 0, container: '' })
  else spec.value.targets = spec.value.targets.filter(t => t.type !== 'local')
}
function toggleAsset(a, on) {
  if (on) spec.value.targets.push({ type: assetTargetType(a), asset_id: a.id, label: a.name,
    host: a.host || '', port: a.port || 0, container: '' })
  else spec.value.targets = spec.value.targets.filter(t => String(t.asset_id) !== String(a.id))
}
const manual = reactive({ type: 'ssh', label: '', host: '', port: 22, container: '' })
function addManual() {
  spec.value.targets.push({ ...manual, asset_id: '', label: manual.label || manual.host })
  manual.label = ''; manual.host = ''; manual.container = ''
}
</script>
<style scoped>
.et-selected{display:flex;flex-wrap:wrap;gap:6px;margin-bottom:12px}
.et-sel{display:inline-flex;align-items:center;gap:5px;padding:3px 6px 3px 10px;border-radius:12px;
  background:var(--primary-soft);color:var(--primary);font-size:12px;font-weight:600}
.et-x{display:inline-flex;padding:2px;border-radius:50%;color:inherit}
.et-x:hover{background:var(--hover)}
.et-tools{display:flex;gap:6px;margin-bottom:8px}
.et-types{display:flex;flex-wrap:wrap;gap:6px;margin-bottom:10px}
.et-list{border:1px solid var(--border-soft);border-radius:8px;max-height:300px;overflow:auto;padding:4px}
.et-group{padding:8px 8px 3px;font-size:11.5px;font-weight:600;color:var(--muted)}
.et-row{display:flex;align-items:center;gap:8px;padding:6px 8px;border-radius:6px;cursor:pointer;
  transition:background-color .15s}
.et-row:hover{background:var(--hover)}
.et-row.on{background:var(--primary-soft)}
.et-name{flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;font-size:12.5px}
.et-host{color:var(--muted);font-size:11px}
</style>
