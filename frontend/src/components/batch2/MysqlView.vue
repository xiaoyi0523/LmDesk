<template>
<div class="root">
  <div v-if="real&&connErr" class="msg warn" style="margin:8px 12px 0">{{ $t('连接失败：{0}', [connErr]) }}<button class="lm-btn ghost" @click="connectReal">{{ $t('重试') }}</button></div>
  <div v-if="designerMsg" class="msg warn" style="margin:8px 12px 0">{{ designerMsg }}<button class="lm-btn ghost" @click="designerMsg=''">{{ $t('关闭') }}</button></div>
  <div v-if="real&&connecting" class="msg" style="margin:8px 12px 0">{{ $t('正在连接并加载元数据…') }}</div>

  <!-- 表/视图/序列/存储过程列表（参考实现：工具栏 + 网格，无内嵌树/页签） -->
  <template v-if="isListTab">
    <div class="toolbar">
      <button v-if="!currentCat" class="tbtn green" @click="openQuery"><v-icon size="15">mdi-table-search</v-icon>{{ $t('新建查询') }}</button>
      <button class="tbtn blue" @click="openDesigner('')"><v-icon size="15">mdi-table-plus</v-icon>{{ $t('新建') }}</button>
      <button class="tbtn teal" @click="refresh"><v-icon size="15">mdi-refresh</v-icon>{{ $t('刷新') }}</button>
      <span class="sp"></span>
      <span class="sel-info">{{ $t('已选择 {0} 项,共 {1} 项', [checked.size, filtered.length]) }}</span>
      <span class="sp"></span>
      <div class="seg view-seg">
        <button :class="{on:viewMode==='list'}" :title="$t('列表视图')" @click="viewMode='list'"><v-icon size="15">mdi-format-list-bulleted</v-icon></button>
        <button :class="{on:viewMode==='grid'}" :title="$t('网格视图')" @click="viewMode='grid'"><v-icon size="15">mdi-view-grid-outline</v-icon></button>
      </div>
      <input ref="searchInput" v-model="kw" class="lm-input list-search" :placeholder="$t('名称/注释 (')+hotkeyLabel('find')+')'">
      <DdlPopover :open="ddlOpen" :text="ddlText" title="DDL" @close="ddlOpen=false" @copy="copyText(ddlText,$t('DDL 已复制'))">
        <button class="tbtn plain" :class="{on:ddlOpen}" :title="$t('查看 DDL (Ctrl+Alt+S)')" @click="toggleDdl"><v-icon size="15">mdi-code-tags</v-icon>DDL <span class="hotkey">(Ctrl+Alt+S)</span></button>
      </DdlPopover>
    </div>
    <div v-if="viewMode==='grid'" class="card-grid">
      <div v-for="r in groupedRows" :key="(r._dir?'dir:':'')+r.name" class="table-card" :class="{sel:!r._dir&&checked.has(r.name)}"
           @click="pickRow(r,$event)" @dblclick="openData(r)" @contextmenu.prevent="openCtx($event,r)">
        <v-icon size="20" :color="r._dir?'#E8B93C':'#5B9E46'">{{ r._dir ? (r._collapsed?'mdi-folder':'mdi-folder-open') : 'mdi-table' }}</v-icon><b>{{ r.name }}</b><span class="muted">{{ r.comment }}</span>
      </div>
      <div v-if="!groupedRows.length" class="empty">{{ $t('暂无数据') }}</div>
    </div>
    <div v-else class="grid-wrap"><CanvasGrid :columns="listCols" :rows="groupedRows" header-bg="card"
              :row-height="25" :header-height="27" sort-icon-mode="always"
              :sort-key="sortKey" :sort-dir="sortDir" :selected-indexes="listSelIdx"
              @sort="({key}) => sortBy(key)" @row-click="(r, i, e) => pickRow(r, e)"
              @blank-click="clearListSel"
              @row-dblclick="r => openData(r)" @row-contextmenu="(r, i, e) => openCtx(e, r)" /></div>
  </template>

  <!-- 查询（参考实现实测：action-bar 高48，[连接][库] 运行全部/执行计划/AI/格式化/压缩/导出/保存，编辑器空开，底部 sql-info 高30） -->
  <template v-else-if="tab===$t('查询')">
    <div class="toolbar query-bar">
      <select class="lm-input qsel" :value="props.asset?.name"><option>{{ props.asset?.name }}</option></select>
      <select v-model="db" class="lm-input qsel" @change="pickDb(db)"><option v-for="d in dbs" :key="d">{{ d }}</option></select>
      <button class="tbtn teal" @click="run"><v-icon size="15">mdi-arrow-right-drop-circle-outline</v-icon>{{ $t('运行全部') }} <span class="hotkey">({{ hotkeyLabel('executeQuery') }})</span></button>
      <button class="tbtn blue" @click="explain"><v-icon size="15">mdi-cog-play-outline</v-icon>{{ $t('执行计划') }}</button>
      <button class="tbtn plain" @click="showAiSql=true"><v-icon size="15">mdi-creation-outline</v-icon>AI</button>
      <button v-if="queryError" class="tbtn plain" @click="askAiErr"><v-icon size="15">mdi-help-circle-outline</v-icon>{{ $t('问 AI') }}</button>
      <button class="tbtn plain" @click="formatSql">{{ $t('格式化') }}</button>
      <button class="tbtn plain" @click="compressSql">{{ $t('压缩') }}</button>
      <button class="tbtn plain" @click="openTransfer('export','query')">{{ $t('导出') }}<v-icon size="13">mdi-chevron-down</v-icon></button>
      <button class="tbtn plain" @click="saveQuery"><v-icon size="15">mdi-content-save-outline</v-icon>{{ $t('保存') }} <span class="hotkey">({{ hotkeyLabel('saveQuery') }})</span></button>
      <span class="sp"></span><span v-if="runMsg" class="muted">{{ runMsg }}</span></div>
    <div class="split">
      <div class="editor-wrap" :style="{flex:resultRows.length||queryError?1.1:1}"><div class="gutter"><div v-for="i in lines" :key="i">{{ i }}</div></div>
        <textarea ref="sqlEditor" v-model="sql" class="code" spellcheck="false" @input="complete.refresh" @keydown="complete.onKeydown" @blur="complete.close"></textarea><div v-if="complete.open.value" class="sql-complete" :style="complete.style.value"><div v-for="(it,i) in complete.items.value" :key="it.kind+it.label" class="sc-item" :class="{on:i===complete.index.value}" @mousedown.prevent="complete.accept(i)"><span>{{ it.label }}</span><span class="sc-kind">{{ it.detail }}</span></div></div></div>
      <template v-if="resultRows.length||queryError">
        <div class="pane-h"><v-icon size="15">mdi-table</v-icon>{{ $t('结果') }} <span class="muted" style="font-weight:400">{{ resultRows.length }} {{ $t('行') }}{{ real?'':$t(' · 耗时 12 ms') }}</span>
          <span style="flex:1"></span><button class="lm-btn ghost" @click="openTransfer('export','query')">{{ $t('导出结果') }}</button></div>
        <div v-if="queryError" class="msg warn" style="margin:8px 12px">{{ queryError }}</div>
        <div v-else class="grid-wrap" style="flex:1"><CanvasGrid :columns="resultGridCols" :rows="resultRows" /></div>
      </template>
    </div>
    <div class="pagerbar sql-info">
      <button class="lm-icon-btn" :title="$t('查询历史')" @click="tab=$t('查询历史')"><v-icon size="14">mdi-history</v-icon></button>
      <span class="sp"></span>
      <span>{{ $t('限制查询数量：') }}</span>
      <select v-model="limitSel" class="page-size"><option value="无限制">{{ $t('无限制') }}</option><option>100</option><option>1000</option><option>10000</option></select>
    </div>
  </template>

  <!-- 表数据（参考实现：提交/回滚工具栏 + 双行表头 + 行号栏 + 底部页码栏） -->
  <template v-else-if="tab===$t('数据')">
    <div class="toolbar">
      <button class="tbtn blue" :title="$t('提交')" @click="commitPending"><v-icon size="15">mdi-check-circle-outline</v-icon>{{ $t('提交') }}</button>
      <button class="tbtn red" :title="$t('回滚')" @click="rollbackPending"><v-icon size="15">mdi-undo-variant</v-icon>{{ $t('回滚') }}</button>
      <button class="lm-icon-btn" :title="$t('刷新 (F5)')" @click="refreshData"><v-icon size="16">mdi-refresh</v-icon></button>
      <button class="lm-icon-btn" :title="$t('添加记录 (Ctrl+Insert)')" @click="onAddRow"><v-icon size="16">mdi-plus</v-icon></button>
      <button class="lm-icon-btn" :title="$t('删除记录 (Backspace)')" @click="delRow"><v-icon size="16">mdi-minus</v-icon></button>
      <button class="lm-icon-btn" :title="$t('克隆数据 (Ctrl+Shift+C)')" @click="cloneRow"><v-icon size="16">mdi-content-copy</v-icon></button>
      <button class="lm-icon-btn" :title="$t('撤销 (Ctrl+Z)')" :disabled="!hasPending" @click="rollbackPending"><v-icon size="16">mdi-undo</v-icon></button>
      <span class="vline"></span>
      <button class="lm-icon-btn" :title="$t('导出')" @click="openTransfer('export','table')"><v-icon size="16">mdi-export</v-icon></button>
      <button class="lm-icon-btn" :class="{on:filterCol!==null}" :title="filterCol!==null?$t('关闭筛选'):$t('筛选')" @click="focusFilter"><v-icon size="16">{{ filterCol!==null?'mdi-close':'mdi-filter-outline' }}</v-icon></button>
      <button class="lm-icon-btn" :title="$t('排序')" @click="sortDataBy(0)"><v-icon size="16">mdi-sort-variant</v-icon></button>
      <button class="lm-icon-btn" :title="$t('导入')" @click="openTransfer('import','csv')"><v-icon size="16">mdi-import</v-icon></button>
      <button class="lm-icon-btn" :title="$t('设计表')" @click="openDesignerSel"><v-icon size="16">mdi-table-cog</v-icon></button>
      <button class="lm-icon-btn" :title="columnView?$t('行式视图'):$t('列式视图 (Ctrl+Alt+V)')" @click="columnView=!columnView"><v-icon size="16">{{ columnView?'mdi-view-sequential-outline':'mdi-view-column-outline' }}</v-icon></button>
      <span class="sp"></span>
      <span v-if="dataMsg" class="data-msg">{{ dataMsg }}</span>
      <DdlPopover :open="ddlOpen" :text="ddlText" title="DDL" @close="ddlOpen=false" @copy="copyText(ddlText,$t('DDL 已复制'))">
        <button class="tbtn plain" :class="{on:ddlOpen}" :title="$t('查看 DDL (Ctrl+Alt+S)')" @click="toggleDdl"><v-icon size="15">mdi-code-tags</v-icon>DDL <span class="hotkey">(Ctrl+Alt+S)</span></button>
      </DdlPopover>
      <button class="lm-icon-btn" :title="$t('数据同步')" @click="openSync"><v-icon size="16">mdi-table-sync</v-icon></button>
      <button class="lm-icon-btn" :title="$t('数据库工作台')" @click="openWorkbench"><v-icon size="16">mdi-view-dashboard-outline</v-icon></button>
      <button class="lm-icon-btn" :title="$t('查询历史')" @click="tab=$t('查询历史')"><v-icon size="16">mdi-history</v-icon></button>
    </div>
    <div v-if="filterCol!==null" class="filter-bar">
      <span>{{ $t('筛选 {0} 包含', [dataCols[filterCol]]) }}</span>
      <input ref="filterInput" v-model="filterText" class="lm-input" :placeholder="$t('输入筛选值，Esc 清除')" @keyup.esc="clearFilter">
      <button class="lm-btn ghost" @click="clearFilter">{{ $t('清除') }}</button>
      <span class="muted">{{ $t('当前页内筛选') }}</span>
    </div>
    <div v-if="columnView" class="grid-wrap"><CanvasGrid :columns="columnGridCols" :rows="columnGridRows"
              bordered cell-select editable stripe-mode="third" :fill="false" :cell-pad="6" :header-height="30"
              :locked-cols="2" :empty-text="loading ? $t('加载中…') : $t('暂无数据')"
              @cell-edit="onColumnCellEdit"
              @row-contextmenu="(r, di, e, ci) => openDataCtx(e, selData ?? 0, r.srcCol)" /></div>
    <div v-else class="grid-wrap"><CanvasGrid ref="dataGridRef" :columns="dataGridCols" :rows="dataGridRows" row-number :gutter-width="40"
              :row-offset="(page-1)*pageSize" bordered cell-select editable stripe-mode="third" :fill="false" :cell-pad="6"
              :header-height="40" :active-index="dataActiveIdx" :active-col="selCell?.c ?? 0"
              :edited-cells="dataEditedCells" :deleted-rows="dataDeletedRows" :input-row="draftInputRow"
              :highlight-rows="highlightDisplayIdx" :locked-cols="lockedCols"
              :empty-text="loading ? $t('加载中…') : $t('暂无数据')"
              @row-click="onDataRowClick" @cell-edit="onDataCellEdit" @header-action="onDataHeaderAction"
              @blank-click="clearDataSel"
              @input-row-change="(ci, v) => { if (draft) draft[ci] = v }"
              @row-contextmenu="(r, di, e, ci) => r && r._idx !== undefined && openDataCtx(e, r._idx, ci >= 0 ? ci : 0)" /></div>
    <div class="pagerbar">
      <button class="lm-icon-btn" :title="$t('刷新')" @click="refreshData"><v-icon size="14">mdi-refresh</v-icon></button>
      <button class="lm-icon-btn" :title="$t('导出')" @click="openTransfer('export','table')"><v-icon size="14">mdi-export</v-icon></button>
      <span class="sp"></span>
      <span>{{ $t('已选择{0}条,当前第{1}条,共{2}条,共{3}页', [selData===null?0:1, selData===null?0:selData+1, totalRows, totalPages]) }}</span>
      <span class="pager-sep"></span>
      <label class="auto-refresh"><v-icon size="13">mdi-refresh</v-icon>{{ $t('自动刷新') }} <input type="checkbox" v-model="autoRefresh"></label>
      <button class="pager-btn" :disabled="page<=1" :title="$t('首页')" @click="gotoPage(1)"><v-icon size="14">mdi-chevron-double-left</v-icon></button>
      <button class="pager-btn" :disabled="page<=1" :title="$t('上一页')" @click="gotoPage(page-1)"><v-icon size="14">mdi-chevron-left</v-icon></button>
      <input class="page-input" :value="page" :title="$t('页码')" @keyup.enter="gotoPage(Number($event.target.value)||1)">
      <button class="pager-btn" :disabled="page>=totalPages" :title="$t('下一页')" @click="gotoPage(page+1)"><v-icon size="14">mdi-chevron-right</v-icon></button>
      <button class="pager-btn" :disabled="page>=totalPages" :title="$t('末页')" @click="gotoPage(totalPages)"><v-icon size="14">mdi-chevron-double-right</v-icon></button>
      <span class="pager-gear-wrap">
        <button class="pager-btn" :title="$t('分页设置')" @click.stop="pagerGear=!pagerGear"><v-icon size="15">mdi-cog-outline</v-icon></button>
        <span v-if="pagerGear" class="pager-gear-pop" @click.stop>
          <span class="pager-gear-title">{{ $t('每页行数') }}</span>
          <button v-for="n in PAGE_SIZES" :key="n" class="pager-gear-item" @click="setPageSize(n)">
            <v-icon size="13">{{ pageSize===n?'mdi-check':'mdi-blank' }}</v-icon>{{ $t('{0} 条/页', [n]) }}</button>
        </span>
      </span>
    </div>
  </template>

  <template v-else-if="tab===$t('实时信息')">
   <template v-if="real">
   <div class="toolbar"><b>{{ $t('实时信息') }}</b><button class="lm-btn ghost" :disabled="infoSets.realtime?.loading" @click="loadInfo('realtime')"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button><span class="muted" v-if="infoSets.realtime?.loading">{{ $t('加载中…') }}</span></div>
   <div v-if="infoSets.realtime?.err" class="msg warn" style="margin:12px">{{ $t('加载失败：{0}', [infoSets.realtime.err]) }}</div>
   <div v-else style="flex:1;min-height:0;overflow:auto">
     <template v-for="(s,si) in (infoSets.realtime?.sets||[])" :key="si">
       <div class="pane-h" v-if="(infoSets.realtime.sets||[]).length>1">{{ $t('结果集 {0} · {1} 行', [si+1, (s.rows||[]).length]) }}</div>
       <div class="grid-wrap" style="flex:none;height:240px"><CanvasGrid :columns="setGridCols(s.columns)" :rows="setGridRows(s)" /></div>
       <div v-if="!(s.rows||[]).length" class="muted" style="margin:12px">{{ $t('无数据') }}</div>
     </template>
     <div v-if="!infoSets.realtime?.loading && !(infoSets.realtime?.sets||[]).length" class="muted" style="margin:12px">{{ $t('暂无数据，点击刷新加载') }}</div>
   </div>
 </template>
   <div v-if="!real" style="padding:16px;overflow:auto">
     <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:12px">
       <div v-for="m in metrics" :key="m.label" class="lm-card" style="padding:14px 16px">
         <div class="muted" style="display:flex;gap:6px;align-items:center"><v-icon size="16">{{ m.icon }}</v-icon>{{ m.label }}</div>
         <div style="font-size:23px;font-weight:650;margin:5px 0">{{ m.value }}<span class="muted" style="font-size:12px;font-weight:400"> {{ m.unit }}</span></div>
         <div class="bar"><i :style="{width:m.percent+'%'}"></i></div><div class="small-note" style="margin-top:6px">{{ m.sub }}</div>
       </div>
     </div>
     <div class="pane-h" style="margin-top:16px;border:1px solid var(--border-soft);border-radius:8px 8px 0 0">{{ $t('当前连接 / 进程列表（SHOW PROCESSLIST）') }}</div>
     <div class="grid-wrap" style="border:1px solid var(--border-soft);border-top:0;border-radius:0 0 8px 8px">
       <table class="grid"><thead><tr><th>ID</th><th>{{ $t('用户') }}</th><th>{{ $t('主机') }}</th><th>{{ $t('数据库') }}</th><th>{{ $t('命令') }}</th><th>{{ $t('耗时(秒)') }}</th><th>{{ $t('状态') }}</th><th>SQL</th></tr></thead>
       <tbody><tr v-for="p in procs" :key="p.id"><td>{{p.id}}</td><td>{{p.user}}</td><td class="mono">{{p.host}}</td><td>{{p.db}}</td><td>{{p.cmd}}</td><td>{{p.time}}</td><td>{{p.state}}</td><td class="mono">{{p.sql}}</td></tr></tbody></table></div>
   </div>
  </template>

  <template v-else-if="tab===$t('账号')">
   <template v-if="real">
   <div class="toolbar"><b>{{ $t('账号') }}</b><button class="lm-btn ghost" :disabled="infoSets.users?.loading" @click="loadInfo('users')"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button><span class="muted" v-if="infoSets.users?.loading">{{ $t('加载中…') }}</span></div>
   <div v-if="infoSets.users?.err" class="msg warn" style="margin:12px">{{ $t('加载失败：{0}', [infoSets.users.err]) }}</div>
   <div v-else style="flex:1;min-height:0;overflow:auto">
     <template v-for="(s,si) in (infoSets.users?.sets||[])" :key="si">
       <div class="pane-h" v-if="(infoSets.users.sets||[]).length>1">{{ $t('结果集 {0} · {1} 行', [si+1, (s.rows||[]).length]) }}</div>
       <div class="grid-wrap" style="flex:none;height:240px"><CanvasGrid :columns="setGridCols(s.columns)" :rows="setGridRows(s)" /></div>
       <div v-if="!(s.rows||[]).length" class="muted" style="margin:12px">{{ $t('无数据') }}</div>
     </template>
     <div v-if="!infoSets.users?.loading && !(infoSets.users?.sets||[]).length" class="muted" style="margin:12px">{{ $t('暂无数据，点击刷新加载') }}</div>
   </div>
 </template>
   <div v-if="!real" class="toolbar"><button class="lm-btn primary" @click="fillSql(&quot;CREATE USER 'new_user'@'%' IDENTIFIED BY 'change_me';&quot;,$t('已填入建账号语句，改好后点运行'))"><v-icon size="15">mdi-account-plus-outline</v-icon>{{ $t('新建账号') }}</button><span class="muted">{{ $t('共 6 个账号') }}</span></div>
   <div v-if="!real" class="grid-wrap"><table class="grid"><thead><tr><th>{{ $t('账号') }}</th><th>{{ $t('主机') }}</th><th>{{ $t('认证插件') }}</th><th>{{ $t('全局权限') }}</th><th>{{ $t('锁定') }}</th><th>{{ $t('操作') }}</th></tr></thead>
   <tbody><tr v-for="a in accounts" :key="a.name+a.host"><td><v-icon size="15" style="vertical-align:-3px;margin-right:5px">mdi-account-outline</v-icon><b>{{a.name}}</b></td><td class="mono">{{a.host}}</td><td class="mono">{{a.plugin}}</td><td>{{a.priv}}</td><td>{{a.locked}}</td><td><button class="lm-btn ghost" @click="fillSql(`SHOW GRANTS FOR '${a.name}'@'${a.host}';`,$t('已填入查看权限语句，点运行查看'))">{{ $t('编辑权限') }}</button><button class="lm-btn ghost" style="color:var(--danger)" @click="fillSql(`DROP USER '${a.name}'@'${a.host}';`,$t('已填入删除账号语句，确认后点运行'))">{{ $t('删除') }}</button></td></tr></tbody></table></div>
  </template>

  <template v-else-if="tab===$t('索引')">
   <template v-if="real">
   <div class="toolbar"><b>{{ $t('索引{0}', [sel ? ' · ' + sel.name : '']) }}</b><button class="lm-btn ghost" :disabled="infoSets.indexes?.loading" @click="loadInfo('indexes')"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button><span class="muted" v-if="infoSets.indexes?.loading">{{ $t('加载中…') }}</span></div>
   <div v-if="infoSets.indexes?.err" class="msg warn" style="margin:12px">{{ $t('加载失败：{0}', [infoSets.indexes.err]) }}</div>
   <div v-else style="flex:1;min-height:0;overflow:auto">
     <template v-for="(s,si) in (infoSets.indexes?.sets||[])" :key="si">
       <div class="pane-h" v-if="(infoSets.indexes.sets||[]).length>1">{{ $t('结果集 {0} · {1} 行', [si+1, (s.rows||[]).length]) }}</div>
       <div class="grid-wrap" style="flex:none;height:240px"><CanvasGrid :columns="setGridCols(s.columns)" :rows="setGridRows(s)" /></div>
       <div v-if="!(s.rows||[]).length" class="muted" style="margin:12px">{{ $t('无数据') }}</div>
     </template>
     <div v-if="!infoSets.indexes?.loading && !(infoSets.indexes?.sets||[]).length" class="muted" style="margin:12px">{{ $t('暂无数据，点击刷新加载') }}</div>
   </div>
 </template>
  </template>

  <template v-else-if="tab===$t('ER 图')"><ErDiagram :asset="props.asset" :schema="db" :schemas="dbs" /></template>
  <template v-else-if="tab===$t('查询历史')">
    <div style="flex:1;min-height:0;padding:0 12px"><QueryHistory :asset="props.asset" rerun-mode="fill" @fill-sql="onFillSql" /></div>
  </template>

  <div v-if="ctxMenu" class="lm-menu" :style="{left:ctxMenu.x+'px',top:ctxMenu.y+'px'}" @click.stop>
    <div class="mi disabled">{{ $t('操作') }}</div><div class="sep"></div>
    <div v-for="m in ctxMenu.items" :key="m.action" class="mi" @click="ctxAction(m.action)">
      <v-icon size="15">{{ m.icon }}</v-icon>{{ m.label }}<span v-if="m.hotkey" class="mi-hotkey">{{ m.hotkey }}</span>
    </div>
  </div>
