<template>

<div class="root">
  <div class="toolbar">
    <v-icon size="18" color="#C74634">mdi-database-cog</v-icon><b>{{ asset?.name || 'ERP SQLServer' }}</b>
    <span class="lm-tag">{{ asset?.host || '192.168.1.10' }}:{{ asset?.port || '' }}</span>
    <span class="vline"></span>
    <button class="lm-btn" @click="tab=$t('查询')"><v-icon size="15">mdi-console-line</v-icon>{{ $t('新建查询') }}</button>
    <button class="lm-btn" @click="openDesigner('')"><v-icon size="15">mdi-table-plus</v-icon>{{ $t('新建表') }}</button>
    <button class="lm-btn" @click="refresh"><v-icon size="15">mdi-refresh</v-icon>{{ $t('刷新') }}</button><button class="lm-btn" @click="showSync=true"><v-icon size="15">mdi-table-sync</v-icon>{{ $t('数据同步') }}</button><button class="lm-btn" @click="tab=$t('查询历史')"><v-icon size="15">mdi-history</v-icon>{{ $t('查询历史') }}</button>
    <span class="sp"></span>
    <div class="search"><v-icon size="15">mdi-magnify</v-icon><input v-model="kw" class="lm-input" :placeholder="$t('搜索表 / 对象')"></div>
    <button class="lm-icon-btn" :title="$t('导出')" @click="openTransfer('export','table')"><v-icon size="16">mdi-export</v-icon></button>
    <button class="lm-icon-btn" :title="$t('设置')" @click="goSettings"><v-icon size="16">mdi-cog-outline</v-icon></button>
  </div>
  <div class="tabs"><button v-for="t in tabs" :key="t" :class="{on:tab===t}" @click="openTab(t)">{{ t }}</button></div>
  <div v-if="real&&connErr" class="msg warn" style="margin:8px 12px 0">{{ $t('连接失败：{0}', [connErr]) }}<button class="lm-btn ghost" @click="connectReal">{{ $t('重试') }}</button></div>
  <div v-if="designerMsg" class="msg warn" style="margin:8px 12px 0">{{ designerMsg }}<button class="lm-btn ghost" @click="designerMsg=''">{{ $t('关闭') }}</button></div>
  <div v-if="real&&connecting" class="msg" style="margin:8px 12px 0">{{ $t('正在连接并加载元数据…') }}</div>

  <div class="body">
    <aside class="tree">
<div class="tree-h"><v-icon size="16" color="#C74634">mdi-database-cog</v-icon>{{ $t('数据库') }}</div>
<template v-for="d in dbs" :key="d">
  <div class="node" :class="{on:db===d}" @click="pickDb(d)"><v-icon size="15">{{ db===d?'mdi-chevron-down':'mdi-chevron-right' }}</v-icon><v-icon size="15" color="#C74634">mdi-database-outline</v-icon>{{ d }}</div>
  <template v-if="db===d">
    <div class="node" style="padding-left:34px"><v-icon size="15">mdi-chevron-down</v-icon><v-icon size="15" color="#888">mdi-folder-outline</v-icon>{{ real?(sel?.schema&&sel.schema!=='—'?sel.schema:'dbo'):'dbo' }}<span class="cnt">{{ $t('模式') }}</span></div>
    <div v-for="c in cats" :key="c.label" class="node" style="padding-left:52px" @click="openTab(c.tab)"><v-icon size="15" :color="c.color">{{ c.icon }}</v-icon>{{ c.label }}<span class="cnt">{{ c.count }}</span></div>
  </template>
