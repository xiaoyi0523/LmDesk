<template>
  <!-- 文件变更独立卡（参考实现实测）：N files changed +a -d，逐文件行带撤销与展开 diff；
       过程折叠时仍可见。 -->
  <div class="files-card">
    <div class="files-head">
      <span class="files-title">{{ $t('{0} files changed', [block.files.length]) }}</span>
      <span v-if="block.additions != null" class="add">+{{ block.additions }}</span>
      <span v-if="block.deletions != null" class="del">-{{ block.deletions }}</span>
      <span class="sp"></span>
      <button class="icon-btn" :title="$t('撤销全部更改')" :disabled="allReverted"
              @click="$emit('revert-all', block)"><v-icon size="15">mdi-undo-variant</v-icon></button>
      <button class="icon-btn" :title="open ? $t('收起') : $t('展开')" @click="open = !open">
        <v-icon size="16">{{ open ? 'mdi-chevron-up' : 'mdi-chevron-down' }}</v-icon></button>
    </div>
    <template v-if="open">
      <div v-for="f in block.files" :key="f.path" class="file-item" :class="{ reverted: f.reverted }">
        <div class="file-row">
          <span class="file-path mono" :title="f.path">{{ f.path }}</span>
          <span v-if="f.additions != null" class="add">+{{ f.additions }}</span>
          <span v-if="f.deletions != null" class="del">-{{ f.deletions }}</span>
          <span v-if="f.reverted" class="reverted-tag">{{ $t('已撤销') }}</span>
          <span class="sp"></span>
          <button v-if="f.reverted && f.redoable" class="icon-btn" :title="$t('重做此文件更改')"
                  @click="$emit('redo-file', block, f)"><v-icon size="15">mdi-redo-variant</v-icon></button>
          <button class="icon-btn" :title="$t('撤销此文件更改')" :disabled="f.reverted"
                  @click="$emit('revert-file', block, f)"><v-icon size="15">mdi-undo-variant</v-icon></button>
          <button v-if="f.diff" class="icon-btn" :title="expanded === f.path ? $t('收起') : $t('展开')"
                  @click="expanded = expanded === f.path ? '' : f.path">
            <v-icon size="16">{{ expanded === f.path ? 'mdi-chevron-up' : 'mdi-chevron-down' }}</v-icon></button>
        </div>
        <div v-if="f.diff && expanded === f.path" class="diff-block mono">
          <div v-for="(ln, i) in parseDiffLines(f.diff)" :key="i" class="diff-line" :class="ln.kind">{{ ln.text || ' ' }}</div>
        </div>
      </div>
    </template>
  </div>
</template>
<script setup>
import { ref, computed } from 'vue'
import { parseDiffLines } from './agent-events.js'
import { t as $t } from '../../../locales/index.js'

const props = defineProps({ block: { type: Object, required: true } })
defineEmits(['revert-file', 'revert-all', 'redo-file'])
const open = ref(true)
const expanded = ref('')
const allReverted = computed(() => props.block.files.every(f => f.reverted))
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
