<template>
  <div class="view">
    <div class="head">
      <v-icon size="21" color="#336791">mdi-elephant</v-icon>
      <div><h2>{{ real?($t(asset?.name)||'PostgreSQL'):$t('用户中心 PostgreSQL') }}</h2><div class="sub">{{ real?((asset?.host||'')+':'+(asset?.port||'')):$t('192.168.1.11:5432 · PostgreSQL 16.4 · 数据库 user_db') }}</div></div>
      <span v-if="!real" class="lm-tag">{{ $t('生产') }}</span><span v-if="!real" class="lm-tag">{{ $t('SSL 开启') }}</span>
      <span class="sp"></span>
      <span v-if="msg" class="lm-tag">{{ msg }}</span>
      <button class="lm-btn" @click="refresh"><v-icon size="15">mdi-refresh</v-icon>{{ $t('刷新') }}</button>
      <button class="lm-btn" @click="tab=$t('SQL 查询')"><v-icon size="15">mdi-console-line</v-icon>{{ $t('新建查询') }}</button><button class="lm-btn" @click="showSync=true"><v-icon size="15">mdi-table-sync</v-icon>{{ $t('数据同步') }}</button><button class="lm-btn" @click="tab=$t('查询历史')"><v-icon size="15">mdi-history</v-icon>{{ $t('查询历史') }}</button>
      <button class="lm-btn primary" @click="dbDlg={open:true,name:'',extra:''}"><v-icon size="15">mdi-plus</v-icon>{{ $t('新建数据库') }}</button>
    </div>
    <div class="body">
      <aside class="tree">
        <div class="tree-tools">
          <input v-model="kw" class="lm-input" :placeholder="$t('搜索对象')">
          <button class="lm-icon-btn" :title="$t('刷新对象树')" @click="refresh"><v-icon size="16">mdi-database-refresh-outline</v-icon></button>
          <button class="lm-icon-btn" :title="$t('全部展开')" @click="kw=''"><v-icon size="16">mdi-unfold-more-horizontal</v-icon></button>
        </div>
        <div class="tree-scroll">
          <div v-for="n in shownTree" :key="n.label+n.depth" class="node" :class="{on:sel===n.label}"
               :style="{paddingLeft:(7+n.depth*16)+'px'}" @click="pick(n)">
            <v-icon size="15" :color="n.color||'var(--muted)'">{{ n.icon }}</v-icon>
            <span>{{ $t(n.label || '') }}</span>
            <span v-if="n.ro" class="ro">{{ $t('只读') }}</span>
            <span v-if="n.cnt" class="cnt">{{ n.cnt }}</span>
          </div>
          <div v-if="!shownTree.length" class="muted" style="padding:14px">{{ $t('无匹配对象') }}</div>
        </div>
      </aside>
      <section class="main">
        <div class="tabs">
          <button v-for="t in tabs" :key="t" :class="{on:tab===t}" @click="openTab(t)">{{ t }}</button>
        </div>
        <div class="toolbar">
          <input v-model="filter" class="lm-input search" :placeholder="$t('按名称 / 注释过滤')">
          <button class="lm-btn" @click="openDesigner('')"><v-icon size="15">mdi-table-plus</v-icon>{{ $t('新建表') }}</button>
          <button class="lm-btn" @click="openDesignerSel"><v-icon size="15">mdi-pencil-outline</v-icon>{{ $t('设计表') }}</button>
          <button class="lm-btn" :disabled="!selRow" @click="showStructure"><v-icon size="15">mdi-table-eye</v-icon>{{ $t('查看结构') }}</button>
          <button class="lm-btn" :disabled="!selRow" @click="copySql"><v-icon size="15">mdi-content-copy</v-icon>{{ $t('复制 SQL') }}</button>
          <button class="lm-btn" @click="openTransfer('export','table')"><v-icon size="15">mdi-database-export-outline</v-icon>{{ $t('导出') }}</button>
          <button class="lm-btn" @click="openTransfer('import','csv')"><v-icon size="15">mdi-import</v-icon>{{ $t('导入') }}</button><button v-if="real" class="lm-btn" @click="openTab($t('索引'))"><v-icon size="15">mdi-sort-variant</v-icon>{{ $t('索引') }}</button>
          <span class="sp" style="flex:1"></span>
          <span class="muted">{{ $t('当前：') }}<b style="color:var(--text)">{{ sel }}</b></span>
        </div>
        <div class="content">
          <div v-if="real&&connErr" class="notice" style="color:var(--danger)">{{ $t('连接失败：{0}', [connErr]) }}<button class="lm-btn ghost" @click="connectReal">{{ $t('重试') }}</button></div>
          <div v-if="real&&connecting" class="notice">{{ $t('正在连接并加载元数据…') }}</div>
          <template v-if="tab===$t('概览')">
            <div v-if="!real" class="notice"><v-icon size="16" color="var(--primary)">mdi-information-outline</v-icon><span>{{ $t('PostgreSQL 按「数据库 → 模式（Schema）→ 表 / 视图 / 序列 / 函数」组织对象；public 为默认模式，app 为业务模式，audit 存放审计对象。') }}</span></div>
            <div class="kv">
              <div v-for="c in cards" :key="c[0]" class="card lm-card"><div class="lb">{{ c[0] }}</div><div class="val">{{ c[1] }}</div><div class="muted" style="font-size:11.5px;margin-top:2px">{{ c[2] }}</div></div>
            </div>
            <LmTable :columns="cols" :rows="shownRows" selectable @row-click="r=>selRow=r" @row-dblclick="openRow" @row-contextmenu="openCtx" />
          </template>
          <template v-else-if="tab===$t('数据')">
            <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;margin-bottom:10px">
              <b>{{ curTable ? (curTable.schema ? curTable.schema + '.' : '') + curTable.name : $t('未选择表') }}</b>
              <button class="lm-btn" @click="addRow"><v-icon size="14">mdi-plus</v-icon>{{ $t('新增行') }}</button>
              <button class="lm-btn" @click="delRow"><v-icon size="14">mdi-minus</v-icon>{{ $t('删除行') }}</button>
              <template v-if="draft"><button class="lm-btn primary" @click="saveDraft">{{ $t('保存新行') }}</button><button class="lm-btn" @click="draft=null">{{ $t('取消') }}</button></template>
              <button class="lm-btn" @click="refreshData"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button>
              <button class="lm-btn" @click="openTransfer('export','table')"><v-icon size="14">mdi-export</v-icon>{{ $t('导出') }}</button>
              <button class="lm-btn" @click="openTransfer('import','csv')"><v-icon size="14">mdi-import</v-icon>{{ $t('导入') }}</button>
              <span style="flex:1"></span><span v-if="loading" class="muted">{{ $t('加载中…') }}</span>
              <button class="lm-btn" :disabled="page<=1||loading" @click="loadPage(page-1)">{{ $t('上一页') }}</button>
              <span class="muted">{{ $t('第 {0} / {1} 页 · 共 {2} 行', [page, totalPages, total]) }}{{ totalCached ? $t('（总数缓存）') : '' }}</span>
              <button class="lm-btn" :disabled="page>=totalPages||loading" @click="loadPage(page+1)">{{ $t('下一页') }}</button>
              <select v-model.number="pageSize" class="lm-input" style="width:auto" @change="loadPage(1)"><option :value="20">{{ $t('20/页') }}</option><option :value="50">{{ $t('50/页') }}</option><option :value="100">{{ $t('100/页') }}</option><option :value="200">{{ $t('200/页') }}</option></select>
            </div>
            <div v-if="dataMsg" class="notice" style="color:var(--danger)">{{ dataMsg }}</div>
            <div style="overflow:auto"><table class="dgrid result-grid">
              <thead><tr><th style="width:40px">#</th><th v-for="(c,ci) in dataCols" :key="ci">{{ c }}</th></tr></thead>
              <tbody>
                <tr v-if="draft"><td class="muted">{{ $t('新') }}</td><td v-for="(c,ci) in dataCols" :key="ci"><input v-model="draft[ci]" class="lm-input" style="height:24px;min-width:90px" :placeholder="c + $t('（留空用默认值）')"></td></tr>
                <tr v-for="(r,i) in dataRows" :key="i" :class="{sel:selData===i}" @click="selData=i">
                  <td class="muted">{{ (page-1)*pageSize+i+1 }}</td>
                  <td v-for="(c,ci) in dataCols" :key="ci" class="mono" :class="{'null-italic':r[ci]==null}" :title="$t('双击编辑（清空保存为 NULL）')" @dblclick="startEdit(i,ci)"><input v-if="editing&&editing.r===i&&editing.c===ci" v-model="editing.val" class="lm-input" style="height:24px;min-width:90px" autofocus @click.stop @keyup.enter="saveEdit" @keyup.esc="editing=null" @blur="saveEdit"><template v-else>{{ fmtCell(r[ci]) }}</template></td>
                </tr>
              </tbody></table></div>
            <div class="muted mono" style="margin-top:8px">{{ dataSql }}</div>
          </template>
          <template v-else-if="tab===$t('SQL 查询')">
            <div class="sql-complete-wrap"><textarea ref="sqlEditor" v-model="sql" class="sqlbox" spellcheck="false" @input="complete.refresh" @keydown="complete.onKeydown" @blur="complete.close"></textarea><div v-if="complete.open.value" class="sql-complete" :style="complete.style.value"><div v-for="(it,i) in complete.items.value" :key="it.kind+it.label" class="sc-item" :class="{on:i===complete.index.value}" @mousedown.prevent="complete.accept(i)"><span>{{ it.label }}</span><span class="sc-kind">{{ it.detail }}</span></div></div></div><AiSqlInline :get-sql="()=>sql" :get-error="()=>queryError" :get-editor="()=>sqlEditor" :apply-sql="v=>sql=v" :get-plan-text="()=>qCols[0]?.title==='QUERY PLAN'?qRows.map(r=>Object.values(r).join(' ')).join('\n'):''" :asset="props.asset" :object-name="props.asset?.name" />
            <div style="display:flex;gap:8px;margin:10px 0;align-items:center">
              <button class="lm-btn primary" @click="run()"><v-icon size="15">mdi-play</v-icon>{{ $t('运行') }} <span class="hotkey">({{ hotkeyLabel('executeQuery') }})</span></button>
              <button class="lm-btn" @click="saveQuery"><v-icon size="15">mdi-content-save-outline</v-icon>{{ $t('保存查询') }} <span class="hotkey">({{ hotkeyLabel('saveQuery') }})</span></button>
              <button class="lm-btn" @click="openTransfer('export','query')"><v-icon size="15">mdi-export</v-icon>{{ $t('导出结果') }}</button>
              <button class="lm-btn" @click="formatSql"><v-icon size="15">mdi-format-align-left</v-icon>{{ $t('格式化') }}</button>
              <button class="lm-btn" @click="explainSql"><v-icon size="15">mdi-chart-tree</v-icon>{{ $t('执行计划') }}</button>
              <button class="lm-btn" @click="showAiSql=true"><v-icon size="15">mdi-creation-outline</v-icon>{{ $t('AI 写 SQL') }}</button>
              <button v-if="queryError" class="lm-btn" @click="askAiErr"><v-icon size="15">mdi-help-circle-outline</v-icon>{{ $t('问 AI') }}</button><button v-if="queryError" class="lm-btn" @click="aiFixSql({sql,error:queryError,asset:props.asset,objectName:props.asset?.name,apply:v=>sql=v})"><v-icon size="15">mdi-auto-fix</v-icon>{{ $t('修复') }}</button>
              <span v-if="ran" class="muted">{{ ran }}</span>
            </div>
            <LmTable v-if="ran&&!real" :columns="cols" :rows="shownRows.slice(0,4)" />
            <AiResultInline v-if="ran" :cols="qCols.length?qCols:cols" :rows="qRows.length?qRows:shownRows.slice(0,4)" :asset="props.asset" :object-name="props.asset?.name" /><LmTable v-if="ran&&real&&qCols.length" :columns="qCols" :rows="qRows" />
            <div v-else-if="ran&&real" class="muted">{{ $t('无结果集（见上方执行信息）') }}</div>
          </template>
                    <template v-else-if="tab===$t('实时信息')">
            <template v-if="real">
   <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;margin-bottom:10px"><b>{{ $t('实时信息') }}</b><button class="lm-btn" :disabled="infoSets.realtime?.loading" @click="loadInfo('realtime')"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button><span class="muted" v-if="infoSets.realtime?.loading">{{ $t('加载中…') }}</span></div>
   <div v-if="infoSets.realtime?.err" class="notice" style="margin:12px">{{ $t('加载失败：{0}', [infoSets.realtime.err]) }}</div>
   <div v-else style="flex:1;min-height:0;overflow:auto">
     <template v-for="(s,si) in (infoSets.realtime?.sets||[])" :key="si">
       <div class="notice" v-if="(infoSets.realtime.sets||[]).length>1">{{ $t('结果集 {0} · {1} 行', [si+1, (s.rows||[]).length]) }}</div>
       <div style="overflow:auto"><table class="dgrid result-grid"><thead><tr><th v-for="(c,ci) in (s.columns||[])" :key="ci">{{ c }}</th></tr></thead>
       <tbody><tr v-for="(r,i) in (s.rows||[])" :key="i"><td v-for="(c,ci) in (s.columns||[])" :key="ci" class="mono" :class="{'null-italic':(Array.isArray(r)?r[ci]:r?.[c])==null}">{{ fmtCell(Array.isArray(r)?r[ci]:r?.[c]) }}</td></tr></tbody></table></div>
       <div v-if="!(s.rows||[]).length" class="muted" style="margin:12px">{{ $t('无数据') }}</div>
     </template>
     <div v-if="!infoSets.realtime?.loading && !(infoSets.realtime?.sets||[]).length" class="muted" style="margin:12px">{{ $t('暂无数据，点击刷新加载') }}</div>
   </div>
 </template>
          </template>
          <template v-else-if="tab===$t('账号')">
            <template v-if="real">
   <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;margin-bottom:10px"><b>{{ $t('账号') }}</b><button class="lm-btn" :disabled="infoSets.users?.loading" @click="loadInfo('users')"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button><span class="muted" v-if="infoSets.users?.loading">{{ $t('加载中…') }}</span></div>
   <div v-if="infoSets.users?.err" class="notice" style="margin:12px">{{ $t('加载失败：{0}', [infoSets.users.err]) }}</div>
   <div v-else style="flex:1;min-height:0;overflow:auto">
     <template v-for="(s,si) in (infoSets.users?.sets||[])" :key="si">
       <div class="notice" v-if="(infoSets.users.sets||[]).length>1">{{ $t('结果集 {0} · {1} 行', [si+1, (s.rows||[]).length]) }}</div>
       <div style="overflow:auto"><table class="dgrid result-grid"><thead><tr><th v-for="(c,ci) in (s.columns||[])" :key="ci">{{ c }}</th></tr></thead>
       <tbody><tr v-for="(r,i) in (s.rows||[])" :key="i"><td v-for="(c,ci) in (s.columns||[])" :key="ci" class="mono" :class="{'null-italic':(Array.isArray(r)?r[ci]:r?.[c])==null}">{{ fmtCell(Array.isArray(r)?r[ci]:r?.[c]) }}</td></tr></tbody></table></div>
       <div v-if="!(s.rows||[]).length" class="muted" style="margin:12px">{{ $t('无数据') }}</div>
     </template>
     <div v-if="!infoSets.users?.loading && !(infoSets.users?.sets||[]).length" class="muted" style="margin:12px">{{ $t('暂无数据，点击刷新加载') }}</div>
   </div>
 </template>
          </template>
          <template v-else-if="tab===$t('索引')">
            <template v-if="real">
   <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;margin-bottom:10px"><b>{{ $t('索引{0}', [curTable ? ' · ' + (curTable.schema ? curTable.schema + '.' : '') + curTable.name : '']) }}</b><button class="lm-btn" :disabled="infoSets.indexes?.loading" @click="loadInfo('indexes')"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button><span class="muted" v-if="infoSets.indexes?.loading">{{ $t('加载中…') }}</span></div>
   <div v-if="infoSets.indexes?.err" class="notice" style="margin:12px">{{ $t('加载失败：{0}', [infoSets.indexes.err]) }}</div>
   <div v-else style="flex:1;min-height:0;overflow:auto">
     <template v-for="(s,si) in (infoSets.indexes?.sets||[])" :key="si">
       <div class="notice" v-if="(infoSets.indexes.sets||[]).length>1">{{ $t('结果集 {0} · {1} 行', [si+1, (s.rows||[]).length]) }}</div>
       <div style="overflow:auto"><table class="dgrid result-grid"><thead><tr><th v-for="(c,ci) in (s.columns||[])" :key="ci">{{ c }}</th></tr></thead>
       <tbody><tr v-for="(r,i) in (s.rows||[])" :key="i"><td v-for="(c,ci) in (s.columns||[])" :key="ci" class="mono" :class="{'null-italic':(Array.isArray(r)?r[ci]:r?.[c])==null}">{{ fmtCell(Array.isArray(r)?r[ci]:r?.[c]) }}</td></tr></tbody></table></div>
       <div v-if="!(s.rows||[]).length" class="muted" style="margin:12px">{{ $t('无数据') }}</div>
     </template>
     <div v-if="!infoSets.indexes?.loading && !(infoSets.indexes?.sets||[]).length" class="muted" style="margin:12px">{{ $t('暂无数据，点击刷新加载') }}</div>
   </div>
 </template>
          </template>
          <template v-else-if="tab===$t('ER 图')">
            <div style="height:calc(100vh - 270px);min-height:420px"><ErDiagram :asset="props.asset" :schema="curTable?.schema || 'public'" /></div>
          </template>
          <template v-else-if="tab===$t('查询历史')">
            <div style="height:calc(100vh - 270px);min-height:420px"><QueryHistory :asset="props.asset" rerun-mode="fill" @fill-sql="onFillSql" /></div>
          </template>
          <template v-else-if="extra[tab]">
            <div v-if="real&&extraLoading" class="notice">{{ $t('正在加载真数据…') }}</div>
            <div v-if="real&&extraErr" class="notice" style="color:var(--danger)">{{ $t('加载失败：{0}', [extraErr]) }}<button class="lm-btn ghost" @click="loadExtra(tab)">{{ $t('重试') }}</button></div>
            <LmTable :columns="extra[tab].cols" :rows="extraRows(tab)" selectable @row-click="r=>selRow=r" />
          </template>
          <template v-else>
            <LmTable :columns="cols" :rows="shownRows" selectable @row-click="r=>selRow=r" @row-dblclick="openRow" @row-contextmenu="openCtx" />
          </template>
        </div>
        <div class="foot"><span v-if="!real">{{ $t('连接：postgres@user_db') }}</span><span v-if="!real">search_path：app, public</span><span v-if="real">{{ connErr?$t('连接失败'):connecting?$t('连接中'):$t('已连接') }}</span><span style="margin-left:auto">{{ $t('{0} 个对象 · {1}', [shownRows.length, tab]) }}</span></div>
      </section>
    </div>
  </div>
    <LmDialog v-model="dbDlg.open" :title="$t('新建数据库')" :width="440">
      <div class="dlg-form">
        <label>{{ $t('名称') }}<input v-model="dbDlg.name" class="lm-input mono" placeholder="new_db"></label>
        <label>{{ $t('模板库（可选，如 template0）') }}<input v-model="dbDlg.extra" class="lm-input mono"></label>
        
      </div>
      <template #footer>
        <button class="lm-btn" @click="dbDlg.open=false">{{ $t('取消') }}</button>
        <button class="lm-btn primary" :disabled="dlgBusy" @click="submitDbDlg">{{ $t('确定') }}</button>
      </template>
    </LmDialog>
    <LmDialog v-model="structDlg.open" :title="$t('表结构 · ') + structDlg.name" :width="640">
      <div v-if="structDlg.err" class="notice" style="color:var(--danger)">{ structDlg.err }</div>
      <table v-else class="dgrid"><thead><tr><th>{{ $t('列') }}</th><th>{{ $t('类型') }}</th><th>{{ $t('可空') }}</th><th>{{ $t('默认值') }}</th></tr></thead>
        <tbody><tr v-for="(r,i) in structDlg.rows" :key="i"><td class="mono">{ r[0] }</td><td class="mono">{ r[1] }</td><td>{ r[2] }</td><td class="mono">{ r[3] }</td></tr>
        <tr v-if="!structDlg.rows.length"><td colspan="4" class="muted">{{ $t('暂无列信息') }}</td></tr></tbody></table>
      <template #footer><button class="lm-btn" @click="structDlg.open=false">{{ $t('关闭') }}</button></template>
    </LmDialog>
    <TableDesigner v-if="designer" :asset="props.asset" :schema="designer.schema" :table="designer.table" kind="postgres"
      @close="designer=null" @done="onDesignerDone" />
    <TableContextMenu v-if="ctxMenu" :x="ctxMenu.x" :y="ctxMenu.y" @close="ctxMenu=null"
      @design="openDesigner(ctxMenu.target)" @new="openDesigner('')" />
    <TransferDialog v-if="transfer" :asset="rawOf(props.asset)" :schema="curTable?.schema||''" :table="curTable?.name||''" :sql="sql"
      :initial-mode="transfer.mode" :initial-kind="transfer.kind" @close="transfer=null" @done="onTransferDone" />
    <SyncDialog v-if="showSync" :source-asset="props.asset" :schema="curTable?.schema || 'public'" @close="showSync=false" />