</template>
<div class="tree-h" style="margin-top:10px"><v-icon size="16">mdi-shield-account-outline</v-icon>{{ $t('安全性') }}</div>
<div class="node" style="padding-left:26px" @click="openTab($t('账号'))"><v-icon size="15">mdi-account-outline</v-icon>{{ $t('登录名') }}<span class="cnt">5</span></div>
<div v-if="!real" class="node" style="padding-left:26px"><v-icon size="15">mdi-account-group-outline</v-icon>{{ $t('服务器角色') }}</div>
</aside>
    <section class="main">
      <template v-if="tab===$t('表') || tab===$t('对象')">
        <div class="toolbar" style="border-bottom:1px solid var(--border-soft)">
          <span class="muted">{{ $t('共 {0} 张表', [filtered.length]) }}</span><span class="vline"></span>
          <button class="lm-btn ghost" @click="openData()"><v-icon size="14">mdi-table-eye</v-icon>{{ $t('打开数据') }}</button><button v-if="real" class="lm-btn ghost" @click="openTab($t('索引'))"><v-icon size="14">mdi-sort-variant</v-icon>{{ $t('索引') }}</button>
          <button class="lm-btn ghost" @click="openTransfer('export','table')"><v-icon size="14">mdi-export</v-icon>{{ $t('导出') }}</button>
          <button class="lm-btn ghost" @click="openTransfer('import','csv')"><v-icon size="14">mdi-import</v-icon>{{ $t('导入') }}</button>
          <button class="lm-btn ghost" @click="openDesignerSel"><v-icon size="14">mdi-pencil-outline</v-icon>{{ $t('设计表') }}</button>
          <button class="lm-btn ghost" @click="openDlg2('CopyTableDialog')"><v-icon size="14">mdi-content-copy</v-icon>{{ $t('复制表') }}</button>
          <button class="lm-btn ghost" style="color:var(--danger)" @click="openDlg2('DelTableConfirm')"><v-icon size="14">mdi-delete-outline</v-icon>{{ $t('删除') }}</button>
          <span class="sp"></span><span class="muted" v-if="sel">{{ $t('已选：{0}', [sel.name]) }}</span>
        </div>
        <div class="grid-wrap"><table class="grid"><thead><tr><th style="width:34px"><input type="checkbox" @change="toggleAll"></th>
          <th v-for="c in columns" :key="c.key">{{ c.title }}</th></tr></thead>
          <tbody><tr v-for="r in filtered" :key="r.name" :class="{sel:sel&&sel.name===r.name}" @click="pickTable(r)" @dblclick="openData(r)" @contextmenu.prevent="openCtx($event, r)">
            <td><input type="checkbox" :checked="checked.has(r.name)" @click.stop="toggle(r.name)"></td>
            <td v-for="c in columns" :key="c.key"><template v-if="c.key==='name'"><v-icon size="15" color="#C74634" style="vertical-align:-3px;margin-right:5px">mdi-table</v-icon><b>{{ r.name }}</b></template><template v-else>{{ r[c.key] }}</template></td>
          </tr></tbody></table></div>
      </template>
      <template v-else-if="tab===$t('查询')">
        <div class="toolbar"><button class="lm-btn primary" @click="run"><v-icon size="15">mdi-play</v-icon>{{ $t('运行') }} <span class="hotkey">({{ hotkeyLabel('executeQuery') }})</span></button>
          <button class="lm-btn" @click="stopQuery"><v-icon size="15">mdi-stop-circle-outline</v-icon>{{ $t('停止') }}</button>
          <button class="lm-btn" @click="formatSql"><v-icon size="15">mdi-format-align-left</v-icon>{{ $t('格式化') }}</button>
          <button class="lm-btn" @click="saveQuery"><v-icon size="15">mdi-content-save-outline</v-icon>{{ $t('保存查询') }} <span class="hotkey">({{ hotkeyLabel('saveQuery') }})</span></button>
          <span class="vline"></span><select v-model="db" class="lm-input" @change="pickDb(db)"><option v-for="d in dbs" :key="d">{{ d }}</option></select>
          <span class="sp"></span><span class="muted">{{ runMsg }}</span></div>
        <div class="split">
          <div class="editor-wrap" style="flex:1.1"><div class="gutter"><div v-for="i in lines" :key="i">{{ i }}</div></div>
            <textarea ref="sqlEditor" v-model="sql" class="code" spellcheck="false" @input="complete.refresh" @keydown="complete.onKeydown" @blur="complete.close"></textarea><div v-if="complete.open.value" class="sql-complete" :style="complete.style.value"><div v-for="(it,i) in complete.items.value" :key="it.kind+it.label" class="sc-item" :class="{on:i===complete.index.value}" @mousedown.prevent="complete.accept(i)"><span>{{ it.label }}</span><span class="sc-kind">{{ it.detail }}</span></div></div></div>
          <div class="pane-h"><v-icon size="15">mdi-table</v-icon>{{ $t('结果') }} <span class="muted" style="font-weight:400">{{ resultRows.length }} {{ $t('行') }}{{ real?'':$t(' · 耗时 12 ms') }}</span>
            <span style="flex:1"></span><button class="lm-btn ghost" @click="openTransfer('export','query')">{{ $t('导出结果') }}</button></div>
          <div class="grid-wrap" style="flex:1"><table class="grid result-grid"><thead><tr><th v-for="(c,ci) in resultCols" :key="ci">{{ c }}</th></tr></thead>
            <tbody><tr v-for="(r,i) in resultRows" :key="i"><td v-for="(c,ci) in resultCols" :key="ci" class="mono" :class="{'null-italic':r[ci]==null}">{{ fmtCell(r[ci]) }}</td></tr></tbody></table></div>
        </div>
      </template>
      <template v-else-if="tab===$t('数据')">
        <div class="toolbar"><v-icon size="16" color="#C74634">mdi-table</v-icon><b>{{ sel?.name || 'orders' }}</b><span class="muted">{{ sel?.comment || '' }}</span>
          <span class="vline"></span><button class="lm-btn ghost" @click="addRow"><v-icon size="14">mdi-plus</v-icon>{{ $t('新增行') }}</button>
          <button class="lm-btn ghost" @click="delRow"><v-icon size="14">mdi-minus</v-icon>{{ $t('删除行') }}</button>
          <template v-if="draft"><button class="lm-btn primary" @click="saveDraft">{{ $t('保存新行') }}</button><button class="lm-btn" @click="draft=null">{{ $t('取消') }}</button></template>
          <button class="lm-btn ghost" @click="refreshData"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button>
          <button class="lm-btn ghost" @click="openTransfer('export','table')"><v-icon size="14">mdi-export</v-icon>{{ $t('导出') }}</button>
          <button class="lm-btn ghost" @click="openTransfer('import','csv')"><v-icon size="14">mdi-import</v-icon>{{ $t('导入') }}</button>
          <span class="sp"></span>
          <template v-if="real"><span class="muted" v-if="loading">{{ $t('加载中…') }}</span>
            <button class="lm-btn ghost" :disabled="page<=1||loading" @click="loadPage(page-1)">{{ $t('上一页') }}</button>
            <span class="muted">{{ $t('第 {0} / {1} 页 · 共 {2} 行', [page, totalPages, total]) }}</span>
            <button class="lm-btn ghost" :disabled="page>=totalPages||loading" @click="loadPage(page+1)">{{ $t('下一页') }}</button>
            <select v-model.number="pageSize" class="lm-input" style="width:auto" @change="loadPage(1)"><option :value="20">{{ $t('20/页') }}</option><option :value="50">{{ $t('50/页') }}</option><option :value="100">{{ $t('100/页') }}</option><option :value="200">{{ $t('200/页') }}</option></select></template>
          <span v-else class="muted">{{ $t('第 1 页 / 共 98231 页 · 每页 100 行') }}</span></div>
        <div class="grid-wrap"><table class="grid result-grid"><thead><tr><th style="width:40px">#</th><th v-for="(c,ci) in dataCols" :key="ci">{{ c }}</th></tr></thead>
          <tbody>
          <tr v-if="draft"><td class="muted">{{ $t('新') }}</td><td v-for="(c,ci) in dataCols" :key="ci"><input v-model="draft[ci]" class="lm-input" style="height:24px;min-width:90px" :placeholder="c + $t('（留空用默认值）')"></td></tr>
          <tr v-for="(r,i) in dataRows" :key="i" :class="{sel:selData===i}" @click="selData=i">
            <td class="muted">{{ (page-1)*pageSize+i+1 }}</td>
            <td v-for="(c,ci) in dataCols" :key="ci" class="mono" :class="{'null-italic':r[ci]==null}" :title="real?$t('双击编辑（清空保存为 NULL）'):''" @dblclick="startEdit(i,ci)"><input v-if="editing&&editing.r===i&&editing.c===ci" v-model="editing.val" class="lm-input" style="height:24px;min-width:90px" autofocus @click.stop @keyup.enter="saveEdit" @keyup.esc="editing=null" @blur="saveEdit"><template v-else>{{ fmtCell(r[ci]) }}</template></td>
          </tr></tbody></table></div>
        <div class="statusbar"><span class="mono">{{ real ? dataSql : 'SELECT * FROM ' + (sel?.name || 'orders') + ' LIMIT 100' }}</span><span v-if="dataMsg" style="margin-left:12px;color:var(--danger)">{{ dataMsg }}</span></div>
      </template>
      
 <template v-else-if="tab===$t('实时信息')">
   <template v-if="real">
   <div class="toolbar"><b>{{ $t('实时信息') }}</b><button class="lm-btn ghost" :disabled="infoSets.realtime?.loading" @click="loadInfo('realtime')"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button><span class="muted" v-if="infoSets.realtime?.loading">{{ $t('加载中…') }}</span></div>
   <div v-if="infoSets.realtime?.err" class="msg warn" style="margin:12px">{{ $t('加载失败：{0}', [infoSets.realtime.err]) }}</div>
   <div v-else style="flex:1;min-height:0;overflow:auto">
     <template v-for="(s,si) in (infoSets.realtime?.sets||[])" :key="si">
       <div class="pane-h" v-if="(infoSets.realtime.sets||[]).length>1">{{ $t('结果集 {0} · {1} 行', [si+1, (s.rows||[]).length]) }}</div>
       <div class="grid-wrap" style="flex:none;overflow:auto"><table class="grid result-grid"><thead><tr><th v-for="(c,ci) in (s.columns||[])" :key="ci">{{ c }}</th></tr></thead>
       <tbody><tr v-for="(r,i) in (s.rows||[])" :key="i"><td v-for="(c,ci) in (s.columns||[])" :key="ci" class="mono" :class="{'null-italic':(Array.isArray(r)?r[ci]:r?.[c])==null}">{{ fmtCell(Array.isArray(r)?r[ci]:r?.[c]) }}</td></tr></tbody></table></div>
       <div v-if="!(s.rows||[]).length" class="muted" style="margin:12px">{{ $t('无数据') }}</div>
     </template>
     <div v-if="!infoSets.realtime?.loading && !(infoSets.realtime?.sets||[]).length" class="muted" style="margin:12px">{{ $t('暂无数据，点击刷新加载') }}</div>
   </div>
 </template>
   <div v-if="!real" style="padding:16px;overflow:auto"><div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:12px">
     <div v-for="m in metrics" :key="m.label" class="lm-card" style="padding:14px 16px">
       <div class="muted" style="display:flex;gap:6px;align-items:center"><v-icon size="16">{{m.icon}}</v-icon>{{m.label}}</div>
       <div style="font-size:23px;font-weight:650;margin:5px 0">{{m.value}}<span class="muted" style="font-size:12px;font-weight:400"> {{m.unit}}</span></div>
       <div class="bar"><i :style="{width:m.percent+'%'}"></i></div><div class="small-note" style="margin-top:6px">{{m.sub}}</div></div>
   </div></div>
 </template>
 <template v-else-if="tab===$t('账号')">
   <template v-if="real">
   <div class="toolbar"><b>{{ $t('账号') }}</b><button class="lm-btn ghost" :disabled="infoSets.users?.loading" @click="loadInfo('users')"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button><span class="muted" v-if="infoSets.users?.loading">{{ $t('加载中…') }}</span></div>
   <div v-if="infoSets.users?.err" class="msg warn" style="margin:12px">{{ $t('加载失败：{0}', [infoSets.users.err]) }}</div>
   <div v-else style="flex:1;min-height:0;overflow:auto">
     <template v-for="(s,si) in (infoSets.users?.sets||[])" :key="si">
       <div class="pane-h" v-if="(infoSets.users.sets||[]).length>1">{{ $t('结果集 {0} · {1} 行', [si+1, (s.rows||[]).length]) }}</div>
       <div class="grid-wrap" style="flex:none;overflow:auto"><table class="grid result-grid"><thead><tr><th v-for="(c,ci) in (s.columns||[])" :key="ci">{{ c }}</th></tr></thead>
       <tbody><tr v-for="(r,i) in (s.rows||[])" :key="i"><td v-for="(c,ci) in (s.columns||[])" :key="ci" class="mono" :class="{'null-italic':(Array.isArray(r)?r[ci]:r?.[c])==null}">{{ fmtCell(Array.isArray(r)?r[ci]:r?.[c]) }}</td></tr></tbody></table></div>
       <div v-if="!(s.rows||[]).length" class="muted" style="margin:12px">{{ $t('无数据') }}</div>
     </template>
     <div v-if="!infoSets.users?.loading && !(infoSets.users?.sets||[]).length" class="muted" style="margin:12px">{{ $t('暂无数据，点击刷新加载') }}</div>
   </div>
 </template>
   <div v-if="!real" class="toolbar"><button class="lm-btn primary" @click="fillSql(&quot;CREATE LOGIN new_user WITH PASSWORD = 'Change_Me_123!';&quot;,$t('已填入建登录名语句，改好后点运行'))"><v-icon size="15">mdi-account-plus-outline</v-icon>{{ $t('新建登录名') }}</button><span class="muted">{{ $t('共 5 个登录名') }}</span></div>
   <div v-if="!real" class="grid-wrap"><table class="grid"><thead><tr><th>{{ $t('登录名') }}</th><th>{{ $t('类型') }}</th><th>{{ $t('默认数据库') }}</th><th>{{ $t('服务器角色') }}</th><th>{{ $t('禁用') }}</th><th>{{ $t('操作') }}</th></tr></thead>
   <tbody><tr v-for="a in accounts" :key="a.name"><td><b>{{a.name}}</b></td><td>{{a.type}}</td><td>{{a.db}}</td><td>{{a.role}}</td><td>{{a.disabled}}</td><td><button class="lm-btn ghost" @click="fillSql(`SELECT * FROM sys.server_principals WHERE name = '${a.name}';`,$t('已填入查看语句，点运行查看'))">{{ $t('编辑') }}</button><button class="lm-btn ghost" style="color:var(--danger)" @click="fillSql(`DROP LOGIN [${a.name}];`,$t('已填入删除登录名语句，确认后点运行'))">{{ $t('删除') }}</button></td></tr></tbody></table></div>
 </template>
 <template v-else-if="tab===$t('索引')">
   <template v-if="real">
   <div class="toolbar"><b>{{ $t('索引{0}', [sel ? ' · ' + sel.name : '']) }}</b><button class="lm-btn ghost" :disabled="infoSets.indexes?.loading" @click="loadInfo('indexes')"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button><span class="muted" v-if="infoSets.indexes?.loading">{{ $t('加载中…') }}</span></div>
   <div v-if="infoSets.indexes?.err" class="msg warn" style="margin:12px">{{ $t('加载失败：{0}', [infoSets.indexes.err]) }}</div>
   <div v-else style="flex:1;min-height:0;overflow:auto">
     <template v-for="(s,si) in (infoSets.indexes?.sets||[])" :key="si">
       <div class="pane-h" v-if="(infoSets.indexes.sets||[]).length>1">{{ $t('结果集 {0} · {1} 行', [si+1, (s.rows||[]).length]) }}</div>
       <div class="grid-wrap" style="flex:none;overflow:auto"><table class="grid result-grid"><thead><tr><th v-for="(c,ci) in (s.columns||[])" :key="ci">{{ c }}</th></tr></thead>
       <tbody><tr v-for="(r,i) in (s.rows||[])" :key="i"><td v-for="(c,ci) in (s.columns||[])" :key="ci" class="mono" :class="{'null-italic':(Array.isArray(r)?r[ci]:r?.[c])==null}">{{ fmtCell(Array.isArray(r)?r[ci]:r?.[c]) }}</td></tr></tbody></table></div>
       <div v-if="!(s.rows||[]).length" class="muted" style="margin:12px">{{ $t('无数据') }}</div>
     </template>
     <div v-if="!infoSets.indexes?.loading && !(infoSets.indexes?.sets||[]).length" class="muted" style="margin:12px">{{ $t('暂无数据，点击刷新加载') }}</div>
   </div>
 </template>
 </template>
      <template v-else-if="tab===$t('ER 图')">
        <ErDiagram :asset="props.asset" :schema="db" :schemas="dbs" />
      </template>
      <template v-else-if="tab===$t('查询历史')">
        <div style="flex:1;min-height:0;padding:0 12px"><QueryHistory :asset="props.asset" rerun-mode="fill" @fill-sql="onFillSql" /></div>
      </template>
    </section>
  </div>
  <TableDesigner v-if="designer" :asset="props.asset" :schema="designer.schema" :table="designer.table" kind='sql_server'
    @close="designer=null" @done="onDesignerDone" />
  <TableContextMenu v-if="ctxMenu" :x="ctxMenu.x" :y="ctxMenu.y" @close="ctxMenu=null"
    @design="openDesigner(ctxMenu.row)" @new="openDesigner('')" />
  <TransferDialog v-if="transfer" :asset="rawOf(props.asset)" :schema="transferSchema" :table="sel?.name||''" :sql="sql"
    :initial-mode="transfer.mode" :initial-kind="transfer.kind" @close="transfer=null" @done="onTransferDone" />
  <SyncDialog v-if="showSync" :source-asset="props.asset" :schema="db" @close="showSync=false" />
  <div class="statusbar"><span><v-icon size="13" :color="real&&connErr?'var(--danger)':'var(--success)'">mdi-circle</v-icon> {{ real?(connErr?$t('连接失败'):connecting?$t('连接中'):$t('已连接')):$t('已连接') }}</span><span v-if="!real">SQL Server 2022 (16.0)</span><span v-if="!real">{{ $t('排序规则 Chinese_PRC_CI_AS') }}</span><span v-if="!real">{{ $t('恢复模式 FULL') }}</span><span style="flex:1"></span><span>{{ refreshedAt }}</span></div>
