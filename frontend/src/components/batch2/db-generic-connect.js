// DbGenericView 真连接与元数据懒加载：库/schema/表/列、Mongo 集合统计、例程列表
// （原 DbGenericView.vue 内联拆出，逻辑逐字保留；pending 搜索定位经 takePendingSearchNav 取出）。
import { errText } from '../../utils/errors.js'
import { settingBool } from '../../api/app-settings.js'
import { rememberLastDb, restoreLastDb } from '../../utils/last-db.js'
import { dbTestConnection, dbListDatabases, dbListTables, dbListColumns, dbExecute,
  mongoCollectionStats } from '../../api/tauri.js'
import { rawOf } from '../../api/real.js'
import { t as $t } from '../../locales/index.js'

export function useDbConnect({ props, cfg, type, real, db, schema, dbs, schemasByDb, schemas, expandedDbs, expandedSchemas, sel, checked, cat, mode, rows, metaTables, mockRow, toast, connecting, connErr, dataCols, dataRows, total, loadPage, routineRows, takePendingSearchNav, openSearchTable }) {
  function walkMeta(nodes){
    const dbList=[], tables=[], schemasMap={}
    const walk=(ns,dbName,schemaName)=>{ for(const n of ns||[]){
      if(n.kind==='database'){ if(!dbList.includes(n.name)) dbList.push(n.name); walk(n.children,n.name,schemaName) }
      else if(n.kind==='schema'){ const owner=dbName||db.value||''
        if(owner){ schemasMap[owner]=schemasMap[owner]||[]; if(!schemasMap[owner].includes(n.name)) schemasMap[owner].push(n.name) }
        walk(n.children,dbName,n.name) }
      else if(['table','view','collection','index'].includes(n.kind))
        tables.push({name:n.name,db:dbName||'',schema:schemaName||'',kind:n.kind,children:n.children||[]})
      else walk(n.children,dbName,schemaName)
    } }
    walk(nodes,'','')
    return {dbList,tables,schemasMap}
  }
  function syncRows(){
    const list=metaTables.value.filter(t=>cfg.topCats ? true
      : (!db.value||t.db===db.value||!t.db) && (!cfg.schemaLevel||!schema.value||t.schema===schema.value||!t.schema))
    rows.value=list.map(t=>mockRow(t.name,
      t.comment && !t.comment.startsWith('pk:') ? t.comment : (t.kind==='view'?$t('视图'):cfg.objLabel),{
      rows:'—',data:'—',index:'—',autoInc:'—',engine:t.kind,charset:'—',updated:'—',created:'—',owner:'—',tablespace:'—',
      pk:t.comment?.startsWith('pk:') ? t.comment.slice(3) : '—',
      fields:t.column_count ?? ((t.children||[]).length||'—'),indexes:'—',fks:'—',type:t.kind==='view'?$t('视图'):'',
      estDocs:'—',dataSize:'—',indexSize:'—',sampleFields:(t.children||[]).map(c=>c.name||c).join(', ')||'—',indexCount:'—',
      sortKey:'—',partitionKey:'—',storagePolicy:'—',docCount:'—',storeSize:'—',
      priSize:'—',fieldCount:t.column_count ?? ((t.children||[]).length||'—'),
      schema:t.schema||schema.value,_db:t.db,_kind:t.kind}))
    if(!sel.value||!rows.value.some(r=>r.name===sel.value.name)) sel.value=rows.value[0]||null
  }
  async function loadMongoStats(){
    if(!real||cfg.queryKind!=='mongo'||!db.value) return
    try{
      const stats=await mongoCollectionStats(rawOf(props.asset),db.value)
      const byName=Object.fromEntries((stats||[]).map(r=>[r.name,r]))
      const fmt=(n)=>{ if(n==null||isNaN(n)) return '—'; const u=['B','KB','MB','GB','TB']; let i=0,v=Number(n)
        while(v>=1024&&i<u.length-1){ v/=1024; i++ } return (i?v.toFixed(1):v)+' '+u[i] }
      rows.value.forEach(r=>{ const st=byName[r.name]; if(!st) return
        if(st.error){ r.comment=st.error; return }
        r.estDocs=Number(st.count||0).toLocaleString(); r.dataSize=fmt(st.size)
        r.indexSize=fmt(st.total_index_size); r.indexCount=st.nindexes??'—' })
    }catch(e){ toast($t('集合统计加载失败：')+errText(e)) }
  }
  // ---- 元数据懒加载：库列表 -> 当前库表列表 -> 单表列，按需拉取+前端缓存 ----
  const tablesCache = new Map() // key: db|schema -> metaTables 项数组
  const columnsCache = new Map() // key: db|schema|table -> 列节点数组
  async function loadTablesFor(force) {
    if (!real) return
    const key = (cfg.topCats ? '' : db.value) + '|' + (cfg.schemaLevel ? schema.value : '')
    if (!force && tablesCache.has(key)) { metaTables.value = tablesCache.get(key); syncRows(); loadMongoStats(); return }
    const nodes = await dbListTables(rawOf(props.asset),
      cfg.topCats ? null : db.value, cfg.schemaLevel ? schema.value : null, force)
    const tables = (nodes || []).map(n => ({ name: n.name, db: cfg.topCats ? '' : db.value,
      schema: cfg.schemaLevel ? schema.value : '', kind: n.kind,
      children: n.children || [], column_count: n.column_count ?? null, comment: n.comment || '' }))
    tablesCache.set(key, tables)
    metaTables.value = tables
    syncRows(); loadMongoStats()
  }
  async function loadColumnsFor(row) {
    if (!real || !row?.name) return []
    const key = db.value + '|' + (cfg.schemaLevel ? schema.value : '') + '|' + row.name
    if (columnsCache.has(key)) return columnsCache.get(key)
    try {
      const cols = await dbListColumns(rawOf(props.asset),
        cfg.topCats ? null : db.value, cfg.schemaLevel ? schema.value : null, row.name) || []
      columnsCache.set(key, cols)
      const t = metaTables.value.find(x => x.name === row.name)
      if (t) { t.children = cols; t.column_count = cols.length }
      row.fields = cols.length; row.fieldCount = cols.length
      row.sampleFields = cols.map(c => c.name).join(', ') || '—'
      return cols
    } catch (e) { toast($t('列信息加载失败：') + errText(e)); return [] }
  }
  async function connectReal(force) {
    if (!real) return
    connecting.value = true; connErr.value = ''
    try {
      const t = await dbTestConnection(rawOf(props.asset))
      if (t === false || t?.ok === false) throw new Error(t?.message || t?.error || $t('连接测试失败'))
      if (force) { tablesCache.clear(); columnsCache.clear() }
      if (cfg.topCats) {
        sel.value = null
        await loadTablesFor(force)
      } else {
        const nodes = await dbListDatabases(rawOf(props.asset), force) || []
        const dbNodes = nodes.filter(n => n.kind === 'database')
        const schemaNodes = nodes.filter(n => n.kind === 'schema')
        if (dbNodes.length) {
          dbs.value = dbNodes.map(n => n.name)
          const map = {}
          dbNodes.forEach(n => {
            const ss = (n.children || []).filter(c => c.kind === 'schema').map(c => c.name)
            if (ss.length) map[n.name] = ss
          })
          if (Object.keys(map).length) schemasByDb.value = { ...schemasByDb.value, ...map }
        } else if (schemaNodes.length) {
          // PG/DuckDB：顶层即 schema，库为连接默认库
          const rawDb = rawOf(props.asset)?.database
          dbs.value = [rawDb || db.value || $t('(默认库)')]
          schemasByDb.value = { [dbs.value[0]]: schemaNodes.map(n => n.name) }
        } else if (!dbs.value.length) dbs.value = [$t('(默认库)')]
        const lastDb = await restoreLastDb(props.asset, dbs.value, settingBool('database/连接/打开连接时自动选择上次库'))
        if (lastDb) db.value = typeof lastDb === 'object' ? lastDb.db : lastDb
        else if (!dbs.value.includes(db.value)) db.value = dbs.value[0]
        if (cfg.schemaLevel) {
          const ss = schemasByDb.value[db.value] || []
          if (lastDb && typeof lastDb === 'object' && ss.includes(lastDb.schema)) schema.value = lastDb.schema
          else if (ss.length && !ss.includes(schema.value)) schema.value = ss[0]
        }
        expandedDbs.value = new Set([db.value])
        if (schema.value) expandedSchemas.value = new Set([db.value + '/' + schema.value])
        sel.value = null
        await loadTablesFor(force)
      }
      if (sel.value && mode.value === 'data') await loadPage(1)
    } catch (e) {
      connErr.value = errText(e); rows.value = []; sel.value = null
      if (!cfg.topCats) dbs.value = []
      dataCols.value = []; dataRows.value = []; total.value = 0
    } finally {
      connecting.value = false
      const pendingNav = takePendingSearchNav(); if (pendingNav) openSearchTable(pendingNav)
    }
  }
  async function pickDb(d) {
    db.value = d; cat.value = ''; mode.value = 'list'; checked.value = new Set(); sel.value = null
    expandedDbs.value = new Set([...expandedDbs.value, d])
    if (cfg.schemaLevel) {
      const ss = schemas.value
      if (ss.length && !ss.includes(schema.value)) schema.value = ss[0]
      if (schema.value) expandedSchemas.value = new Set([...expandedSchemas.value, d + '/' + schema.value])
    }
    rememberLastDb(props.asset, cfg.schemaLevel ? { db: d, schema: schema.value } : d)
    if (real) { try { await loadTablesFor(false) } catch (e) { toast($t('加载表列表失败：') + errText(e)) } }
  }
  async function pickSchema(s) {
    schema.value = s; rememberLastDb(props.asset, { db: db.value, schema: s })
    cat.value = ''; mode.value = 'list'; checked.value = new Set(); sel.value = null
    expandedSchemas.value = new Set([...expandedSchemas.value, db.value + '/' + s])
    if (real) { try { await loadTablesFor(false) } catch (e) { toast($t('加载表列表失败：') + errText(e)) } }
  }
  function pickCat(label){
    if(label===$t('ER 图')){ cat.value=label; mode.value='er'; return }
    cat.value=label; mode.value='list'; checked.value=new Set()
    if([$t('序列'),$t('存储过程/函数'),$t('函数')].includes(label)) loadRoutines(label)
  }
  const ROUTINE_SQL={
    PostgreSQL:{ [$t('物化视图')]:"SELECT matviewname AS name FROM pg_matviews WHERE schemaname=current_schema()",
      [$t('序列')]:"SELECT sequence_name AS name FROM information_schema.sequences WHERE sequence_schema=current_schema()",
      [$t('存储过程/函数')]:"SELECT routine_name AS name, routine_type AS comment FROM information_schema.routines WHERE routine_schema=current_schema()" },
    SQLServer:{ [$t('序列')]:"SELECT name FROM sys.sequences", [$t('存储过程/函数')]:"SELECT name, type_desc AS comment FROM sys.objects WHERE type IN ('P','FN','IF','TF')" },
    DuckDB:{ [$t('函数')]:"SELECT function_name AS name FROM duckdb_functions()", [$t('序列')]:"SELECT sequence_name AS name FROM duckdb_sequences()" },
    Cassandra:{ [$t('存储过程/函数')]:"SELECT function_name AS name FROM system_schema.functions WHERE keyspace_name='__KS__'" },
    Doris:{ [$t('存储过程/函数')]:"SELECT ROUTINE_NAME AS name, ROUTINE_TYPE AS comment FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA=DATABASE()" },
    StarRocks:{ [$t('存储过程/函数')]:"SELECT ROUTINE_NAME AS name, ROUTINE_TYPE AS comment FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA=DATABASE()" },
  }
  async function loadRoutines(label){
    if(!real){ routineRows.value=[mockRow(label===$t('序列')?'users_id_seq':'fn_refresh_stats',label,{_kind:'routine'}),
      mockRow(label===$t('序列')?'orders_id_seq':'sp_recalc_order',label,{_kind:'routine'})]; return }
    const q=ROUTINE_SQL[type]?.[label]
    if(!q){ routineRows.value=[]; return }
    try{
      const ks = String(db.value).replace(/'/g, "''")
      const queries = type==='Cassandra'
        ? [q.replace('__KS__', ks),
           "SELECT aggregate_name AS name FROM system_schema.aggregates WHERE keyspace_name='"+ks+"'"]
        : [q]
      const all=[]
      for(const query of queries){
        const res=await dbExecute(rawOf(props.asset),query)
        all.push(...(res?.[0]?.rows||[]))
      }
      routineRows.value=all.map(r=>mockRow(String(r[0]),String(r[1]||label),{_kind:'routine',rows:'—',data:'—',index:'—',engine:'—'}))
    }catch(e){ routineRows.value=[]; toast($t('加载')+label+$t('失败：')+errText(e)) }
  }
  return { tablesCache, loadTablesFor, loadColumnsFor, connectReal, pickDb, pickSchema, pickCat, loadRoutines }
}
