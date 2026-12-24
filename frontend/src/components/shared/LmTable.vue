<template>
  <!-- 无插槽：Canvas 网格（虚拟滚动）；带 cell-* 插槽（按钮/图标/复选框等 DOM 内容）
       无法在 Canvas 里绘制，保留原 DOM 表格。现存插槽用法：CompoundTablesList 结构页、
       SshConfigEditor 隧道、SshCopyIdDialog、SshPasswordPairChoice、
       SshPrivateKeyChoice、SshTunnelConfigEditor。 -->
  <CanvasGrid v-if="!hasCellSlots" class="lm-table-canvas" :columns="columns" :rows="rows"
              :selectable="selectable" :sort-icon-mode="sortIconMode"
              @row-click="(r, i, e, ci) => emit('row-click', r, i, e, ci)"
              @row-dblclick="(r, i, e, ci) => emit('row-dblclick', r, i, e, ci)"
              @row-contextmenu="(r, i, e, ci) => emit('row-contextmenu', r, i, e, ci)"
              @selection="idx => emit('selection', idx)" />
  <div v-else class="lm-table-wrap">
    <table class="lm-table">
      <thead><tr><th v-if="selectable" style="width:34px"><input type="checkbox" @change="toggleAll"></th>
        <th v-for="c in columns" :key="c.key" :style="{width:c.width}">{{ $t(c.title || '') }}</th></tr></thead>
      <tbody>
        <tr v-for="(r,i) in rows" :key="i" :class="{sel:selected.has(i)}" @click="rowClick(r,i)" @dblclick="$emit('row-dblclick',r)" @contextmenu.prevent="$emit('row-contextmenu',r,i,$event)">
          <td v-if="selectable"><input type="checkbox" :checked="selected.has(i)" @click.stop="toggle(i)"></td>
          <td v-for="c in columns" :key="c.key"><slot :name="'cell-'+c.key" :row="r"><span v-if="r[c.key]==null" class="null-cell">NULL</span><template v-else>{{ r[c.key] }}</template></slot></td>
        </tr>
        <tr v-if="!rows.length"><td :colspan="columns.length+1" class="empty">{{ $t('暂无数据') }}</td></tr>
      </tbody>
    </table>
  </div>
</template>
<script setup>
import { ref, computed, useSlots } from 'vue'
import CanvasGrid from './CanvasGrid.vue'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ columns:{type:Array,required:true}, rows:{type:Array,default:()=>[]},
  selectable:Boolean, sortIconMode:{type:String,default:'sorted'} })
const emit = defineEmits(['row-click','row-dblclick','selection','row-contextmenu'])
const slots = useSlots()
const hasCellSlots = computed(() => Object.keys(slots).some(k => k.startsWith('cell-')))
const selected = ref(new Set())
function toggle(i){ selected.value.has(i)?selected.value.delete(i):selected.value.add(i); selected.value=new Set(selected.value); emit('selection',[...selected.value]) }
function toggleAll(e){ selected.value = e.target.checked ? new Set(props.rows.map((_,i)=>i)) : new Set(); emit('selection',[...selected.value]) }
function rowClick(r,i){ emit('row-click',r,i) }
</script>
<style scoped>
.lm-table-canvas{border:.5px solid var(--border-soft);border-radius:4px;overflow:hidden;min-height:61px}
.lm-table-wrap{overflow:auto;border:1px solid var(--border-soft);border-radius:4px;background:var(--surface)}
.lm-table{width:100%;border-collapse:collapse;font-size:var(--result-font-size,12px)}
.lm-table th{text-align:left;height:30px;padding:2px 6px;background:var(--th-bg);color:var(--text-2);font-weight:500;border-bottom:1px solid var(--border-soft);white-space:nowrap;position:sticky;top:0}
.lm-table td{height:30px;padding:0 6px;border-bottom:1px solid var(--border-soft);white-space:nowrap}
.lm-table tbody tr{transition:background-color .2s var(--ease),color .2s var(--ease)}.lm-table tbody tr:nth-child(even):not(.sel){background:var(--tr-striped)}
.lm-table tbody tr.sel{background:var(--selected-list);color:var(--selected-font)}
.empty{text-align:center;color:var(--muted);padding:26px!important}
</style>