</div>
</template>
<script setup>
import { errText } from '../../utils/errors.js'
import { getBinding, formatCombo, onBindingsChange, pickSqlToExecute } from '../../utils/hotkeys.js'
import { settingBool, onSettingsChange } from '../../api/app-settings.js'
import { useSqlComplete, tableOptions, collectColumns } from '../../utils/sql-complete.js'
import { rememberLastDb, restoreLastDb } from '../../utils/last-db.js'

import { ref, computed, onMounted, onUnmounted } from 'vue'
import { dbTestConnection, dbMetadata, dbTablePage, dbExecute, dbRealtimeInfo, dbUsers, dbIndexes } from '../../api/tauri.js'
import { isReal, rawOf, fmtCell, quoteIdent, sqlLiteral } from '../../api/real.js'
import TransferDialog from '../shared/TransferDialog.vue'
import ErDiagram from '../shared/ErDiagram.vue'
import TableDesigner from '../shared/TableDesigner.vue'
import TableContextMenu from '../shared/TableContextMenu.vue'
import SyncDialog from '../shared/SyncDialog.vue'
import QueryHistory from '../shared/QueryHistory.vue'
import { takePendingFill } from '../../api/tools.js'
import { sampleRows } from '../../mock/data.js'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:{type:Boolean,default:false} })
const tabs = isReal(props.asset) ? [$t('表'),$t('查询'),$t('数据'),$t('实时信息'),$t('账号'),$t('索引'),$t('ER 图'),$t('查询历史')] : [$t('表'),$t('查询'),$t('数据'),$t('实时信息'),$t('账号'),$t('ER 图'),$t('查询历史')]
const tab = ref(tabs[0]); const kw = ref(''); const sel = ref(null); const checked = ref(new Set())
const columns = [{key:'name',title:$t('名称')},{key:'rows',title:$t('估算行数')},{key:'comment',title:$t('注释')},{key:'owner',title:$t('所有者')},{key:'schema',title:$t('模式')},{key:'data',title:$t('数据长度')},{key:'created',title:$t('创建时间')},{key:'updated',title:$t('修改时间')}]
const rows = ref([{name:'Users',rows:'128,450',comment:$t('用户表'),owner:'dbo',schema:'dbo',data:'48.2 MB',created:'2025-08-14 10:20',updated:'2026-12-20 09:12'},
{name:'Orders',rows:'982,310',comment:$t('订单表'),owner:'dbo',schema:'dbo',data:'386 MB',created:'2025-08-14 10:21',updated:'2026-12-20 11:40'},
{name:'OrderItems',rows:'2,410,880',comment:$t('订单明细'),owner:'dbo',schema:'dbo',data:'512 MB',created:'2025-08-14 10:22',updated:'2026-12-20 11:41'},
{name:'Products',rows:'8,642',comment:$t('商品表'),owner:'dbo',schema:'dbo',data:'8.4 MB',created:'2025-09-02 15:40',updated:'2026-12-19 22:03'},
{name:'Payments',rows:'763,204',comment:$t('支付流水'),owner:'fin',schema:'fin',data:'210 MB',created:'2025-09-10 09:12',updated:'2026-12-20 10:26'},
{name:'SysConfig',rows:'128',comment:$t('系统配置'),owner:'dbo',schema:'dbo',data:'64 KB',created:'2025-08-14 10:18',updated:'2026-12-18 15:30'}])
const filtered = computed(()=>rows.value.filter(r=>!kw.value||r.name.includes(kw.value)||(r.comment||'').includes(kw.value)))
function toggle(n){ checked.value.has(n)?checked.value.delete(n):checked.value.add(n); checked.value=new Set(checked.value) }
function toggleAll(e){ checked.value = e.target.checked?new Set(filtered.value.map(r=>r.name)):new Set() }
const dbs = ref(['ERP','master','model','msdb','tempdb','ReportDB']); const db = ref(dbs.value[0])
const sql = ref('SELECT TOP 100 id, order_no, user_id, amount, status, created_at\nFROM dbo.Orders\nWHERE status = 1\nORDER BY created_at DESC;')

