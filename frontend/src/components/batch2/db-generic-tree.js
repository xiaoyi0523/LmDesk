// DbGenericView 面板树 / 面包屑 / 页签同步（由 DbGenericView.vue 内联拆出，
// 闭包依赖经 ctx 传入，树构建与事件载荷不变）。
import { ref, watch } from 'vue'
import { errText } from '../../utils/errors.js'
import { sortObjsByPin } from '../../app-obj-pins.js'
import { hashConn, parseAppHash, setAppHash } from '../../app-route.js'
import { t as $t } from '../../locales/index.js'

export function useDbTree({ cfg, db, schema, real, rowsData, fetchTablesForScope, toast,
  expandedDbs, expandedSchemas, schemasByDb, rows, savedQueries, routineRows, props,
  mode, sel, expandedCats, cat, dbs, infoTitle }) {
  // ---- 面板树 / 面包屑 / 页签同步（参考实现模型，treeRows） ----
  // 左侧树按库/schema 缓存表：展开非当前库后台加载该 scope 的表，
  // 只显示自己的对象，不切换右侧面板、不串用当前库的表。
  const treeTablesByScope = ref({})
  const treeLoadingScopes = new Set()
  const scopeKey = (d, s) => d + '|' + (cfg.schemaLevel ? (s || '') : '')
  const isCurrentScope = (d, s) => d === db.value && (!cfg.schemaLevel || s === schema.value)
  async function loadTreeScope(d, s){
    const key = scopeKey(d, s)
    if(treeLoadingScopes.has(key) || Object.prototype.hasOwnProperty.call(treeTablesByScope.value, key)) return
    if(!real){
      treeTablesByScope.value = { ...treeTablesByScope.value,
        [key]: rowsData.map(r => ({ name: r.name, kind: r._kind || 'table' })) }
      emitState(); return
    }
    treeLoadingScopes.add(key)
    try{
      const tables = await fetchTablesForScope(d, s, false)
      treeTablesByScope.value = { ...treeTablesByScope.value, [key]: tables }
    }catch(e){
      treeTablesByScope.value = { ...treeTablesByScope.value, [key]: [] }
      toast($t('加载表列表失败：') + errText(e))
    }finally{ treeLoadingScopes.delete(key); emitState() }
  }
  // 已展开但未加载的 scope 触发后台加载（展开/刷新后回填）
  function ensureTreeScopes(){
    if(cfg.topCats) return
    for(const d of expandedDbs.value){
      if(cfg.schemaLevel){
        for(const s of (schemasByDb.value[d] || []))
          if(expandedSchemas.value.has(d + '/' + s) && !isCurrentScope(d, s)) loadTreeScope(d, s)
      } else if(d !== db.value) loadTreeScope(d, '')
    }
  }
  function scopeItems(d, s){
    // 当前 scope 用 rows 现算；非当前只用该 scope 已加载的表，未加载返回 null
    if(cfg.topCats || isCurrentScope(d, s))
      return rows.value.map(r => ({ name: r.name, kind: r._kind || 'table' }))
    const key = scopeKey(d, s)
    return Object.prototype.hasOwnProperty.call(treeTablesByScope.value, key)
      ? treeTablesByScope.value[key] : null
  }
  function catCount(label, items, isCurrent){
    if(label===$t('表')) return items.filter(r=>r.kind!=='view').length
    if(label===$t('视图')||label===$t('物化视图')) return items.filter(r=>r.kind==='view').length
    if(label===$t('集合')||label===$t('索引')) return items.length
    if(!isCurrent) return 0 // 查询/序列/过程未按 scope 加载，点开时切换加载
    if(label===$t('查询')) return savedQueries.value.length
    if([$t('序列'),$t('存储过程/函数'),$t('函数')].includes(label)) return routineRows.value.length
    return 0
  }
  function objectsForCat(label, items, scopeDb, isCurrent){
    let list=[]
    if(label===$t('表')) list=items.filter(r=>r.kind!=='view')
      .map(r=>({name:r.name,objKind:'table',icon:'mdi-table',color:'#3E9B8F'}))
    else if(label===$t('视图')||label===$t('物化视图')) list=items.filter(r=>r.kind==='view')
      .map(r=>({name:r.name,objKind:'view',icon:'mdi-view-dashboard-outline',color:'#7C5CD6'}))
    else if(label===$t('集合')||label===$t('索引')) list=items
      .map(r=>({name:r.name,objKind:r.kind||'table',icon:cfg.objIcon||'mdi-table',color:'#3E9B8F'}))
    else if(isCurrent && label===$t('查询')) list=savedQueries.value
      .map(r=>({name:r.name,objKind:'query',icon:'mdi-console-line',color:'#3671E8'}))
    else if(isCurrent && [$t('序列'),$t('存储过程/函数'),$t('函数')].includes(label)) list=routineRows.value
      .map(r=>({name:r.name,objKind:'routine',icon:'mdi-function-variant',color:'#D9930D'}))
    const scope=cfg.topCats?'':(scopeDb||db.value)
    return sortObjsByPin(list, props.asset?.id, scope, label)
  }
  function catExpandable(label){
    return [$t('表'),$t('视图'),$t('物化视图'),$t('集合'),$t('索引'),$t('查询'),$t('序列'),$t('存储过程/函数'),$t('函数')].includes(label)
  }
  function pushCatChildren(out, catKey, depth, navBase, items, isCurrent){
    const objs=objectsForCat(navBase.cat, items, navBase.db, isCurrent)
    for(const o of objs) out.push({
      key:'obj:'+catKey+'/'+o.name, depth, label:o.name, icon:o.icon, color:o.color,
      current:isCurrent&&mode.value==='data'&&sel.value?.name===o.name,
      nav:{...navBase, table:o.name, objKind:o.objKind, ...(o.objKind==='query'?{query:o.name}:{}), ...(navBase.cat===$t('索引')?{index:o.name}:{})},
    })
  }
  function pushCats(out, d, s, depth){
    const items=scopeItems(d, s)
    const isCurrent=cfg.topCats||isCurrentScope(d, s)
    if(items===null){
      out.push({key:'loading:'+scopeKey(d,s),depth,label:$t('加载中…'),icon:'mdi-loading',color:'#999999',hasChildren:false,expanded:false,nav:{db:d,schema:s}})
      return
    }
    for(const c of cfg.cats){
      const catKey=cfg.topCats?c.label:(cfg.schemaLevel?d+'/'+s+'/'+c.label:d+'/'+c.label)
      const expanded=expandedCats.value.has(catKey)
      const expandable=catExpandable(c.label)
      const nav=cfg.topCats?{cat:c.label}:(cfg.schemaLevel?{db:d,schema:s,cat:c.label}:{db:d,cat:c.label})
      out.push({key:'cat:'+catKey,depth,label:c.label,icon:c.icon,color:c.color,
        count:catCount(c.label, items, isCurrent),
        countOn:isCurrent&&cat.value===c.label&&mode.value==='list',
        current:isCurrent&&cat.value===c.label&&mode.value==='list',hasChildren:expandable,expanded,nav})
      if(expandable&&expanded) pushCatChildren(out, catKey, depth+1, nav, items, isCurrent)
    }
  }
  function buildTreeRows(){
    const out=[]
    if(cfg.topCats){ pushCats(out, '', '', 0); return out }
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
          if(sExp) pushCats(out, d, s, 2)
        }
      } else pushCats(out, d, '', 1)
    }
    return out
  }
  function emitState(){
    if(!props.asset?.id) return
    ensureTreeScopes()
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
  watch([db,schema,cat,mode,sel,dbs,rows,savedQueries,expandedDbs,expandedSchemas,expandedCats,treeTablesByScope],emitState,{deep:true})
  return { treeTablesByScope, emitState }
}