</div>
<TableDesigner v-if="designer" :asset="props.asset" :schema="designer.schema" :table="designer.table" kind='mysql'
  @close="designer=null" @done="onDesignerDone" />
<TransferDialog v-if="transfer" :asset="rawOf(props.asset)" :schema="transferSchema" :table="sel?.name||''" :sql="sql"
  :result-cols="resultCols" :result-rows="resultRows"
  :initial-mode="transfer.mode" :initial-kind="transfer.kind" @close="transfer=null" @done="onTransferDone" />
<DbWorkbench v-if="showWorkbench" :asset="rawOf(props.asset)" :asset-name="props.asset?.name||''" :database="db" :schemas="dbs" @close="closeWorkbench" />
<SyncDialog v-if="showSync" :source-asset="props.asset" :schema="db" @close="closeSync" />
<AiSqlDialog v-if="showAiSql" :asset="props.asset" :database="db" dialect="MySQL" @close="showAiSql=false" @fill="onFillSql($event,false)" />
</template>
<script setup>
import { errText } from '../../utils/errors.js'
import { getBinding, formatCombo, onBindingsChange, pickSqlToExecute, matchAction } from '../../utils/hotkeys.js'
import { settingBool, onSettingsChange } from '../../api/app-settings.js'
import { useSqlComplete, tableOptions, collectColumns } from '../../utils/sql-complete.js'
import { rememberLastDb, restoreLastDb } from '../../utils/last-db.js'
import { toggleObjPin, isObjPinned, sortObjsByPin, objPinsVersion } from '../../app-obj-pins.js'

