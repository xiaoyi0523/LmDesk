<template>

<HxDialog ref="dlg" :title="$t('删除表确认')" :width="520" :preview="preview" @close="$emit('close')">
  <div class="del-nav">
    <v-icon size="16" color="#E48E00">mdi-database</v-icon><span>{{ $t('订单库 MySQL') }}</span>
    <v-icon size="14" color="var(--muted)">mdi-slash-forward</v-icon>
    <v-icon size="16" color="#E48E00">mdi-database-outline</v-icon><span>order_db</span>
    <v-icon size="14" color="var(--muted)">mdi-slash-forward</v-icon>
    <v-icon size="16" color="#E48E00">mdi-table</v-icon><b>orders</b>
    <span class="hx-tag" style="color:var(--danger);border-color:rgba(214,69,69,.4)">{{ $t('生产环境') }}</span>
  </div>
  <div class="msg warn" style="margin:14px 0">
    <v-icon size="16" style="vertical-align:-3px">mdi-alert-outline</v-icon> {{ $t('即将删除表') }} <b class="mono">orders</b>{{ $t('（982,310 行 · 482 MB），此操作不可恢复。建议先备份或改名保留。') }} </div>
  <div class="checks" style="margin-bottom:12px">
    <label><input type="radio" v-model="mode" value="drop">{{ $t('直接删除（DROP TABLE）') }}</label>
    <label><input type="radio" v-model="mode" value="rename">{{ $t('改名保留（RENAME TO orders_bak_20261220）') }}</label>
    <label><input type="radio" v-model="mode" value="truncate">{{ $t('仅清空数据（TRUNCATE）') }}</label>
  </div>
  <HxField :label="$t('输入表名确认')" :hint="$t('请输入 orders 以启用删除按钮')">
    <input v-model="confirmText" class="hx-input mono" placeholder="orders"></HxField>
  <div v-if="msg" class="msg ok">{{ msg }}</div>
  <template #footer>
    <button class="hx-btn" @click="$refs.dlg.close()">{{ $t('取消') }}</button>
    <button class="hx-btn danger" :disabled="confirmText!=='orders'" @click="msg=$t('已执行：')+sqlText">{{ $t('确定删除') }}</button>
  </template>
</HxDialog>
</template>
<script setup>

import { ref, reactive, computed } from 'vue'
import HxDialog from '../shared/HxDialog.vue'
import HxField from '../shared/HxField.vue'
import { t as $t } from '../../locales/index.js'
defineProps({ asset:{type:Object,default:null}, preview:{type:Boolean,default:false} })
defineEmits(['close'])
const mode=ref('drop'); const confirmText=ref(''); const msg=ref('')
const sqlText=computed(()=>({drop:'DROP TABLE `orders`;',rename:'RENAME TABLE `orders` TO `orders_bak_20261220`;',truncate:'TRUNCATE TABLE `orders`;'}[mode.value]))

</script>
<style scoped>

