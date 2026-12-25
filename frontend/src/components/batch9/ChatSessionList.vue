<template>
  <!-- 聊天会话列表：搜索+新建一行、按时间分组、hover 浮现重命名/删除。
       首页三栏、首页历史浮层、Agent 面板、独立页共用同一组件。 -->
  <div class="chat-list">
    <div class="cl-head">
      <label class="cl-search">
        <v-icon size="15" class="cl-search-ico">mdi-magnify</v-icon>
        <input :value="kw" :placeholder="panel ? $t('搜索 Agent...') : $t('搜索会话...')"
          @input="emit('update:kw', $event.target.value)" @keydown.esc="emit('update:kw', '')">
        <button v-if="kw" class="cl-clear" :title="$t('清除搜索')" @click="emit('update:kw', '')">
          <v-icon size="13">mdi-close</v-icon>
        </button>
      </label>
      <button class="cl-new" :title="panel ? $t('新建 Agent') : $t('新建会话')" @click="emit('new')">
        <v-icon size="16">mdi-plus</v-icon>
      </button>
    </div>

    <div class="cl-body">
      <template v-for="g in groups" :key="g.key">
        <div class="cl-group">{{ $t(GROUP_LABEL[g.key]) }}</div>
        <div v-for="s in g.items" :key="s.id" class="cl-item" :class="{ active: s.id === activeId }"
          role="button" tabindex="0" :aria-current="s.id === activeId || undefined"
          :title="s.title || $t('未命名会话')"
          @click="emit('select', s)" @dblclick="startRename(s)"
          @keydown.enter="emit('select', s)" @keydown.space.prevent="emit('select', s)">
          <span class="cl-dot"></span>
          <input v-if="editingId === s.id" :ref="el => editInput = el" v-model="editText" class="cl-rename"
            @click.stop @dblclick.stop @keydown.enter.stop="commitRename(s)"
            @keydown.esc.stop="cancelRename" @blur="commitRename(s)">
          <span v-else class="cl-title">{{ $t(s.title || '未命名会话') }}</span>
          <span v-if="editingId !== s.id" class="cl-time">{{ timeLabel(s) }}</span>
          <span v-if="editingId !== s.id" class="cl-acts">
            <button class="cl-act" :title="$t('重命名会话')" @click.stop="startRename(s)">
              <v-icon size="13">mdi-pencil</v-icon>
            </button>
            <button class="cl-act danger" :title="$t('删除会话')" @click.stop="emit('remove', s)">
              <v-icon size="13">mdi-delete-outline</v-icon>
            </button>
          </span>
        </div>
      </template>

      <div v-if="!groups.length" class="cl-empty">
        <v-icon v-if="loading" size="20" class="cl-empty-ico mdi-spin">mdi-loading</v-icon>
        <v-icon v-else size="20" class="cl-empty-ico">mdi-comment-plus-outline</v-icon>
        <span>{{ loading ? $t('加载中…') : kw ? $t('无匹配会话') : $t('暂无会话') }}</span>
        <button v-if="!loading && kw" class="lm-btn ghost sm" @click="emit('update:kw', '')">{{ $t('清除搜索') }}</button>
        <button v-else-if="!loading" class="lm-btn ghost sm" @click="emit('new')">
          {{ panel ? $t('新建 Agent') : $t('新建会话') }}
        </button>
      </div>
    </div>

    <div v-if="showFooter && usageTotal" class="cl-foot">
      {{ $t('输入 {0} · 输出 {1} · 共 {2} tokens', [usageTotal.prompt, usageTotal.completion, usageTotal.total]) }}
    </div>
    <div v-else-if="showFooter && !real" class="cl-foot">{{ $t('浏览器本地保存会话') }}</div>
  </div>
</template>
<script setup>
import { ref, computed, nextTick } from 'vue'
import { t as $t } from '../../locales/index.js'
import { groupSessions, sessionTs, sessionTimeLabel } from './chat-session-list-utils.js'

const props = defineProps({
  sessions: { type: Array, default: () => [] },
  kw: { type: String, default: '' },
  activeId: { type: [String, Number], default: null },
  panel: Boolean,
  loading: Boolean,
  usageTotal: { type: Object, default: null },
  real: Boolean,
  showFooter: Boolean,
})
const emit = defineEmits(['update:kw', 'new', 'select', 'remove', 'rename'])

const GROUP_LABEL = { today: '今天', yesterday: '昨天', week: '本周', earlier: '更早' }
const groups = computed(() => groupSessions(props.sessions))
const timeLabel = (s) => sessionTimeLabel(sessionTs(s))

