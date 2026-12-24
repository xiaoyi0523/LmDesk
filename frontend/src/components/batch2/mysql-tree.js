// MysqlView 面板库树 / 面包屑 / 页签同步（由 MysqlView.vue 内联拆出，
// 闭包依赖经 ctx 传入，树构建与事件载荷不变）。
import { watch } from 'vue'
import { errText } from '../../utils/errors.js'
import { sortObjsByPin } from '../../app-obj-pins.js'
import { dbListTables } from '../../api/tauri.js'
import { rawOf } from '../../api/real.js'
import { hashConn, parseAppHash, setAppHash } from '../../app-route.js'
import { t as $t } from '../../locales/index.js'

export function useMysqlTree({ props, db, rows, routineRows, cats, real, tablesCache,
  mysqlMock, treeCatsByDb, treeLoadingDbs, toast, tab, sel, isListTab, dbs, currentCat }) {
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
  // 某库的树分类：当前库走 rows/routineRows 现算；非当前库只用该库
  // 已加载的表（tablesCache/mock 按库表），序列/过程等未加载类留空，
  // 点开分类时再切换加载，绝不拿当前库对象冒充。
  function buildCatsForDb(dbName){
    if(dbName===db.value) return cats.value.map(c=>{
      const objects=objectsForCat(c.label)
      const count=c.label===$t('表')?rows.value.filter(r=>r._kind!=='view'&&r.engine!=='VIEW').length
        :c.label===$t('视图')?rows.value.filter(r=>r._kind==='view'||r.engine==='VIEW').length
        :(typeof c.count==='number'?c.count:objects.length)
      return {label:c.label,icon:c.icon,color:c.color,count,objects,expandable:objects.length>0
        ||[$t('表'),$t('视图'),$t('序列'),$t('存储过程/函数')].includes(c.label)}
    })
    const tables = real ? (tablesCache.get(dbName)||[])
      : (mysqlMock.tablesByDb[dbName]||[]).map(r=>({name:r.name,kind:r.engine==='VIEW'?'view':'table'}))
    const objs = kind => sortObjsByPin(
      tables.filter(t=>kind==='view'?t.kind==='view':t.kind!=='view')
        .map(t=>({name:t.name,objKind:kind,icon:kind==='view'?'mdi-view-dashboard-outline':'mdi-table',color:kind==='view'?'#7C5CD6':'#3E9B8F'})),
      props.asset?.id, dbName, kind==='view'?$t('视图'):$t('表'))
    return cats.value.map(c=>{
      const objects = c.label===$t('表') ? objs('table') : c.label===$t('视图') ? objs('view') : []
      return {label:c.label,icon:c.icon,color:c.color,count:objects.length,objects,
        expandable:objects.length>0||[$t('表'),$t('视图'),$t('序列'),$t('存储过程/函数')].includes(c.label)}
    })
  }
  // 展开非当前库时后台加载该库表列表（不切换 db/rows/sel）
  async function loadTreeDb(dbName){
    if(!dbName || treeLoadingDbs.has(dbName)) return
    if(!real){ treeCatsByDb.value={...treeCatsByDb.value,[dbName]:buildCatsForDb(dbName)}; emitState(); return }
    if(tablesCache.has(dbName)){ treeCatsByDb.value={...treeCatsByDb.value,[dbName]:buildCatsForDb(dbName)}; emitState(); return }
    treeLoadingDbs.add(dbName)
    try{
      const nodes = await dbListTables(rawOf(props.asset), dbName, null, false) || []
      tablesCache.set(dbName, nodes.map(n=>({name:n.name,db:dbName,schema:dbName,kind:n.kind,
        children:n.children||[],column_count:n.column_count??null,comment:n.comment||'',stats:n.stats||null})))
      treeCatsByDb.value={...treeCatsByDb.value,[dbName]:buildCatsForDb(dbName)}
    }catch(e){
      // 失败留空标记防反复重试，收起再展开可重试；不串用别的库
      treeCatsByDb.value={...treeCatsByDb.value,[dbName]:[]}
      toast($t('加载表列表失败：')+errText(e))
    }finally{ treeLoadingDbs.delete(dbName); emitState() }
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
      cats:buildCatsForDb(db.value),
      catsByDb:{...treeCatsByDb.value,[db.value]:buildCatsForDb(db.value)},
      breadcrumb:[{icon:'mdi-database-outline',label:assetName},{icon:'mdi-database',label:db.value},
        ...(isData?[{icon:'mdi-table',label:sel.value.name}]:[])],
      tabLabel:label, tabHidden:isListTab.value,
    }}))
    const hp = parseAppHash()
    if (hp.kind !== 'conn' || String(hp.id) === String(props.asset.id))
      setAppHash(hashConn(props.asset.id, connDetail))
  }
  watch([db,tab,sel,currentCat,dbs,rows,routineRows],emitState,{deep:true})
  return { emitState, loadTreeDb }
}