<AiSqlDialog v-if="showAiSql" :asset="props.asset" database="public" dialect="PostgreSQL" @close="showAiSql=false" @fill="onFillSql($event,false)" />
</template>
<script setup>
import { errText } from '../../utils/errors.js'
import { getBinding, formatCombo, onBindingsChange, pickSqlToExecute } from '../../utils/hotkeys.js'
import { settingBool, onSettingsChange } from '../../api/app-settings.js'
import { useSqlComplete, tableOptions, collectColumns } from '../../utils/sql-complete.js'
import { useSqlHighlight } from '../../utils/sql-highlight.js'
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
import AiSqlDialog from '../shared/AiSqlDialog.vue'; import AiSqlInline from '../ai-inline/AiSqlInline.vue'; import AiResultInline from '../ai-inline/AiResultInline.vue'; import { aiFixSql } from '../ai-inline/ai-inline.js'
import { askAiAboutError } from '../../api/ai.js'
import LmTable from '../shared/LmTable.vue'
import LmDialog from '../shared/LmDialog.vue'
import { t as $t } from '../../locales/index.js'
import { tableMetaCells, fmtBytes } from '../../utils/table-meta.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:{type:Boolean,default:false} })
const tabs = isReal(props.asset) ? [$t('概览'), $t('表'), $t('数据'), $t('视图'), $t('物化视图'), $t('序列'), $t('函数'), $t('SQL 查询'), $t('实时信息'), $t('账号'), $t('索引'), $t('ER 图'), $t('查询历史')] : [$t('概览'), $t('表'), $t('视图'), $t('物化视图'), $t('序列'), $t('函数'), $t('SQL 查询'), $t('ER 图'), $t('查询历史')]
const tab = ref(tabs[0]); const kw = ref(''); const filter = ref(''); const msg = ref(''); const ran = ref('')
const tree = ref([{"depth": 0, "icon": "mdi-database", "label": "user_db", "cnt": $t('3 模式'), "ro": false, "color": "#336791", "tab": $t('概览')}, {"depth": 1, "icon": "mdi-folder-outline", "label": "public", "cnt": "12", "ro": false, "color": "", "tab": $t('表')}, {"depth": 2, "icon": "mdi-table", "label": "users", "cnt": "", "ro": false, "color": "", "tab": $t('表')}, {"depth": 2, "icon": "mdi-table", "label": "orders", "cnt": "", "ro": false, "color": "", "tab": $t('表')}, {"depth": 2, "icon": "mdi-eye-outline", "label": "v_user_orders", "cnt": "", "ro": false, "color": "", "tab": $t('视图')}, {"depth": 2, "icon": "mdi-counter", "label": "users_id_seq", "cnt": "", "ro": false, "color": "", "tab": $t('序列')}, {"depth": 1, "icon": "mdi-folder-outline", "label": "app", "cnt": "8", "ro": false, "color": "", "tab": $t('表')}, {"depth": 2, "icon": "mdi-table", "label": "tenants", "cnt": "", "ro": false, "color": "", "tab": $t('表')}, {"depth": 2, "icon": "mdi-table", "label": "subscriptions", "cnt": "", "ro": false, "color": "", "tab": $t('表')}, {"depth": 2, "icon": "mdi-function-variant", "label": "fn_refresh_stats()", "cnt": "", "ro": false, "color": "", "tab": $t('函数')}, {"depth": 1, "icon": "mdi-folder-outline", "label": "audit", "cnt": "4", "ro": false, "color": "", "tab": $t('表')}, {"depth": 2, "icon": "mdi-table", "label": "login_log", "cnt": "", "ro": false, "color": "", "tab": $t('表')}, {"depth": 0, "icon": "mdi-database-outline", "label": "order_db", "cnt": "", "ro": false, "color": "", "tab": $t('概览')}, {"depth": 0, "icon": "mdi-database-outline", "label": "postgres", "cnt": "", "ro": false, "color": "", "tab": $t('概览')}, {"depth": 0, "icon": "mdi-account-group-outline", "label": $t('角色'), "cnt": "6", "ro": false, "color": "", "tab": $t('概览')}, {"depth": 0, "icon": "mdi-harddisk", "label": $t('表空间'), "cnt": "pg_default", "ro": false, "color": "", "tab": $t('概览')}])
const sel = ref(tree.value.find(n=>n.depth>0&&n.tab===$t('表'))?.label || tree.value[0].label)
const shownTree = computed(()=> tree.value.filter(n=>!kw.value || n.label.toLowerCase().includes(kw.value.toLowerCase())))
const colNames = [$t('名称'), $t('注释'), $t('所有者'), $t('表空间'), $t('估计行数'), $t('大小')]
const cols = ref(colNames.map((t,i)=>({key:'c'+i, title:t})))
const rawRows = ref([["public.users", $t('用户表'), "postgres", "pg_default", "128,450", "62 MB"], ["public.orders", $t('订单表'), "postgres", "pg_default", "982,310", "486 MB"], ["app.tenants", $t('租户表'), "app_owner", "pg_default", "1,204", "3.1 MB"], ["app.subscriptions", $t('订阅表'), "app_owner", "fast_ssd", "38,902", "21 MB"], ["audit.login_log", $t('登录审计'), "auditor", "pg_default", "5,210,330", "1.4 GB"], ["public.products", $t('商品表'), "postgres", "pg_default", "8,642", "11 MB"]])
const toObj = r => Object.fromEntries(r.map((v,i)=>['c'+i, v]))
const shownRows = computed(()=> rawRows.value.filter(r=>!filter.value || r.join(' ').toLowerCase().includes(filter.value.toLowerCase())).map(toObj))
const selRow = ref(toObj(rawRows.value[0]))
const cards = ref([[$t('数据库大小'), "2.8 GB", $t('user_db 全部模式')], [$t('活跃连接'), "42 / 100", $t('含 6 个空闲事务')], [$t('缓存命中率'), "98.7%", "shared_buffers 4 GB"], [$t('WAL 位置'), "0/8F3A2C10", $t('归档正常')]])
const extraRaw = {[$t('视图')]: {"cols": [$t('名称'), $t('所有者'), $t('定义摘要')], "rows": [["public.v_user_orders", "postgres", $t('users JOIN orders 按用户汇总')], ["app.v_active_subs", "app_owner", $t('status = \'active\' 的订阅')]]}, [$t('物化视图')]: {"cols": [$t('名称'), $t('所有者'), $t('上次刷新'), $t('行数')], "rows": [["public.mv_daily_sales", "postgres", "2026-12-20 06:00", "365"], ["app.mv_tenant_stats", "app_owner", "2026-12-20 06:05", "1,204"]]}, [$t('序列')]: {"cols": [$t('名称'), $t('当前值'), $t('递增'), $t('最小值'), $t('最大值'), $t('缓存')], "rows": [["users_id_seq", "128,451", "1", "1", "9223372036854775807", "1"], ["orders_id_seq", "982,311", "1", "1", "9223372036854775807", "20"]]}, [$t('函数')]: {"cols": [$t('名称'), $t('参数'), $t('返回类型'), $t('语言'), $t('所有者')], "rows": [["fn_refresh_stats", "p_day date", "void", "plpgsql", "app_owner"], ["fn_mask_email", "p_email text", "text", "sql", "postgres"]]}}
const extra = ref(Object.fromEntries(Object.entries(extraRaw).map(([k,v])=>[k,{cols:v.cols.map((t,i)=>({key:'c'+i,title:t})), rows:v.rows}])))
function extraRows(t){ return extra.value[t].rows.filter(r=>!filter.value||r.join(' ').toLowerCase().includes(filter.value.toLowerCase())).map(toObj) }
const sql = ref("-- 按模式查询：统计每个租户的订单量\nSELECT t.name, count(o.id) AS orders, sum(o.amount) AS total\nFROM app.tenants t\nLEFT JOIN public.orders o ON o.tenant_id = t.id\nWHERE o.created_at >= now() - interval '30 days'\nGROUP BY t.name\nORDER BY total DESC;")