import { ref, computed, onMounted, onUnmounted, watch, nextTick } from 'vue'
import { dbTestConnection, dbListDatabases, dbListTables, dbListColumns, dbTablePage, dbExecute, dbRealtimeInfo, dbUsers, dbIndexes } from '../../api/tauri.js'
import { isReal, rawOf, quoteIdent } from '../../api/real.js'
import TransferDialog from '../shared/TransferDialog.vue'
import DbWorkbench from '../shared/DbWorkbench.vue'
import ErDiagram from '../shared/ErDiagram.vue'
import TableDesigner from '../shared/TableDesigner.vue'
import SyncDialog from '../shared/SyncDialog.vue'
import QueryHistory from '../shared/QueryHistory.vue'
import { takePendingFill, takePendingDbNav, clearPendingDbNav } from '../../api/tools.js'
import { hashConn, parseAppHash, setAppHash } from '../../app-route.js'
import AiSqlDialog from '../shared/AiSqlDialog.vue'
import CanvasGrid from '../shared/CanvasGrid.vue'
import DdlPopover from '../shared/DdlPopover.vue'
import { askAiAboutError } from '../../api/ai.js'
import { sampleRows, tableColumns } from '../../mock/data.js'
import { parseDirs, createDir, toggleDirCollapsed,
  groupRows, PAGE_SIZES } from '../../utils/db-features.js'
