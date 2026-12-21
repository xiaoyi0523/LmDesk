<template>
<div class="root">
  <div v-if="real&&connErr" class="msg warn" style="margin:8px 12px 0">{{ $t('连接失败：{0}', [connErr]) }}<button class="lm-btn ghost" @click="connectReal">{{ $t('重试') }}</button></div>
  <div v-if="designerMsg" class="msg warn" style="margin:8px 12px 0">{{ designerMsg }}<button class="lm-btn ghost" @click="designerMsg=''">{{ $t('关闭') }}</button></div>
  <div v-if="real&&connecting" class="msg" style="margin:8px 12px 0">{{ $t('正在连接并加载元数据…') }}</div>

  <!-- 列表（参考实现：工具栏 + 网格，面板树在主框架） -->
  <template v-if="mode==='list'">
    <div class="toolbar">
      <button v-if="!cat" class="tbtn green" :title="$t('新建查询')" @click="openQuery()"><v-icon size="15">mdi-table-search</v-icon>{{ $t('新建查询') }}</button>
      <button class="tbtn blue" :title="$t('新建')" @click="onNew"><v-icon size="15">mdi-table-plus</v-icon>{{ $t('新建') }}</button>
      <button class="tbtn teal" :title="$t('刷新')" @click="refresh"><v-icon size="15">mdi-refresh</v-icon>{{ $t('刷新') }}</button>
      <span class="sp"></span>
      <span class="sel-info">{{ $t('已选择 {0} 项,共 {1} 项', [checked.size, filtered.length]) }}</span>
      <span class="sp"></span>
      <div class="seg view-seg">
        <button :class="{on:viewMode==='list'}" :title="$t('列表视图')" @click="viewMode='list'"><v-icon size="15">mdi-format-list-bulleted</v-icon></button>
        <button :class="{on:viewMode==='grid'}" :title="$t('网格视图')" @click="viewMode='grid'"><v-icon size="15">mdi-view-grid-outline</v-icon></button>
      </div>
      <input ref="searchInput" v-model="kw" class="lm-input list-search" :placeholder="$t('名称/注释 (')+hotkeyLabel('find')+')'">
      <DdlPopover v-if="!cat" :open="ddlOpen" :text="ddlText" :title="cfg.ddlLabel" @close="ddlOpen=false" @copy="copyText(ddlText,cfg.ddlLabel+$t(' 已复制'))">
        <button class="tbtn plain" :class="{on:ddlOpen}" :title="$t('查看 ')+cfg.ddlLabel+' (Ctrl+Alt+S)'" @click="toggleDdl"><v-icon size="15">mdi-code-tags</v-icon>{{ cfg.ddlLabel }} <span class="hotkey">(Ctrl+Alt+S)</span></button>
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

  <!-- 查询（参考实现：选择器 + 运行全部/执行计划/AI/格式化/压缩/导出/保存，底部限制查询数量） -->
  <template v-else-if="mode==='query'">
    <div class="toolbar query-bar">
      <template v-if="cfg.queryKind==='mongo'">
        <select v-model="db" class="lm-input qsel" @change="pickDb(db)"><option v-for="d in dbs" :key="d">{{ d }}</option></select>
        <button class="lm-icon-btn" :title="$t('格式化')" @click="formatSql"><v-icon size="15">mdi-code-parentheses</v-icon></button>
        <button class="lm-icon-btn" :title="$t('压缩')" @click="compressSql"><v-icon size="15">mdi-code-json</v-icon></button>
        <button class="tbtn teal" @click="run"><v-icon size="15">mdi-play-circle-outline</v-icon>{{ $t('运行全部') }} <span class="hotkey">({{ hotkeyLabel('executeQuery') }})</span></button>
        <button class="tbtn plain" @click="saveQuery"><v-icon size="15">mdi-content-save-outline</v-icon>{{ $t('保存') }} <span class="hotkey">({{ hotkeyLabel('saveQuery') }})</span></button>
      </template>
      <template v-else>
        <select class="lm-input qsel" :value="props.asset?.name"><option>{{ $t(props.asset?.name) }}</option></select>
        <select v-if="cfg.queryKind!=='es'" v-model="db" class="lm-input qsel" @change="pickDb(db)"><option v-for="d in dbs" :key="d">{{ d }}</option></select>
        <select v-if="cfg.schemaLevel" v-model="schema" class="lm-input qsel" @change="pickSchema(schema)"><option v-for="s in schemas" :key="s">{{ s }}</option></select>
        <button class="tbtn teal" @click="run"><v-icon size="15">mdi-play-circle-outline</v-icon>{{ $t('运行全部') }} <span class="hotkey">({{ hotkeyLabel('executeQuery') }})</span></button>
        <button class="tbtn blue" @click="explain"><v-icon size="15">mdi-sitemap-outline</v-icon>{{ $t('执行计划') }}</button>
        <button class="tbtn plain" @click="showAiSql=true"><v-icon size="15">mdi-creation-outline</v-icon>AI</button>
        <button v-if="queryError" class="tbtn plain" @click="askAiErr"><v-icon size="15">mdi-help-circle-outline</v-icon>{{ $t('问 AI') }}</button>
        <button class="tbtn plain" @click="formatSql">{{ $t('格式化') }}</button>
        <button class="tbtn plain" @click="compressSql">{{ $t('压缩') }}</button>
        <button class="tbtn plain" @click="openTransfer('export','query')">{{ $t('导出') }}<v-icon size="13">mdi-chevron-down</v-icon></button>
        <button class="tbtn plain" @click="saveQuery"><v-icon size="15">mdi-content-save-outline</v-icon>{{ $t('保存') }} <span class="hotkey">({{ hotkeyLabel('saveQuery') }})</span></button>
      </template>
      <span class="sp"></span><span class="muted">{{ runMsg }}</span>
    </div>
    <div class="split">
      <div class="editor-wrap" :style="{flex:resultRows.length||queryError?1.1:1}"><div class="gutter"><div v-for="i in lines" :key="i">{{ i }}</div></div>
        <textarea ref="sqlEditor" v-model="sql" class="code" spellcheck="false" @input="complete.refresh" @keydown="complete.onKeydown" @blur="complete.close"></textarea><div v-if="complete.open.value" class="sql-complete" :style="complete.style.value"><div v-for="(it,i) in complete.items.value" :key="it.kind+it.label" class="sc-item" :class="{on:i===complete.index.value}" @mousedown.prevent="complete.accept(i)"><span>{{ it.label }}</span><span class="sc-kind">{{ it.detail }}</span></div></div></div>
      <template v-if="resultRows.length||queryError">
        <div class="pane-h"><v-icon size="15">mdi-table</v-icon>{{ $t('结果') }} <span class="muted" style="font-weight:400">{{ $t('{0} 行', [resultRows.length]) }}</span>
          <span style="flex:1"></span><button class="lm-btn ghost" @click="openTransfer('export','query')">{{ $t('导出结果') }}</button></div>
        <div v-if="queryError" class="msg warn" style="margin:8px 12px">{{ queryError }}</div>
        <div v-else class="grid-wrap" style="flex:1"><CanvasGrid :columns="resultGridCols" :rows="resultRows" /></div>
      </template>
    </div>
    <div class="pagerbar sql-info">
      <button class="lm-icon-btn" :title="$t('查询历史')" @click="mode='history'"><v-icon size="14">mdi-history</v-icon></button>
      <span class="sp"></span>
      <span>{{ $t('限制查询数量：') }}</span>
      <select v-model="limitSel" class="page-size"><option value="无限制">{{ $t('无限制') }}</option><option>100</option><option>1000</option><option>10000</option></select>
    </div>
  </template>

  <!-- 数据（关系型：提交/回滚；Mongo/ES：图标工具栏 + BSON/JSON _source 右面板） -->
  <template v-else-if="mode==='data'">
    <div class="toolbar">
      <template v-if="cfg.commitBar">
        <button class="tbtn blue" :title="$t('提交')" @click="commitPending"><v-icon size="15">mdi-check-circle-outline</v-icon>{{ $t('提交') }}</button>
        <button class="tbtn red" :title="$t('回滚')" @click="rollbackPending"><v-icon size="15">mdi-undo-variant</v-icon>{{ $t('回滚') }}</button>
      </template>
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
      <DdlPopover :open="ddlOpen" :text="ddlText" :title="cfg.ddlLabel" @close="ddlOpen=false" @copy="copyText(ddlText,cfg.ddlLabel+$t(' 已复制'))">
        <button class="tbtn plain" :class="{on:ddlOpen}" :title="$t('查看 ')+cfg.ddlLabel+' (Ctrl+Alt+S)'" @click="toggleDdl"><v-icon size="15">mdi-code-tags</v-icon>{{ cfg.ddlLabel }} <span class="hotkey">(Ctrl+Alt+S)</span></button>
      </DdlPopover>
      <button class="lm-icon-btn" :title="$t('数据同步')" @click="openSync"><v-icon size="16">mdi-table-sync</v-icon></button>
      <button class="lm-icon-btn" :title="$t('数据库工作台')" @click="openWorkbench"><v-icon size="16">mdi-view-dashboard-outline</v-icon></button>
      <button class="lm-icon-btn" :title="$t('查询历史')" @click="mode='history'"><v-icon size="16">mdi-history</v-icon></button>
    </div>
    <div v-if="filterCol!==null" class="filter-bar">
      <span>{{ $t('筛选 {0} 包含', [dataCols[filterCol]]) }}</span>
      <input ref="filterInput" v-model="filterText" class="lm-input" :placeholder="$t('输入筛选值，Esc 清除')" @keyup.esc="clearFilter">
      <button class="lm-btn ghost" @click="clearFilter">{{ $t('清除') }}</button>
      <span class="muted">{{ $t('当前页内筛选') }}</span>
    </div>
    <div class="data-body">
      <div v-if="columnView" class="grid-wrap"><CanvasGrid :columns="columnGridCols" :rows="columnGridRows"
              bordered cell-select editable stripe-mode="third" :fill="false" :cell-pad="6" :header-height="30"
              :locked-cols="2" :empty-text="loading ? $t('加载中…') : $t('暂无数据')"
              @cell-edit="onColumnCellEdit"
              @row-contextmenu="(r, di, e, ci) => openDataCtx(e, selData ?? 0, r.srcCol)" /></div>
      <div v-else class="grid-wrap"><CanvasGrid ref="dataGridRef" :columns="dataGridCols" :rows="dataGridRows" row-number :gutter-width="40"
              :row-offset="(page-1)*pageSize" bordered cell-select editable stripe-mode="third" :fill="false" :cell-pad="6"
              :header-height="cfg.commitBar ? 40 : 30" :active-index="dataActiveIdx" :active-col="selCell?.c ?? 0"
              :edited-cells="dataEditedCells" :deleted-rows="dataDeletedRows" :input-row="draftInputRow"
              :highlight-rows="highlightDisplayIdx" :locked-cols="lockedCols"
              :empty-text="loading ? $t('加载中…') : $t('暂无数据')"
              @row-click="onDataRowClick" @cell-edit="onDataCellEdit" @header-action="onDataHeaderAction"
              @blank-click="clearDataSel"
              @input-row-change="(ci, v) => { if (draft) draft[ci] = v }"
              @row-contextmenu="(r, di, e, ci) => r && r._idx !== undefined && openDataCtx(e, r._idx, ci >= 0 ? ci : 0)" /></div>
      <aside v-if="cfg.docPane" class="doc-pane">
        <div class="doc-head"><v-icon size="14">mdi-code-json</v-icon>{{ cfg.docPane }}
          <span class="sp"></span>
          <button v-if="hasPending" class="lm-btn ghost" @click="commitPending">{{ $t('提交') }}</button>
          <button v-if="hasPending" class="lm-btn ghost" @click="rollbackPending">{{ $t('回滚') }}</button>
          <button class="lm-icon-btn" :title="$t('复制')" @click="copyText(docText,$t('已复制'))"><v-icon size="14">mdi-content-copy</v-icon></button>
        </div>
        <pre v-if="selData!==null&&dataRows[selData]" class="doc-body" v-html="docHtml"></pre>
        <div v-else class="doc-empty">{{ cfg.docEmpty }}</div>
      </aside>
    </div>
    <div class="pagerbar">
      <span v-if="cfg.queryKind==='es'" class="muted">{{ sel?.name }} · {{ dataMs }} ms ·</span>
      <button v-else class="lm-icon-btn" :title="$t('刷新')" @click="refreshData"><v-icon size="14">mdi-refresh</v-icon></button>
      <button class="lm-icon-btn" :title="$t('导出')" @click="openTransfer('export','table')"><v-icon size="14">mdi-export</v-icon></button>
      <span class="sp"></span>
      <span>{{ $t('已选择') }}{{ selData===null?0:1 }}{{ $t('条,当前第') }}{{ selData===null?0:selData+1 }}{{ $t('条,') }}{{ totalKnown===false ? $t('至少')+totalRows+$t('条') : $t('共')+totalRows+$t('条') }},{{ totalKnown===false ? $t('第')+page+$t('页')+(hasNext?$t('（还有下一页）'):'') : $t('共')+totalPages+$t('页') }}</span>
      <span class="pager-sep"></span>
      <label class="auto-refresh"><v-icon size="13">mdi-refresh</v-icon>{{ $t('自动刷新') }} <input type="checkbox" v-model="autoRefresh"></label>
      <button class="pager-btn" :disabled="page<=1" :title="$t('首页')" @click="gotoPage(1)"><v-icon size="14">mdi-chevron-double-left</v-icon></button>
      <button class="pager-btn" :disabled="page<=1" :title="$t('上一页')" @click="gotoPage(page-1)"><v-icon size="14">mdi-chevron-left</v-icon></button>
      <input class="page-input" :value="page" :title="$t('页码')" @keyup.enter="gotoPage(Number($event.target.value)||1)">
      <button class="pager-btn" :disabled="totalKnown===false ? !hasNext : page>=totalPages" :title="$t('下一页')" @click="gotoPage(page+1)"><v-icon size="14">mdi-chevron-right</v-icon></button>
      <button class="pager-btn" :disabled="totalKnown===false || page>=totalPages" :title="totalKnown===false ? $t('总数未知（不做全表计数），无末页跳转') : $t('末页')" @click="gotoPage(totalPages)"><v-icon size="14">mdi-chevron-double-right</v-icon></button>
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

  <template v-else-if="mode==='info'">
    <div class="toolbar"><b>{{ infoTitle }}</b><button class="lm-btn ghost" :disabled="infoSets[infoKey]?.loading" @click="loadInfo(infoKey)"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button><span class="muted" v-if="infoSets[infoKey]?.loading">{{ $t('加载中…') }}</span></div>
    <div v-if="!real" class="muted" style="margin:12px">{{ $t('模拟连接无{0}数据，真连接时从后端加载。', [infoTitle]) }}</div>
    <div v-else-if="infoSets[infoKey]?.err" class="msg warn" style="margin:12px">{{ $t('加载失败：{0}', [infoSets[infoKey].err]) }}</div>
    <div v-else style="flex:1;min-height:0;overflow:auto">
      <template v-for="(s,si) in (infoSets[infoKey]?.sets||[])" :key="si">
        <div class="pane-h" v-if="(infoSets[infoKey].sets||[]).length>1">{{ $t('结果集 {0} · {1} 行', [si+1, (s.rows||[]).length]) }}</div>
        <div class="grid-wrap" style="flex:none;height:240px"><CanvasGrid :columns="setGridCols(s.columns)" :rows="setGridRows(s)" /></div>
        <div v-if="!(s.rows||[]).length" class="muted" style="margin:12px">{{ $t('无数据') }}</div>
      </template>
      <div v-if="!infoSets[infoKey]?.loading && !(infoSets[infoKey]?.sets||[]).length" class="muted" style="margin:12px">{{ $t('暂无数据，点击刷新加载') }}</div>
    </div>
  </template>

  <template v-else-if="mode==='validator'">
    <div class="toolbar"><b>{{ $t('校验器') }}</b><span class="muted mono">{{ db }}.{{ sel?.name }}</span>
      <select v-model="validator.level" class="lm-input" style="width:130px"><option>strict</option><option>moderate</option><option>off</option></select>
      <select v-model="validator.action" class="lm-input" style="width:110px"><option>error</option><option>warn</option></select>
      <button class="lm-btn primary" :disabled="!!validatorErr||validatorSaving" @click="saveValidator"><v-icon size="14">mdi-content-save-outline</v-icon>{{ validatorSaving?$t('保存中…'):$t('保存校验器') }}</button>
      <span v-if="validatorErr" class="data-msg">{{ validatorErr }}</span></div>
    <div v-if="validatorLoadErr" class="msg warn" style="margin:8px 12px 0">{{ $t('校验器加载失败：{0}', [validatorLoadErr]) }}<button class="lm-btn ghost" @click="loadValidator">{{ $t('重试') }}</button></div>
    <textarea v-model="validator.json" class="code validator-code" spellcheck="false"></textarea>
  </template>

  <template v-else-if="mode==='er'"><ErDiagram :asset="props.asset" :schema="schema||db" :schemas="cfg.schemaLevel?schemas:dbs" /></template>
  <template v-else-if="mode==='history'">
    <div style="flex:1;min-height:0;padding:0 12px"><QueryHistory :asset="props.asset" rerun-mode="fill" @fill-sql="onFillSql" /></div>
  </template>

  <div v-if="ctxMenu" class="lm-menu" :style="{left:ctxMenu.x+'px',top:ctxMenu.y+'px'}" @click.stop>
    <div class="mi disabled">{{ $t('操作') }}</div><div class="sep"></div>
    <template v-for="(m,mi) in ctxMenu.items" :key="mi">
      <div v-if="m.sep" class="sep"></div>
      <div v-else class="mi" @click="ctxAction(m.action)">
        <v-icon size="15">{{ m.icon }}</v-icon>{{ m.label }}<span v-if="m.hotkey" class="mi-hotkey">{{ m.hotkey }}</span>
      </div>
    </template>
  </div>