// 快捷键提示随注册表绑定动态显示；executeSelected 只执行选区/光标所在语句，绝不误跑全量
const sqlEditor = ref(null)
const hkVer = ref(0)
const hotkeyLabel = id => { void hkVer.value; return formatCombo(getBinding(id)) }
let offHkChange = null
onMounted(() => { offHkChange = onBindingsChange(() => hkVer.value++) })
onUnmounted(() => offHkChange?.())
// 设置消费：自动补全（关键字+当前库表/字段）与打开连接时自动选择上次库
const completeTables = () => metaTables.value.length ? tableOptions(metaTables.value, db.value) : rows.value.map(r => ({ name: r.name, columns: [] }))
const complete = useSqlComplete({ getSql: () => sql.value, setSql: v => sql.value = v,
  tables: completeTables, columns: () => collectColumns(completeTables(), [...dataCols.value, ...resultCols.value]),
  enabled: () => settingBool('database/查询/自动补全') })
const offCompleteSetting = onSettingsChange(k => { if (k === 'database/查询/自动补全' && !settingBool('database/查询/自动补全')) complete.close() })
onUnmounted(() => offCompleteSetting())

function runSelected() {
  const el = sqlEditor.value
  if (!el) { tab.value = $t('查询'); runMsg.value = $t('请先在编辑器中选中语句，或将光标置于要执行的语句内'); toast(runMsg.value); return }
  const pick = pickSqlToExecute(sql.value, el.selectionStart ?? 0, el.selectionEnd ?? 0)
  if (!pick.sql) {
    runMsg.value = pick.reason === 'empty-selection' ? $t('选中的内容为空，未执行') : $t('光标处没有可执行的语句，未执行')
    toast(runMsg.value); return
  }
  toast(pick.source === 'selection' ? $t('执行选中语句') : $t('执行光标所在语句'))
  run(pick.sql)
}
const lines = computed(()=>sql.value.split('\n').length)
const resultCols = ref(['id','order_no','user_id','amount','status','created_at','updated_at'])
const resultRows = ref(sampleRows.map(r=>resultCols.value.map(c=>r[c]))); const runMsg = ref($t('就绪'))