import { t as $t } from '../../locales/index.js'
import { buildMysqlMock } from './mysql-mock.js'
import { useMysqlDataWrite } from './mysql-data-write.js'
import { useMysqlMenus } from './mysql-menus.js'
import { useMysqlDdl } from './mysql-ddl.js'
import { useMysqlGrid } from './mysql-grid.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:{type:Boolean,default:false} })
const tabs = isReal(props.asset) ? [$t('表'),$t('查询'),$t('数据'),$t('实时信息'),$t('账号'),$t('索引'),$t('ER 图'),$t('查询历史')] : [$t('表'),$t('查询'),$t('数据'),$t('实时信息'),$t('账号'),$t('ER 图'),$t('查询历史')]
const tab = ref(tabs[0]); const kw = ref(''); const sel = ref(null); const checked = ref(new Set())
function openDlg(n){ dispatchEvent(new CustomEvent('lmdesk:open-dialog',{detail:n})) }
const mysqlMock = buildMysqlMock()
const columns = mysqlMock.columns
const rows = ref(isReal(props.asset) ? [] : mysqlMock.rowsData)
const MOCK_USERS = mysqlMock.MOCK_USERS
const currentCat = ref('') // ''=点库 / 表 / 视图 / 序列 / 查询 / ER 图 / 存储过程/函数
const viewMode = ref('list'), sortKey = ref('name'), sortDir = ref(1), pinned = ref(new Set())
const isListTab = computed(()=>[$t('表'),$t('视图'),$t('序列'),$t('存储过程/函数')].includes(tab.value))
const routineRows = ref([])
const listSource = computed(()=>{
  if(tab.value===$t('视图')) return rows.value.filter(r=>r._kind==='view'||r.engine==='VIEW')
  if(tab.value===$t('表')) return rows.value.filter(r=>r._kind!=='view'&&r.engine!=='VIEW')
  if(tab.value===$t('序列')||tab.value===$t('存储过程/函数')) return routineRows.value
  return rows.value
})
const filtered = computed(()=>{
  let list=listSource.value.filter(r=>!kw.value||r.name.includes(kw.value)||(r.comment||'').includes(kw.value))
  const k=sortKey.value
  list=[...list].sort((a,b)=>String(a[k]??'').localeCompare(String(b[k]??''),'zh',{numeric:true})*sortDir.value)
  return [...list.filter(r=>pinned.value.has(r.name)),...list.filter(r=>!pinned.value.has(r.name))]
})
function sortBy(k){ if(sortKey.value===k) sortDir.value*=-1; else { sortKey.value=k; sortDir.value=1 } }
function pickRow(r,e){
  if (r._dir) { saveDirs(toggleDirCollapsed(dirState.value, r.name)); return }
  sel.value=r
  if(e?.ctrlKey||e?.metaKey){ checked.value.has(r.name)?checked.value.delete(r.name):checked.value.add(r.name); checked.value=new Set(checked.value) }
  else checked.value=new Set([r.name])
  if(real) loadPage(1)
}
function clearListSel(){ checked.value=new Set(); sel.value=null }
function clearDataSel(){ selData.value=null; selCell.value=null }
function toggle(n){ checked.value.has(n)?checked.value.delete(n):checked.value.add(n); checked.value=new Set(checked.value) }
function toggleAll(e){ checked.value = e.target.checked?new Set(filtered.value.map(r=>r.name)):new Set() }
const dbs = ref(isReal(props.asset) ? [] : ['order_db','user_db','report_db','information_schema','mysql','performance_schema','sys']); const db = ref(dbs.value[0]||'')
// ---- 表目录（本地分组，localStorage 按连接+库+分类持久化） ----
const dirKey = computed(() => 'lmdesk-table-dirs-' + (props.asset?.id || 'mysql') + '-' + db.value + '-' + (tab.value || $t('表')))
const dirState = ref(parseDirs(localStorage.getItem(dirKey.value)))
watch(dirKey, k => { dirState.value = parseDirs(localStorage.getItem(k)) })
function saveDirs(next) { dirState.value = next; localStorage.setItem(dirKey.value, JSON.stringify(next)) }
const groupedRows = computed(() => [$t('序列'),$t('存储过程/函数')].includes(tab.value)
  ? filtered.value : groupRows(filtered.value, dirState.value, kw.value))
