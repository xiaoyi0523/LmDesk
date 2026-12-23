// DbGenericView 真连接与元数据懒加载：库/schema/表/列、Mongo 集合统计、例程列表
// （原 DbGenericView.vue 内联拆出，逻辑逐字保留；pending 搜索定位经 takePendingSearchNav 取出）。
import { errText } from '../../utils/errors.js'
import { settingBool } from '../../api/app-settings.js'
import { rememberLastDb, restoreLastDb } from '../../utils/last-db.js'
import { dbTestConnection, dbListDatabases, dbListTables, dbListColumns, dbExecute,
  mongoCollectionStats } from '../../api/tauri.js'
import { rawOf } from '../../api/real.js'
import { t as $t } from '../../locales/index.js'
import { tableMetaCells, fmtCount, fmtMetaTime } from '../../utils/table-meta.js'

export function useDbConnect({ props, cfg, type, real, db, schema, dbs, schemasByDb, schemas, expandedDbs, expandedSchemas, sel, checked, cat, mode, rows, metaTables, mockRow, toast, connecting, connErr, dataCols, dataRows, total, loadPage, routineRows, takePendingSearchNav, openSearchTable }) {
  function syncRows(){
    const list=metaTables.value.filter(t=>cfg.topCats ? true
      : (!db.value||t.db===db.value||!t.db) && (!cfg.schemaLevel||!schema.value||t.schema===schema.value||!t.schema))
    rows.value=list.map(t=>{ const cells=tableMetaCells(t.stats); return mockRow(t.name,
      t.comment && !t.comment.startsWith('pk:') ? t.comment : (t.kind==='view'?$t('视图'):cfg.objLabel),{
      ...cells,
      // 旧后端借 comment 通道带主键（pk: 前缀）时兜底，新后端走 stats.primary_key
      pk:cells.pk!=='—' ? cells.pk : (t.comment?.startsWith('pk:') ? t.comment.slice(3) : '—'),
      fields:t.column_count ?? ((t.children||[]).length||'—'),
      type:t.kind==='view'?$t('视图'):t.kind==='stable'?$t('超级表'):t.kind==='collection'?$t('集合'):(type==='TDengine'&&cells.engine!=='—'?cells.engine:''),
      sampleFields:cells.sampleFields!=='—' ? cells.sampleFields
        : ((t.children||[]).map(c=>c.name||c).join(', ')||'—'),
      fieldCount:t.column_count ?? ((t.children||[]).length||'—'),
      schema:t.schema||schema.value,_db:t.db,_kind:t.kind}) })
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
        r.indexSize=fmt(st.total_index_size); r.indexCount=st.nindexes??'—'
        if(st.sample_fields) r.sampleFields=st.sample_fields })
    }catch(e){ toast($t('集合统计加载失败：')+errText(e)) }
  }
  // ---- 元数据懒加载：库列表 -> 当前库表列表 -> 单表列，按需拉取+前端缓存 ----
  const tablesCache = new Map() // key: db|schema -> metaTables 项数组
  const columnsCache = new Map() // key: db|schema|table -> 列节点数组
  // 按库/schema 拉表并入缓存（不切换当前库）：左侧树展开非当前库用。
  async function fetchTablesForScope(dbName, schemaName, force) {
    const key = (cfg.topCats ? '' : dbName) + '|' + (cfg.schemaLevel ? schemaName : '')
    if (!force && tablesCache.has(key)) return tablesCache.get(key)
    const nodes = await dbListTables(rawOf(props.asset),
      cfg.topCats ? null : dbName, cfg.schemaLevel ? schemaName : null, force)
    const tables = (nodes || []).map(n => ({ name: n.name, db: cfg.topCats ? '' : dbName,
      schema: cfg.schemaLevel ? schemaName : '', kind: n.kind,
      children: n.children || [], column_count: n.column_count ?? null, comment: n.comment || '',
      stats: n.stats || null }))
    tablesCache.set(key, tables)
    return tables
  }
  async function loadTablesFor(force) {
    if (!real) return
    metaTables.value = await fetchTablesForScope(db.value, schema.value, force)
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
  // 例程/序列/物化视图统一列：name, comment, owner, created, updated, rows,
  // tablespace, charset, engine（查不到的列 SELECT NULL，前端如实显示 —）
  const ROUTINE_SQL={
    PostgreSQL:{
      [$t('物化视图')]:"SELECT m.matviewname, 'MATERIALIZED VIEW', m.matviewowner, NULL, NULL, " +
        "CASE WHEN c.reltuples < 0 THEN NULL ELSE c.reltuples::bigint END, COALESCE(m.tablespace,'pg_default'), NULL, NULL " +
        "FROM pg_matviews m LEFT JOIN pg_class c ON c.relname=m.matviewname " +
        "AND c.relnamespace=(SELECT oid FROM pg_namespace WHERE nspname=m.schemaname) " +
        "WHERE m.schemaname=current_schema()",
      [$t('序列')]:"SELECT sequence_name, 'SEQUENCE', sequence_owner, NULL, NULL, last_value, NULL, NULL, NULL " +
        "FROM pg_sequences WHERE schemaname=current_schema()",
      [$t('存储过程/函数')]:"SELECT p.proname, CASE WHEN p.prokind='p' THEN 'PROCEDURE' ELSE 'FUNCTION' END, " +
        "pg_get_userbyid(p.proowner), NULL, NULL, NULL, NULL, NULL, NULL " +
        "FROM pg_proc p JOIN pg_namespace n ON n.oid=p.pronamespace WHERE n.nspname=current_schema()" },
    SQLServer:{
      [$t('序列')]:"SELECT seq.name, 'SEQUENCE', dp.name, CONVERT(NVARCHAR(19), seq.create_date, 120), " +
        "CONVERT(NVARCHAR(19), seq.modify_date, 120), CAST(seq.current_value AS NVARCHAR(30)), NULL, NULL, NULL " +
        "FROM sys.sequences seq JOIN sys.schemas s ON s.schema_id=seq.schema_id " +
        "LEFT JOIN sys.database_principals dp ON dp.principal_id=s.principal_id",
      [$t('存储过程/函数')]:"SELECT o.name, o.type_desc, dp.name, CONVERT(NVARCHAR(19), o.create_date, 120), " +
        "CONVERT(NVARCHAR(19), o.modify_date, 120), NULL, NULL, NULL, o.type_desc " +
        "FROM sys.objects o JOIN sys.schemas s ON s.schema_id=o.schema_id " +
        "LEFT JOIN sys.database_principals dp ON dp.principal_id=s.principal_id " +
        "WHERE o.type IN ('P','FN','IF','TF')" },
    DuckDB:{
      [$t('函数')]:"SELECT function_name, COALESCE(any_value(comment), any_value(description), any_value(function_type)), " +
        "NULL, NULL, NULL, NULL, NULL, NULL, any_value(function_type) FROM duckdb_functions() " +
        "WHERE NOT internal GROUP BY function_name",
      [$t('序列')]:"SELECT sequence_name, COALESCE(comment, 'SEQUENCE'), NULL, NULL, NULL, start_value, NULL, NULL, NULL " +
        "FROM duckdb_sequences()" },
    Cassandra:{ [$t('存储过程/函数')]:"SELECT function_name, return_type FROM system_schema.functions WHERE keyspace_name='__KS__'" },
    Doris:{ [$t('存储过程/函数')]:"SELECT ROUTINE_NAME, ROUTINE_TYPE, DEFINER, CREATED, LAST_ALTERED, NULL, NULL, CHARACTER_SET_CLIENT, ROUTINE_TYPE " +
      "FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA=DATABASE()" },
    StarRocks:{ [$t('存储过程/函数')]:"SELECT ROUTINE_NAME, ROUTINE_TYPE, DEFINER, CREATED, LAST_ALTERED, NULL, NULL, CHARACTER_SET_CLIENT, ROUTINE_TYPE " +
      "FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA=DATABASE()" },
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
           "SELECT aggregate_name AS name, return_type FROM system_schema.aggregates WHERE keyspace_name='"+ks+"'"]
        : [q]
      const all=[]
      for(const query of queries){
        const res=await dbExecute(rawOf(props.asset),query)
        all.push(...(res?.[0]?.rows||[]))
      }
      const commentOf=(v)=>({PROCEDURE:$t('存储过程'),FUNCTION:$t('函数'),SEQUENCE:$t('序列'),
        'MATERIALIZED VIEW':$t('物化视图')}[String(v||'')]||String(v||label))
      routineRows.value=all.map(r=>mockRow(String(r[0]),commentOf(r[1]),{
        ...tableMetaCells(null),_kind:'routine',fields:'—',fieldCount:'—',
        owner:r[2]||'—',created:fmtMetaTime(r[3]),updated:fmtMetaTime(r[4]),
        rows:fmtCount(r[5]),tablespace:r[6]||'—',charset:r[7]||'—',engine:r[8]||'—'}))
    }catch(e){ routineRows.value=[]; toast($t('加载')+label+$t('失败：')+errText(e)) }
  }
  return { tablesCache, loadTablesFor, fetchTablesForScope, loadColumnsFor, connectReal, pickDb, pickSchema, pickCat, loadRoutines }
}