function toast(msg){ dispatchEvent(new CustomEvent('lmdesk:toast',{detail:msg})) }
function goSettings(){ location.hash='#/setting' }
function stopQuery(){ runMsg.value=$t('当前没有正在执行的查询'); toast($t('当前没有正在执行的查询')) }
function saveQuery(){
  if(!sql.value.trim()){ runMsg.value=$t('请先输入 SQL 再保存'); toast($t('请先输入 SQL 再保存')); return }
  try{ const k='lmdesk-saved-queries'; const list=JSON.parse(localStorage.getItem(k)||'[]')
    list.unshift({sql:sql.value,at:Date.now()}); localStorage.setItem(k,JSON.stringify(list.slice(0,50)))
    runMsg.value=$t('查询已保存到本地'); toast($t('查询已保存到本地'))
  }catch{ toast($t('保存查询失败')) }
}
function fillSql(text,msg){ sql.value=text; tab.value=$t('查询'); runMsg.value=msg||$t('已填入编辑器，确认后点运行执行'); toast(runMsg.value) }
function openDlg2(n){ dispatchEvent(new CustomEvent('lmdesk:open-dialog',{detail:n})) }
async function copyText(t,msg){ try{ await navigator.clipboard.writeText(t); toast(msg||$t('已复制')) }catch{ toast($t('复制失败')) } }
function run(sqlText = sql.value){ if(real) return runReal(sqlText); runMsg.value=$t('执行成功 · 返回 ')+resultRows.value.length+$t(' 行 · 12 ms') }
function formatSql(){ sql.value = sql.value.replace(/\s+/g,' ').replace(/ (FROM|WHERE|ORDER BY|LIMIT|GROUP BY) /g,'\n$1 ') }
const refreshedAt = ref($t('刷新于 12:40:08'))
function refresh(){ if(real) return connectReal(); refreshedAt.value=$t('刷新于 ')+new Date().toLocaleTimeString('zh-CN',{hour12:false}) }

const cats=ref([{label:$t('表'),icon:'mdi-table',color:'#C74634',count:6,tab:$t('表')},{label:$t('视图'),icon:'mdi-view-dashboard-outline',color:'#7C5CD6',count:4,tab:$t('表')},{label:$t('存储过程'),icon:'mdi-cog-play-outline',color:'#3671E8',count:9,tab:$t('查询')},{label:$t('函数'),icon:'mdi-function-variant',color:'#2E9E5B',count:6,tab:$t('查询')},{label:$t('触发器'),icon:'mdi-lightning-bolt-outline',color:'#D9930D',count:3,tab:$t('表')},{label:$t('查询'),icon:'mdi-console-line',color:'#3671E8',count:10,tab:$t('查询')}])
const metrics=[{label:$t('当前连接'),icon:'mdi-connection',value:'64',unit:$t('个会话'),percent:43,sub:$t('活跃请求 9')},{label:$t('事务速率'),icon:'mdi-swap-horizontal',value:'1,286',unit:$t('事务/秒'),percent:52,sub:$t('写事务 412/秒')},{label:$t('批处理请求'),icon:'mdi-package-variant',value:'3,940',unit:$t('次/秒'),percent:61,sub:$t('编译 86 次/秒')},{label:$t('网络上传'),icon:'mdi-upload-network-outline',value:'6.2',unit:'MB/s',percent:38,sub:''},{label:$t('网络下载'),icon:'mdi-download-network-outline',value:'3.4',unit:'MB/s',percent:21,sub:''},{label:$t('缓冲缓存命中率'),icon:'mdi-cached',value:'99.1',unit:'%',percent:99,sub:$t('页寿命期望 1,840 秒')}]
const accounts=[{name:'sa',type:$t('SQL 登录名'),db:'master',role:'sysadmin',disabled:$t('否')},{name:'erp_app',type:$t('SQL 登录名'),db:'ERP',role:'public',disabled:$t('否')},{name:'DOMAIN\\report',type:$t('Windows 登录名'),db:'ReportDB',role:'public',disabled:$t('否')},{name:'backup_svc',type:$t('SQL 登录名'),db:'master',role:'db_backupoperator',disabled:$t('是')}]