function createDirPrompt() {
  const name = prompt($t('新建目录名称'), $t('新建目录')); if (!name) return
  const { state, error } = createDir(dirState.value, name)
  if (error) { toast(error); return }
  saveDirs(state); toast($t('目录「') + name.trim() + $t('」已创建，右键表可移动到目录'))
}
// ---- 列式视图 / 行高亮 / 列锁定（按表持久化） ----
const columnView = ref(false), highlighted = ref(new Set()), lockedCols = ref(0), pagerGear = ref(false)
const viewPrefKey = () => 'lmdesk-data-view-' + (props.asset?.id || 'mysql') + '-' + db.value + '-' + (sel.value?.name || '')
function loadViewPrefs() {
  try { const v = JSON.parse(localStorage.getItem(viewPrefKey()) || '{}')
    highlighted.value = new Set(v.highlight || []); lockedCols.value = v.locked || 0
  } catch { highlighted.value = new Set(); lockedCols.value = 0 }
}
function saveViewPrefs() {
  localStorage.setItem(viewPrefKey(), JSON.stringify({ highlight: [...highlighted.value], locked: lockedCols.value }))
}
const highlightDisplayIdx = computed(() => displayRows.value
  .map((r, di) => highlighted.value.has(r._idx) ? di : -1).filter(i => i >= 0))
function setPageSize(n) { pageSize.value = n; pagerGear.value = false; gotoPage(1) }
addEventListener('click', () => { pagerGear.value = false })
const sql = ref('')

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
const resultRows = ref([]); const runMsg = ref(''); const limitSel = ref('无限制')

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
function run(sqlText = sql.value){
  if(real) return runReal(sqlText)
  if(!sqlText.trim()){ runMsg.value=$t('请先输入 SQL'); toast($t('请先输入 SQL')); return }
  const lim = limitSel.value==='无限制' ? sampleRows.length : Math.min(sampleRows.length, Number(limitSel.value))
  resultRows.value = sampleRows.slice(0,lim).map(r=>resultCols.value.map(c=>r[c]))
  runMsg.value=$t('执行成功 · 返回 ')+resultRows.value.length+$t(' 行 · 12 ms')
}
function explain(){
  if(!sql.value.trim()){ toast($t('请先输入 SQL')); return }
  fillSql('EXPLAIN '+sql.value.replace(/^EXPLAIN\s+/i,''),$t('已生成执行计划 SQL，点运行全部执行')); run()
}
function compressSql(){ sql.value = sql.value.replace(/\s+/g,' ').trim() }
function formatSql(){ sql.value = sql.value.replace(/\s+/g,' ').replace(/ (FROM|WHERE|ORDER BY|LIMIT|GROUP BY) /g,'\n$1 ') }
const refreshedAt = ref($t('刷新于 12:40:08'))
function refresh(){ if(real) return connectReal(true); refreshedAt.value=$t('刷新于 ')+new Date().toLocaleTimeString('zh-CN',{hour12:false}) }

const cats=ref(mysqlMock.cats)
const { metrics, procs, accounts } = mysqlMock



