<template>
  <span class="tui-wrap">
    <button class="lm-icon-btn" :class="{ on: open }" :title="$t('表格显示')" @click.stop="open = !open">
      <v-icon size="16">mdi-format-list-bulleted</v-icon>
    </button>
    <div v-if="open" class="tui-pop" @click.stop>
      <div class="tui-head">
        <b>{{ $t('表格显示') }}</b>
        <span class="seg tui-scope" v-if="connId">
          <button :class="{ on: scope === 'global' }" @click="scope = 'global'">{{ $t('全部连接') }}</button>
          <button :class="{ on: scope === 'connection' }" @click="scope = 'connection'">{{ $t('当前连接') }}</button>
        </span>
      </div>
      <div class="tui-body">
        <div class="tui-group">{{ $t('表头') }}</div>
        <label class="tui-row"><span>{{ $t('显示字段类型') }}</span><input type="checkbox" :checked="ui.showType" @change="set('showType', $event.target.checked)"></label>
        <label class="tui-row"><span>{{ $t('显示字段注释') }}</span><input type="checkbox" :checked="ui.showComment" @change="set('showComment', $event.target.checked)"></label>
        <label class="tui-row"><span>{{ $t('显示主键标记') }}</span><input type="checkbox" :checked="ui.showPk" @change="set('showPk', $event.target.checked)"></label>

        <div class="tui-group">{{ $t('网格') }}</div>
        <label class="tui-row"><span>{{ $t('纵向分割线') }}</span><input type="checkbox" :checked="ui.vDivider" @change="set('vDivider', $event.target.checked)"></label>
        <label class="tui-row"><span>{{ $t('横向分割线') }}</span><input type="checkbox" :checked="ui.hDivider" @change="set('hDivider', $event.target.checked)"></label>
        <div class="tui-row"><span>{{ $t('斑马纹') }}</span>
          <span class="seg">
            <button :class="{ on: ui.stripe === 'none' }" @click="set('stripe', 'none')">{{ $t('关闭') }}</button>
            <button :class="{ on: ui.stripe === 'odd' }" @click="set('stripe', 'odd')">{{ $t('隔行') }}</button>
            <button :class="{ on: ui.stripe === 'third' }" @click="set('stripe', 'third')">{{ $t('每三行') }}</button>
          </span></div>
        <div class="tui-row"><span>{{ $t('行高密度') }}</span>
          <span class="seg">
            <button :class="{ on: ui.density === 'compact' }" @click="set('density', 'compact')">{{ $t('紧凑') }}</button>
            <button :class="{ on: ui.density === 'standard' }" @click="set('density', 'standard')">{{ $t('标准') }}</button>
            <button :class="{ on: ui.density === 'loose' }" @click="set('density', 'loose')">{{ $t('宽松') }}</button>
          </span></div>
        <label class="tui-row"><span>{{ $t('显示行号') }}</span><input type="checkbox" :checked="ui.rowNumber" @change="set('rowNumber', $event.target.checked)"></label>
        <label class="tui-row"><span>{{ $t('长文本换行') }}</span><input type="checkbox" :checked="ui.wrapText" @change="set('wrapText', $event.target.checked)"></label>

        <div class="tui-group">{{ $t('文字与格式') }}</div>
        <div class="tui-row"><span>{{ $t('字体大小') }}</span>
          <span class="seg">
            <button v-for="n in [11, 12, 13, 14]" :key="n" :class="{ on: ui.fontSize === n }" @click="set('fontSize', n + 'px')">{{ n }}</button>
          </span></div>
        <label class="tui-row"><span>{{ $t('等宽字体') }}</span><input type="checkbox" :checked="ui.mono" @change="set('mono', $event.target.checked)"></label>
        <div class="tui-row"><span>NULL {{ $t('显示') }}</span>
          <span class="tui-null">
            <input class="lm-input tui-null-input" :value="ui.nullText" @change="set('nullText', $event.target.value)">
            <label class="tui-italic"><input type="checkbox" :checked="ui.nullItalic" @change="set('nullItalic', $event.target.checked)">{{ $t('斜体') }}</label>
          </span></div>
        <div class="tui-row"><span>{{ $t('空字符串显示') }}</span>
          <span class="seg">
            <button :class="{ on: ui.emptyMark === 'blank' }" @click="set('emptyMark', 'blank')">{{ $t('空白') }}</button>
            <button :class="{ on: ui.emptyMark === 'empty' }" @click="set('emptyMark', 'empty')">(empty)</button>
          </span></div>
        <label class="tui-row"><span>{{ $t('数字千分位') }}</span><input type="checkbox" :checked="ui.thousands" @change="set('thousands', $event.target.checked)"></label>
        <div class="tui-row"><span>{{ $t('数字对齐') }}</span>
          <span class="seg">
            <button :class="{ on: ui.numberAlign === 'auto' }" @click="set('numberAlign', 'auto')">{{ $t('自动') }}</button>
            <button :class="{ on: ui.numberAlign === 'left' }" @click="set('numberAlign', 'left')">{{ $t('左对齐') }}</button>
            <button :class="{ on: ui.numberAlign === 'right' }" @click="set('numberAlign', 'right')">{{ $t('右对齐') }}</button>
          </span></div>
        <div class="tui-row"><span>{{ $t('日期时间格式') }}</span>
          <select class="lm-input tui-select" :value="ui.dateFormat" @change="set('dateFormat', $event.target.value)">
            <option value="original">{{ $t('原样') }}</option>
            <option value="datetime">YYYY-MM-DD HH:mm:ss</option>
            <option value="date">YYYY-MM-DD</option>
            <option value="short">MM-DD HH:mm</option>
          </select></div>
        <div class="tui-row"><span>{{ $t('布尔显示') }}</span>
          <span class="seg">
            <button :class="{ on: ui.boolFormat === 'truefalse' }" @click="set('boolFormat', 'truefalse')">true/false</button>
            <button :class="{ on: ui.boolFormat === '10' }" @click="set('boolFormat', '10')">1/0</button>
            <button :class="{ on: ui.boolFormat === 'yesno' }" @click="set('boolFormat', 'yesno')">{{ $t('是/否') }}</button>
          </span></div>

        <div class="tui-group">{{ $t('列') }}</div>
        <label class="tui-row"><span>{{ $t('记住列宽（按表）') }}</span><input type="checkbox" :checked="ui.rememberWidths" @change="set('rememberWidths', $event.target.checked)"></label>
        <div class="tui-row"><span></span><button class="lm-btn ghost" @click="emit('reset-widths')">{{ $t('重置当前表列宽') }}</button></div>
        <template v-if="columns && columns.length">
          <div class="tui-row"><span>{{ $t('隐藏列') }}</span><button class="lm-btn ghost" @click="emit('show-all-columns')">{{ $t('全部显示') }}</button></div>
          <div class="tui-cols">
            <label v-for="c in columns" :key="c" class="tui-col">
              <input type="checkbox" :checked="!hidden.includes(c)" @change="emit('toggle-column', c, $event.target.checked)">
              <span>{{ c }}</span>
            </label>
          </div>
        </template>
      </div>
      <div class="tui-foot">
        <button class="lm-btn ghost" @click="reset">{{ $t('恢复默认') }}</button>
        <span class="muted">{{ scope === 'connection' ? $t('仅当前连接生效') : $t('作用于全部数据表格') }}</span>
      </div>
    </div>
  </span>