// ---- 真数据对接：Tauri + 真连接走真命令，浏览器/模拟连接保留上方模拟数据 ----
const real = isReal(props.asset)
const connErr = ref(''), connecting = ref(false), loading = ref(false), connOk = ref(false)
const metaTables = ref([]), page = ref(1), pageSize = ref(50), total = ref(0)
const dataCols = ref([...resultCols.value])
const dataRows = ref(sampleRows.map(r => resultCols.value.map(c => r[c])))
const selData = ref(null), editing = ref(null), draft = ref(null), dataMsg = ref(''), dataSql = ref('')
const totalPages = computed(() => Math.max(1, Math.ceil(total.value / pageSize.value)))
let loadSeq = 0
// ---- 实时信息 / 账号 / 索引：真模式调后端命令渲染结果集，错误如实展示 ----
const infoSets = ref({})
async function loadInfo(key) {
  if (!real) return
  if (key === 'indexes' && !((sel.value?.name || null))) {
    infoSets.value = { ...infoSets.value, indexes: { loading: false, err: $t('请先选择一张表 / 集合'), sets: [] } }; return
  }
  infoSets.value = { ...infoSets.value, [key]: { ...(infoSets.value[key] || {}), loading: true, err: '' } }
  try {
    const res = key === 'realtime' ? await dbRealtimeInfo(rawOf(props.asset))
      : key === 'users' ? await dbUsers(rawOf(props.asset))
      : await dbIndexes(rawOf(props.asset), (sel.value?.schema && sel.value.schema !== '—' ? sel.value.schema : (db.value || null)), (sel.value?.name || null))
    infoSets.value = { ...infoSets.value, [key]: { loading: false, err: '', sets: Array.isArray(res) ? res : [res] } }
  } catch (e) {
    infoSets.value = { ...infoSets.value, [key]: { loading: false, err: errText(e), sets: [] } }
  }
}
function openTab(t) {
  tab.value = t
  if (!real) return
  if (t===$t('实时信息')||t===$t('数据库信息')) loadInfo('realtime')
  else if (t === $t('账号')) loadInfo('users')
  else if (t === $t('索引')) loadInfo('indexes')
}
function logHook(sqlText, ok, ms, error, type) {  }
function walkMeta(nodes) {
  const dbs = [], tables = []
  const walk = (ns, db, schema) => { for (const n of ns || []) {
    if (n.kind === 'database') { if (!dbs.includes(n.name)) dbs.push(n.name); walk(n.children, n.name, schema) }
    else if (n.kind === 'schema') walk(n.children, db, n.name)
    else if (n.kind === 'table' || n.kind === 'view' || n.kind === 'collection')
      tables.push({ name: n.name, db: db || schema || '', schema: schema || db || '', kind: n.kind, children: n.children || [] })
    else walk(n.children, db, schema)
  } }
  walk(nodes, '', '')
  return { dbs, tables }
}
function syncRows() {
  const list = metaTables.value.filter(t => !db.value || t.db === db.value || !t.db)
  rows.value = list.map(t => ({ name: t.name, comment: t.kind === 'view' ? $t('视图') : $t('表'), rows: '—', data: '—', index: '—',
    autoInc: '—', engine: t.kind, charset: '—', updated: '—', created: '—', pri: '—',
    fields: (t.children || []).length || '—', indexes: '—', fks: '—', triggers: '—', owner: '—',
    schema: t.schema || '—', _db: t.db, _kind: t.kind }))
  if (!sel.value || !rows.value.some(r => r.name === sel.value.name)) sel.value = rows.value[0] || null
  for (const c of cats.value) {
    if (c.label === $t('表')) c.count = list.filter(t => t.kind === 'table').length
    else if (c.label === $t('视图')) c.count = list.filter(t => t.kind === 'view').length
    else c.count = '—'
  }
}
const qualName = () => sel.value?.schema && sel.value.schema !== '—'
  ? quoteIdent(sel.value.schema) + '.' + quoteIdent(sel.value.name) : quoteIdent(sel.value.name)