// ---- 真数据对接：Tauri + 真连接走真命令，浏览器/模拟连接保留上方模拟数据 ----
const real = isReal(props.asset)
const connErr = ref(''), connecting = ref(false), loading = ref(false), connOk = ref(false)
const metaTables = ref([]), page = ref(1), pageSize = ref(50), total = ref(0)
const dataCols = ref([...resultCols.value])
const dataRows = ref(sampleRows.map(r => resultCols.value.map(c => r[c])))
const selData = ref(null), editing = ref(null), draft = ref(null), dataMsg = ref(''), dataSql = ref('')
const dataColTypes = ref([]), dataColComments = ref([]), selCell = ref(null), pendingEdits = ref({}), pendingDelete = ref(new Set())
const MOCK_COL_META = {
  users: Object.fromEntries([
    ['id', ['bigint', $t('主键')]], ['name', ['varchar(64)', $t('昵称')]], ['email', ['varchar(128)', $t('邮箱')]],
    ['age', ['int', $t('年龄')]], ['level', ['varchar(16)', $t('会员等级')]], ['city', ['varchar(32)', $t('城市')]],
    ['created_at', ['datetime', $t('创建时间')]],
  ]),
  orders: Object.fromEntries((tableColumns || []).map(c => [c.name, [c.type, c.comment || '']])),
}
function applyMockColMeta(names) {
  const table = sel.value?.name || 'orders'
  const map = MOCK_COL_META[table] || MOCK_COL_META.orders || {}
  dataColTypes.value = names.map(n => map[n]?.[0] || '')
  dataColComments.value = names.map(n => map[n]?.[1] || '')
}
async function loadColMetaFor(names) {
  if (!real || !sel.value?.name || !names?.length) return
  try {
    const dbName = String(db.value || '').replace(/'/g, "''")
    const table = String(sel.value.name).replace(/'/g, "''")
    const res = await dbExecute(rawOf(props.asset),
      `SELECT COLUMN_NAME, COLUMN_TYPE, COLUMN_COMMENT FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='${dbName}' AND TABLE_NAME='${table}' ORDER BY ORDINAL_POSITION`)
    const rows = res?.[0]?.rows || res?.rows || []
    const map = Object.fromEntries(rows.map(r => [r[0], [r[1] || '', r[2] || '']]))
    dataColTypes.value = names.map(n => map[n]?.[0] || '')
    dataColComments.value = names.map(n => map[n]?.[1] || '')
  } catch { /* 类型/注释取不到时保留已有 */ }
}
const filterCol = ref(null), filterText = ref(''), filterInput = ref(null), searchInput = ref(null)
const dataSort = ref({col:-1,dir:1}), autoRefresh = ref(false)
const hasPending = computed(()=>!!draft.value||pendingDelete.value.size>0||Object.keys(pendingEdits.value).length>0)
const totalRows = computed(()=> real? total.value : dataRows.value.length)
const displayRows = computed(()=>{
  let list=dataRows.value.map((r,i)=>Object.assign([...r],{_idx:i}))
  if(filterCol.value!==null&&filterText.value) list=list.filter(r=>String(r[filterCol.value]??'').includes(filterText.value))
  if(dataSort.value.col>=0){ const c=dataSort.value.col
    list=[...list].sort((a,b)=>String(a[c]??'').localeCompare(String(b[c]??''),'zh',{numeric:true})*dataSort.value.dir) }
  return list
})
function selectCell(r,c){ selData.value=r; selCell.value={r,c} }
function isPk(c){ return c==='id' }
function colWidth(c,ci){ const t=dataColTypes.value[ci]||''
  if(/varchar\((\d+)\)/.test(t)) return Math.max(c.length*8+64,Math.min(220,Math.max(120,Number(RegExp.$1)*1.4)))
  if(/datetime|timestamp/.test(t)) return 165
  if(/bigint/.test(t)) return 96
  if(/int/.test(t)) return 100
  return Math.max(100,c.length*9+40) }
function openFilter(ci){ filterCol.value=ci; nextTick(()=>filterInput.value?.focus()) }
function focusFilter(){ if(filterCol.value!==null){ clearFilter(); return } openFilter(selCell.value?.c??0) }
function clearFilter(){ filterCol.value=null; filterText.value='' }
function sortDataBy(ci){ if(dataSort.value.col===ci) dataSort.value.dir*=-1; else dataSort.value={col:ci,dir:1} }
function gotoPage(p){ p=Math.min(Math.max(1,p),totalPages.value); if(real) loadPage(p); else page.value=p }
function cloneRow(){ if(selData.value===null||!dataRows.value[selData.value]){ dataMsg.value=$t('请先选中要克隆的行'); return }
  draft.value=dataRows.value[selData.value].map(v=>v===null?'':String(v)); dataMsg.value=$t('已克隆为新行，改好后点提交') }
const totalPages = computed(() => Math.max(1, Math.ceil((real?total.value:dataRows.value.length) / pageSize.value)))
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
  if([$t('表'),$t('视图'),$t('序列'),$t('存储过程/函数')].includes(t)) loadRoutines(t)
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
  rows.value = list.map(t => ({ name: t.name, comment: t.comment || (t.kind === 'view' ? $t('视图') : $t('表')), rows: '—', data: '—', index: '—',
    autoInc: '—', engine: t.kind, charset: '—', updated: '—', created: '—', pri: '—',
    fields: t.column_count ?? ((t.children || []).length || '—'), indexes: '—', fks: '—', triggers: '—', owner: '—',
    schema: t.schema || '—', _db: t.db, _kind: t.kind }))
  if (!sel.value || !rows.value.some(r => r.name === sel.value.name)) sel.value = rows.value[0] || null
  for (const c of cats.value) {
    if (c.label === $t('表')) c.count = list.filter(t => t.kind === 'table').length
    else if (c.label === $t('视图')) c.count = list.filter(t => t.kind === 'view').length
    else if (c.label === $t('查询') || c.label === $t('ER 图')) c.count = 0
  }
}
const qualName = () => sel.value?.schema && sel.value.schema !== '—'
  ? quoteIdent(sel.value.schema,'mysql') + '.' + quoteIdent(sel.value.name,'mysql') : quoteIdent(sel.value.name,'mysql')
// 元数据懒加载：库列表 -> 当前库表 -> 单表列（前端缓存，刷新 force）
const tablesCache = new Map(), columnsCache = new Map()
async function loadTablesFor(force) {
  if (!real) return
  if (!force && tablesCache.has(db.value)) { metaTables.value = tablesCache.get(db.value); syncRows(); return }
  const nodes = await dbListTables(rawOf(props.asset), db.value, null, force) || []
  const tables = nodes.map(n => ({ name: n.name, db: db.value, schema: db.value, kind: n.kind,
    children: n.children || [], column_count: n.column_count ?? null, comment: n.comment || '' }))
  tablesCache.set(db.value, tables)
  metaTables.value = tables
  syncRows()
}
async function loadColumnsFor(row) {
  if (!real || !row?.name) return []
  const key = db.value + '|' + row.name
  if (columnsCache.has(key)) return columnsCache.get(key)
  try {
    const cols = await dbListColumns(rawOf(props.asset), db.value, null, row.name) || []
    columnsCache.set(key, cols)
    const t = metaTables.value.find(x => x.name === row.name)
    if (t) { t.children = cols; t.column_count = cols.length }
    row.fields = cols.length
    return cols
  } catch { return [] }
}
async function connectReal(force) {
  if (!real) return
  connecting.value = true; connErr.value = ''
  const t0 = performance.now()
  try {
    const t = await dbTestConnection(rawOf(props.asset))
    if (t === false || t?.ok === false) throw new Error(t?.message || t?.error || $t('连接测试失败'))
    if (force) { tablesCache.clear(); columnsCache.clear() }
    const nodes = await dbListDatabases(rawOf(props.asset), force) || []
    dbs.value = nodes.filter(n => n.kind === 'database').map(n => n.name)
    if (!dbs.value.length) dbs.value = [$t('(默认库)')]
    const lastDb = await restoreLastDb(props.asset, dbs.value, settingBool('database/连接/打开连接时自动选择上次库'))
    if (lastDb) db.value = lastDb
    else if (!dbs.value.includes(db.value)) db.value = dbs.value[0]
    sel.value = null
    await loadTablesFor(force)
    connOk.value = true
    refreshedAt.value = $t('刷新于 ') + new Date().toLocaleTimeString('zh-CN', { hour12: false })
    logHook($t('连接并懒加载元数据'), true, Math.round(performance.now() - t0), '', $t('连接'))
    if (sel.value) await loadPage(1)
    else { dataCols.value = []; dataRows.value = []; total.value = 0; dataMsg.value = $t('未发现表') }
  } catch (e) {
    connErr.value = errText(e); connOk.value = false
    dbs.value = []; rows.value = []; sel.value = null
    dataCols.value = []; dataRows.value = []; total.value = 0
    resultCols.value = []; resultRows.value = []
    logHook($t('连接并懒加载元数据'), false, Math.round(performance.now() - t0), connErr.value, $t('连接'))
  } finally { connecting.value = false
    if (pendingSearchNav) { const d = pendingSearchNav; pendingSearchNav = null; openSearchTable(d) } }
}
onMounted(async () => { if (!real) { const lastDb = await restoreLastDb(props.asset, dbs.value, settingBool('database/连接/打开连接时自动选择上次库')); if (lastDb) db.value = lastDb } })
onMounted(connectReal)
const transfer = ref(null)
const showWorkbench = ref(false)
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
async function pickDb(d) { db.value = d; rememberLastDb(props.asset, d); currentCat.value=''; tab.value=$t('表'); checked.value=new Set(); sel.value=null
  if (real) { try { await loadTablesFor(false) } catch (e) { connErr.value = errText(e) } if (sel.value) loadPage(1) } }
function openQuery(){ currentCat.value=$t('查询'); tab.value=$t('查询') }
function pickTable(r) { sel.value = r; if (real) loadPage(1) }
function openData(r) {
  if (r?._dir) { saveDirs(toggleDirCollapsed(dirState.value, r.name)); return }
  if (r) { sel.value = r; checked.value=new Set([r.name]) }
  columnView.value=false; loadViewPrefs()
  if(tab.value===$t('表')||tab.value===$t('视图')) currentCat.value=tab.value; tab.value = $t('数据'); rollbackPending(); selData.value=null; selCell.value=null; clearFilter()
  if (real) { if (!sel.value) { dataMsg.value = $t('请先在表列表中选择一张表'); return } loadColumnsFor(sel.value); loadPage(1) }
  else if (sel.value?.name==='users') {
    dataCols.value=[...MOCK_USERS.cols]; dataRows.value=MOCK_USERS.rows.map(x=>[...x]); page.value=1
    applyMockColMeta(dataCols.value)
  } else {
    dataCols.value=[...resultCols.value]
    dataRows.value=sampleRows.map(x=>resultCols.value.map(c=>x[c])); page.value=1
    applyMockColMeta(dataCols.value)
  }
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
    await loadColMetaFor(dataCols.value)
    if (!dataRows.value.length && total.value > 0 && page.value > totalPages.value) return loadPage(totalPages.value)
  } catch (e) {
    if (seq !== loadSeq) return
    dataMsg.value = $t('加载表数据失败：') + errText(e); dataCols.value = []; dataRows.value = []; total.value = 0
  } finally { if (seq === loadSeq) loading.value = false }
}
function refreshData() { if (real) loadPage(page.value); else refresh() }
async function runReal(sqlText = sql.value) {
  queryError.value = ''; runMsg.value = $t('执行中…')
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
    queryError.value = errText(e); runMsg.value = $t('执行失败：') + errText(e)
    logHook(sqlText, false, Math.round(performance.now() - t0), errText(e), $t('SQL 查询'))
  }
}
const dataGridRef = ref(null)
const { execWrite, addRow: addRowCore, delRow, startEdit, saveEdit, rollbackPending, commitPending } = useMysqlDataWrite({ props, real, dataCols, dataRows, selData, editing, draft, dataMsg, pendingEdits, pendingDelete, hasPending, page, qualName, loadPage, logHook })
function onAddRow(){
  columnView.value = false
  addRowCore()
  nextTick(() => { if (draft.value) dataGridRef.value?.scrollToRow?.(displayRows.value.length) })
}
const addRow = onAddRow
// ---- ER 图 / 数据同步 / 查询历史入口 ----
const showSync = ref(false)
function openSync(){ showSync.value = true }
function closeSync(){ showSync.value = false }
function openWorkbench(){ showWorkbench.value = true }
function closeWorkbench(){ showWorkbench.value = false }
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
const { ddlOpen, ddlText, fetchDdl, toggleDdl, loadRoutines } = useMysqlDdl({ props, real, db, sel, routineRows, cats, toast })
function pinRow(row){
  if(!row?.name||!props.asset?.id) return
  const cat = isListTab.value ? tab.value : (currentCat.value || tab.value)
  const on = toggleObjPin(props.asset.id, db.value, cat, row.name)
  const set = new Set(pinned.value); on ? set.add(row.name) : set.delete(row.name); pinned.value = set
  emitState()
}
function syncPinnedFromStore(){
  if(!props.asset?.id||!isListTab.value) return
  const set = new Set()
  for(const r of listSource.value) if(isObjPinned(props.asset.id, db.value, tab.value, r.name)) set.add(r.name)
  pinned.value = set
}
watch([db, tab, rows, routineRows, objPinsVersion], syncPinnedFromStore)
function onObjPin(e){
  const d=e.detail; if(!d||String(d.assetId)!==String(props.asset?.id)) return
  if(d.db && d.db!==db.value) return
  const set=new Set(pinned.value); d.pinned?set.add(d.name):set.delete(d.name); pinned.value=set
  emitState()
}
const { openCtx, openDataCtx, ctxAction } = useMysqlMenus({ sel, checked, dirState, hotkeyLabel, ctxMenu, columnView, highlighted, lockedCols, selectCell, pinned, pinRow, openData, openDesigner, openQuery, createDirPrompt, saveDirs, toast, real, db, execWrite, connectReal, refresh, copyText, fetchDdl, openTransfer, showSync, tab, rows, addRow, cloneRow, rollbackPending, delRow, refreshData, selCell, fillSql, dataCols, dataRows, selData, pendingEdits, sortDataBy, saveViewPrefs })
// ---- 与主框架同步：面板库树 / 面包屑 / 页签标签（参考实现模型） ----
function objectsForCat(label){
  let list=[]
  if(label===$t('表')) list=rows.value.filter(r=>r._kind!=='view'&&r.engine!=='VIEW')
    .map(r=>({name:r.name,objKind:'table',icon:'mdi-table',color:'#3E9B8F'}))
  else if(label===$t('视图')) list=rows.value.filter(r=>r._kind==='view'||r.engine==='VIEW')
    .map(r=>({name:r.name,objKind:'view',icon:'mdi-view-dashboard-outline',color:'#7C5CD6'}))
  else if(label===$t('序列')||label===$t('存储过程/函数'))
    list=routineRows.value.map(r=>({name:r.name,objKind:'routine',icon:'mdi-function-variant',color:'#D9930D'}))
  return sortObjsByPin(list, props.asset?.id, db.value, label)
}
function emitState(){
  if(!props.asset?.id) return
  const assetName=$t(props.asset.name)
  const isData=tab.value===$t('数据')&&sel.value
  const label=isData? sel.value.name+' @'+db.value+'('+assetName+')'
    : tab.value===$t('查询')? $t('查询 @')+db.value+'('+assetName+')'
    : tab.value===$t('ER 图')? $t('ER 图 @')+db.value+'('+assetName+')'
    : isListTab.value? null : tab.value+' @'+db.value+'('+assetName+')'
  const connDetail = isData ? { view: 'data', db: db.value || null, schema: null, table: sel.value.name } : null
  dispatchEvent(new CustomEvent('lmdesk:db-state',{detail:{
    assetId:props.asset.id, dbs:dbs.value, db:db.value, cat:currentCat.value,
    table: isData ? sel.value.name : null,
    connDetail,
    cats:cats.value.map(c=>{
      const objects=objectsForCat(c.label)
      const count=c.label===$t('表')?rows.value.filter(r=>r._kind!=='view'&&r.engine!=='VIEW').length
        :c.label===$t('视图')?rows.value.filter(r=>r._kind==='view'||r.engine==='VIEW').length
        :(typeof c.count==='number'?c.count:objects.length)
      return {label:c.label,icon:c.icon,color:c.color,count,objects,expandable:objects.length>0
        ||[$t('表'),$t('视图'),$t('序列'),$t('存储过程/函数')].includes(c.label)}
    }),
    breadcrumb:[{icon:'mdi-database-outline',label:assetName},{icon:'mdi-database',label:db.value},
      ...(isData?[{icon:'mdi-table',label:sel.value.name}]:[])],
    tabLabel:label, tabHidden:isListTab.value,
  }}))
  const hp = parseAppHash()
  if (hp.kind !== 'conn' || String(hp.id) === String(props.asset.id))
    setAppHash(hashConn(props.asset.id, connDetail))
}
watch([db,tab,sel,currentCat,dbs,rows,routineRows],emitState,{deep:true})
/* 全局搜索点表定位：切到命中库后打开表数据；元数据未连上时存 pending 待 connectReal 结束再定位 */
let pendingSearchNav=null
function openSearchTable(d){
  if(real && connecting.value){ pendingSearchNav=d; return }
  if(d.db&&d.db!==db.value) pickDb(d.db)
  tab.value = d.objKind==='view' ? $t('视图') : $t('表')
  const row = rows.value.find(r=>r.name===d.table)
    || { name:d.table, comment:d.objKind==='view'?$t('视图'):$t('表'), rows:'—', data:'—', index:'—',
      autoInc:'—', engine:d.objKind||'table', charset:'—', updated:'—', created:'—', pri:'—',
      fields:'—', indexes:'—', fks:'—', triggers:'—', owner:'—',
      schema:d.db||db.value, _db:d.db||db.value, _kind:d.objKind||'table' }
  openData(row)
}
function onDbNav(e){
  const d=e.detail; if(!d||String(d.assetId)!==String(props.asset?.id)) return
  if(d.table){ clearPendingDbNav(d.assetId); openSearchTable(d); return }
  if(d.db&&d.db!==db.value) pickDb(d.db)
  if(d.action){
    const map={catNewTable:()=>openDesigner(''),catNewQuery:openQuery,catRefresh:refresh,
      catTransfer:()=>openTransfer('export','table'),catSync:()=>showSync.value=true,
      catSqlLog:()=>tab.value=$t('查询历史'),catExport:()=>openTransfer('export','table'),
      catImport:()=>openTransfer('import','csv'),catDelete:()=>toast($t('请在表行右键菜单删除具体的表')),
      catNewDir:()=>createDirPrompt(),
      accounts:()=>openTab($t('账号')),realtime:()=>openTab($t('实时信息')),
      createDb:()=>fillSql('CREATE DATABASE new_db DEFAULT CHARACTER SET utf8mb4;',$t('已填入建库语句，改好库名后点运行')),
      importDb:()=>openTransfer('import','csv'),exportDb:()=>openTransfer('export','table')}
    map[d.action]?.(); return
  }
  if(d.cat){ currentCat.value=d.cat
    const c=cats.value.find(x=>x.label===d.cat); if(c) openTab(c.tab) }
  else if(d.db){ currentCat.value=''; tab.value=$t('表') }
}
function onViewKey(e){
  if(matchAction('find', e)&&isListTab.value){ e.preventDefault(); searchInput.value?.focus() }
  else if(e.ctrlKey&&e.altKey&&e.key.toLowerCase()==='s'){ e.preventDefault(); toggleDdl() }
  else if(e.key==='Escape'&&ctxMenu.value) ctxMenu.value=null
}
function onDocClick(){ ctxMenu.value=null }
onMounted(()=>{ addEventListener('lmdesk:db-nav',onDbNav); addEventListener('lmdesk:obj-pin',onObjPin); addEventListener('keydown',onViewKey); addEventListener('click',onDocClick); syncPinnedFromStore(); emitState() })
onUnmounted(()=>{ removeEventListener('lmdesk:db-nav',onDbNav); removeEventListener('lmdesk:obj-pin',onObjPin); removeEventListener('keydown',onViewKey); removeEventListener('click',onDocClick) })
let autoTimer=null
watch(autoRefresh,v=>{ clearInterval(autoTimer); if(v) autoTimer=setInterval(()=>{ if(tab.value===$t('数据')) refreshData() },10000) })
onUnmounted(()=>clearInterval(autoTimer))
function onDesignerDone() { designer.value = null; refresh() }
const showAiSql = ref(false), queryError = ref('')
function askAiErr() { askAiAboutError({ assetName: props.asset?.name || '', dialect: 'MySQL', sql: sql.value, error: queryError.value }) }
function onFillSql(sqlText, runIt) { sql.value = sqlText; tab.value = $t('查询'); if (runIt) run() }
function onFillEvent(e) {
  const d = e.detail
  if (d && ((d.assetId == null && !d.assetName) || String(d.assetId) === String(props.asset?.raw?.id ?? props.asset?.id) || d.assetName === props.asset?.name))
    onFillSql(d.sql, d.run)
}
onMounted(() => { addEventListener('lmdesk:fill-sql', onFillEvent)
  const p = takePendingFill(props.asset); if (p) onFillSql(p.sql, p.run)
  const nav = takePendingDbNav(props.asset)
  if (nav?.table) { if (real) pendingSearchNav = nav; else openSearchTable(nav) }
  else if (nav?.db && nav.db !== db.value) pickDb(nav.db) })