// 快捷键提示随注册表绑定动态显示；executeSelected 只执行选区/光标所在语句，绝不误跑全量
const sqlEditor = ref(null)
useSqlHighlight(sqlEditor, () => sql.value)
const hkVer = ref(0)
const hotkeyLabel = id => { void hkVer.value; return formatCombo(getBinding(id)) }
let offHkChange = null
onMounted(() => { offHkChange = onBindingsChange(() => hkVer.value++) })
onUnmounted(() => offHkChange?.())
// 设置消费：自动补全（关键字+当前库表/字段）与打开连接时自动选择上次库
const completeTables = () => metaTables.value.length ? tableOptions(metaTables.value, curTable.value?.db || '') : rawRows.value.map(r => ({ name: String(r[0]).split('.').pop(), columns: [] }))
const complete = useSqlComplete({ getSql: () => sql.value, setSql: v => sql.value = v,
  tables: completeTables, columns: () => collectColumns(completeTables(), [...dataCols.value, ...qCols.value.map(c => c.title)]),
  enabled: () => settingBool('database/查询/自动补全') })
const offCompleteSetting = onSettingsChange(k => { if (k === 'database/查询/自动补全' && !settingBool('database/查询/自动补全')) complete.close() })
onUnmounted(() => offCompleteSetting())