async function connectReal() {
  if (!real) return
  connecting.value = true; connErr.value = ''
  
  const t0 = performance.now()
  try {
    const t = await dbTestConnection(rawOf(props.asset))
    if (t === false || t?.ok === false) throw new Error(t?.message || t?.error || $t('连接测试失败'))
    const meta = await dbMetadata(rawOf(props.asset))
    const { dbs: md, tables: mt } = walkMeta(meta)
    metaTables.value = mt
    dbs.value = md.length ? md : [...new Set(mt.map(x => x.db).filter(Boolean))]
    if (!dbs.value.length) dbs.value = [$t('(默认库)')]
    const lastDb = await restoreLastDb(props.asset, dbs.value, settingBool('database/连接/打开连接时自动选择上次库'))
    if (lastDb) db.value = lastDb
    else if (!dbs.value.includes(db.value)) db.value = dbs.value[0]
    sel.value = null; syncRows(); connOk.value = true
    refreshedAt.value = $t('刷新于 ') + new Date().toLocaleTimeString('zh-CN', { hour12: false })
    logHook($t('连接并加载元数据'), true, Math.round(performance.now() - t0), '', $t('连接'))
    if (sel.value) await loadPage(1)
    else { dataCols.value = []; dataRows.value = []; total.value = 0; dataMsg.value = $t('未发现表') }
  } catch (e) {
    connErr.value = errText(e); connOk.value = false
    dbs.value = []; rows.value = []; sel.value = null
    dataCols.value = []; dataRows.value = []; total.value = 0
    resultCols.value = []; resultRows.value = []
    logHook($t('连接并加载元数据'), false, Math.round(performance.now() - t0), connErr.value, $t('连接'))
  } finally { connecting.value = false }
}
onMounted(async () => { if (!real) { const lastDb = await restoreLastDb(props.asset, dbs.value, settingBool('database/连接/打开连接时自动选择上次库')); if (lastDb) db.value = lastDb } })
onMounted(connectReal)
const transfer = ref(null)
const transferSchema = computed(() => sel.value?.schema && sel.value.schema !== '—' ? sel.value.schema : (db.value || ''))
function openTransfer(mode, kind) { transfer.value = { mode, kind } }
function onTransferDone() { if (real) connectReal() }
function onHotkeyAction(e) {
  const a = e.detail
  if (a === 'executeQuery') { tab.value = $t('查询'); run() }
  else if (a === 'executeSelected') runSelected()
  else if (a === 'saveQuery') saveQuery()
  else if (a === 'exportResult') openTransfer('export', tab.value === $t('查询') ? 'query' : 'table')
  else if (a === 'refreshTables') refresh()
  else if (a === 'newQuery') tab.value = $t('查询')
}
onMounted(() => addEventListener('lmdesk:hotkey', onHotkeyAction))
onUnmounted(() => removeEventListener('lmdesk:hotkey', onHotkeyAction))
function pickDb(d) { db.value = d; rememberLastDb(props.asset, d); if (real) { sel.value = null; syncRows(); if (sel.value) loadPage(1) } }
function pickTable(r) { sel.value = r; if (real) loadPage(1) }
function openData(r) {
  if (r) sel.value = r
  tab.value = $t('数据')
  if (real) { if (!sel.value) { dataMsg.value = $t('请先在表列表中选择一张表'); return } loadPage(1) }
}
async function loadPage(p) {
  if (!real || !sel.value) return
  const seq = ++loadSeq
  page.value = Math.max(1, p); loading.value = true; dataMsg.value = ''
  try {
    const schema = sel.value.schema && sel.value.schema !== '—' ? sel.value.schema : null
    const r = await dbTablePage(rawOf(props.asset), schema, sel.value.name, page.value, pageSize.value)
    if (seq !== loadSeq) return
    dataCols.value = r?.columns || []
    dataRows.value = (r?.rows || []).map(row => Array.isArray(row) ? row : dataCols.value.map(c => row?.[c]))
    total.value = r?.total ?? dataRows.value.length
    selData.value = null; editing.value = null; draft.value = null
    dataSql.value = 'SELECT * FROM ' + qualName() + ' LIMIT ' + pageSize.value + ' OFFSET ' + (page.value - 1) * pageSize.value
    if (!dataRows.value.length && total.value > 0 && page.value > totalPages.value) return loadPage(totalPages.value)
  } catch (e) {
    if (seq !== loadSeq) return
    dataMsg.value = $t('加载表数据失败：') + errText(e); dataCols.value = []; dataRows.value = []; total.value = 0
  } finally { if (seq === loadSeq) loading.value = false }
}
function refreshData() { if (real) loadPage(page.value); else refresh() }
async function runReal(sqlText = sql.value) {
  runMsg.value = $t('执行中…')
  const t0 = performance.now()
  try {
    const res = await dbExecute(rawOf(props.asset), sqlText)
    const sets = Array.isArray(res) ? res : [res]
    const first = sets.find(s => s?.columns?.length) || sets[0] || {}
    resultCols.value = first.columns || []
    resultRows.value = (first.rows || []).map(row => Array.isArray(row) ? row : resultCols.value.map(c => row?.[c]))
    const aff = sets.reduce((a, s) => a + (s?.affected || 0), 0)
    const ms = Math.round(performance.now() - t0)
    runMsg.value = $t('执行成功 · 返回 ') + resultRows.value.length + $t(' 行') + (aff ? $t(' · 影响 ') + aff + $t(' 行') : '')
      + (sets.length > 1 ? $t(' · 共 ') + sets.length + $t(' 个结果集，仅显示第一个') : '') + ' · ' + ms + ' ms'
    logHook(sqlText, true, ms, '', $t('SQL 查询'))
  } catch (e) {
    resultCols.value = []; resultRows.value = []
    runMsg.value = $t('执行失败：') + errText(e)
    logHook(sqlText, false, Math.round(performance.now() - t0), errText(e), $t('SQL 查询'))
  }
}
const boolLit = v => v => v ? '1' : '0'
function whereClause(row) {
  const parts = []
  dataCols.value.forEach((c, i) => {
    const v = row[i]
    if (v === null || v === undefined) parts.push(quoteIdent(c) + ' IS NULL')
    else if (typeof v === 'boolean') parts.push(quoteIdent(c) + ' = ' + boolLit(v))
    else if (typeof v === 'object') { /* 对象列无法安全定位，跳过 */ }
    else if (v === '') parts.push(quoteIdent(c) + " = ''")
    else parts.push(quoteIdent(c) + ' = ' + sqlLiteral(v))
  })
  return parts.join(' AND ')
}
async function execWrite(sqlText, label) {
  const t0 = performance.now()
  try {
    const res = await dbExecute(rawOf(props.asset), sqlText)
    const sets = Array.isArray(res) ? res : [res]
    const aff = sets.reduce((a, s) => a + (s?.affected || 0), 0)
    logHook(sqlText, true, Math.round(performance.now() - t0), '', $t('表数据编辑'))
    await loadPage(page.value)
    dataMsg.value = label + $t('成功') + (aff ? $t(' · 影响 ') + aff + $t(' 行') : '')
    return true
  } catch (e) {
    dataMsg.value = label + $t('失败：') + errText(e)
    logHook(sqlText, false, Math.round(performance.now() - t0), errText(e), $t('表数据编辑'))
    return false
  }
}
async function confirmLocate(row, action) {
  const w = whereClause(row)
  if (!w) { dataMsg.value = $t('该行没有可定位的列值（全为对象列），无法安全定位，已取消') + action; return null }
  try {
    const res = await dbExecute(rawOf(props.asset), 'SELECT COUNT(*) AS c FROM ' + qualName() + ' WHERE ' + w)
    const n = Number(res?.[0]?.rows?.[0]?.[0])
    if (n === 0) { dataMsg.value = $t('未匹配到该行（数据可能已变更），已刷新'); await loadPage(page.value); return null }
    if (n > 1 && !confirm($t('全列匹配命中 ') + n + $t(' 行（存在重复行），') + action + $t('将作用于全部 ') + n + $t(' 行，继续？'))) return null
  } catch (e) { /* 计数校验失败不阻断：仍按全列 WHERE 执行 */ }
  return w
}
function addRow() {
  if (!real) return
  if (!sel.value || !dataCols.value.length) { dataMsg.value = $t('请先打开一张有数据的表再新增行'); return }
  draft.value = dataCols.value.map(() => '')
}
async function saveDraft() {
  const entries = dataCols.value.map((c, i) => [c, draft.value[i]]).filter(([, v]) => v !== '')
  const sqlText = entries.length
    ? 'INSERT INTO ' + qualName() + ' (' + entries.map(([c]) => quoteIdent(c)).join(', ') + ') VALUES (' + entries.map(([, v]) => sqlLiteral(v)).join(', ') + ')'
    : 'INSERT INTO ' + qualName() + ' DEFAULT VALUES'
  if (await execWrite(sqlText, $t('新增行'))) draft.value = null
}
async function delRow() {
  if (!real) return
  if (selData.value === null || !dataRows.value[selData.value]) { dataMsg.value = $t('请先点击选中要删除的行'); return }
  const row = dataRows.value[selData.value]
  if (!confirm($t('确定删除选中行？将按全部列值匹配定位（WHERE 全列）。'))) return
  const w = await confirmLocate(row, $t('删除'))
  if (w) await execWrite('DELETE FROM ' + qualName() + ' WHERE ' + w, $t('删除行'))
}
function startEdit(i, ci) {
  if (!real) return
  const v = dataRows.value[i]?.[ci]
  if (v !== null && typeof v === 'object') { dataMsg.value = $t('对象类型单元格不支持直接编辑'); return }
  selData.value = i
  editing.value = { r: i, c: ci, val: v === null || v === undefined ? '' : String(v) }
}
async function saveEdit() {
  if (!editing.value) return
  const { r, c, val } = editing.value
  editing.value = null
  const row = dataRows.value[r]
  if (!row) return
  const orig = row[c]
  if (val === (orig === null || orig === undefined ? '' : String(orig))) return
  const w = await confirmLocate(row, $t('更新'))
  if (!w) return
  const setVal = val === '' ? 'NULL' : sqlLiteral(val)
  await execWrite('UPDATE ' + qualName() + ' SET ' + quoteIdent(dataCols.value[c]) + ' = ' + setVal + ' WHERE ' + w, $t('更新单元格'))
}
// ---- ER 图 / 数据同步 / 查询历史入口 ----
const showSync = ref(false)
// ---- 表设计器入口 ----

const designer = ref(null), ctxMenu = ref(null), designerMsg = ref('')
function openDesigner(row) {
  designerMsg.value = ''
  designer.value = { table: row ? row.name : '',
    schema: row?.schema && row.schema !== '—' ? row.schema : (db.value || '') }
}
function openDesignerSel() {
  if (!sel.value) { designerMsg.value = $t('请先在表列表中选择一张表再设计'); return }
  openDesigner(sel.value)
}
function openCtx(e, r) { sel.value = r; ctxMenu.value = { x: e.clientX, y: e.clientY, row: r } }
function onDesignerDone() { designer.value = null; refresh() }
function onFillSql(sqlText, runIt) { sql.value = sqlText; tab.value = $t('查询'); if (runIt) run() }
function onFillEvent(e) {
  const d = e.detail
  if (d && (String(d.assetId) === String(props.asset?.raw?.id ?? props.asset?.id) || d.assetName === props.asset?.name))
    onFillSql(d.sql, d.run)
}
onMounted(() => { addEventListener('lmdesk:fill-sql', onFillEvent)
  const p = takePendingFill(props.asset); if (p) onFillSql(p.sql, p.run) })