onUnmounted(() => removeEventListener('lmdesk:fill-sql', onFillEvent))
// ---- Canvas 网格适配（列定义/选中下标/编辑回写，工具栏与提交逻辑不变） ----
const { listCols, listSelIdx, columnGridRows, columnGridCols, onColumnCellEdit, resultGridCols, dataGridCols, dataEditedCells, dataDeletedRows, dataActiveIdx, draftInputRow, dataGridRows, onDataHeaderAction, onDataCellEdit, onDataRowClick, setGridCols, setGridRows } = useMysqlGrid({ columns, groupedRows, checked, dataCols, dataColTypes, dataColComments, displayRows, page, pageSize, pendingEdits, editing, saveEdit, resultCols, colWidth, isPk, dataSort, pendingDelete, selData, draft, openFilter, sortDataBy, selectCell })
if (!real) applyMockColMeta(dataCols.value)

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



.toolbar .tbtn{display:inline-flex;align-items:center;gap:5px;height:28px;padding:0 8px;font-size:12px;border-radius:4px}
.toolbar .tbtn:hover{background:var(--hover)}
.toolbar .tbtn.green{color:#2E9E5B}.toolbar .tbtn.blue{color:#3671E8}.toolbar .tbtn.teal{color:#1FA8A0}
.toolbar .tbtn.red{color:#D64545}.toolbar .tbtn.plain{color:var(--text-2)}
.toolbar .tbtn.plain.on{background:var(--hover);color:var(--text)}
.toolbar .tbtn:disabled{opacity:.45;cursor:default;background:transparent}
.toolbar.query-bar{height:48px}
.qsel{width:170px;height:28px;font-size:12px;background:var(--input-light-bg)}
.pagerbar.sql-info{height:30px;font-size:12px}
.hotkey{font-size:9px;opacity:.75}
.sel-info{font-size:12px;color:var(--text)}
.list-search{width:175px;height:24px;font-size:12px;background:var(--input-light-bg)}
.view-seg{height:24px}.view-seg button{padding:0 7px;display:inline-flex;align-items:center}
table.list-grid th{cursor:pointer}
table.list-grid th:nth-child(1){width:218px}table.list-grid th:nth-child(2){width:135px}
table.list-grid th:nth-child(3),table.list-grid th:nth-child(4),table.list-grid th:nth-child(5),table.list-grid th:nth-child(6){width:135px}
table.list-grid th:nth-child(7){width:110px}table.list-grid th:nth-child(8){width:100px}
table.data-grid{width:auto;min-width:0}
table.list-grid td:first-child,table.list-grid th:first-child{padding-left:10px}
.card-grid{flex:1;overflow:auto;display:grid;grid-template-columns:repeat(auto-fill,minmax(180px,1fr));gap:10px;padding:12px;align-content:start}
.table-card{display:flex;flex-direction:column;gap:4px;padding:14px;border:1px solid var(--border-soft);border-radius:6px;cursor:pointer}
.table-card:hover{background:var(--hover)}.table-card.sel{background:var(--tree-selected)}
.empty{text-align:center;color:var(--muted);padding:40px 0}
.filter-bar{flex:none;display:flex;align-items:center;gap:8px;height:34px;padding:0 10px;border-bottom:1px solid var(--border-soft);font-size:12px}
.filter-bar input{height:24px;width:220px}
table.data-grid th{height:40px;vertical-align:top;padding:4px 6px}
.col-head{display:flex;align-items:center;justify-content:space-between;gap:8px}
.col-name{font-size:12px;color:var(--text)}
.col-tools{display:inline-flex;gap:2px;color:var(--muted)}
.col-tools .v-icon{cursor:pointer}.col-tools .v-icon:hover{color:var(--text)}
.col-type{font-size:10px;color:var(--muted);display:flex;gap:6px}
.pk{color:var(--muted)}
table.data-grid td{border-right:1px solid var(--border-soft)}
.gutter-th{width:38px;min-width:38px}
.gutter-td{text-align:center;color:var(--muted);font-size:11px;background:var(--th-bg)}
.gutter-td.on{background:var(--tree-selected);color:var(--text);font-size:8px}
table.data-grid td.cell-sel{background:var(--primary);color:#fff}
table.data-grid td.cell-edited{background:var(--th-edited,#FFF3CD)}
table.data-grid tr.row-del td{color:var(--danger);text-decoration:line-through}
.cell-input{width:100%;height:26px;border:1px solid var(--input-focus);border-radius:2px;padding:0 4px;background:var(--surface);color:var(--text);font-size:12px;outline:none}
.data-msg{font-size:11px;color:var(--danger);max-width:360px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.pagerbar .sp{flex:1}
.pager-gear-wrap{position:relative;display:inline-flex}
.pager-gear-pop{position:absolute;right:0;bottom:26px;z-index:40;display:flex;flex-direction:column;min-width:128px;padding:4px;background:var(--menu-bg);border:.5px solid var(--border-soft);border-radius:6px;box-shadow:var(--shadow-menu)}
.pager-gear-title{padding:4px 8px;font-size:11px;color:var(--muted)}
.pager-gear-item{display:flex;align-items:center;gap:6px;height:26px;padding:0 8px;border-radius:4px;font-size:12px;text-align:left;color:var(--text)}
.pager-gear-item:hover{background:var(--hover)}
.pagerbar{flex:none;display:flex;align-items:center;gap:6px;height:25px;padding:0 10px;border-top:1px solid var(--border-soft);color:var(--text-2);font-size:10px}
.pager-sep{width:1px;height:14px;background:var(--border);margin:0 4px}
.auto-refresh{display:inline-flex;align-items:center;gap:3px;cursor:pointer}
.pager-btn{display:inline-flex;padding:2px;border-radius:3px;color:var(--text-2)}
.pager-btn:hover:not(:disabled){background:var(--hover)}.pager-btn:disabled{opacity:.35}
.page-input{width:50px;height:16px;text-align:center;border:1px solid var(--input-border);border-radius:3px;background:var(--input-light-bg);color:var(--text);font-size:10px;outline:none}
.page-size{height:18px;font-size:10px;border:1px solid var(--input-border);border-radius:3px;background:var(--input-light-bg);color:var(--text)}
.mi-hotkey{margin-left:auto;font-size:11px;opacity:.65;padding-left:24px}
</style>