</div>
<TableDesigner v-if="designer" :asset="props.asset" :schema="designer.schema" :table="designer.table" :kind="cfg.designerKind"
  @close="designer=null" @done="onDesignerDone" />
<TransferDialog v-if="transfer" :asset="rawOf(props.asset)" :schema="transferSchema" :table="sel?.name||''" :sql="sql"
  :result-cols="resultCols" :result-rows="resultRows"
  :initial-mode="transfer.mode" :initial-kind="transfer.kind" @close="transfer=null" @done="onTransferDone" />
<DbWorkbench v-if="showWorkbench" :asset="rawOf(props.asset)" :asset-name="props.asset?.name||''" :database="db" :schemas="dbs" @close="closeWorkbench" />
<SyncDialog v-if="showSync" :source-asset="props.asset" :schema="schema||db" @close="closeSync" />
<AiSqlDialog v-if="showAiSql" :asset="props.asset" :database="db" :dialect="props.asset?.type||''" @close="showAiSql=false" @fill="onFillSql($event,false)" />
</template>
<script setup>
// 其他数据源参考实现形态共享视图（第4批）：面板树/工具栏/网格列/右键/详情页签/面包屑
// 逐数据源对照参考实现补丁站实测（见 进度.md 第4批）；类型差异只走下方 CONFIG。
import { errText } from '../../utils/errors.js'
import { highlightJson } from '../../utils/json-highlight.js'
import { getBinding, formatCombo, onBindingsChange, pickSqlToExecute, matchAction } from '../../utils/hotkeys.js'
import { settingBool, onSettingsChange } from '../../api/app-settings.js'
import { useSqlComplete, tableOptions, collectColumns } from '../../utils/sql-complete.js'
import { restoreLastDb } from '../../utils/last-db.js'
import { toggleObjPin, isObjPinned, sortObjsByPin, objPinsVersion } from '../../app-obj-pins.js'
import { ref, computed, onMounted, onUnmounted, watch, nextTick } from 'vue'
import { dbTablePage, dbExecute, mongoQuery, mongoAggregate,
  mongoCreateCollection, mongoDropCollection, mongoRenameCollection,
  esCreateIndex, esDeleteIndex, esRenameIndex } from '../../api/tauri.js'
