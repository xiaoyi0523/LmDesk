<template>
  <!-- 双栏模式左栏：本地目录（右栏为现有远程文件列表） -->
  <aside class="dual-pane" @dragover.prevent @drop.prevent="onDrop">
    <div class="dual-head">
      <span class="dual-title">{{ $t('本地') }}</span>
      <button class="lm-icon-btn" :title="$t('上级目录')" @click="emit('up')">
        <v-icon size="15">mdi-arrow-up</v-icon></button>
      <button class="lm-icon-btn" :title="$t('刷新')" @click="emit('refresh')">
        <v-icon size="15">mdi-refresh</v-icon></button>
      <button class="lm-icon-btn" :title="$t('关闭双栏')" @click="emit('close')">
        <v-icon size="15">mdi-close</v-icon></button>
    </div>
    <input :value="path" class="lm-input dual-path mono"
      :placeholder="$t('本地目录路径')"
      @change="e => emit('navigate', e.target.value)">
    <div v-if="error" class="dual-err">{{ error }}</div>
    <div class="dual-list">
      <div v-for="f in entries" :key="f.path || f.name" class="dual-row"
        :class="{ sel: selected === f.name }" draggable="true"
        :title="f.path || f.name"
        @click="selected = f.name"
        @dblclick="f.dir ? emit('navigate', f.path) : emit('upload', f)"
        @dragstart="onDragStart($event, f)">
        <v-icon size="15" :color="f.dir ? '#E8B93C' : undefined">
          {{ f.dir ? 'mdi-folder' : 'mdi-file-outline' }}</v-icon>
        <span class="dual-name">{{ f.name }}</span>
        <span class="dual-size">{{ f.dir ? '' : (f.size || '') }}</span>
      </div>
      <div v-if="!entries.length" class="dual-empty">
        {{ loading ? $t('加载中…') : $t('暂无文件') }}</div>
    </div>
    <div class="dual-foot">
      <button class="lm-btn sm" :disabled="!selectedEntry || selectedEntry.dir"
        :title="$t('上传所选本地文件到远程当前目录')"
        @click="selectedEntry && emit('upload', selectedEntry)">
        <v-icon size="14">mdi-upload-outline</v-icon>{{ $t('上传所选') }}</button>
      <span class="dual-hint">{{ $t('可拖到右侧远程栏') }}</span>
    </div>
  </aside>
</template>
<script setup>
import { ref, computed } from 'vue'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  path: { type: String, default: '' },
  entries: { type: Array, default: () => [] },
  loading: Boolean,
  error: { type: String, default: '' },
})
const emit = defineEmits(['navigate', 'up', 'refresh', 'close', 'upload',
  'drop-remote'])
const selected = ref('')
const selectedEntry = computed(() =>
  props.entries.find((f) => f.name === selected.value) || null)
function onDragStart(e, f) {
  e.dataTransfer?.setData('application/x-lmdesk-local-file',
    JSON.stringify({ name: f.name, path: f.path || '', dir: !!f.dir,
      bytes: f.bytes ?? null, mtimeUnix: f.mtimeUnix ?? null }))
  if (e.dataTransfer) e.dataTransfer.effectAllowed = 'copy'
}
function onDrop(e) {
  const raw = e.dataTransfer?.getData('application/x-lmdesk-remote-file')
  if (!raw) return
  try { emit('drop-remote', JSON.parse(raw)) } catch { /* 非本应用拖拽忽略 */ }
}
</script>
<style scoped>
.dual-pane{width:240px;flex:none;display:flex;flex-direction:column;min-height:0;
  border-right:1px solid var(--border-soft);background:var(--surface);padding:8px}
.dual-head{display:flex;align-items:center;gap:2px}
.dual-title{flex:1;font-size:13px;font-weight:600;color:var(--text)}
.dual-path{width:100%;margin:6px 0;font-size:12px}
.dual-err{font-size:12px;color:var(--danger);margin-bottom:6px;word-break:break-all}
.dual-list{flex:1;overflow-y:auto;min-height:0}
.dual-row{display:flex;align-items:center;gap:6px;padding:5px 6px;border-radius:6px;
  cursor:pointer;font-size:12px;color:var(--text)}
.dual-row:hover{background:var(--hover)}
.dual-row.sel{background:var(--active)}
.dual-name{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.dual-size{color:var(--text-2);font-size:11px}
.dual-empty{padding:16px;text-align:center;color:var(--text-2);font-size:12px}
.dual-foot{display:flex;align-items:center;gap:8px;padding-top:8px}
.dual-hint{font-size:11px;color:var(--text-2)}
.lm-btn.sm{padding:4px 10px;font-size:12px}
</style>
