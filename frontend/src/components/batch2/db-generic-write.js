// DbGenericView 表数据写入：全列 WHERE 定位、新增/编辑/删除/提交（原 DbGenericView.vue 内联拆出）。
// A01/A02/B02/B03/B04：提交时冻结连接与行快照；整批结束后再刷新；空串按 '' 定位；定位失败不写。
import { errText } from '../../utils/errors.js'
import { dbExecute } from '../../api/tauri.js'
import { rawOf, quoteIdent, sqlLiteral, fmtCell, isObjectCell, isBigIntCell, isValidBigIntEdit } from '../../api/real.js'
import { t as $t } from '../../locales/index.js'
import { buildTableBatch, buildRowUpdate, pkQueryFor, parsePkRows, parsePkMeta,
  insertPkCapture, extractInsertedIdentity, settleVerified, affectedVerifiable } from './table-write-safety.js'
import { updateSnapshot } from '../safety/safety-runtime.js'
import { qualifiedTableName, canonicalKind } from './db-dialect.js'
import { rowIdsFor, parsePendingKey, pendingKey } from './table-draft.js'

export function useDbDataWrite({ props, cfg, real, sel, db, schema, dataCols, dataRows, selData, editing, draft, dataMsg, pendingEdits, pendingDelete, hasPending, page, loadPage }) {
  const dialect = () => props.asset?.type || props.asset?.kind || cfg?.kind || ''
  const qi = (s) => quoteIdent(s, dialect())
  // 全限定坐标：kind/database/schema/table，缺坐标抛错拒裸表名（第 4 条）
  const coords=(row)=>({ kind: canonicalKind(cfg.designerKind||dialect()),
    database: row?._db || row?.db || db?.value || props.asset?.raw?.database || props.asset?.database || '',
    schema: (row?.schema && row.schema!=='—' ? row.schema : schema?.value) || '',
    table: row?.name || sel.value?.name || '' })
  const qualName=(row)=> qualifiedTableName(coords(row||sel.value))
  /** 冻结当前写入目标，避免切标签后 props.asset 已变（A01） */
  function writeAsset(){ return rawOf(props.asset) }
  // R09：cols 可冻结传入，提交期间切表/刷新不改变定位列
  function whereClause(row, cols=dataCols.value){ const parts=[]
    cols.forEach((c,i)=>{ const v=row[i]
      if(v===null||v===undefined) parts.push(qi(c)+' IS NULL')
      else if(isObjectCell(v)) { /* 真对象/数组无法用等值条件定位，跳过；bigint 标签走 sqlLiteral 裸十进制（R04） */ }
      else if(v==='') parts.push(qi(c)+" = ''")
      else parts.push(qi(c)+' = '+sqlLiteral(v)) })
    return parts.join(' AND ') }
  async function execWrite(sqlText,label,opts={}){
    const asset=opts.asset||writeAsset()
    try{ const res=await dbExecute(asset,sqlText,opts)
      // CH mutation 异步：轮询 system.mutations 直到 is_done（最多 30s）
      if(canonicalKind(dialect())==='clickhouse'&&/^\s*ALTER\s+TABLE/i.test(sqlText)&&/\b(UPDATE|DELETE)\b/i.test(sqlText)){
        const deadline=Date.now()+30000
        while(Date.now()<deadline){
          await new Promise(r=>setTimeout(r,500))
          const q=await dbExecute(asset,"SELECT count() AS pending, any(latest_fail_reason) AS reason FROM system.mutations WHERE is_done=0 AND table='"+String(sel.value?.name||'').replace(/'/g,"''")+"'")
          const pending=Number(q?.[0]?.rows?.[0]?.[0]||0)
          if(pending===0) break
          if(Date.now()>=deadline) dataMsg.value=label+$t(' mutation 仍在后台执行，可稍后刷新确认')
        }
      }
      const sets=Array.isArray(res)?res:[res]
      const aff=sets.reduce((a,s)=>a+(s?.affected||0),0)
      if(opts.onResult) opts.onResult(res)
      // DB-02/04：影响行数严格等于预期（不可核方言传 expectAffected:null 跳过）
      const expect=opts.expectAffected!==undefined?opts.expectAffected
        :(opts.requireAffected?1:null)
      if(expect!==null && aff!==expect){
        dataMsg.value=label+$t('失败：影响 {0} 行，预期 {1} 行（可能已被他人修改）',[aff,expect])
        return false
      }
      if(!opts.skipReload) await loadPage(page.value,{preserveDrafts:true})
      dataMsg.value=label+$t('成功')+(aff?$t(' · 影响 ')+aff+$t(' 行'):''); return true
    }catch(e){ dataMsg.value=label+$t('失败：')+errText(e); return false }
  }
  async function confirmLocate(row,action,asset,target=null){
    const w=whereClause(row,target?.cols)
    if(!w){ dataMsg.value=$t('该行没有可定位的列值，已取消')+action; return null }
    try{ const res=await dbExecute(asset||writeAsset(),'SELECT COUNT(*) AS c FROM '+(target?.table||qualName())+' WHERE '+w)
      const n=Number(res?.[0]?.rows?.[0]?.[0])
      if(Number.isNaN(n)){ dataMsg.value=$t('无法确认行定位结果，已取消')+action; return null }
      if(n===0){ dataMsg.value=$t('未匹配到该行（数据可能已变更），已刷新'); await loadPage(page.value,{preserveDrafts:true}); return null }
      // DB-02：定位必须恰 1 行；重复行无法唯一定位，禁止整批作用于多行
      if(n!==1){ dataMsg.value=$t('全列匹配命中 {0} 行，无法唯一定位，已取消',[n])+action; return null }
    }catch(e){ dataMsg.value=$t('定位校验失败：')+errText(e)+$t('，已取消')+action; return null }
    return w
  }
  function addRow(){ if(!dataCols.value.length){ dataMsg.value=$t('请先打开')+cfg.objLabel+$t('再新增行'); return }
    draft.value=dataCols.value.map(()=>''); dataMsg.value=$t('已添加新行，改好后点提交') }
  // R09：删除标记按稳定行 ID 记录，刷新/排序后不绑到别的行
  function delRow(){ if(selData.value===null||!dataRows.value[selData.value]){ dataMsg.value=$t('请先点击选中要删除的行'); return }
    const rowId=rowIdsFor(dataCols.value,dataRows.value)[selData.value]
    const set=new Set(pendingDelete.value); set.has(rowId)?set.delete(rowId):set.add(rowId)
    pendingDelete.value=set; dataMsg.value=set.has(rowId)?$t('已标记删除，点提交生效'):$t('已取消删除标记') }
  function startEdit(i,ci){ const v=dataRows.value[i]?.[ci]
    if(isObjectCell(v)){ dataMsg.value=$t('对象类型单元格不支持直接编辑'); return }
    selData.value=i; editing.value={r:i,c:ci,val:v===null||v===undefined?'':fmtCell(v)} }
  function saveEdit(){ if(!editing.value) return
    const {r,c,val}=editing.value; editing.value=null
    const orig=dataRows.value[r]?.[c], next={...pendingEdits.value}
    if(isBigIntCell(orig)&&!isValidBigIntEdit(val)){ dataMsg.value=$t('大整数只能填十进制整数'); return }
    const key=pendingKey(rowIdsFor(dataCols.value,dataRows.value)[r],c)
    if(val===(orig===null||orig===undefined?'':fmtCell(orig))) delete next[key]; else next[key]=val
    pendingEdits.value=next }
  function rollbackPending(){ pendingEdits.value={}; pendingDelete.value=new Set(); draft.value=null; editing.value=null; dataMsg.value='' }
  let committing=false
  async function commitPending(){
    if(!hasPending.value||committing) return
    committing=true
    try{ await commitPendingInner() } finally{ committing=false }
  }
  async function commitPendingInner(){
    if(!real){
      const ids=rowIdsFor(dataCols.value,dataRows.value)
      for(const [k,v] of Object.entries(pendingEdits.value)){ const pk=parsePendingKey(k); const r=pk?ids.indexOf(pk.rowId):-1; if(r>=0) dataRows.value[r][pk.c]=v==='' ? null : v }
      if(pendingDelete.value.size) dataRows.value=dataRows.value.filter((_,i)=>!pendingDelete.value.has(ids[i]))
      if(draft.value) dataRows.value.push(draft.value.map(v=>v==='' ? null : v))
      rollbackPending(); dataMsg.value=$t('提交成功（模拟数据）'); return
    }
    // A02: 提交前冻结行快照与目标连接；整批完成后再刷新，避免下标漂移
    const asset = writeAsset()
    const assetId = String(asset?.id ?? props.asset?.id ?? '')
    if(assetId && String(props.asset?.id ?? props.asset?.raw?.id ?? '') !== assetId && String(rawOf(props.asset)?.id ?? '') !== assetId){
      dataMsg.value=$t('连接已切换，已取消提交，请回到原标签重试'); return
    }
    // R09：冻结列/表坐标，草稿按稳定行 ID 解析原始行快照；
    // 未绑定项（原行已变化或不在当前页）保留草稿并拦截整批，
    // 绝不按行号绑到另一条记录，也不当作已提交丢弃。
    const frozenCols=[...dataCols.value]
    const frozenCoords=coords(sel.value)
    let frozenTable
    try{ frozenTable=qualifiedTableName(frozenCoords) }catch(e){ dataMsg.value=e.message; return }
    const target={ table:frozenTable, cols:frozenCols }
    const rowIds=rowIdsFor(frozenCols,dataRows.value)
    const edits=[]; const deletes=[]; let unbound=0
    for(const [k,v] of Object.entries(pendingEdits.value)){
      const pk=parsePendingKey(k); const r=pk?rowIds.indexOf(pk.rowId):-1
      if(r<0||pk.c>=frozenCols.length){ unbound++; continue }
      edits.push({ key:k, r, rowId:pk.rowId, c:pk.c, v, row:[...dataRows.value[r]] })
    }
    for(const rowId of pendingDelete.value){
      const r=rowIds.indexOf(rowId)
      if(r<0){ unbound++; continue }
      deletes.push({ r, rowId, row:[...dataRows.value[r]] })
    }
    if(unbound){ dataMsg.value=$t('有 {0} 项草稿的原行已变化或不在当前页，草稿已保留，请回原页核对或回滚后重试',[unbound]); return }
    const draftSnap = draft.value ? [...draft.value] : null
    // DB-01：提交前查真实主键；查不到/不支持按未知处理，新增撤销禁用
    const kind = canonicalKind(dialect())
    let pkCols = null
    let pkMeta = null
    const pkSql = pkQueryFor(kind, frozenCoords)
    if (pkSql) {
      try {
        const res = await dbExecute(asset, pkSql)
        pkCols = parsePkRows(kind, res?.[0]?.rows)
        pkMeta = parsePkMeta(kind, res?.[0]?.rows)
      } catch { pkCols = null; pkMeta = null }
    }
    // SAFE02/05/06：整批一次预览+快照（首个写携带，其余 skipPreview）；
    // 脱敏值混入直接拦截不提交
    let batch
    try {
      batch = buildTableBatch({ asset, qualName:()=>frozenTable, cols: frozenCols,
        edits, deletes, draft: draftSnap, qi,
        whereClause:(row)=>whereClause(row,frozenCols), pkCols, dialect: kind, pkMeta })
    } catch (e) { dataMsg.value = e.message; return }
    let firstWrite = true
    const writeOpts = () => {
      const o = firstWrite
        ? { entrypoint: 'table', riskAction: deletes.length && !edits.length ? 'delete_rows' : 'table_edit',
            preview: batch.preview, snapshot: batch.snapshot,
            recoverySupport: (batch.snapshot.planComplete
              || (batch.insertUndo.state === 'pending-pk' && batch.snapshot.planCompleteExcludingInsert))
              ? 'snapshot_restore' : 'unsupported' }
        : { entrypoint: 'table', skipPreview: true, skipSnapshot: true }
      firstWrite = false
      return o
    }
    let ok=0, fail=0, attempted=false
    let insertOutcome = draftSnap ? 'not-attempted' : 'none'
    let insertedIdentity = null
    // R03：逐 op 记录已确认执行/失败/结果未知，结算计划只含已执行项
    const appliedOps = []
    const opStates = {}
    const expectAff = affectedVerifiable(kind) ? 1 : null
    // DB-02：同行多列聚合一条 UPDATE；取消/定位失败即阻断整批，
    // 不再 skipped 后继续删除/新增（审计 DB-02 通用路径）
    for(const [gi, g] of batch.groups.entries()){
      const opId = 'edit:' + gi
      const w=await confirmLocate(g.row,$t('更新'),asset,target)
      if(!w){ fail++; opStates[opId]='failed'; break }
      const sql=buildRowUpdate({ table: frozenTable, cols: frozenCols, group: g, qi, whereClause: () => w })
      attempted=true
      if(!await execWrite(sql,$t('更新单元格'),{ asset, skipReload:true, expectAffected:expectAff, ...writeOpts() })){ fail++; opStates[opId]='unknown'; break }
      const next={...pendingEdits.value}; for(const k of g.keys) delete next[k]; pendingEdits.value=next; ok++; appliedOps.push(opId)
    }
    for(const [di, d] of deletes.entries()){
      if(fail) break
      const opId = 'delete:' + di
      const w=await confirmLocate(d.row,$t('删除'),asset,target)
      if(!w){ fail++; opStates[opId]='failed'; break }
      attempted=true
      if(!await execWrite('DELETE FROM '+frozenTable+' WHERE '+w,$t('删除行'),{ asset, skipReload:true, expectAffected:expectAff, ...writeOpts() })){ fail++; opStates[opId]='unknown'; break }
      const set=new Set(pendingDelete.value); set.delete(d.rowId); pendingDelete.value=set; ok++; appliedOps.push(opId)
    }
    if(draftSnap && !fail){
      const entries=frozenCols.map((c,i)=>[c,draftSnap[i]]).filter(([,v])=>v!=='')
      // R01：缺主键时以插入语句本身证明身份（SQLite/PG RETURNING 完整
      // 主键、MySQL 仅已确认 AUTO_INCREMENT；驱动对裸 INSERT 不回行）
      const capture = batch.insertUndo.state === 'pending-pk'
        ? insertPkCapture(kind, pkCols, qi,
          { cols: frozenCols, pkMeta, missingPk: batch.insertUndo.missingPk }) : null
      const base = entries.length
        ? 'INSERT INTO '+frozenTable+' ('+entries.map(([c])=>qi(c)).join(', ')+') VALUES ('+entries.map(([,v])=>sqlLiteral(v)).join(', ')+')'
        : 'INSERT INTO '+frozenTable+' DEFAULT VALUES'
      let sqlText = base
      if(capture?.mode==='returning') sqlText = base+capture.clause
      else if(capture?.mode==='last-insert-id') sqlText = base+'; '+capture.sql
      attempted=true
      // RETURNING 形式 affected 为 0，以返回行身份 + 结算复核为准
      const done = await execWrite(sqlText,$t('新增行'),{ asset, skipReload:true,
        expectAffected: capture?.mode==='returning' ? null : expectAff,
        onResult: (res) => { if(capture) insertedIdentity = extractInsertedIdentity(kind, pkCols, batch.insertUndo.missingPk, res, { cols: frozenCols, pkMeta }) },
        ...writeOpts() })
      if(done){ if(draft.value&&draftSnap.every((v,i)=>draft.value[i]===v)) draft.value=null; ok++; appliedOps.push('insert'); insertOutcome='applied' }
      else { fail++; insertOutcome='failed'; opStates.insert='unknown' /* B02: 保留 draft 可改后重试 */ }
    }
    // DB-01/04：按实际执行结果结算快照
    if(attempted){
      await updateSnapshot(batch.snapshot.id, await settleVerified(batch.snapshot,
        { insertOutcome, pkValues: insertedIdentity?.pkValues ?? null,
          rowValues: insertedIdentity?.rowValues ?? null,
          identityProof: insertedIdentity?.proof ?? null,
          applied: ok, appliedOps, opStates, qi },
        async (sql) => Number((await dbExecute(asset, sql))?.[0]?.rows?.[0]?.[0]))).catch(() => {})
    }
    // R09：刷新保留失败草稿（稳定行 ID 重绑原行）；提交期间已切
    // 连接/表则不刷新当前页，避免把草稿绑到新目标。
    const stillCurrent=String(rawOf(props.asset)?.id??props.asset?.id??'')===assetId
      && (()=>{ try{ return qualName()===frozenTable }catch{ return false } })()
    if(stillCurrent) await loadPage(page.value,{preserveDrafts:true})
    if(fail) dataMsg.value=$t('提交部分失败：成功 {0}，失败 {1}（失败项草稿已保留）', [ok, fail])
    else dataMsg.value=$t('提交成功')+(ok?$t(' · 共 {0} 项', [ok]):'')
      + (draftSnap && insertOutcome==='applied' && batch.insertUndo.state==='pending-pk' && !insertedIdentity
        ? $t('；未取得新增行真实主键，该行不可自动撤销') : '')
  }
  return { qualName, coords, execWrite, addRow, delRow, startEdit, saveEdit, rollbackPending, commitPending, whereClause }
}