import { isReal, rawOf } from '../../api/real.js'
import TransferDialog from '../shared/TransferDialog.vue'
import DbWorkbench from '../shared/DbWorkbench.vue'
import ErDiagram from '../shared/ErDiagram.vue'
import TableDesigner from '../shared/TableDesigner.vue'
import SyncDialog from '../shared/SyncDialog.vue'
import QueryHistory from '../shared/QueryHistory.vue'
import DdlPopover from '../shared/DdlPopover.vue'
import { takePendingFill, takePendingDbNav, clearPendingDbNav } from '../../api/tools.js'
import { hashConn, parseAppHash, setAppHash } from '../../app-route.js'
import AiSqlDialog from '../shared/AiSqlDialog.vue'
import CanvasGrid from '../shared/CanvasGrid.vue'
import { askAiAboutError } from '../../api/ai.js'
import { parseDirs, createDir, toggleDirCollapsed,
  groupRows, PAGE_SIZES } from '../../utils/db-features.js'
import { t as $t } from '../../locales/index.js'
import { buildDbConfig } from './db-generic-config.js'
import { useDbMock } from './db-generic-mock.js'
import { useDbDataWrite } from './db-generic-write.js'
import { useDbConnect } from './db-generic-connect.js'
import { useDbInfo } from './db-generic-info.js'
import { useDbMenus } from './db-generic-menus.js'
import { useDbGrid } from './db-generic-grid.js'
const props = defineProps({ asset:{type:Object,default:null}, preview:{type:Boolean,default:false} })
const type = props.asset?.type || 'PostgreSQL'
const { COLS, CONFIG } = buildDbConfig()
const cfg = CONFIG[type] || CONFIG.PostgreSQL
const real = isReal(props.asset)
const mode = ref('list'), cat = ref(''), kw = ref(''), sel = ref(null), checked = ref(new Set())
const viewMode = ref('list'), sortKey = ref('name'), sortDir = ref(1), pinned = ref(new Set())
const showWorkbench = ref(false)
const dbs = ref(real ? [] : [...cfg.mockDbs]), db = ref(dbs.value[0]||'')
const schemasByDb = ref(Object.fromEntries(dbs.value.map(d=>[d,[...(cfg.mockSchemas||[])]])))
const schema = ref(real ? '' : (cfg.mockSchemas?.[0]||''))
const schemas = computed(()=>schemasByDb.value[db.value]||[])
const expandedDbs = ref(new Set(db.value?[db.value]:[]))
const expandedSchemas = ref(new Set(schema.value?[db.value+'/'+schema.value]:[]))
const expandedCats = ref(new Set([$t('索引')]))
const searchInput = ref(null), filterInput = ref(null)
const { mockRow, rowsData } = useDbMock({ type, schema, db })
const rows = ref(real ? [] : rowsData)
const routineRows = ref([])
const savedQueries = ref(JSON.parse(localStorage.getItem('lmdesk-saved-queries-'+(props.asset?.id||type))||'[]'))
const columns = computed(()=> (cat.value===$t('查询')?COLS.saved:cfg.cols).map(([key,title])=>({key,title})))
const listSource = computed(()=>{
  if(cat.value===$t('查询')) return savedQueries.value
  if(cat.value===$t('视图')||cat.value===$t('物化视图')) return rows.value.filter(r=>r._kind==='view')
  if(cat.value===$t('表')||cat.value===$t('集合')||cat.value===$t('索引')||!cat.value)
    return (cfg.queryKind||cat.value===$t('集合')||cat.value===$t('索引')) ? rows.value
      : rows.value.filter(r=>r._kind!=='view')
  if([$t('序列'),$t('存储过程/函数'),$t('函数')].includes(cat.value)) return routineRows.value
  return rows.value
})
const filtered = computed(()=>{
  let list=listSource.value.filter(r=>!kw.value||r.name.includes(kw.value)||(r.comment||'').includes(kw.value))
  const k=sortKey.value
  list=[...list].sort((a,b)=>String(a[k]??'').localeCompare(String(b[k]??''),'zh',{numeric:true})*sortDir.value)
  return [...list.filter(r=>pinned.value.has(r.name)),...list.filter(r=>!pinned.value.has(r.name))]
})
function sortBy(k){ if(sortKey.value===k) sortDir.value*=-1; else { sortKey.value=k; sortDir.value=1 } }
// ---- 表目录（本地分组，localStorage 按连接+库+模式+分类持久化） ----
const dirKey = computed(() => 'lmdesk-table-dirs-' + (props.asset?.id || type) + '-' + db.value + '-' + schema.value + '-' + (cat.value || cfg.objLabel))
const dirState = ref(parseDirs(localStorage.getItem(dirKey.value)))
watch(dirKey, k => { dirState.value = parseDirs(localStorage.getItem(k)) })
function saveDirs(next) { dirState.value = next; localStorage.setItem(dirKey.value, JSON.stringify(next)) }
const groupedRows = computed(() => [$t('查询'),$t('序列'),$t('存储过程/函数'),$t('函数')].includes(cat.value)
  ? filtered.value : groupRows(filtered.value, dirState.value, kw.value))