function toast(m){ dispatchEvent(new CustomEvent('lmdesk:toast',{detail:m})) }
function runSelected() {
  const el = sqlEditor.value
  if (!el) { tab.value = $t('SQL 查询'); ran.value = $t('请先在编辑器中选中语句，或将光标置于要执行的语句内'); toast(ran.value); return }
  const pick = pickSqlToExecute(sql.value, el.selectionStart ?? 0, el.selectionEnd ?? 0)
  if (!pick.sql) {
    ran.value = pick.reason === 'empty-selection' ? $t('选中的内容为空，未执行') : $t('光标处没有可执行的语句，未执行')
    toast(ran.value); return
  }
  toast(pick.source === 'selection' ? $t('执行选中语句') : $t('执行光标所在语句'))
  run(pick.sql)
}
function saveQuery(){
  if(!sql.value.trim()){ ran.value=$t('请先输入 SQL 再保存'); toast($t('请先输入 SQL 再保存')); return }
  try{ const k='lmdesk-saved-queries'; const list=JSON.parse(localStorage.getItem(k)||'[]')
    list.unshift({sql:sql.value,at:Date.now()}); localStorage.setItem(k,JSON.stringify(list.slice(0,50)))
    ran.value=$t('查询已保存到本地'); toast($t('查询已保存到本地'))
  }catch{ toast($t('保存查询失败')) }
}
function pick(n){ sel.value=n.label; if (n.db || n.kind === 'database') rememberLastDb(props.asset, n.db || n.name); else if (!real && n.depth === 0) rememberLastDb(props.asset, n.label); if(real&&(n.kind==='table'||n.kind==='view')){ curTable.value={name:n.name,schema:n.schema,db:n.db,kind:n.kind}; tab.value=$t('数据'); loadPage(1); return } if(n.tab) tab.value=n.tab }
function refresh(){ if(real) return connectReal(); msg.value=$t('对象树已刷新 · ')+new Date().toLocaleTimeString() }
async function copySql(){ const ddl = await buildDdl(); try{ await navigator.clipboard.writeText(ddl); msg.value=$t('已复制建表 SQL') }catch{ msg.value=$t('复制失败：浏览器未授权剪贴板') } }
function run(sqlText = sql.value){ if(real) return runReal(sqlText); ran.value=$t('执行成功 · 返回 ')+Math.min(4,shownRows.value.length)+$t(' 行 · 耗时 18 ms') }