.root{height:100%;min-height:0;display:flex;flex-direction:column;background:var(--surface);color:var(--text);font-size:12.5px}
.toolbar{flex:none;display:flex;align-items:center;gap:6px;padding:6px 10px;border-bottom:1px solid var(--border-soft);flex-wrap:wrap}
.toolbar .sp{flex:1}.vline{width:1px;height:18px;background:var(--border);opacity:.55;margin:0 4px}
.search{position:relative;width:190px}.search input{height:26px;padding-left:26px}.search .v-icon{position:absolute;left:6px;top:5px;color:var(--muted)}
.tabs{display:flex;gap:2px;padding:0 10px;border-bottom:1px solid var(--border-soft);flex:none;overflow-x:auto}
.tabs button{padding:7px 12px;color:var(--muted);border-bottom:2px solid transparent;margin-bottom:-1px;white-space:nowrap;display:inline-flex;gap:5px;align-items:center}
.tabs button.on{color:var(--text);border-bottom-color:var(--text);font-weight:600}
.body{flex:1;min-height:0;display:flex}
.tree{width:228px;flex:none;border-right:1px solid var(--border-soft);overflow:auto;padding:6px;background:var(--surface)}
.tree-h{font-weight:600;padding:4px 8px;display:flex;align-items:center;gap:6px}
.node{display:flex;align-items:center;gap:6px;padding:4.5px 8px;border-radius:6px;cursor:pointer;white-space:nowrap}
.node:hover{background:var(--hover)}.node.on{background:var(--primary-soft)}
.node .cnt{margin-left:auto;color:var(--muted);font-size:11px}
.main{flex:1;min-width:0;min-height:0;display:flex;flex-direction:column}
.grid-wrap{flex:1;min-height:0;overflow:auto}
table.grid{width:100%;border-collapse:collapse;font-size:12.5px}
table.grid th{text-align:left;padding:7px 10px;background:var(--surface-2);color:var(--muted);font-weight:500;border-bottom:1px solid var(--border-soft);white-space:nowrap;position:sticky;top:0;z-index:1}
table.grid td{padding:6.5px 10px;border-bottom:1px solid var(--border-soft);white-space:nowrap}
table.grid tbody tr{cursor:pointer}table.grid tbody tr{transition:background-color .2s var(--ease),color .2s var(--ease)}table.grid tbody tr:nth-child(even):not(.sel){background:var(--tr-striped)}table.grid tbody tr.sel{background:var(--primary-soft)}
.statusbar{flex:none;display:flex;gap:16px;align-items:center;padding:5px 12px;border-top:1px solid var(--border-soft);color:var(--muted);font-size:11.5px;flex-wrap:wrap}
.editor-wrap{flex:1;min-height:120px;display:flex;background:var(--editor);overflow:hidden}
.gutter{flex:none;width:44px;padding:10px 8px 10px 0;text-align:right;color:var(--muted);font-family:ui-monospace,Menlo,monospace;font-size:12px;line-height:1.65;border-right:1px solid var(--border-soft);user-select:none;overflow:hidden}
textarea.code{flex:1;min-width:0;border:0;outline:none;resize:none;padding:10px 12px;background:transparent;color:var(--text);font-family:ui-monospace,Menlo,Consolas,monospace;font-size:12.5px;line-height:1.65}
.split{flex:1;min-height:0;display:flex;flex-direction:column}
.pane-h{flex:none;display:flex;align-items:center;gap:8px;padding:6px 12px;border-top:1px solid var(--border-soft);border-bottom:1px solid var(--border-soft);background:var(--surface-2);font-weight:550}
.form-grid{display:grid;grid-template-columns:1fr 1fr;gap:0 16px}
.checks{display:flex;flex-wrap:wrap;gap:8px 22px;padding:4px 0}
.checks label,.radio-row label{display:inline-flex;align-items:center;gap:6px;cursor:pointer}
.radio-row{display:flex;gap:20px;padding:4px 0}
.foot{display:flex;justify-content:flex-end;gap:8px;align-items:center}
.msg{padding:8px 12px;border-radius:6px;background:var(--surface-2);border:1px solid var(--border-soft);font-size:12px}
.msg.ok{color:var(--success);border-color:rgba(46,158,91,.4)}
.msg.warn{color:var(--danger);border-color:rgba(214,69,69,.4);background:rgba(214,69,69,.06)}
.bar{height:7px;border-radius:4px;background:var(--surface-2);overflow:hidden}.bar i{display:block;height:100%;background:var(--primary);border-radius:4px}
.log{font-family:ui-monospace,Menlo,monospace;font-size:12px;line-height:1.7;padding:10px 12px;background:var(--surface-2);border:1px solid var(--border-soft);border-radius:8px;max-height:220px;overflow:auto;white-space:pre-wrap}
.seg{display:inline-flex;border:1px solid var(--border-soft);border-radius:6px;overflow:hidden}
.seg button{padding:4px 11px;color:var(--muted);background:var(--surface-2)}
.seg button.on{background:var(--primary);color:#fff}
select.hx-input{width:auto;min-width:130px}
select.hx-input.full{width:100%}
.small-note{color:var(--muted);font-size:11.5px;line-height:1.6}

.del-nav{display:flex;flex-wrap:wrap;align-items:center;gap:6px;font-size:12.5px;padding:10px 12px;background:var(--surface-2);border:1px solid var(--border-soft);border-radius:8px}
</style>
