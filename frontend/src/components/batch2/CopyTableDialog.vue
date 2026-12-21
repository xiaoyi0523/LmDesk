<template>

<HxDialog ref="dlg" :title="$t('复制表')" :width="640" :preview="preview" @close="$emit('close')">
  <template v-if="step==='begin'">
    <div style="padding:0 4px">
      <div class="target-row">
        <HxField :label="$t('源表')"><select v-model="form.source" class="hx-input full"><option v-for="t in tables" :key="t.name" :value="t.name">{{ t.name }}（{{ t.comment }}）</option></select></HxField>
        <HxField :label="$t('目标表名')"><input v-model="form.target" class="hx-input mono"></HxField>
        <HxField :label="$t('目标连接')"><select v-model="form.conn" class="hx-input full"><option value="订单库 MySQL">{{ $t('订单库 MySQL') }}</option><option value="测试 MySQL">{{ $t('测试 MySQL') }}</option><option>ERP SQLServer</option></select></HxField>
        <HxField :label="$t('目标数据库')"><select v-model="form.db" class="hx-input full"><option>order_db</option><option>user_db</option><option>report_db</option></select></HxField>
      </div>
      <div class="checks" style="margin-top:4px">
        <label><input type="checkbox" v-model="form.struct">{{ $t('表结构') }}</label>
        <label><input type="checkbox" v-model="form.data">{{ $t('表数据') }}</label>
        <label><input type="checkbox" v-model="form.indexes">{{ $t('索引') }}</label>
        <label><input type="checkbox" v-model="form.triggers">{{ $t('触发器') }}</label>
        <label><input type="checkbox" v-model="form.dropIfExists">{{ $t('目标存在时先删除') }}</label>
      </div>
      <p class="small-note">{{ $t('预计传输') }} {{ form.data ? $t('982,310 行 · 约 482 MB') : $t('仅结构') }}{{ $t('，传输过程中可随时中断。') }}</p>
    </div>
  </template>
  <template v-else>
    <div style="display:flex;align-items:center;gap:12px;margin-bottom:10px">
      <b>{{ done ? $t('传输完成') : $t('正在传输…') }}</b><span class="muted">{{ $t('耗时 {0} 秒', [elapsed]) }}</span><span style="flex:1"></span>
      <span class="mono">{{ progress }}%</span>
    </div>
    <div class="bar" style="height:9px"><i :style="{width:progress+'%'}"></i></div>
    <div class="log" style="margin-top:12px">{{ logText }}</div>
  </template>
  <template #footer>
    <button class="hx-btn" @click="$refs.dlg.close()">{{ step==='begin' ? $t('取消') : (done ? $t('完成') : $t('中断传输')) }}</button>
    <button v-if="step==='begin'" class="hx-btn primary" @click="start"><v-icon size="15">mdi-content-copy</v-icon>{{ $t('开始复制') }}</button>
  </template>
</HxDialog>
</template>
<script setup>

import { ref, reactive, computed } from 'vue'
import HxDialog from '../shared/HxDialog.vue'
import HxField from '../shared/HxField.vue'

import { tables } from '../../mock/data.js'
import { t as $t } from '../../locales/index.js'
defineProps({ asset:{type:Object,default:null}, preview:{type:Boolean,default:false} })
defineEmits(['close'])
const step=ref('begin'); const progress=ref(0); const done=ref(false); const elapsed=ref(0)
const form=reactive({source:'orders',target:'orders_copy',conn:$t('订单库 MySQL'),db:'order_db',struct:true,data:true,indexes:true,triggers:false,dropIfExists:false})
const logText=computed(()=>[
 $t('[开始] 复制表 {0} → {1}.{2}', [form.source, form.db, form.target]),
 form.struct?$t('[结构] CREATE TABLE 已执行'):'',
 form.indexes?$t('[索引] 3 个索引已创建'):'',
 form.data?$t('[数据] 已传输 {0} / 982,310 行', [Math.round(982310*progress.value/100).toLocaleString()]):'',
 done.value?$t('[完成] 全部传输完成'):''].filter(Boolean).join('\n'))
let timer=null
function start(){ step.value='run'; progress.value=0; done.value=false; elapsed.value=0
  timer=setInterval(()=>{ progress.value=Math.min(100,progress.value+9); elapsed.value++
    if(progress.value>=100){ done.value=true; clearInterval(timer) } },220) }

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

.target-row{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:0 12px}
</style>
