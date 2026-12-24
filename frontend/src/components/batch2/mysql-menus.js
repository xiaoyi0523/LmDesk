// MysqlView 右键菜单定义与动作分发（原 MysqlView.vue 内联拆出，逻辑逐字保留）。
// 菜单在 setup 时构建，$t 求值时机不变。
import { quoteIdent, sqlLiteral } from '../../api/real.js'
import { renameDir, deleteDir, moveToDir, toggleDirCollapsed, nextLockedCols } from '../../utils/db-features.js'
import { t as $t } from '../../locales/index.js'
import { rowIdsFor, pendingKey } from './table-draft.js'
import { dbAutomationDrafts } from '../../scene-actions.js'
import { crossModuleMenuItems } from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'

export function useMysqlMenus({ asset, sel, checked, dirState, hotkeyLabel, ctxMenu, columnView, highlighted, lockedCols, selectCell, pinned, pinRow, openData, openDesigner, openQuery, createDirPrompt, saveDirs, toast, real, db, execWrite, connectReal, refresh, copyText, fetchDdl, openTransfer, showSync, tab, rows, addRow, cloneRow, rollbackPending, delRow, refreshData, selCell, fillSql, dataCols, dataRows, selData, pendingEdits, sortDataBy, saveViewPrefs }) {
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
  const DIR_MENU=[
    {label:$t('展开/收起'),icon:'mdi-folder-open-outline',action:'dirToggle'},
    {label:$t('重命名目录'),icon:'mdi-rename-outline',action:'dirRename'},
    {label:$t('新建目录'),icon:'mdi-folder-plus-outline',action:'newDir'},
    {label:$t('删除目录'),icon:'mdi-delete-outline',action:'dirDelete'},
  ]
  function openCtx(e, r) {
    let items
    if (r._dir) items = DIR_MENU
    else {
      sel.value = r; checked.value=new Set([r.name])
      items = TABLE_MENU.map(m=>m.action==='newQuery'?{...m,hotkey:hotkeyLabel('newQuery')}:m)
      const moves = dirState.value.dirs.filter(d => dirState.value.assign[r.name] !== d.name)
        .map(d => ({ label:$t('移动到「')+d.name+'」', icon:'mdi-folder-move-outline', action:'moveDir:'+d.name }))
      if (dirState.value.assign[r.name])
        moves.push({ label:$t('移出目录'), icon:'mdi-folder-remove-outline', action:'moveDir:' })
      if (moves.length) items.splice(items.findIndex(m => m.action === 'newDir') + 1, 0, ...moves)
      // 场景链：表右键建自动化（草稿停用未授权，进编辑器确认）
      items.push({ sep: true }, { label: $t('建自动化任务'),
        icon: 'mdi-robot-outline',
        submenu: dbAutomationDrafts({ asset, db: db.value, table: r.name })
          .map(d => ({ label: d.label, icon: 'mdi-clock-plus-outline',
            action: 'auto:' + d.key })) })
      // 阶段 2 右键跨模块：问 AI / ER 图中查看 / 打开监控（不适用禁用说明）
      for (const a of crossModuleMenuItems('table',
          { asset, db: db.value, table: r.name }).slice(1))
        items.push({ label: $t(a.label), icon: a.icon,
          action: 'scene:' + a.key, disabled: a.disabled, reason: a.reason })
    }
    const x = Math.min(e.clientX,innerWidth-260)
    // 子菜单宽约 198px：菜单+子菜单放不下右侧时翻到左侧展开
    ctxMenu.value = { x, flipSub: x > 220 && x + 480 > innerWidth,
      y: Math.min(e.clientY,innerHeight-520), row: r, items } }
  function openDataCtx(e,r,c){ selectCell(r,c)
    const items = DATA_MENU.map(m =>
      m.action === 'columnView' ? { ...m, label: columnView.value ? $t('进入行式视图') : $t('进入列式视图') }
      : m.action === 'highlight' ? { ...m, label: highlighted.value.has(r) ? $t('取消行高亮') : $t('行高亮') }
      : m.action === 'lockCol' ? { ...m, label: lockedCols.value === c + 1 ? $t('取消列锁定') : $t('列锁定（到此列）') }
      : m)
    ctxMenu.value = { x: Math.min(e.clientX,innerWidth-260), y: Math.min(e.clientY,innerHeight-520), row: sel.value, items } }
  async function ctxAction(action){
    const row=ctxMenu.value?.row; ctxMenu.value=null
    if (action.startsWith('scene:')) {
      const found = crossModuleMenuItems('table',
        { asset, db: db.value, table: row?.name })
        .find(a => a.key === action.slice(6))
      if (found && !found.disabled && found.intent)
        dispatchSceneIntent(found.intent)
      return
    }
    if (action.startsWith('auto:')) {
      const found = dbAutomationDrafts({ asset, db: db.value, table: row?.name })
        .find(d => d.key === action.slice(5))
      if (found) dispatchSceneIntent(found.intent)
      return
    }
    switch(action){
      case 'openData': openData(row); break
      case 'design': openDesigner(row); break
      case 'pin': if(pinRow) pinRow(row); else { const set=new Set(pinned.value); set.has(row.name)?set.delete(row.name):set.add(row.name); pinned.value=set } break
      case 'newTable': openDesigner(''); break
      case 'newQuery': openQuery(); break
      case 'newDir': createDirPrompt(); break
      case 'dirToggle': saveDirs(toggleDirCollapsed(dirState.value, row.name)); break
      case 'dirRename': { const name=prompt($t('重命名目录'),row.name); if(!name||name===row.name) break
        const { state, error } = renameDir(dirState.value, row.name, name)
        if (error) toast(error); else saveDirs(state); break }
      case 'dirDelete': if (confirm($t('删除目录「')+row.name+$t('」？目录内的表不会被删除。')))
        saveDirs(deleteDir(dirState.value, row.name)); break
      case 'rename': { const name=prompt($t('重命名表'),row.name); if(!name||name===row.name) break
        if(real){ await execWrite('RENAME TABLE '+quoteIdent(db.value)+'.'+quoteIdent(row.name)+' TO '+quoteIdent(db.value)+'.'+quoteIdent(name),$t('重命名表')); connectReal() }
        else { row.name=name; toast($t('已重命名（模拟数据）')) } break }
      case 'refresh': refresh(); break
      case 'optimize': if(real){ await execWrite('OPTIMIZE TABLE '+quoteIdent(db.value)+'.'+quoteIdent(row.name),$t('优化表')) } else toast($t('优化表完成（模拟数据）')); break
      case 'copyDdl': copyText(await fetchDdl(row),$t('DDL 已复制')); break
      case 'transfer': case 'export': openTransfer('export','table'); break
      case 'import': openTransfer('import','csv'); break
      case 'sync': showSync.value=true; break
      case 'sqlLog': tab.value=$t('查询历史'); break
      case 'delete': if(confirm($t('确定删除表 ')+row.name+$t('？此操作不可恢复。'))){
        if(real){ await execWrite('DROP TABLE '+quoteIdent(db.value)+'.'+quoteIdent(row.name),$t('删除表'),{skipDangerConfirm:true}); connectReal() }
        else { rows.value=rows.value.filter(r=>r.name!==row.name); toast($t('已删除（模拟数据）')) } } break
      case 'addRow': addRow(); break
      case 'cloneRow': cloneRow(); break
      case 'rollback': rollbackPending(); break
      case 'delRow': delRow(); break
      case 'refreshData': refreshData(); break
      case 'fillWhere': { const c=selCell.value?.c??0; fillSql('SELECT * FROM '+quoteIdent(sel.value?.name||'')+' WHERE '+quoteIdent(dataCols.value[c])+' = '+sqlLiteral(dataRows.value[selData.value]?.[c]??'')+';',$t('已填入 Where 条件查询')); break }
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
  return { openCtx, openDataCtx, ctxAction }
}