// 行内重命名：双击标题或 hover 铅笔进入，回车/失焦保存，Esc 取消，空名不保存
const editingId = ref(null), editText = ref('')
let editInput = null, renameCancelled = false
function startRename(s) {
  editingId.value = s.id
  editText.value = s.title || ''
  renameCancelled = false
  nextTick(() => { editInput?.focus(); editInput?.select() })
}
function cancelRename() { renameCancelled = true; editingId.value = null }
function commitRename(s) {
  if (editingId.value !== s.id) return
  editingId.value = null
  const title = editText.value.trim()
  if (!renameCancelled && title && title !== s.title) emit('rename', s, title)
}
</script>
<style scoped>
.chat-list{display:flex;flex-direction:column;flex:1;min-height:0}
.cl-head{display:flex;align-items:center;gap:6px;padding:2px 2px 10px}
.cl-search{flex:1;min-width:0;display:flex;align-items:center;gap:6px;height:32px;padding:0 8px 0 10px;
  background:var(--surface-2);border:1px solid transparent;border-radius:8px;cursor:text;
  transition:border-color .15s var(--ease,ease),background-color .15s var(--ease,ease)}
.cl-search:focus-within{background:var(--surface);border-color:var(--primary);
  box-shadow:0 0 0 2px var(--primary-soft)}
.cl-search-ico{flex:none;color:var(--muted)}
.cl-search input{flex:1;min-width:0;border:none;outline:none;background:none;
  font-size:12.5px;color:var(--text)}
.cl-search input::placeholder{color:var(--muted)}
.cl-clear{flex:none;width:18px;height:18px;padding:0;border-radius:50%;display:inline-flex;
  align-items:center;justify-content:center;color:var(--muted);cursor:pointer}
.cl-clear:hover{background:var(--hover);color:var(--text)}
.cl-new{flex:none;width:32px;height:32px;padding:0;border:0;border-radius:8px;cursor:pointer;
  background:var(--primary);color:#fff;display:inline-flex;align-items:center;justify-content:center;
  transition:filter .15s var(--ease,ease)}
.cl-new:hover{filter:brightness(1.07)}
.cl-body{flex:1;min-height:0;overflow-y:auto;padding:0 2px 6px;scrollbar-width:thin}
.cl-group{padding:12px 10px 5px;font-size:11px;font-weight:600;letter-spacing:.04em;color:var(--muted)}
.cl-group:first-child{padding-top:2px}
.cl-item{position:relative;display:flex;align-items:center;gap:7px;height:36px;padding:0 10px;
  border-radius:8px;font-size:13px;color:var(--text-2);cursor:pointer;outline:none;
  transition:background-color .15s var(--ease,ease),color .15s var(--ease,ease)}
.cl-item:hover{background:var(--hover);color:var(--text)}
.cl-item:focus-visible{box-shadow:inset 0 0 0 1.5px var(--primary)}
.cl-item.active{background:var(--primary-soft);color:var(--text);font-weight:600}
.cl-dot{flex:none;width:5px;height:5px;border-radius:50%;background:transparent}
.cl-item.active .cl-dot{background:var(--primary)}
.cl-title{flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.cl-time{flex:none;font-size:11px;font-weight:400;color:var(--muted);font-variant-numeric:tabular-nums}
.cl-acts{position:absolute;right:6px;display:none;align-items:center;gap:2px;padding-left:14px;
}
.cl-item:hover .cl-acts,.cl-item:focus-visible .cl-acts,.cl-acts:focus-within{display:inline-flex}
.cl-item:hover .cl-time,.cl-item:focus-visible .cl-time{visibility:hidden}
.cl-act{width:24px;height:24px;padding:0;border-radius:6px;display:inline-flex;align-items:center;
  justify-content:center;color:var(--muted);cursor:pointer}
.cl-act:hover{background:var(--hover);color:var(--text)}
.cl-act.danger:hover{color:var(--danger)}
.cl-rename{flex:1;min-width:0;height:26px;padding:0 7px;border:1px solid var(--primary);border-radius:6px;
  outline:none;background:var(--surface);font-size:13px;color:var(--text);
  box-shadow:0 0 0 2px var(--primary-soft)}
.cl-empty{display:flex;flex-direction:column;align-items:center;gap:9px;padding:36px 12px;
  font-size:12.5px;color:var(--muted);text-align:center}
.cl-empty-ico{color:var(--muted);opacity:.55}
.cl-foot{flex:none;padding:9px 10px 2px;border-top:1px solid var(--border-soft);
  font-size:11px;line-height:1.6;color:var(--muted);font-variant-numeric:tabular-nums}
</style>