// ---- 真数据对接：Tauri + 真连接走真命令，浏览器/模拟连接保留上方模拟数据 ----
const real = isReal(props.asset)
const connErr = ref(''), connecting = ref(false), loading = ref(false)
const metaTables = ref([]), curTable = ref(null)
const page = ref(1), pageSize = ref(50), total = ref(0), totalCached = ref(false)
const dataCols = ref([]), dataRows = ref([]), selData = ref(null), editing = ref(null), draft = ref(null)
const dataMsg = ref(''), dataSql = ref(''), qCols = ref([]), qRows = ref([])
const totalPages = computed(() => Math.max(1, Math.ceil(total.value / pageSize.value)))
let loadSeq = 0
// ---- 实时信息 / 账号 / 索引：真模式调后端命令渲染结果集，错误如实展示 ----
const infoSets = ref({})
async function loadInfo(key) {
  if (!real) return
  if (key === 'indexes' && !((curTable.value?.name || null))) {
    infoSets.value = { ...infoSets.value, indexes: { loading: false, err: $t('请先选择一张表 / 集合'), sets: [] } }; return
  }
  infoSets.value = { ...infoSets.value, [key]: { ...(infoSets.value[key] || {}), loading: true, err: '' } }
  try {
    const res = key === 'realtime' ? await dbRealtimeInfo(rawOf(props.asset))
      : key === 'users' ? await dbUsers(rawOf(props.asset))
      : await dbIndexes(rawOf(props.asset), (curTable.value?.schema || curTable.value?.db || null), (curTable.value?.name || null))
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
  else if (extra.value[t]) loadExtra(t)
}
function walkMeta(nodes) {
  const dbs = [], tables = []
  const walk = (ns, db, schema) => { for (const n of ns || []) {
    if (n.kind === 'database') { if (!dbs.includes(n.name)) dbs.push(n.name); walk(n.children, n.name, schema) }
    else if (n.kind === 'schema') walk(n.children, db, n.name)
    else if (n.kind === 'table' || n.kind === 'view' || n.kind === 'collection')
      tables.push({ name: n.name, db: db || schema || '', schema: schema || db || '', kind: n.kind, children: n.children || [], comment: n.comment || '', stats: n.stats || null, column_count: n.column_count ?? null })
    else walk(n.children, db, schema)
  } }
  walk(nodes, '', '')
  return { dbs, tables }
}
const qualName = () => curTable.value?.schema
  ? quoteIdent(curTable.value.schema) + '.' + quoteIdent(curTable.value.name) : quoteIdent(curTable.value.name)
async function connectReal() {
  if (!real) return
  connecting.value = true; connErr.value = ''
  try {
    const t = await dbTestConnection(rawOf(props.asset))
    if (t === false || t?.ok === false) throw new Error(t?.message || t?.error || $t('连接测试失败'))
    const meta = await dbMetadata(rawOf(props.asset))
    const { dbs: md, tables: mt } = walkMeta(meta)
    metaTables.value = mt
    const nodes = []
    const walk = (ns, depth, db, schema) => { for (const n of ns || []) {
      if (n.kind === 'database') {
        nodes.push({ depth, icon: 'mdi-database', label: n.name, cnt: (n.children || []).length ? String(n.children.length) : '', tab: $t('概览'), kind: n.kind, name: n.name, db: n.name, schema: '' })
        walk(n.children, depth + 1, n.name, schema)
      } else if (n.kind === 'schema') {
        nodes.push({ depth, icon: 'mdi-folder-outline', label: n.name, cnt: (n.children || []).length ? String(n.children.length) : '', tab: $t('表'), kind: n.kind, name: n.name, db, schema: n.name })
        walk(n.children, depth + 1, db, n.name)
      } else if (n.kind === 'table' || n.kind === 'view' || n.kind === 'collection') {
        nodes.push({ depth, icon: n.kind === 'view' ? 'mdi-eye-outline' : 'mdi-table', label: n.name, cnt: '', tab: n.kind === 'view' ? $t('视图') : $t('表'), kind: n.kind, name: n.name, db, schema: schema || db })
      } else walk(n.children, depth, db, schema)
    } }
    walk(meta, 0, '', '')
    tree.value = nodes
    cols.value = colNames.map((x,i)=>({key:'c'+i,title:x}))
    rawRows.value = mt.map(t => { const c = tableMetaCells(t.stats)
      const size = (t.stats?.data_length ?? 0) + (t.stats?.index_length ?? 0)
      return [(t.schema?t.schema+'.':'')+t.name, t.comment||'—', c.owner, c.tablespace, c.rows,
        t.stats?.data_length == null ? '—' : fmtBytes(size)] })
    const views = mt.filter(x => x.kind === 'view')
    cards.value = [[$t('表数量'), String(mt.filter(x => x.kind === 'table').length), $t('视图 ') + views.length + $t(' 个')],
      [$t('数据库'), String(md.length || new Set(mt.map(x => x.db).filter(Boolean)).size), md.join('、') || '—'],
      [$t('连接状态'), $t('已连接'), (props.asset?.host || '') + ':' + (props.asset?.port || '')],
      [$t('对象总数'), String(mt.length), $t('元数据树')]]
    for (const k of Object.keys(extra.value)) {
      if (k === $t('视图')) extra.value[k] = { cols: [{ key: 'c0', title: $t('名称') }, { key: 'c1', title: $t('模式') }, { key: 'c2', title: $t('数据库') }],
        rows: views.map(x => [(x.schema ? x.schema + '.' : '') + x.name, x.schema || '—', x.db || '—']) }
      else if (EXTRA_QUERIES[k]) loadExtra(k)
    }
    const lastDb = await restoreLastDb(props.asset, [...new Set(mt.map(x => x.db).filter(Boolean))], settingBool('database/连接/打开连接时自动选择上次库'))
    curTable.value = (lastDb && mt.find(x => x.db === lastDb && x.kind === 'table')) || mt.find(x => x.kind === 'table') || mt[0] || null
    sel.value = curTable.value?.name || nodes[0]?.label || ''
    selRow.value = rawRows.value[0] ? toObj(rawRows.value[0]) : null
    msg.value = $t('已连接 · ') + mt.length + $t(' 个对象')
    if (curTable.value) await loadPage(1)
    else { dataCols.value = []; dataRows.value = []; total.value = 0; dataMsg.value = $t('未发现表') }
  } catch (e) {
    connErr.value = errText(e)
    tree.value = []; rawRows.value = []; selRow.value = null; curTable.value = null
    dataCols.value = []; dataRows.value = []; total.value = 0; qCols.value = []; qRows.value = []
    cards.value = [[$t('连接状态'), $t('连接失败'), $t('见上方错误信息')]]
    for (const k of Object.keys(extra.value)) extra.value[k] = { cols: extra.value[k].cols, rows: [] }
  } finally { connecting.value = false }
}
onMounted(async () => { if (!real) { const lastDb = await restoreLastDb(props.asset, tree.value.filter(n => n.depth === 0).map(n => n.label), settingBool('database/连接/打开连接时自动选择上次库')); if (lastDb) sel.value = lastDb } })
onMounted(connectReal)
const transfer = ref(null)
function openTransfer(mode, kind) { transfer.value = { mode, kind } }
function onTransferDone() { if (real) connectReal() }
function onHotkeyAction(e) {
  const a = e.detail
  if (a === 'executeQuery') { tab.value = $t('SQL 查询'); run() }
  else if (a === 'executeSelected') runSelected()
  else if (a === 'saveQuery') saveQuery()
  else if (a === 'exportResult') openTransfer('export', tab.value === $t('SQL 查询') ? 'query' : 'table')
  else if (a === 'refreshTables') refresh()
  else if (a === 'newQuery') tab.value = $t('SQL 查询')
}
onMounted(() => addEventListener('lmdesk:hotkey', onHotkeyAction))
onUnmounted(() => removeEventListener('lmdesk:hotkey', onHotkeyAction))
function openRow(r) {
  if (!real) return
  const t = metaTables.value.find(x => ((x.schema ? x.schema + '.' : '') + x.name) === r.c0 || x.name === r.c0)
  if (!t) { msg.value = $t('未找到对应表对象'); return }
  curTable.value = t; sel.value = t.name; if (t.db) rememberLastDb(props.asset, t.db); tab.value = $t('数据'); loadPage(1)
}
async function loadPage(p, force = false) {
  if (!real || !curTable.value) return
  const seq = ++loadSeq
  page.value = Math.max(1, p); loading.value = true; dataMsg.value = ''
  try {
    const r = await dbTablePage(rawOf(props.asset), curTable.value.schema || null, curTable.value.name, page.value, pageSize.value, force)
    if (seq !== loadSeq) return
    dataCols.value = r?.columns || []
    dataRows.value = (r?.rows || []).map(row => Array.isArray(row) ? row : dataCols.value.map(c => row?.[c]))
    total.value = r?.total ?? dataRows.value.length; totalCached.value = !!r?.total_cached
    selData.value = null; editing.value = null; draft.value = null
    dataSql.value = 'SELECT * FROM ' + qualName() + ' LIMIT ' + pageSize.value + ' OFFSET ' + (page.value - 1) * pageSize.value
    if (!dataRows.value.length && total.value > 0 && page.value > totalPages.value) return loadPage(totalPages.value)
  } catch (e) {
    if (seq !== loadSeq) return
    dataMsg.value = $t('加载表数据失败：') + errText(e); dataCols.value = []; dataRows.value = []; total.value = 0
  } finally { if (seq === loadSeq) loading.value = false }
}
function refreshData() { if (real) loadPage(page.value, true) }
async function runReal(sqlText = sql.value) {
  queryError.value = ''; ran.value = $t('执行中…')
  const t0 = performance.now()
  try {
    const res = await dbExecute(rawOf(props.asset), sqlText)
    const sets = Array.isArray(res) ? res : [res]
    const first = sets.find(s => s?.columns?.length) || sets[0] || {}
    qCols.value = (first.columns || []).map((c, i) => ({ key: 'c' + i, title: c }))
    qRows.value = (first.rows || []).map(row => toObj((Array.isArray(row) ? row : qCols.value.map(c => row?.[c.title])).map(fmtCell)))
    const aff = sets.reduce((a, s) => a + (s?.affected || 0), 0)
    ran.value = $t('执行成功 · 返回 ') + qRows.value.length + $t(' 行') + (aff ? $t(' · 影响 ') + aff + $t(' 行') : '')
      + (sets.length > 1 ? $t(' · 共 ') + sets.length + $t(' 个结果集，仅显示第一个') : '') + ' · ' + Math.round(performance.now() - t0) + ' ms'
  } catch (e) {
    qCols.value = []; qRows.value = []
    queryError.value = errText(e); ran.value = $t('执行失败：') + errText(e)
  }
}
function whereClause(row) {
  const parts = []
  dataCols.value.forEach((c, i) => {
    const v = row[i]
    if (v === null || v === undefined) parts.push(quoteIdent(c) + ' IS NULL')
    else if (typeof v === 'boolean') parts.push(quoteIdent(c) + ' = ' + (v ? 'TRUE' : 'FALSE'))
    else if (typeof v === 'object') { /* 对象列无法安全定位，跳过 */ }
    else if (v === '') parts.push(quoteIdent(c) + " = ''")
    else parts.push(quoteIdent(c) + ' = ' + sqlLiteral(v))
  })
  return parts.join(' AND ')
}
async function execWrite(sqlText, label) {
  try {
    const res = await dbExecute(rawOf(props.asset), sqlText)
    const sets = Array.isArray(res) ? res : [res]
    const aff = sets.reduce((a, s) => a + (s?.affected || 0), 0)
    await loadPage(page.value)
    dataMsg.value = label + $t('成功') + (aff ? $t(' · 影响 ') + aff + $t(' 行') : '')
    return true
  } catch (e) { dataMsg.value = label + $t('失败：') + errText(e); return false }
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
  if (!curTable.value || !dataCols.value.length) { dataMsg.value = $t('请先打开一张有数据的表再新增行'); return }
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
// ---- extra 页签真查询 / 新建库表 / 结构 / 复制 SQL / 格式化 / 执行计划 ----
const EXTRA_QUERIES = {
  [$t('视图')]: "SELECT schemaname || '.' || viewname, viewowner, left(definition, 120) FROM pg_views WHERE schemaname NOT IN ('pg_catalog','information_schema') ORDER BY 1",
  [$t('物化视图')]: "SELECT schemaname || '.' || matviewname, matviewowner, CASE WHEN ispopulated THEN '已填充' ELSE '未填充' END, pg_size_pretty(pg_total_relation_size(quote_ident(schemaname) || '.' || quote_ident(matviewname))) FROM pg_matviews ORDER BY 1",
  [$t('序列')]: "SELECT sequence_schema || '.' || sequence_name, data_type, start_value, increment, minimum_value, maximum_value FROM information_schema.sequences ORDER BY 1",
  [$t('函数')]: "SELECT n.nspname || '.' || p.proname, pg_get_function_identity_arguments(p.oid), pg_get_function_result(p.oid), l.lanname, pg_get_userbyid(p.proowner) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace JOIN pg_language l ON l.oid = p.prolang WHERE n.nspname NOT IN ('pg_catalog','information_schema') ORDER BY 1 LIMIT 500",
}
const EXTRA_COLS = {
  [$t('视图')]: [$t('名称'),$t('所有者'),$t('定义摘要')], [$t('物化视图')]: [$t('名称'),$t('所有者'),$t('状态'),$t('大小')],
  [$t('序列')]: [$t('名称'),$t('类型'),$t('起始值'),$t('递增'),$t('最小值'),$t('最大值')], [$t('函数')]: [$t('名称'),$t('参数'),$t('返回类型'),$t('语言'),$t('所有者')],
}
const extraLoading = ref(false); const extraErr = ref('')
async function loadExtra(t) {
  if (!real || !EXTRA_QUERIES[t]) return
  extraLoading.value = true; extraErr.value = ''
  try {
    const res = await dbExecute(rawOf(props.asset), EXTRA_QUERIES[t])
    const set = (Array.isArray(res) ? res : [res])[0] || {}
    extra.value[t] = { cols: EXTRA_COLS[t].map((x, i) => ({ key: 'c' + i, title: x })),
      rows: (set.rows || []).map(r => (Array.isArray(r) ? r : Object.values(r)).map(v => fmtCell(v))) }
  } catch (e) { extraErr.value = errText(e) } finally { extraLoading.value = false }
}
const dbDlg = ref({ open: false, name: '', extra: '', readonly: false })
const structDlg = ref({ open: false, name: '', rows: [], err: '' })
const dlgBusy = ref(false)
async function submitDbDlg() {
  const name = dbDlg.value.name.trim()
  if (!name) { msg.value = $t('请填写名称'); return }
  if (!real) { dbDlg.value.open = false; msg.value = $t('新建数据库（模拟）：') + name; return }
  dlgBusy.value = true
  try {
    const stmt = 'CREATE DATABASE ' + quoteIdent(name) + (dbDlg.value.extra.trim() ? ' TEMPLATE ' + quoteIdent(dbDlg.value.extra.trim()) : '')
    await dbExecute(rawOf(props.asset), stmt)
    dbDlg.value.open = false; msg.value = $t('数据库已创建：') + name
    connectReal()
  } catch (e) { msg.value = $t('执行失败：') + errText(e) } finally { dlgBusy.value = false }
}
function selTableParts() {
  const raw = selRow.value?.c0 || (curTable.value ? (curTable.value.schema ? curTable.value.schema + '.' : '') + curTable.value.name : '')
  const parts = String(raw).split('.')
  return parts.length > 1 ? { schema: parts.slice(0, -1).join('.'), name: parts[parts.length - 1], raw } : { schema: '', name: raw, raw }
}
async function fetchColumns() {
  const { schema, name } = selTableParts()
  const where = "table_name = " + sqlLiteral(name) + (schema ? " AND table_schema = " + sqlLiteral(schema) : '')
  const res = await dbExecute(rawOf(props.asset),
    "SELECT column_name, data_type, is_nullable, COALESCE(column_default, '') FROM information_schema.columns WHERE " + where + " ORDER BY ordinal_position")
  const set = (Array.isArray(res) ? res : [res])[0] || {}
  return (set.rows || []).map(r => (Array.isArray(r) ? r : Object.values(r)).map(v => fmtCell(v)))
}
async function showStructure() {
  const { raw } = selTableParts()
  structDlg.value = { open: true, name: raw, rows: [], err: '' }
  if (!real) {
    structDlg.value.rows = [['id','bigint','NO',''],['name','varchar(100)','YES',''],['created_at','timestamp','NO','now()']]
    return
  }
  try { structDlg.value.rows = await fetchColumns() }
  catch (e) { structDlg.value.err = errText(e) }
}
async function buildDdl() {
  const { raw } = selTableParts()
  if (!real) return 'CREATE TABLE ' + raw + ' (\n  id BIGINT PRIMARY KEY,\n  name VARCHAR(100),\n  created_at TIMESTAMP DEFAULT now()\n);'
  try {
    const rows = await fetchColumns()
    if (!rows.length) return $t('-- 未查到 ') + raw + $t(' 的列信息')
    const lines = rows.map(r => '  ' + quoteIdent(r[0]) + ' ' + r[1] + (r[2] === 'NO' ? ' NOT NULL' : '') + (r[3] ? ' DEFAULT ' + r[3] : ''))
    return 'CREATE TABLE ' + raw.split('.').map(quoteIdent).join('.') + ' (\n' + lines.join(',\n') + '\n);'
  } catch (e) { return '-- 生成建表 SQL 失败：' + errText(e) }
}
function formatSql() {
  sql.value = sql.value
    .replace(/\b(select|from|where|left join|right join|inner join|join|group by|order by|limit|having|union all|insert into|values|update|set|delete from)\b/gi, m => '\n' + m.toUpperCase())
    .replace(/^\n+/, '').replace(/\n{2,}/g, '\n')
  msg.value = $t('已格式化 SQL')
}
async function explainSql() {
  if (!real) { ran.value = $t('执行计划（模拟）：Seq Scan → Sort → Limit'); return }
  const stmt = sql.value.trim().replace(/;+\s*$/, '')
  if (!stmt) { ran.value = $t('请先填写 SQL'); return }
  ran.value = $t('正在生成执行计划…')
  try {
    const res = await dbExecute(rawOf(props.asset), 'EXPLAIN ' + stmt)
    const set = (Array.isArray(res) ? res : [res])[0] || {}
    qCols.value = (set.columns || ['QUERY PLAN']).map((c, i) => ({ key: 'c' + i, title: c }))
    qRows.value = (set.rows || []).map(row => toObj((Array.isArray(row) ? row : Object.values(row)).map(fmtCell)))
    ran.value = $t('执行计划已生成 · ') + qRows.value.length + $t(' 行')
  } catch (e) { ran.value = $t('执行计划失败：') + errText(e) }
}
// ---- ER 图 / 数据同步 / 查询历史入口 ----
const showSync = ref(false)
// ---- 表设计器入口 ----
const designer = ref(null), ctxMenu = ref(null)
function designerTarget(row) {
  if (row?.c0) { const parts = String(row.c0).split('.')
    return parts.length > 1 ? { schema: parts.slice(0,-1).join('.'), table: parts[parts.length-1] }
      : { schema: curTable.value?.schema || 'public', table: row.c0 } }
  if (curTable.value) return { schema: curTable.value.schema || 'public', table: curTable.value.name }
  const parts = selTableParts()
  return parts.name ? { schema: parts.schema || 'public', table: parts.name } : null
}
function openDesigner(target) {
  designer.value = target ? { ...target, isNew: false }
    : { schema: curTable.value?.schema || 'public', table: '', isNew: true }
}
function openDesignerSel() {
  const t = designerTarget(selRow.value)
  if (!t?.table) { msg.value = $t('请先在表列表中选择一张表再设计'); return }
  openDesigner(t)
}
function openCtx(row, i, e) { selRow.value = row; ctxMenu.value = { x: e.clientX, y: e.clientY, target: designerTarget(row) } }
function onDesignerDone(info) {
  const wasNew = designer.value?.isNew, schema = designer.value?.schema
  designer.value = null
  if (real) { connectReal(); return }
  if (wasNew && info?.name) rawRows.value.unshift([(schema ? schema + '.' : '') + info.name, $t('新建表'), '', '', '0', '—'])
  msg.value = (wasNew ? $t('表已创建（模拟）：') : $t('表结构已更新（模拟）：')) + (info?.name || '')
}
const showAiSql = ref(false), queryError = ref('')
function askAiErr() { askAiAboutError({ asset: props.asset, assetId: props.asset?.raw?.id ?? props.asset?.id ?? '', assetName: props.asset?.name || '', dialect: 'PostgreSQL', sql: sql.value, error: queryError.value }) }
function onFillSql(sqlText, runIt) { sql.value = sqlText; tab.value = $t('SQL 查询'); if (runIt) run() }
function onFillEvent(e) {
  const d = e.detail
  if (d && ((d.assetId == null && !d.assetName) || String(d.assetId) === String(props.asset?.raw?.id ?? props.asset?.id) || d.assetName === props.asset?.name))
    onFillSql(d.sql, d.run)
}
onMounted(() => { addEventListener('lmdesk:fill-sql', onFillEvent)
  const p = takePendingFill(props.asset); if (p) onFillSql(p.sql, p.run) })
onUnmounted(() => removeEventListener('lmdesk:fill-sql', onFillEvent))
</script>
<style scoped>
.view{height:100%;min-height:660px;display:flex;flex-direction:column;background:var(--surface);border:1px solid var(--border-soft);border-radius:6px;overflow:hidden;font-size:12px}
.head{display:flex;align-items:center;gap:9px;height:40px;padding:0 12px;border-bottom:1px solid var(--border-soft)}
.head h2{font-size:13px;margin:0;font-weight:650}
.head .sub{color:var(--muted);font-size:12px}
.head .sp{flex:1}
.body{flex:1;min-height:0;display:flex}
.tree{width:246px;flex:none;border-right:1px solid var(--border-soft);background:var(--asset-bg);display:flex;flex-direction:column;min-height:0}
.tree-tools{display:flex;gap:2px;height:35px;padding:5px 8px;align-items:center;border-bottom:1px solid var(--border-soft)}
.tree-tools input{flex:1;min-width:0}
.tree-scroll{flex:1;overflow:auto;padding:4px 0}
.node{display:flex;align-items:center;gap:6px;height:30px;padding:0 8px;border-radius:0;transition:background-color .2s var(--ease);cursor:pointer;white-space:nowrap;font-size:12px}
.node:hover{background:var(--hover)} .node.on{background:var(--tree-selected)}
.node .cnt{margin-left:auto;color:var(--muted);font-size:11px}
.node .ro{font-size:10.5px;color:var(--warning);border:1px solid var(--warning);border-radius:3px;padding:0 3px}
.main{flex:1;min-width:0;display:flex;flex-direction:column}
.tabs{display:flex;gap:2px;padding:0 10px;border-bottom:1px solid var(--border-soft);overflow-x:auto}
.tabs button{height:32px;padding:0 12px;font-size:12px;color:var(--muted);border-bottom:2px solid transparent;margin-bottom:-1px;white-space:nowrap}
.tabs button.on{color:var(--text);font-weight:600;border-bottom-color:var(--thick-border)}
.toolbar{display:flex;align-items:center;gap:7px;min-height:35px;padding:3px 10px;border-bottom:1px solid var(--border-soft);flex-wrap:wrap}
.toolbar .search{width:175px;height:24px;background:var(--input-bg);font-size:12px}
.content{flex:1;min-height:0;overflow:auto;padding:10px}
.foot{display:flex;gap:16px;align-items:center;height:25px;padding:0 10px;font-size:10px;border-top:1px solid var(--border-soft);color:var(--muted);font-size:11px;background:var(--surface-2)}
.sqlbox{width:100%;height:190px;font-size:var(--editor-font-size);border:1px solid var(--border-soft);border-radius:4px;background:var(--editor);padding:11px 13px;font-family:var(--mono);line-height:1.5;resize:vertical;outline:none}
.sqlbox:focus{border-color:var(--primary)}
.sql-complete-wrap{position:relative}
.sql-complete-wrap .sqlbox{display:block}
.sql-complete{position:absolute;z-index:30;min-width:220px;max-height:208px;overflow:auto;background:var(--surface);color:var(--text);border:1px solid var(--border-soft);border-radius:6px;box-shadow:0 8px 24px rgba(0,0,0,.18);padding:4px}
.sc-item{display:flex;justify-content:space-between;gap:16px;padding:4px 8px;border-radius:4px;cursor:pointer;font-family:var(--mono);font-size:12px;white-space:nowrap}
.sc-item.on{background:var(--selected-list);color:var(--selected-font)}
.sc-kind{color:var(--muted);font-size:11px}
.dgrid.result-grid{font-size:var(--result-font-size,12px)}
:global(html.null-italic) .dgrid.result-grid td.null-italic{font-style:italic}
.kv{display:grid;grid-template-columns:repeat(auto-fit,minmax(170px,1fr));gap:11px;margin-bottom:12px}
.kv .card{padding:12px 14px}.kv .lb{color:var(--muted);font-size:11px}.kv .val{font-size:16px;font-family:Roboto,sans-serif;font-weight:650;margin-top:3px;word-break:break-all}
.dlg-form{display:flex;flex-direction:column;gap:10px}.dlg-form label{display:flex;flex-direction:column;gap:4px;font-size:12px;color:var(--muted)}.dlg-form .chk{flex-direction:row;align-items:center;gap:7px}
.notice{display:flex;gap:8px;align-items:flex-start;padding:9px 12px;border-radius:4px;background:var(--primary-soft);font-size:12px;margin-bottom:12px}
.mono{font-family:ui-monospace,Menlo,Consolas,monospace}

.dgrid{width:100%;border-collapse:collapse;font-size:12px;border:1px solid var(--border-soft);border-radius:4px}
.dgrid th{text-align:left;height:30px;padding:2px 6px;background:var(--th-bg);color:var(--text-2);font-weight:500;border-bottom:1px solid var(--border-soft);white-space:nowrap}
.dgrid td{height:30px;padding:0 6px;border-bottom:1px solid var(--border-soft);white-space:nowrap}
.dgrid tbody tr{transition:background-color .2s var(--ease),color .2s var(--ease)}.dgrid tbody tr:nth-child(even):not(.sel){background:var(--tr-striped)}
.dgrid tbody tr.sel td{background:var(--selected-list);color:var(--selected-font)}
.hotkey{font-size:9px;opacity:.75}
</style>
