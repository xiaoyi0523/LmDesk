<template>
  <!-- 文件变更独立卡（参考实现实测）：N files changed +a -d，逐文件行带撤销与展开 diff；
       过程折叠时仍可见。 -->
  <div class="files-card">
    <div class="files-head">
      <span class="files-title">{{ $t('{0} files changed', [files.length]) }}</span>
      <span v-if="block?.additions != null" class="add">+{{ block?.additions }}</span>
      <span v-if="block?.deletions != null" class="del">-{{ block?.deletions }}</span>
      <span class="sp"></span>
      <button class="icon-btn" :title="revertAllTitle" :disabled="!revertableCount"
              @click="$emit('revert-all', block)"><v-icon size="15">mdi-undo-variant</v-icon></button>
      <button class="icon-btn" :title="open ? $t('收起') : $t('展开')" @click="open = !open">
        <v-icon size="16">{{ open ? 'mdi-chevron-up' : 'mdi-chevron-down' }}</v-icon></button>
    </div>
    <template v-if="open">
      <div v-for="f in files" :key="f.key || f.path" class="file-item" :class="{ reverted: f.reverted }">
        <div class="file-row">
          <span class="file-path mono" :title="f.path">{{ f.path }}</span>
          <span v-if="f.remote" class="scope-tag">{{ $t('远端') }}<template v-if="f.asset_id"> · {{ f.asset_id }}</template></span>
          <span v-else-if="f.asset_id" class="scope-tag">{{ f.asset_id }}</span>
          <span v-if="f.additions != null" class="add">+{{ f.additions }}</span>
          <span v-if="f.deletions != null" class="del">-{{ f.deletions }}</span>
          <span v-if="f.reverted" class="reverted-tag">{{ $t('已撤销') }}</span>
          <span class="sp"></span>
          <button v-if="f.reverted && f.redoable" class="icon-btn"
                  :title="revertable(f) ? $t('重做此文件更改') : $t('远端文件无账本记录，不支持重做')"
                  :disabled="!revertable(f)"
                  @click="$emit('redo-file', block, f)"><v-icon size="15">mdi-redo-variant</v-icon></button>
          <button class="icon-btn"
                  :title="revertable(f) ? $t('撤销此文件更改') : $t('远端文件无账本记录，不支持远端撤销')"
                  :disabled="f.reverted || !revertable(f)"
                  @click="$emit('revert-file', block, f)"><v-icon size="15">mdi-undo-variant</v-icon></button>
          <button v-if="f.diff" class="icon-btn" :title="expanded === rowKey(f) ? $t('收起') : $t('展开')"
                  @click="expanded = expanded === rowKey(f) ? '' : rowKey(f)">
            <v-icon size="16">{{ expanded === rowKey(f) ? 'mdi-chevron-up' : 'mdi-chevron-down' }}</v-icon></button>
        </div>
        <div v-if="f.diff && expanded === rowKey(f)" class="diff-block mono">
          <div v-for="(ln, i) in parseDiffLines(f.diff)" :key="i" class="diff-line" :class="ln.kind">{{ ln.text || ' ' }}</div>
        </div>
      </div>
    </template>
  </div>
</template>
<script setup>
import { ref, computed } from 'vue'
import { parseDiffLines, fileChangeRevertable } from './agent-events.js'
import { t as $t } from '../../../locales/index.js'

const props = defineProps({ block: { type: Object, default: () => ({}) } })
// files 缺失/非数组（历史恢复旧形态）收成空，不让 block.files.filter 崩页
const files = computed(() => (Array.isArray(props.block?.files)
  ? files.value.filter(f => f && typeof f === 'object') : []))
defineEmits(['revert-file', 'revert-all', 'redo-file'])
const open = ref(true)
const expanded = ref('')
const revertable = (f) => fileChangeRevertable(f)
const rowKey = (f) => f.key || f.path
const revertableCount = computed(() =>
  files.value.filter(f => !f.reverted && revertable(f)).length)
const revertAllTitle = computed(() => {
  const skipped = files.value.filter(f => !f.reverted && !revertable(f)).length
  if (!revertableCount.value && skipped) return $t('远端文件无账本记录，不支持远端撤销')
  return skipped
    ? $t('撤销全部可撤销更改（{0} 个远端文件不支持撤销，将跳过）', [skipped])
    : $t('撤销全部更改')
})
</script>
<style scoped>
.files-card{border:1px solid var(--border-soft);border-radius:8px;background:var(--surface);
  margin:10px 0;overflow:hidden}
.files-head,.file-row{display:flex;align-items:center;gap:8px;padding:9px 12px;font-size:12.5px}
.files-head{border-bottom:1px solid var(--border-soft)}
.files-title{font-weight:600;color:var(--text);font-family:var(--mono);font-size:12.5px}
.file-item + .file-item{border-top:1px solid var(--border-soft)}
.file-path{color:var(--text-2);font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;min-width:0}
.file-item.reverted .file-path{color:var(--muted);text-decoration:line-through}
.add{color:var(--success);font-family:var(--mono);font-size:12px;flex:none}
.del{color:var(--danger);font-family:var(--mono);font-size:12px;flex:none}
.sp{flex:1}
.reverted-tag{font-size:11px;color:var(--muted);flex:none}
.scope-tag{font-size:11px;color:var(--muted);flex:none;border:1px solid var(--border-soft);
  border-radius:4px;padding:0 5px;line-height:1.6}
.icon-btn{width:26px;height:26px;flex:none;display:inline-flex;align-items:center;justify-content:center;
  border-radius:6px;color:var(--muted)}
.icon-btn:hover:not(:disabled){background:var(--hover);color:var(--text)}
.icon-btn:disabled{opacity:.35;cursor:not-allowed}
.diff-block{background:var(--surface-2);margin:0 12px 10px;border-radius:8px;padding:8px 0;
  font-size:12px;line-height:1.65;overflow:auto;max-height:320px;color:var(--text-2)}
.diff-line{padding:0 13px;white-space:pre-wrap;word-break:break-word}
.diff-line.add{background:rgba(76,175,80,.13);color:var(--text)}
.diff-line.del{background:rgba(216,67,21,.10);color:var(--text)}
.diff-line.hunk{color:var(--primary)}
.diff-line.meta{color:var(--muted)}
</style>