</template>

<script setup>
import { ref, computed, watch, onBeforeUnmount } from 'vue'
import { appSettings } from '../../api/app-settings.js'
import { resolveTableUi, effectiveTableUi, setTableUiValue, resetTableUi } from './table-ui.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  connId: { type: [String, Number], default: null },
  columns: { type: Array, default: null },   // 当前表列名（隐藏列选择器）
  hidden: { type: Array, default: () => [] },
})
const emit = defineEmits(['toggle-column', 'show-all-columns', 'reset-widths'])
const open = ref(false)
const scope = ref('global')
const ui = computed(() => scope.value === 'connection' && props.connId
  ? effectiveTableUi(props.connId) : resolveTableUi(appSettings))
const set = (field, value) => setTableUiValue(field, value, { scope: scope.value, connId: props.connId })
const reset = () => resetTableUi({ scope: scope.value, connId: props.connId })

function onDocClick() { open.value = false }
function onEsc(e) { if (e.key === 'Escape') open.value = false }
watch(open, v => {
  if (v) { addEventListener('click', onDocClick); addEventListener('keydown', onEsc) }
  else { removeEventListener('click', onDocClick); removeEventListener('keydown', onEsc) }
})
onBeforeUnmount(() => { removeEventListener('click', onDocClick); removeEventListener('keydown', onEsc) })
</script>

<style scoped>
.tui-wrap{position:relative;display:inline-flex}
.tui-pop{position:absolute;right:0;top:calc(100% + 6px);z-index:60;width:min(330px,calc(100vw - 24px));max-height:min(640px,calc(100vh - 96px));
  display:flex;flex-direction:column;background:var(--menu-bg,var(--surface));border:.5px solid var(--border-soft);
  border-radius:10px;box-shadow:var(--shadow-menu,0 8px 32px rgba(0,0,0,.18));color:var(--text);font-size:12px}
.tui-head{display:flex;align-items:center;justify-content:space-between;padding:12px 14px 8px}
.tui-body{overflow-y:auto;padding:0 14px 10px;scrollbar-width:none}
.tui-body::-webkit-scrollbar{display:none}
.tui-group{font-size:11px;color:var(--muted);margin:12px 0 4px}
.tui-row{display:flex;align-items:center;justify-content:space-between;gap:10px;min-height:30px;cursor:default}
.tui-row>span:first-child{color:var(--text-2,var(--text))}
.tui-row input[type=checkbox]{width:15px;height:15px;accent-color:var(--primary);cursor:pointer}
.seg{display:inline-flex;height:24px;border:1px solid var(--input-border,var(--border-soft));border-radius:4px;background:var(--input-bg,var(--surface));overflow:hidden}
.seg button{padding:0 9px;font-size:11px;color:var(--muted);background:transparent;border:none;cursor:pointer;white-space:nowrap}
.seg button.on{background:var(--primary);color:#fff}
.tui-null{display:inline-flex;align-items:center;gap:8px}
.tui-null-input{width:76px;height:24px;padding:0 6px;font-size:12px}
.tui-italic{display:inline-flex;align-items:center;gap:4px;color:var(--muted)}
.tui-select{height:24px;font-size:11px;max-width:170px}
.tui-cols{max-height:150px;overflow-y:auto;border:.5px solid var(--border-soft);border-radius:6px;padding:4px 8px}
.tui-col{display:flex;align-items:center;gap:7px;min-height:24px;cursor:pointer}
.tui-col span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.tui-foot{display:flex;align-items:center;justify-content:space-between;padding:9px 14px;border-top:.5px solid var(--border-soft)}
.muted{color:var(--muted);font-size:11px}
</style>