onUnmounted(() => removeEventListener('lmdesk:fill-sql', onFillEvent))
</script>
<style scoped>

.root{height:100%;min-height:0;display:flex;flex-direction:column;background:var(--surface);color:var(--text);font-size:12px}
.toolbar{flex:none;display:flex;align-items:center;gap:6px;height:35px;padding:0 10px;background:var(--surface);border-bottom:1px solid var(--border-soft);flex-wrap:wrap}
.toolbar .sp{flex:1}.vline{width:1px;height:18px;background:rgba(160,160,160,.5);margin:0 10px;flex:none}
.search{position:relative;width:175px}.search input{height:24px;background:var(--input-bg);font-size:12px;padding-left:26px}.search .v-icon{position:absolute;left:6px;top:5px;color:var(--muted)}
.tabs{display:flex;gap:2px;padding:0 10px;border-bottom:1px solid var(--border-soft);flex:none;overflow-x:auto}
.tabs button{height:32px;padding:0 12px;font-size:12px;color:var(--muted);border-bottom:2px solid transparent;margin-bottom:-1px;white-space:nowrap;display:inline-flex;gap:5px;align-items:center}
.tabs button.on{color:var(--text);border-bottom-color:var(--text);font-weight:600}
.body{flex:1;min-height:0;display:flex}
.tree{width:228px;flex:none;border-right:1px solid var(--border-soft);overflow:auto;padding:4px 0;background:var(--surface)}
.tree-h{font-weight:600;padding:4px 8px;display:flex;align-items:center;gap:6px}
.node{display:flex;align-items:center;gap:6px;height:30px;padding:0 8px;border-radius:0;transition:background-color .2s var(--ease);cursor:pointer;white-space:nowrap}
.node:hover{background:var(--hover)}.node.on{background:var(--tree-selected)}
.node .cnt{margin-left:auto;color:var(--muted);font-size:11px}
.main{flex:1;min-width:0;min-height:0;display:flex;flex-direction:column}
.grid-wrap{flex:1;min-height:0;overflow:auto}
table.grid{width:100%;border-collapse:collapse;font-size:12px}
table.grid th{text-align:left;height:30px;padding:2px 6px;background:var(--th-bg);color:var(--text-2);font-weight:500;border-bottom:1px solid var(--border-soft);white-space:nowrap;position:sticky;top:0;z-index:1}
table.grid td{height:30px;padding:0 6px;border-bottom:1px solid var(--border-soft);white-space:nowrap}
table.grid tbody tr{cursor:pointer}table.grid tbody tr{transition:background-color .2s var(--ease),color .2s var(--ease)}table.grid tbody tr:nth-child(even):not(.sel){background:var(--tr-striped)}table.grid tbody tr.sel{background:var(--selected-list);color:var(--selected-font)}
.statusbar{flex:none;display:flex;gap:16px;align-items:center;height:25px;padding:0 10px;border-top:1px solid var(--border-soft);color:var(--muted);font-size:10px;flex-wrap:wrap}
.editor-wrap{flex:1;min-height:120px;display:flex;background:var(--editor);overflow:hidden}
.editor-wrap{position:relative}
.sql-complete{position:absolute;z-index:30;min-width:220px;max-height:208px;overflow:auto;background:var(--surface);color:var(--text);border:1px solid var(--border-soft);border-radius:6px;box-shadow:0 8px 24px rgba(0,0,0,.18);padding:4px}
.sc-item{display:flex;justify-content:space-between;gap:16px;padding:4px 8px;border-radius:4px;cursor:pointer;font-family:var(--mono);font-size:12px;white-space:nowrap}
.sc-item.on{background:var(--selected-list);color:var(--selected-font)}
.sc-kind{color:var(--muted);font-size:11px}
table.grid.result-grid{font-size:var(--result-font-size,12px)}
:global(html.null-italic) table.grid.result-grid td.null-italic{font-style:italic}
.gutter{flex:none;width:44px;padding:8px 8px 8px 0;text-align:right;color:var(--muted);font-family:var(--mono);font-size:var(--editor-font-size);line-height:1.5;border-right:1px solid var(--border-soft);user-select:none;overflow:hidden}
textarea.code{flex:1;min-width:0;border:0;outline:none;resize:none;padding:8px 12px;background:transparent;color:var(--text);font-family:var(--mono);font-size:var(--editor-font-size);line-height:1.5}
.split{flex:1;min-height:0;display:flex;flex-direction:column}
.pane-h{flex:none;display:flex;align-items:center;gap:8px;height:30px;padding:0 10px;font-size:12px;border-top:1px solid var(--border-soft);border-bottom:1px solid var(--border-soft);background:var(--surface-2);font-weight:550}
.form-grid{display:grid;grid-template-columns:1fr 1fr;gap:0 16px}
.checks{display:flex;flex-wrap:wrap;gap:8px 22px;padding:4px 0}
.checks label,.radio-row label{display:inline-flex;align-items:center;gap:6px;cursor:pointer}
.radio-row{display:flex;gap:20px;padding:4px 0}
.foot{display:flex;justify-content:flex-end;gap:8px;align-items:center}
.msg{padding:8px 12px;border-radius:4px;background:var(--surface-2);border:1px solid var(--border-soft);font-size:12px}
.msg.ok{color:var(--success);border-color:rgba(76,175,80,.4)}
.msg.warn{color:var(--danger);border-color:rgba(216,67,21,.4);background:rgba(216,67,21,.06)}
.bar{height:7px;border-radius:4px;background:var(--surface-2);overflow:hidden}.bar i{display:block;height:100%;background:var(--primary);border-radius:4px}
.log{font-family:var(--mono);font-size:12px;line-height:18px;padding:6px;background:var(--log-bg);border:1px solid var(--border-soft);border-radius:4px;max-height:220px;overflow:auto;white-space:pre-wrap}
.seg{display:inline-flex;height:24px;border:1px solid var(--input-border);border-radius:4px;background:var(--input-bg);overflow:hidden}
.seg button{padding:0 11px;font-size:12px;color:var(--muted);background:var(--surface-2)}
.seg button.on{background:var(--primary);color:#fff}
select.lm-input{width:auto;min-width:130px}
select.lm-input.full{width:100%}
.small-note{color:var(--muted);font-size:11px;line-height:1.6}


.hotkey{font-size:9px;opacity:.75}
</style>