function createDirPrompt() {
  const name = prompt($t('新建目录名称'), $t('新建目录')); if (!name) return
  const { state, error } = createDir(dirState.value, name)
  if (error) { toast(error); return }
  saveDirs(state); toast($t('目录「') + name.trim() + $t('」已创建，右键表可移动到目录'))
}
// ---- 列式视图 / 行高亮 / 列锁定（按表持久化） ----
const columnView = ref(false), highlighted = ref(new Set()), lockedCols = ref(0), pagerGear = ref(false)
const viewPrefKey = () => 'lmdesk-data-view-' + (props.asset?.id || type) + '-' + db.value + '-' + (sel.value?.name || '')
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
function pickRow(r,e){
  if (r._dir) { saveDirs(toggleDirCollapsed(dirState.value, r.name)); return }
  sel.value=r
  if(e?.ctrlKey||e?.metaKey){ checked.value.has(r.name)?checked.value.delete(r.name):checked.value.add(r.name); checked.value=new Set(checked.value) }
  else checked.value=new Set([r.name])
  if(real&&mode.value==='data') loadPage(1)
}
function clearListSel(){ checked.value=new Set(); sel.value=null }
function clearDataSel(){ selData.value=null; selCell.value=null }
function toast(msg){ dispatchEvent(new CustomEvent('lmdesk:toast',{detail:msg})) }
async function copyText(t,msg){ try{ await navigator.clipboard.writeText(t); toast(msg||$t('已复制')) }catch{ toast($t('复制失败')) } }
const refreshedAt = ref('')
function refresh(){ if(real) return connectReal(true); refreshedAt.value=new Date().toLocaleTimeString('zh-CN',{hour12:false}); toast($t('已刷新')) }
function onNew(){
  if(cat.value===$t('查询')){ openQuery(); return }
  if(cfg.queryKind){ createObjPrompt(); return }
  openDesigner('')
}
// Mongo/ES 新建·重命名·删除真执行：Mongo 走专用命令（create/drop/
// renameCollection），ES 走索引管理命令（PUT/DELETE/_reindex+删旧），
// 无空外壳；只读拦截在后端命令层。
async function execObjPlan(action, name, target) {
  if (!real) { // 模拟数据本地增删改
    if (action === 'create') rows.value = [mockRow(target, ''), ...rows.value]
    else if (action === 'rename') { const r = rows.value.find(x => x.name === name); if (r) r.name = target }
    else rows.value = rows.value.filter(x => x.name !== name)
    toast((action === 'create' ? $t('已新建') : action === 'rename' ? $t('已重命名') : $t('已删除')) + $t('（模拟数据）'))
    return true
  }
  try {
    const raw = rawOf(props.asset)
    if (cfg.queryKind === 'mongo') {
      if (action === 'create') await mongoCreateCollection(raw, db.value, target)
      else if (action === 'rename') await mongoRenameCollection(raw, db.value, name, target)
      else await mongoDropCollection(raw, db.value, name)
      toast((action === 'create' ? $t('已新建集合「') + target + '」'
        : action === 'rename' ? $t('重命名为「') + target + '」' : $t('删除集合「') + name + '」'))
    } else {
      if (action === 'create') await esCreateIndex(raw, target)
      else if (action === 'rename') await esRenameIndex(raw, name, target)
      else await esDeleteIndex(raw, name)
      toast((action === 'create' ? $t('已新建索引「') + target + '」'
        : action === 'rename' ? $t('重命名为「') + target + $t('」（reindex 后删旧索引）') : $t('删除索引「') + name + '」'))
    }
    tablesCache.clear()
    await connectReal(true); return true
  } catch (e) {
    toast((action === 'create' ? $t('新建') : action === 'rename' ? $t('重命名') : $t('删除')) + $t('失败：') + errText(e))
    return false
  }
}
function createObjPrompt() {
  const name = prompt($t('新建') + cfg.objLabel + $t('名称'), cfg.queryKind === 'es' ? 'new-index' : 'new_collection')
  if (!name?.trim()) return
  if (rows.value.some(r => r.name === name.trim())) { toast(cfg.objLabel + '「' + name.trim() + $t('」已存在')); return }
  execObjPlan('create', '', name.trim())
}
// ---- 查询 ----
const sql = ref(cfg.queryKind==='mongo' ? 'select * from users where age >= 18 limit 100'
  : cfg.queryKind==='es' ? 'SELECT * FROM "products-2026.12" LIMIT 100'

  : 'SELECT id, name, email, age, created_at\nFROM users\nWHERE age >= 18\nORDER BY created_at DESC\nLIMIT 100;')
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
  if (!el) { mode.value = 'query'; runMsg.value = $t('请先在编辑器中选中语句，或将光标置于要执行的语句内'); toast(runMsg.value); return }
  const pick = pickSqlToExecute(sql.value, el.selectionStart ?? 0, el.selectionEnd ?? 0)
  if (!pick.sql) {
    runMsg.value = pick.reason === 'empty-selection' ? $t('选中的内容为空，未执行') : $t('光标处没有可执行的语句，未执行')
    toast(runMsg.value); return
  }
  toast(pick.source === 'selection' ? $t('执行选中语句') : $t('执行光标所在语句'))
  run(pick.sql)
}
const lines = computed(()=>sql.value.split('\n').length)
const resultCols = ref([]), resultRows = ref([]), runMsg = ref(''), queryError = ref(''), limitSel = ref('无限制')
const showAiSql = ref(false)
function openQuery(stmt){ if(stmt) sql.value=stmt; mode.value='query'; runMsg.value='' }
function formatSql(){ sql.value = sql.value.replace(/\s+/g,' ').replace(/ (FROM|WHERE|ORDER BY|LIMIT|GROUP BY) /g,'\n$1 ') }
function compressSql(){ sql.value = sql.value.replace(/\s+/g,' ').trim() }
function saveQuery(){
  if(!sql.value.trim()){ runMsg.value=$t('请先输入 SQL 再保存'); toast($t('请先输入 SQL 再保存')); return }
  const name = prompt($t('保存查询名称'),$t('新建查询')); if(!name) return
  const now = new Date().toLocaleString('zh-CN',{hour12:false}).replace(/\//g,'-')
  savedQueries.value = [{name,stmt:sql.value,updated:now,created:now,comment:''},
    ...savedQueries.value.filter(q=>q.name!==name)]
  localStorage.setItem('lmdesk-saved-queries-'+(props.asset?.id||type),JSON.stringify(savedQueries.value))
  runMsg.value=$t('查询已保存'); toast($t('查询已保存'))
}
function explain(){ if(cfg.queryKind){ toast($t('当前数据源不支持执行计划')); return }
  const stmt = sql.value; sql.value = 'EXPLAIN ' + stmt.replace(/^EXPLAIN\s+/i,''); run(); sql.value = stmt }
function run(sqlText = sql.value){ if(real) return runReal(sqlText)
  queryError.value=''
  resultCols.value=['id','name','email','age','created_at']
  resultRows.value=[[1,$t('张三'),'zhangsan@example.com',28,'2026-12-01 10:00:00'],[2,$t('李四'),'lisi@example.com',32,'2026-12-02 11:30:00'],[3,$t('王五'),'wangwu@example.com',25,'2026-12-03 09:15:00']]
  runMsg.value=$t('执行成功 · 返回 ')+resultRows.value.length+$t(' 行 · 12 ms') }
async function runReal(sqlText = sql.value){
  queryError.value=''; runMsg.value=$t('执行中…')
  const t0=performance.now()
  try{
    let res
    if(cfg.queryKind==='mongo'){
      const q=parseMongosh(sqlText)
      res = q.method==='aggregate' ? await mongoAggregate(rawOf(props.asset),db.value,q.coll,q.arg)
        : await mongoQuery(rawOf(props.asset),db.value,q.coll,q.arg,q.sort,q.limit)
      const sets=[res]; const first=sets[0]||{}
      resultCols.value=first.columns||[]; resultRows.value=(first.rows||[]).map(r=>Array.isArray(r)?r:resultCols.value.map(c=>r?.[c]))
    } else {
      res = await dbExecute(rawOf(props.asset), sqlText)
      const sets=Array.isArray(res)?res:[res]
      const first=sets.find(s=>s?.columns?.length)||sets[0]||{}
      resultCols.value=first.columns||[]; resultRows.value=(first.rows||[]).map(r=>Array.isArray(r)?r:resultCols.value.map(c=>r?.[c]))
    }
    runMsg.value=$t('执行成功 · 返回 ')+resultRows.value.length+$t(' 行 · ')+Math.round(performance.now()-t0)+' ms'
  }catch(e){ resultCols.value=[]; resultRows.value=[]; queryError.value=errText(e); runMsg.value=$t('执行失败') }
}
function parseMongosh(text){
  const m=text.trim().match(/^db\.([A-Za-z0-9_]+)\.(find|aggregate)\s*\(/)
  if(!m) throw new Error($t('Mongo 查询仅支持 db.<集合>.find({...}).sort({...}).limit(n) 与 db.<集合>.aggregate([...])'))
  const extract=(start)=>{ let depth=0,inStr=null
    for(let i=start;i<text.length;i++){ const ch=text[i]
      if(inStr){ if(ch==='\\') i++; else if(ch===inStr) inStr=null; continue }
      if(ch==='"'||ch==="'") inStr=ch
      else if('([{'.includes(ch)) depth++
      else if(')]}'.includes(ch)){ depth--; if(depth===0) return {arg:text.slice(start+1,i),end:i} } }
    throw new Error($t('括号不匹配')) }
  const relaxed=(t)=>{ t=(t||'').trim(); if(!t) return {}
    try{ return JSON.parse(t) }catch{}
    return JSON.parse(t.replace(/'([^'\\]*)'/g,(_,s)=>JSON.stringify(s))
      .replace(/([{,]\s*)([A-Za-z_$][\w$]*)\s*:/g,'$1"$2":').replace(/,\s*([}\]])/g,'$1')) }
  const first=extract(text.indexOf('(',m.index)), rest=text.slice(first.end+1)
  const sortM=rest.match(/\.sort\s*\(/), limitM=rest.match(/\.limit\s*\(\s*(\d+)\s*\)/)
  return { coll:m[1], method:m[2], arg:relaxed(first.arg),
    sort:sortM?relaxed(extract(text.indexOf('(',m.index)+first.end+1+rest.indexOf('(',sortM.index)).arg):null,
    limit:limitM?Number(limitM[1]):50 }
}
function askAiErr(){ askAiAboutError({ assetName:props.asset?.name||'', dialect:type, sql:sql.value, error:queryError.value }) }
function onFillSql(sqlText,runIt){ sql.value=sqlText; mode.value='query'; if(runIt) run() }
function onFillEvent(e){ const d=e.detail
  if(d && ((d.assetId==null&&!d.assetName)||String(d.assetId)===String(props.asset?.raw?.id??props.asset?.id)||d.assetName===props.asset?.name))
    onFillSql(d.sql,d.run) }
// ---- 数据页 ----
const connErr=ref(''), connecting=ref(false), loading=ref(false)
const metaTables=ref([]), page=ref(1), pageSize=ref(50), total=ref(0), dataMs=ref(0), totalKnown=ref(true), hasNext=ref(false)
const dataCols=ref([]), dataRows=ref([]), dataColTypes=ref([]), dataColComments=ref([]), selData=ref(null), selCell=ref(null)
const editing=ref(null), draft=ref(null), dataMsg=ref('')
const pendingEdits=ref({}), pendingDelete=ref(new Set())
const filterCol=ref(null), filterText=ref(''), dataSort=ref({col:-1,dir:1}), autoRefresh=ref(false)
const MOCK_COL_COMMENTS={ id:$t('主键'), _id:$t('文档ID'), name:$t('名称'), email:$t('邮箱'), age:$t('年龄'), created_at:$t('创建时间') }
function applyMockColMeta(names){
  dataColComments.value=names.map(n=>MOCK_COL_COMMENTS[n]||'')
}
async function loadColMetaFor(names){
  if(!real||!sel.value?.name||!names?.length||cfg.queryKind) return
  try{
    const dbName=String(db.value||'').replace(/'/g,"''")
    const sch=cfg.schemaLevel?String(schema.value||'public').replace(/'/g,"''"):dbName
    const table=String(sel.value.name).replace(/'/g,"''")
    const sql=type==='PostgreSQL'
      ?`SELECT column_name, data_type, col_description(('${sch}.'||quote_ident('${table}'))::regclass, ordinal_position) FROM information_schema.columns WHERE table_schema='${sch}' AND table_name='${table}' ORDER BY ordinal_position`
      :type==='SQLServer'
      ?`SELECT c.name, t.name, ISNULL(ep.value,'') FROM sys.columns c JOIN sys.types t ON c.user_type_id=t.user_type_id LEFT JOIN sys.extended_properties ep ON ep.major_id=c.object_id AND ep.minor_id=c.column_id AND ep.name='MS_Description' WHERE c.object_id=OBJECT_ID('${sch}.${table}') ORDER BY c.column_id`
      :`SELECT COLUMN_NAME, COLUMN_TYPE, COLUMN_COMMENT FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='${dbName}' AND TABLE_NAME='${table}' ORDER BY ORDINAL_POSITION`
    const res=await dbExecute(rawOf(props.asset), sql)
    const rows=res?.[0]?.rows||res?.rows||[]
    const map=Object.fromEntries(rows.map(r=>[r[0],[r[1]||'', String(r[2]||'')]]))
    dataColTypes.value=names.map(n=>map[n]?.[0]||'')
    dataColComments.value=names.map(n=>map[n]?.[1]||'')
  }catch{ /* 类型/注释取不到时保留已有 */ }
}
const hasPending=computed(()=>!!draft.value||pendingDelete.value.size>0||Object.keys(pendingEdits.value).length>0)
const totalRows=computed(()=>real?total.value:dataRows.value.length)
const totalPages=computed(()=>Math.max(1,Math.ceil(totalRows.value/pageSize.value)))
const displayRows=computed(()=>{
  let list=dataRows.value.map((r,i)=>Object.assign([...r],{_idx:i}))
  if(filterCol.value!==null&&filterText.value) list=list.filter(r=>String(r[filterCol.value]??'').includes(filterText.value))
  if(dataSort.value.col>=0){ const c=dataSort.value.col
    list=[...list].sort((a,b)=>String(a[c]??'').localeCompare(String(b[c]??''),'zh',{numeric:true})*dataSort.value.dir) }
  return list
})
const docText=computed(()=>{ const r=dataRows.value[selData.value]; if(!r) return ''
  return JSON.stringify(Object.fromEntries(dataCols.value.map((c,i)=>[c,r[i]])),null,2) })
const docHtml=computed(()=> highlightJson(docText.value))
function selectCell(r,c){ selData.value=r; selCell.value={r,c} }
function isPk(c){ return c==='id'||c==='_id' }
function colWidth(c,ci){ const t=dataColTypes.value[ci]||''
  if(/varchar\((\d+)\)/.test(t)) return Math.max(c.length*8+64,Math.min(220,Math.max(120,Number(RegExp.$1)*1.4)))
  if(/datetime|timestamp/.test(t)) return 165
  if(/bigint/.test(t)) return 96
  return Math.max(100,c.length*9+40) }
function openFilter(ci){ filterCol.value=ci; nextTick(()=>filterInput.value?.focus()) }
function focusFilter(){ if(filterCol.value!==null){ clearFilter(); return } openFilter(selCell.value?.c??0) }
function clearFilter(){ filterCol.value=null; filterText.value='' }
function sortDataBy(ci){ if(dataSort.value.col===ci) dataSort.value.dir*=-1; else dataSort.value={col:ci,dir:1} }
function gotoPage(p){ p=Math.max(1,p); if(totalKnown.value!==false) p=Math.min(p,totalPages.value); if(real) loadPage(p); else page.value=p }
function cloneRow(){ if(selData.value===null||!dataRows.value[selData.value]){ dataMsg.value=$t('请先选中要克隆的行'); return }
  draft.value=dataRows.value[selData.value].map(v=>v===null?'':String(v)); dataMsg.value=$t('已克隆为新行，改好后点提交') }
const MOCK_USERS={cols:cfg.queryKind==='es'?['_id','id','name','email','age','created_at']:['id','name','email','age','created_at'],
  types:['bigint','varchar(64)','varchar(128)','int','datetime'],
  rows:[[1,$t('张三'),'zhangsan@example.com',28,'2026-12-01 10:00:00'],[2,$t('李四'),'lisi@example.com',32,'2026-12-02 11:30:00'],[3,$t('王五'),'wangwu@example.com',25,'2026-12-03 09:15:00'],[4,$t('赵六'),'zhaoliu@example.com',41,'2026-12-04 14:20:00']]}
function openData(r){
  if(r?._dir){ saveDirs(toggleDirCollapsed(dirState.value, r.name)); return }
  if(cat.value===$t('查询')&&r){ openQuery(r.stmt); return }
  columnView.value=false; loadViewPrefs()
  if(r){ sel.value=r; checked.value=new Set([r.name]) }
  mode.value='data'; rollbackPending(); selData.value=null; selCell.value=null; clearFilter()
  if(real){ if(!sel.value){ dataMsg.value=$t('请先选择')+cfg.objLabel; return } loadColumnsFor(sel.value); loadPage(1) }
  else {
    dataCols.value=[...MOCK_USERS.cols]
    dataColTypes.value=cfg.queryKind==='es'?['keyword',...MOCK_USERS.types]:[...MOCK_USERS.types]
    dataRows.value=MOCK_USERS.rows.map(x=>cfg.queryKind==='es'?['doc-'+x[0],...x]:[...x]); page.value=1; dataMs.value=9
    applyMockColMeta(dataCols.value)
  }
}
let loadSeq=0
async function loadPage(p){
  if(!real||!sel.value) return
  const seq=++loadSeq; page.value=Math.max(1,p); loading.value=true; dataMsg.value=''
  const t0=performance.now()
  try{
    const sch = cfg.queryKind ? (db.value||null)
      : (sel.value.schema&&sel.value.schema!=='—'?sel.value.schema:(cfg.schemaLevel?schema.value:null))
    const r=await dbTablePage(rawOf(props.asset),sch,sel.value.name,page.value,pageSize.value)
    if(seq!==loadSeq) return
    dataCols.value=r?.columns||[]
    dataRows.value=(r?.rows||[]).map(row=>Array.isArray(row)?row:dataCols.value.map(c=>row?.[c]))
    total.value=r?.total??dataRows.value.length; totalKnown.value=r?.total_known!==false; hasNext.value=!!r?.has_next; dataMs.value=Math.round(performance.now()-t0)
    selData.value=null; editing.value=null; draft.value=null
    await loadColMetaFor(dataCols.value)
  }catch(e){ if(seq!==loadSeq) return
    dataMsg.value=$t('加载数据失败：')+errText(e); dataCols.value=[]; dataRows.value=[]; total.value=0
  }finally{ if(seq===loadSeq) loading.value=false }
}
function refreshData(){ if(real) loadPage(page.value); else refresh() }
const dataGridRef = ref(null)
const { qualName, execWrite, addRow: addRowCore, delRow, startEdit, saveEdit, rollbackPending, commitPending } = useDbDataWrite({ props, cfg, real, sel, dataCols, dataRows, selData, editing, draft, dataMsg, pendingEdits, pendingDelete, hasPending, page, loadPage })
function onAddRow(){
  columnView.value = false
  addRowCore()
  nextTick(() => { if (draft.value) dataGridRef.value?.scrollToRow?.(displayRows.value.length) })
}
const addRow = onAddRow // 右键菜单等入口统一走可滚动的新增
// ---- 真连接与元数据懒加载（见 db-generic-connect.js） ----
const { tablesCache, loadTablesFor, loadColumnsFor, connectReal, pickDb, pickSchema, pickCat, loadRoutines } = useDbConnect({ props, cfg, type, real, db, schema, dbs, schemasByDb, schemas, expandedDbs, expandedSchemas, sel, checked, cat, mode, rows, metaTables, mockRow, toast, connecting, connErr, dataCols, dataRows, total, loadPage, routineRows, takePendingSearchNav: () => { const d = pendingSearchNav; pendingSearchNav = null; return d }, openSearchTable: (...a) => openSearchTable(...a) })
// ---- 实时信息 / 账号 / 索引 / 校验器 / 设计器 / DDL（见 db-generic-info.js） ----
const { infoSets, infoKey, infoTitle, openInfo, validator, validatorErr, validatorLoadErr, validatorSaving, saveValidator, openValidator, designer, designerMsg, transfer, showSync, transferSchema, openDesigner, openDesignerSel, onDesignerDone, openTransfer, onTransferDone, ddlOpen, ddlText, fetchDdl, toggleDdl } = useDbInfo({ props, cfg, type, real, db, schema, sel, mode, toast, loadColumnsFor, refresh, qualName, connectReal })
function openSync(){ showSync.value = true }
function closeSync(){ showSync.value = false }
function openWorkbench(){ showWorkbench.value = true }
function closeWorkbench(){ showWorkbench.value = false }
// ---- 右键菜单（参考实现实测项序 + 底部 LmDesk 真功能入口，见 db-generic-menus.js） ----
function pinRow(row){
  if(!row?.name||!props.asset?.id) return
  const scope=cfg.topCats?'':db.value
  const on=toggleObjPin(props.asset.id, scope, cat.value||cfg.objLabel, row.name)
  const set=new Set(pinned.value); on?set.add(row.name):set.delete(row.name); pinned.value=set
  emitState()
}
function syncPinnedFromStore(){
  if(!props.asset?.id) return
  const scope=cfg.topCats?'':db.value
  const set=new Set()
  for(const r of listSource.value) if(isObjPinned(props.asset.id, scope, cat.value||cfg.objLabel, r.name)) set.add(r.name)
  pinned.value=set
}
watch([db, cat, rows, routineRows, savedQueries, objPinsVersion], syncPinnedFromStore)
function onObjPin(e){
  const d=e.detail; if(!d||String(d.assetId)!==String(props.asset?.id)) return
  if(!cfg.topCats && d.db && d.db!==db.value) return
  const set=new Set(pinned.value); d.pinned?set.add(d.name):set.delete(d.name); pinned.value=set
  emitState()
}
const { ctxMenu, openCtx, openDataCtx, ctxAction } = useDbMenus({ cfg, type, sel, checked, dirState, hotkeyLabel, selectCell, columnView, highlighted, lockedCols, pinned, pinRow, openData, openDesigner, openValidator, onNew, openQuery, createDirPrompt, saveDirs, toast, execObjPlan, real, execWrite, qualName, connectReal, refresh, copyText, fetchDdl, openTransfer, showSync, mode, rows, openInfo, addRow, cloneRow, rollbackPending, delRow, refreshData, selCell, onFillSql, dataCols, dataRows, selData, pendingEdits, sortDataBy, saveViewPrefs })
// ---- 面板树 / 面包屑 / 页签同步（参考实现模型，treeRows） ----
function catCount(label){
  if(label===$t('表')) return rows.value.filter(r=>r._kind!=='view').length
  if(label===$t('视图')||label===$t('物化视图')) return rows.value.filter(r=>r._kind==='view').length
  if(label===$t('集合')||label===$t('索引')) return rows.value.length
  if(label===$t('查询')) return savedQueries.value.length
  if([$t('序列'),$t('存储过程/函数'),$t('函数')].includes(label)) return routineRows.value.length
  return 0
}
function objectsForCat(label){
  let list=[]
  if(label===$t('表')) list=rows.value.filter(r=>r._kind!=='view')
    .map(r=>({name:r.name,objKind:'table',icon:'mdi-table',color:'#3E9B8F'}))
  else if(label===$t('视图')||label===$t('物化视图')) list=rows.value.filter(r=>r._kind==='view')
    .map(r=>({name:r.name,objKind:'view',icon:'mdi-view-dashboard-outline',color:'#7C5CD6'}))
  else if(label===$t('集合')||label===$t('索引')) list=rows.value
    .map(r=>({name:r.name,objKind:r._kind||'table',icon:cfg.objIcon||'mdi-table',color:'#3E9B8F'}))
  else if(label===$t('查询')) list=savedQueries.value
    .map(r=>({name:r.name,objKind:'query',icon:'mdi-console-line',color:'#3671E8'}))
  else if([$t('序列'),$t('存储过程/函数'),$t('函数')].includes(label)) list=routineRows.value
    .map(r=>({name:r.name,objKind:'routine',icon:'mdi-function-variant',color:'#D9930D'}))
  const scope=cfg.topCats?'':(navDbForCat()||db.value)
  return sortObjsByPin(list, props.asset?.id, scope, label)
}
function navDbForCat(){ return db.value }
function catExpandable(label){
  return [$t('表'),$t('视图'),$t('物化视图'),$t('集合'),$t('索引'),$t('查询'),$t('序列'),$t('存储过程/函数'),$t('函数')].includes(label)
}
function pushCatChildren(out, catKey, depth, navBase){
  const objs=objectsForCat(navBase.cat)
  // objectsForCat 已按置顶排序；若带 db 再按该库键排一次
  const ordered=navBase.db ? sortObjsByPin(objs, props.asset?.id, navBase.db, navBase.cat) : objs
  for(const o of ordered) out.push({
    key:'obj:'+catKey+'/'+o.name, depth, label:o.name, icon:o.icon, color:o.color,
    current:mode.value==='data'&&sel.value?.name===o.name,
    nav:{...navBase, table:o.name, objKind:o.objKind, ...(o.objKind==='query'?{query:o.name}:{}), ...(navBase.cat===$t('索引')?{index:o.name}:{})},
  })
}
function buildTreeRows(){
  const out=[]
  if(cfg.topCats){
    for(const c of cfg.cats){
      const expanded=expandedCats.value.has(c.label)
      const expandable=catExpandable(c.label)
      out.push({key:'cat:'+c.label,depth:0,label:c.label,icon:c.icon,color:c.color,count:catCount(c.label),
        countOn:cat.value===c.label,current:cat.value===c.label&&mode.value==='list',hasChildren:expandable,expanded,
        nav:{cat:c.label}})
      if(expandable&&expanded) pushCatChildren(out, c.label, 1, {cat:c.label})
    }
    return out
  }
  for(const d of dbs.value){
    const dbExp=expandedDbs.value.has(d)
    out.push({key:'db:'+d,depth:0,label:d,icon:'mdi-database',color:'#5B9E46',hasChildren:true,expanded:dbExp,
      current:!cfg.schemaLevel&&d===db.value&&!cat.value&&mode.value==='list',menu:'db',nav:{db:d}})
    if(!dbExp) continue
    if(cfg.schemaLevel){
      for(const s of (schemasByDb.value[d]||[])){
        const sExp=expandedSchemas.value.has(d+'/'+s)
        out.push({key:'sch:'+d+'/'+s,depth:1,label:s,icon:'mdi-database-outline',color:'#5B9E46',hasChildren:true,expanded:sExp,
          current:d===db.value&&s===schema.value&&!cat.value&&mode.value==='list',nav:{db:d,schema:s}})
        if(sExp&&d===db.value&&s===schema.value)
          for(const c of cfg.cats){
            const catKey=d+'/'+s+'/'+c.label
            const expanded=expandedCats.value.has(catKey)
            const expandable=catExpandable(c.label)
            out.push({key:'cat:'+catKey,depth:2,label:c.label,icon:c.icon,color:c.color,
              count:catCount(c.label),countOn:cat.value===c.label&&mode.value==='list',
              current:cat.value===c.label&&mode.value==='list',hasChildren:expandable,expanded,
              nav:{db:d,schema:s,cat:c.label}})
            if(expandable&&expanded) pushCatChildren(out, catKey, 3, {db:d,schema:s,cat:c.label})
          }
      }
    } else if(d===db.value){
      for(const c of cfg.cats){
        const catKey=d+'/'+c.label
        const expanded=expandedCats.value.has(catKey)
        const expandable=catExpandable(c.label)
        out.push({key:'cat:'+catKey,depth:1,label:c.label,icon:c.icon,color:c.color,
          count:catCount(c.label),countOn:cat.value===c.label&&mode.value==='list',
          current:cat.value===c.label&&mode.value==='list',hasChildren:expandable,expanded,
          nav:{db:d,cat:c.label}})
        if(expandable&&expanded) pushCatChildren(out, catKey, 2, {db:d,cat:c.label})
      }
    }
  }
  return out
}
function emitState(){
  if(!props.asset?.id) return
  const assetName=$t(props.asset.name)
  const isData=mode.value==='data'&&sel.value
  const scope=cfg.topCats?(sel.value?.name||''):(cfg.schemaLevel?schema.value:db.value)
  const label=isData? sel.value.name+' @'+scope+'('+assetName+')'
    : mode.value==='query'? (cfg.topCats?$t('新建查询'):$t('新建查询 @')+db.value+'('+assetName+')')
    : mode.value==='er'? $t('ER 图 @')+db.value+'('+assetName+')'
    : mode.value==='list'? null
    : infoTitle.value+' @'+db.value+'('+assetName+')'
  const crumb=[{icon:'mdi-database-outline',label:assetName}]
  if(!cfg.topCats&&db.value) crumb.push({icon:'mdi-database',label:cfg.schemaLevel?(schema.value||db.value):db.value})
  if(isData) crumb.push({icon:'mdi-table',label:sel.value.name})
  else if(mode.value==='query') crumb.push({icon:'mdi-console-line',label:$t('新建查询')})
  const connDetail = isData ? {
    view: 'data',
    db: cfg.topCats ? null : (db.value || null),
    schema: (!cfg.topCats && cfg.schemaLevel) ? (schema.value || sel.value?.schema || null) : null,
    table: sel.value.name,
  } : null
  dispatchEvent(new CustomEvent('lmdesk:db-state',{detail:{
    assetId:props.asset.id, backToList:true, treeRows:buildTreeRows(),
    breadcrumb:crumb, tabLabel:label, tabHidden:mode.value==='list',
    db: connDetail?.db || db.value || null,
    schema: connDetail?.schema || null,
    table: connDetail?.table || null,
    connDetail,
  }}))
  // 仅当前地址指向本连接时写 hash，避免 KeepAlive 后台标签抢改 URL
  const hp = parseAppHash()
  if (hp.kind !== 'conn' || String(hp.id) === String(props.asset.id))
    setAppHash(hashConn(props.asset.id, connDetail))
}
watch([db,schema,cat,mode,sel,dbs,rows,savedQueries,expandedDbs,expandedSchemas,expandedCats],emitState,{deep:true})
/* 全局搜索点表定位：切到命中库/schema 后打开表数据。
   元数据还没连上时先存 pending，connectReal 结束时再定位（见 connectReal finally）。 */
let pendingSearchNav=null
function openSearchTable(d){
  if(real && connecting.value){ pendingSearchNav=d; return }
  if(d.db && !cfg.topCats && d.db!==db.value) pickDb(d.db)
  if(d.schema && cfg.schemaLevel && d.schema!==schema.value) pickSchema(d.schema)
  if(d.db && cfg.queryKind==='mongo' && d.db!==db.value) pickDb(d.db)
  cat.value=''
  const row = rows.value.find(r=>r.name===d.table && (!d.schema || !r.schema || r.schema===d.schema))
    || mockRow(d.table, d.objKind==='view'?$t('视图'):cfg.objLabel,
      { schema:d.schema||schema.value, _db:d.db||db.value, _kind:d.objKind||'table',
        rows:'—', data:'—', index:'—', engine:d.objKind||'table' })
  openData(row)
}
function onDbNav(e){
  const d=e.detail; if(!d||String(d.assetId)!==String(props.asset?.id)) return
  if(d.action==='backToList'){ mode.value='list'; return }
  if(d.action){
    const map={catNewTable:()=>onNew(),catNewQuery:()=>openQuery(),catRefresh:refresh,
      catTransfer:()=>openTransfer('export','table'),catSync:()=>showSync.value=true,
      catSqlLog:()=>mode.value='history',catExport:()=>openTransfer('export','table'),
      catImport:()=>openTransfer('import','csv'),catDelete:()=>toast($t('请在')+cfg.objLabel+$t('行右键菜单删除')),
      catNewDir:()=>createDirPrompt(),
      accounts:()=>{ if(type!=='Cassandra') openInfo('users',$t('账号')) },realtime:()=>openInfo('realtime',$t('实时信息')),
      createDb:()=>{ if(cfg.queryKind){ toast($t('当前数据源不支持新建数据库')); return }
        onFillSql('CREATE DATABASE new_db;') },
      importDb:()=>openTransfer('import','csv'),exportDb:()=>openTransfer('export','table')}
    map[d.action]?.(); return
  }
  if(d.toggle){
    const key=d.toggle
    if(key.startsWith('db:')){ const set=new Set(expandedDbs.value); const v=key.slice(3)
      set.has(v)?set.delete(v):set.add(v); expandedDbs.value=set }
    else if(key.startsWith('sch:')){ const set=new Set(expandedSchemas.value); const v=key.slice(4)
      set.has(v)?set.delete(v):set.add(v); expandedSchemas.value=set }
    else if(key.startsWith('cat:')){ const set=new Set(expandedCats.value); const v=key.slice(4)
      set.has(v)?set.delete(v):set.add(v); expandedCats.value=set }
    emitState(); return
  }
  if(d.table){ clearPendingDbNav(d.assetId); openSearchTable(d); return }
  if(d.query){ const q=savedQueries.value.find(x=>x.name===d.query); openQuery(q?.stmt||''); return }
  if(d.index){ const r=rows.value.find(x=>x.name===d.index); if(r) openData(r); return }
  if(d.cat){
    if(d.db&&d.db!==db.value) pickDb(d.db)
    if(d.schema&&d.schema!==schema.value) pickSchema(d.schema)
    pickCat(d.cat)
    // 左侧树同步展开该分类，显示下属对象
    const catKey=cfg.topCats?d.cat
      :(cfg.schemaLevel?`${d.db||db.value}/${d.schema||schema.value}/${d.cat}`:`${d.db||db.value}/${d.cat}`)
    expandedCats.value=new Set([...expandedCats.value, catKey])
    return
  }
  if(d.schema){ if(d.db&&d.db!==db.value) pickDb(d.db); pickSchema(d.schema); return }
  if(d.db){ pickDb(d.db); return }
}
function onViewKey(e){
  if(matchAction('find', e)&&mode.value==='list'){ e.preventDefault(); searchInput.value?.focus() }
  else if(e.ctrlKey&&e.altKey&&e.key.toLowerCase()==='s'){ e.preventDefault(); toggleDdl() }
  else if(e.key==='Escape'&&ctxMenu.value) ctxMenu.value=null
}
function onDocClick(){ ctxMenu.value=null }
function onHotkeyAction(e){ const a=e.detail
  if (a === 'executeQuery') { mode.value='query'; run() }
  else if (a === 'executeSelected') runSelected()
  else if (a === 'saveQuery') saveQuery()
  else if(a==='exportResult') openTransfer('export',mode.value==='query'?'query':'table')
  else if(a==='refreshTables') refresh()
  else if(a==='newQuery') openQuery()
}
let autoTimer=null
watch(autoRefresh,v=>{ clearInterval(autoTimer); if(v) autoTimer=setInterval(()=>{ if(mode.value==='data') refreshData() },10000) })
onMounted(()=>{ if(!real&&!cfg.topCats) restoreLastDb(props.asset, dbs.value, settingBool('database/连接/打开连接时自动选择上次库')).then(lastDb => { if(!lastDb) return; db.value = typeof lastDb === 'object' ? lastDb.db : lastDb; if(cfg.schemaLevel && typeof lastDb === 'object' && (schemasByDb.value[db.value]||[]).includes(lastDb.schema)) schema.value = lastDb.schema; expandedDbs.value = new Set([db.value]) }); connectReal()
  addEventListener('lmdesk:db-nav',onDbNav); addEventListener('lmdesk:obj-pin',onObjPin); addEventListener('keydown',onViewKey)
  addEventListener('click',onDocClick); addEventListener('lmdesk:hotkey',onHotkeyAction)
  addEventListener('lmdesk:fill-sql',onFillEvent)
  const p=takePendingFill(props.asset); if(p) onFillSql(p.sql,p.run)
  const nav=takePendingDbNav(props.asset)
  if(nav?.table){ if(real) pendingSearchNav=nav; else openSearchTable(nav) }
  else if(nav?.db && !cfg.topCats) pickDb(nav.db)
  syncPinnedFromStore(); emitState() })
onUnmounted(()=>{ removeEventListener('lmdesk:db-nav',onDbNav); removeEventListener('lmdesk:obj-pin',onObjPin); removeEventListener('keydown',onViewKey)
  removeEventListener('click',onDocClick); removeEventListener('lmdesk:hotkey',onHotkeyAction)
  removeEventListener('lmdesk:fill-sql',onFillEvent); clearInterval(autoTimer) })
// ---- Canvas 网格适配（列定义/选中下标/编辑回写，工具栏与提交逻辑不变） ----
const { listCols, listSelIdx, columnGridRows, columnGridCols, onColumnCellEdit, resultGridCols, dataGridCols, dataEditedCells, dataDeletedRows, dataActiveIdx, draftInputRow, dataGridRows, onDataHeaderAction, onDataCellEdit, onDataRowClick, setGridCols, setGridRows } = useDbGrid({ cfg, columns, groupedRows, checked, dataCols, dataColTypes, dataColComments, displayRows, page, pageSize, pendingEdits, editing, saveEdit, resultCols, colWidth, isPk, dataSort, pendingDelete, selData, draft, openFilter, sortDataBy, selectCell })

</script>
<style scoped>
.root{height:100%;min-height:0;display:flex;flex-direction:column;background:var(--surface);color:var(--text);font-size:12px}
.toolbar{flex:none;display:flex;align-items:center;gap:6px;height:35px;padding:0 10px;background:var(--surface);border-bottom:1px solid var(--border-soft);flex-wrap:wrap}
.toolbar .sp{flex:1}.vline{width:1px;height:18px;background:rgba(160,160,160,.5);margin:0 10px;flex:none}
.toolbar .tbtn{display:inline-flex;align-items:center;gap:5px;height:28px;padding:0 8px;font-size:12px;border-radius:4px}
.toolbar .tbtn:hover{background:var(--hover)}
.toolbar .tbtn.green{color:#2E9E5B}.toolbar .tbtn.blue{color:#3671E8}.toolbar .tbtn.teal{color:#1FA8A0}
.toolbar .tbtn.red{color:#D64545}.toolbar .tbtn.plain{color:var(--text-2)}
.toolbar .tbtn.plain.on{background:var(--hover);color:var(--text)}
.hotkey{font-size:9px;opacity:.75}
.sel-info{font-size:12px;color:var(--text)}
.list-search{width:175px;height:24px;font-size:12px;background:var(--input-light-bg)}
.qsel{width:170px;height:28px;font-size:12px;background:var(--input-light-bg)}
.toolbar.query-bar{height:48px}
.pagerbar.sql-info{height:30px;font-size:12px}
.seg{display:inline-flex;height:24px;border:1px solid var(--input-border);border-radius:4px;background:var(--input-bg);overflow:hidden}
.seg button{padding:0 7px;display:inline-flex;align-items:center;color:var(--muted);background:var(--surface-2)}
.seg button.on{background:var(--primary);color:#fff}
.grid-wrap{flex:1;min-height:0;overflow:auto}
table.grid{width:100%;border-collapse:collapse;font-size:12px}
table.grid th{text-align:left;height:30px;padding:2px 6px;background:var(--th-bg);color:var(--text-2);font-weight:500;border-bottom:1px solid var(--border-soft);white-space:nowrap;position:sticky;top:0;z-index:1}
table.grid td{height:30px;padding:0 6px;border-bottom:1px solid var(--border-soft);white-space:nowrap}
table.grid tbody tr{cursor:pointer;transition:background-color .2s var(--ease),color .2s var(--ease)}
table.grid tbody tr:nth-child(even):not(.sel){background:var(--tr-striped)}
table.grid tbody tr.sel{background:var(--selected-list);color:var(--selected-font)}
table.list-grid th{cursor:pointer}
table.list-grid th:first-child{width:218px}
table.list-grid td:first-child,table.list-grid th:first-child{padding-left:10px}
.card-grid{flex:1;overflow:auto;display:grid;grid-template-columns:repeat(auto-fill,minmax(180px,1fr));gap:10px;padding:12px;align-content:start}
.table-card{display:flex;flex-direction:column;gap:4px;padding:14px;border:1px solid var(--border-soft);border-radius:6px;cursor:pointer}
.table-card:hover{background:var(--hover)}.table-card.sel{background:var(--tree-selected)}
.empty{text-align:center;color:var(--muted);padding:40px 0}
.split{flex:1;min-height:0;display:flex;flex-direction:column}
.editor-wrap{flex:1;min-height:120px;display:flex;background:var(--editor);overflow:hidden}
.editor-wrap{position:relative}
.sql-complete{position:absolute;z-index:30;min-width:220px;max-height:208px;overflow:auto;background:var(--surface);color:var(--text);border:1px solid var(--border-soft);border-radius:6px;box-shadow:0 8px 24px rgba(0,0,0,.18);padding:4px}
.sc-item{display:flex;justify-content:space-between;gap:16px;padding:4px 8px;border-radius:4px;cursor:pointer;font-family:var(--mono);font-size:12px;white-space:nowrap}
.sc-item.on{background:var(--selected-list);color:var(--selected-font)}
.sc-kind{color:var(--muted);font-size:11px}
.gutter{flex:none;width:44px;padding:8px 8px 8px 0;text-align:right;color:var(--muted);font-family:var(--mono);font-size:var(--editor-font-size);line-height:1.5;border-right:1px solid var(--border-soft);user-select:none;overflow:hidden}
textarea.code{flex:1;min-width:0;border:0;outline:none;resize:none;padding:8px 12px;background:transparent;color:var(--text);font-family:var(--mono);font-size:var(--editor-font-size);line-height:1.5}
.validator-code{flex:1;min-height:0}
.pane-h{flex:none;display:flex;align-items:center;gap:8px;height:30px;padding:0 10px;font-size:12px;border-top:1px solid var(--border-soft);border-bottom:1px solid var(--border-soft);background:var(--surface-2);font-weight:550}
.msg{padding:8px 12px;border-radius:4px;background:var(--surface-2);border:1px solid var(--border-soft);font-size:12px}
.msg.warn{color:var(--danger);border-color:rgba(216,67,21,.4);background:rgba(216,67,21,.06)}
.filter-bar{flex:none;display:flex;align-items:center;gap:8px;height:34px;padding:0 10px;border-bottom:1px solid var(--border-soft);font-size:12px}
.filter-bar input{height:24px;width:220px}
.data-body{flex:1;min-height:0;display:flex}
.data-body .grid-wrap{flex:1;min-width:0}
.doc-pane{flex:none;width:372px;border-left:1px solid var(--border-soft);background:var(--surface-2);display:flex;flex-direction:column;min-height:0}
.doc-head{flex:none;display:flex;align-items:center;gap:6px;height:35px;padding:0 10px;border-bottom:1px solid var(--border-soft);font-size:12px;font-weight:600}
.doc-head .sp{flex:1}
.doc-body{flex:1;margin:0;padding:12px;font-family:var(--mono);font-size:12px;line-height:1.6;overflow:auto;white-space:pre-wrap;word-break:break-all;color:var(--text)}
.doc-body :deep(.tok-key){color:var(--tok-property)}
.doc-body :deep(.tok-str){color:var(--tok-string)}
.doc-body :deep(.tok-num){color:var(--tok-number)}
.doc-body :deep(.tok-lit){color:var(--tok-keyword)}
.doc-empty{flex:1;display:flex;align-items:center;justify-content:center;color:var(--muted);font-size:12px}
table.data-grid{width:auto;min-width:0}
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
.pager-gear-wrap{position:relative;display:inline-flex}
.pager-gear-pop{position:absolute;right:0;bottom:26px;z-index:40;display:flex;flex-direction:column;min-width:128px;padding:4px;background:var(--menu-bg);border:.5px solid var(--border-soft);border-radius:6px;box-shadow:var(--shadow-menu)}
.pager-gear-title{padding:4px 8px;font-size:11px;color:var(--muted)}
.pager-gear-item{display:flex;align-items:center;gap:6px;height:26px;padding:0 8px;border-radius:4px;font-size:12px;text-align:left;color:var(--text)}
.pager-gear-item:hover{background:var(--hover)}
.pagerbar{flex:none;display:flex;align-items:center;gap:6px;height:25px;padding:0 10px;border-top:1px solid var(--border-soft);color:var(--text-2);font-size:10px}
.pagerbar .sp{flex:1}
.pager-sep{width:1px;height:14px;background:var(--border);margin:0 4px}
.auto-refresh{display:inline-flex;align-items:center;gap:3px;cursor:pointer}
.pager-btn{display:inline-flex;padding:2px;border-radius:3px;color:var(--text-2)}
.pager-btn:hover:not(:disabled){background:var(--hover)}.pager-btn:disabled{opacity:.35}
.page-input{width:50px;height:16px;text-align:center;border:1px solid var(--input-border);border-radius:3px;background:var(--input-light-bg);color:var(--text);font-size:10px;outline:none}
.page-size{height:18px;font-size:10px;border:1px solid var(--input-border);border-radius:3px;background:var(--input-light-bg);color:var(--text)}
.mi-hotkey{margin-left:auto;font-size:11px;opacity:.65;padding-left:24px}
.mono{font-family:var(--mono)}
</style>
