// DbGenericView 右键菜单（参考实现实测项序 + 底部 LmDesk 真功能入口）与动作分发
// （原 DbGenericView.vue 内联拆出，逻辑逐字保留；菜单在 setup 时构建，$t 求值时机不变）。
import { ref } from 'vue'
import { quoteIdent, sqlLiteral } from '../../api/real.js'
import { renameDir, deleteDir, moveToDir, toggleDirCollapsed, nextLockedCols } from '../../utils/db-features.js'
import { t as $t } from '../../locales/index.js'
import { rowIdsFor, pendingKey } from './table-draft.js'
import { renameTableSql, optimizeTableSql } from './db-dialect.js'
import { dbAutomationDrafts } from '../../scene-actions.js'
import { crossModuleMenuItems } from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'

export function useDbMenus({ asset, db, schema, cfg, type, sel, coords, checked, dirState, hotkeyLabel, selectCell, columnView, highlighted, lockedCols, pinned, pinRow, openData, openDesigner, openValidator, onNew, openQuery, createDirPrompt, saveDirs, toast, execObjPlan, real, execWrite, qualName, connectReal, refresh, copyText, fetchDdl, openTransfer, showSync, mode, rows, openInfo, addRow, cloneRow, rollbackPending, delRow, refreshData, selCell, onFillSql, dataCols, dataRows, selData, pendingEdits, sortDataBy, saveViewPrefs }) {
  const ctxMenu=ref(null)
  const TABLE_MENU=[
    {label:$t('打开数据'),icon:'mdi-table-eye',hotkey:'Enter',action:'openData'},
    {label:$t('编辑结构'),icon:'mdi-table-cog',action:'design'},
    {label:$t('点击置顶'),icon:'mdi-pin-outline',action:'pin'},
    {label:$t('新建表'),icon:'mdi-table-plus',action:'newTable'},
    {label:$t('新建查询'),icon:'mdi-console-line',action:'newQuery'},
    {label:$t('新建目录'),icon:'mdi-folder-plus-outline',action:'newDir'},
    {label:$t('重命名'),icon:'mdi-rename-outline',hotkey:'F2',action:'rename'},
    {label:$t('刷新'),icon:'mdi-refresh',hotkey:'F5',action:'refresh'},
    {label:$t('优化表'),icon:'mdi-auto-fix',action:'optimize'},
    {label:$t('复制 DDL'),icon:'mdi-content-copy',action:'copyDdl'},
    {label:$t('数据传输'),icon:'mdi-table-sync',action:'transfer'},
    {label:$t('同步'),icon:'mdi-sync',action:'sync'},
    {label:$t('SQL执行日志'),icon:'mdi-text-box-outline',action:'sqlLog'},
    {label:$t('删除'),icon:'mdi-delete-outline',action:'delete'},
    {label:$t('导出'),icon:'mdi-export',action:'export'},
    {label:$t('导入'),icon:'mdi-import',action:'import'},
    {sep:true},
    {label:$t('实时信息'),icon:'mdi-pulse',action:'realtime'},
    {label:$t('账号'),icon:'mdi-account-group-outline',action:'accounts'},
    {label:$t('索引'),icon:'mdi-sort-variant',action:'indexes'},
  ]
  const MONGO_MENU=[
    {label:$t('打开数据'),icon:'mdi-table-eye',hotkey:'Enter',action:'openData'},
    {label:$t('编辑结构'),icon:'mdi-table-cog',action:'validator'},
    {label:$t('点击置顶'),icon:'mdi-pin-outline',action:'pin'},
    {label:$t('新建集合'),icon:'mdi-table-plus',action:'newTable'},
    {label:$t('新建查询'),icon:'mdi-console-line',action:'newQuery'},
    {label:$t('新建目录'),icon:'mdi-folder-plus-outline',action:'newDir'},
    {label:$t('重命名'),icon:'mdi-rename-outline',hotkey:'F2',action:'rename'},
    {label:$t('刷新'),icon:'mdi-refresh',hotkey:'F5',action:'refresh'},
    {label:$t('复制定义'),icon:'mdi-content-copy',action:'copyDdl'},
    {label:$t('数据传输'),icon:'mdi-table-sync',action:'transfer'},
    {label:$t('同步'),icon:'mdi-sync',action:'sync'},
    {label:$t('SQL执行日志'),icon:'mdi-text-box-outline',action:'sqlLog'},
    {label:$t('删除'),icon:'mdi-delete-outline',action:'delete'},
    {label:$t('导出'),icon:'mdi-export',action:'export'},
    {label:$t('导入'),icon:'mdi-import',action:'import'},
    {sep:true},
    {label:$t('校验器'),icon:'mdi-shield-check-outline',action:'validator'},
    {label:$t('索引'),icon:'mdi-sort-variant',action:'indexes'},
    {label:$t('实时信息'),icon:'mdi-pulse',action:'realtime'},
  ]
  const ES_MENU=[
    {label:$t('打开数据'),icon:'mdi-table-eye',hotkey:'Enter',action:'openData'},
    {label:$t('编辑索引'),icon:'mdi-table-cog',action:'copyDdl'},
    {label:$t('新建索引'),icon:'mdi-table-plus',action:'newTable'},
    {label:$t('新建查询'),icon:'mdi-console-line',action:'newQuery'},
    {label:$t('删除索引'),icon:'mdi-delete-outline',hotkey:'Backspace',action:'delete'},
    {label:$t('操作日志'),icon:'mdi-text-box-outline',action:'sqlLog'},
    {label:$t('导出'),icon:'mdi-export',action:'export'},
    {label:$t('导入'),icon:'mdi-import',action:'import'},
    {label:$t('数据传输'),icon:'mdi-table-sync',action:'transfer'},
    {label:$t('同步'),icon:'mdi-sync',action:'sync'},
    {label:$t('刷新索引'),icon:'mdi-refresh',action:'refresh'},
    {label:$t('刷新'),icon:'mdi-refresh',hotkey:'F5',action:'refresh'},
    {sep:true},
    {label:'Mapping',icon:'mdi-code-json',action:'copyDdl'},
    {label:$t('实时信息'),icon:'mdi-pulse',action:'realtime'},
    {label:$t('账号'),icon:'mdi-account-group-outline',action:'accounts'},
  ]
  const DATA_MENU=[
    {label:$t('进入列式视图'),icon:'mdi-view-column-outline',hotkey:'Ctrl+Alt+V',action:'columnView'},
    {label:$t('添加'),icon:'mdi-plus',hotkey:'Ctrl+Insert',action:'addRow'},
    {label:$t('克隆数据'),icon:'mdi-content-copy',hotkey:'Ctrl+Shift+C',action:'cloneRow'},
    {label:$t('撤销'),icon:'mdi-undo',hotkey:'Ctrl+Z',action:'rollback'},
    {label:$t('删除记录'),icon:'mdi-delete-outline',hotkey:'Backspace',action:'delRow'},
    {label:$t('刷新'),icon:'mdi-refresh',hotkey:'F5',action:'refreshData'},
    {label:$t('填充到Where条件'),icon:'mdi-filter-outline',action:'fillWhere'},
    {label:$t('填充'),icon:'mdi-format-color-fill',action:'fillDown'},
    {label:$t('行高亮'),icon:'mdi-marker',action:'highlight'},
    {label:$t('复制为'),icon:'mdi-content-copy',action:'copyAs'},
    {label:$t('粘贴到'),icon:'mdi-content-paste',action:'pasteTo'},
    {label:$t('跳转行'),icon:'mdi-arrow-right-bold-outline',action:'gotoRow'},
    {label:$t('全选'),icon:'mdi-select-all',action:'selectAll'},
    {label:$t('列锁定'),icon:'mdi-lock-outline',action:'lockCol'},
    {label:$t('排序'),icon:'mdi-sort-variant',action:'sortCol'},
  ]
  function menuItems(){
    let items = cfg.queryKind==='mongo'?MONGO_MENU:cfg.queryKind==='es'?ES_MENU:TABLE_MENU
    if (type === 'Cassandra') items = items.filter(m => m.action !== 'accounts') // 参考实现无账号管理
    return items.map(m=>m.action==='newQuery'?{...m,hotkey:hotkeyLabel('newQuery')}:m)
  }
  const DIR_MENU=[
    {label:$t('展开/收起'),icon:'mdi-folder-open-outline',action:'dirToggle'},
    {label:$t('重命名目录'),icon:'mdi-rename-outline',action:'dirRename'},
    {label:$t('新建目录'),icon:'mdi-folder-plus-outline',action:'newDir'},
    {label:$t('删除目录'),icon:'mdi-delete-outline',action:'dirDelete'},
  ]
  function openCtx(e,r){
    let items
    if (r._dir) items = DIR_MENU
    else {
      sel.value=r; checked.value=new Set([r.name]); items = [...menuItems()]
      const moves = dirState.value.dirs.filter(d => dirState.value.assign[r.name] !== d.name)
        .map(d => ({ label:$t('移动到「')+d.name+'」', icon:'mdi-folder-move-outline', action:'moveDir:'+d.name }))
      if (dirState.value.assign[r.name])
        moves.push({ label:$t('移出目录'), icon:'mdi-folder-remove-outline', action:'moveDir:' })
      if (moves.length) items.splice(items.findIndex(m => m.action === 'newDir') + 1, 0, ...moves)
      // 场景链：表右键建自动化（草稿停用未授权，进编辑器确认）
      items.push({ sep: true }, { label: $t('建自动化任务'),
        icon: 'mdi-robot-outline',
        submenu: dbAutomationDrafts({ asset, db: db?.value || schema?.value,
          table: r.name }).map(d => ({ label: d.label,
            icon: 'mdi-clock-plus-outline', action: 'auto:' + d.key })) })
      // 阶段 2 右键跨模块：问 AI / ER 图中查看 / 打开监控；
      // Mongo/ES 无 ER 图，禁用并说明原因
      for (const a of crossModuleMenuItems('table',
          { asset, db: db?.value, schema: schema?.value, table: r.name })
          .slice(1)) {
        const noEr = a.key === 'open-er' && !!cfg.queryKind
        items.push({ label: $t(a.label), icon: a.icon,
          action: 'scene:' + a.key,
          disabled: a.disabled || noEr,
          reason: noEr ? '该数据源没有 ER 图' : a.reason })
      }
    }
    const x=Math.min(e.clientX,innerWidth-260)
    // 子菜单宽约 198px：菜单+子菜单放不下右侧时翻到左侧展开
    ctxMenu.value={x,flipSub:x>220&&x+480>innerWidth,
      y:Math.min(e.clientY,innerHeight-560),row:r,items} }
  function openDataCtx(e,r,c){ selectCell(r,c)
    const items = DATA_MENU.map(m =>
      m.action === 'columnView' ? { ...m, label: columnView.value ? $t('进入行式视图') : $t('进入列式视图') }
      : m.action === 'highlight' ? { ...m, label: highlighted.value.has(r) ? $t('取消行高亮') : $t('行高亮') }
      : m.action === 'lockCol' ? { ...m, label: lockedCols.value === c + 1 ? $t('取消列锁定') : $t('列锁定（到此列）') }
      : m)
    ctxMenu.value={x:Math.min(e.clientX,innerWidth-260),y:Math.min(e.clientY,innerHeight-520),row:sel.value,items} }
  async function ctxAction(action){
    const row=ctxMenu.value?.row; ctxMenu.value=null
    if (action.startsWith('scene:')) {
      const found = crossModuleMenuItems('table',
        { asset, db: db?.value, schema: schema?.value, table: row?.name })
        .find(a => a.key === action.slice(6))
      if (found && !found.disabled && found.intent)
        dispatchSceneIntent(found.intent)
      return
    }
    if (action.startsWith('auto:')) {
      const found = dbAutomationDrafts({ asset,
        db: db?.value || schema?.value, table: row?.name })
        .find(d => d.key === action.slice(5))
      if (found) dispatchSceneIntent(found.intent)
      return
    }
    switch(action){
      case 'openData': openData(row); break
      case 'design': openDesigner(row); break
      case 'validator': sel.value=row; openValidator(); break
      case 'pin': if(pinRow) pinRow(row); else { const set=new Set(pinned.value); set.has(row.name)?set.delete(row.name):set.add(row.name); pinned.value=set } break
      case 'newTable': onNew(); break
      case 'newQuery': openQuery(); break
      case 'newDir': createDirPrompt(); break
      case 'dirToggle': saveDirs(toggleDirCollapsed(dirState.value, row.name)); break
      case 'dirRename': { const name=prompt($t('重命名目录'),row.name); if(!name||name===row.name) break
        const { state, error } = renameDir(dirState.value, row.name, name)
        if (error) toast(error); else saveDirs(state); break }
      case 'dirDelete': if (confirm($t('删除目录「')+row.name+$t('」？目录内的')+cfg.objLabel+$t('不会被删除。')))
        saveDirs(deleteDir(dirState.value, row.name)); break
      case 'rename': { const name=prompt($t('重命名')+cfg.objLabel,row.name); if(!name||name===row.name) break
        if(cfg.queryKind){ sel.value=row; await execObjPlan('rename', row.name, name.trim()) }
        else if(real){ try{ await execWrite(renameTableSql(coords(row), name.trim()),$t('重命名')+' '+qualName(row)); connectReal() }catch(e){ toast(e.message) } }
        else { row.name=name; toast($t('已重命名（模拟数据）')) } break }
      case 'refresh': refresh(); break
      case 'optimize': if(!real){ toast($t('优化完成（模拟数据）')); break }
        sel.value=row
        try{ const stmt=optimizeTableSql(coords(row)); toast($t('正在优化 ')+qualName(row)+'…')
          await execWrite(stmt,$t('优化表')+' '+qualName(row),{skipReload:true}); connectReal()
        }catch(e){ toast($t('优化失败：')+e.message) } break
      case 'copyDdl': copyText(await fetchDdl(row),cfg.ddlLabel+$t(' 已复制')); break
      case 'transfer': case 'export': sel.value=row; openTransfer('export','table'); break
      case 'import': sel.value=row; openTransfer('import','csv'); break
      case 'sync': showSync.value=true; break
      case 'sqlLog': mode.value='history'; break
      case 'delete': if(confirm($t('确定删除')+cfg.objLabel+' '+(real&&!cfg.queryKind?(()=>{try{return qualName(row)}catch{return row.name}})():row.name)+$t('？此操作不可恢复。'))){
        if(cfg.queryKind){ sel.value=row; await execObjPlan('delete', row.name) }
        else if(real){ try{ await execWrite('DROP TABLE '+qualName(row),$t('删除')+' '+qualName(row),{skipDangerConfirm:true}); connectReal() }catch(e){ toast(e.message) } }
        else { rows.value=rows.value.filter(r=>r.name!==row.name); toast($t('已删除（模拟数据）')) } } break
      case 'realtime': openInfo('realtime',$t('实时信息')); break
      case 'accounts': openInfo('users',$t('账号')); break
      case 'indexes': sel.value=row; openInfo('indexes',$t('索引')); break
      case 'addRow': addRow(); break
      case 'cloneRow': cloneRow(); break
      case 'rollback': rollbackPending(); break
      case 'delRow': delRow(); break
      case 'refreshData': refreshData(); break
      case 'fillWhere': { const c=selCell.value?.c??0
        try{ onFillSql('SELECT * FROM '+qualName(sel.value)+' WHERE '+quoteIdent(dataCols.value[c],cfg.designerKind)+' = '+sqlLiteral(dataRows.value[selData.value]?.[c]??'')+';') }catch(e){ toast(e.message) } break }
      case 'fillDown': { const c=selCell.value?.c??0; const v=dataRows.value[selData.value]?.[c]
        const next={...pendingEdits.value}; const ids=rowIdsFor(dataCols.value,dataRows.value); dataRows.value.forEach((_,i)=>{ if(i!==selData.value) next[pendingKey(ids[i],c)]=v===null?'':String(v) }); pendingEdits.value=next; break }
      case 'copyAs': copyText(dataRows.value.map(r=>r.join('\t')).join('\n'),$t('已复制为 TSV')); break
      case 'pasteTo': try{ const t=await navigator.clipboard.readText()
        if(selCell.value) pendingEdits.value={...pendingEdits.value,[pendingKey(rowIdsFor(dataCols.value,dataRows.value)[selCell.value.r],selCell.value.c)]:t} }catch{ toast($t('读取剪贴板失败')) } break
      case 'gotoRow': { const n=Number(prompt($t('跳转到第几行'),'1')); if(n>=1&&n<=dataRows.value.length) selectCell(n-1,selCell.value?.c??0); break }
      case 'selectAll': toast($t('共 ')+dataRows.value.length+$t(' 行')); break
      case 'sortCol': sortDataBy(selCell.value?.c??0); break
      case 'columnView': columnView.value = !columnView.value; break
      case 'highlight': { const set = new Set(highlighted.value)
        set.has(selData.value) ? set.delete(selData.value) : set.add(selData.value)
        highlighted.value = set; saveViewPrefs(); break }
      case 'lockCol': lockedCols.value = nextLockedCols(lockedCols.value, selCell.value?.c ?? 0)
        saveViewPrefs(); break
      default: if (action.startsWith('moveDir:')) {
        const target = action.slice(8)
        saveDirs(moveToDir(dirState.value, [...checked.value], target))
        toast(target ? $t('已移动到目录「') + target + '」' : $t('已移出目录'))
      } break
    }
  }
  return { ctxMenu, openCtx, openDataCtx, ctxAction }
}
