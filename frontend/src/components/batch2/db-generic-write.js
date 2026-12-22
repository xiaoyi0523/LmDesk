// DbGenericView 表数据写入：全列 WHERE 定位、新增/编辑/删除/提交（原 DbGenericView.vue 内联拆出）。
// A01/A02/B02/B03/B04：提交时冻结连接与行快照；整批结束后再刷新；空串按 '' 定位；定位失败不写。
import { errText } from '../../utils/errors.js'
import { dbExecute } from '../../api/tauri.js'
import { rawOf, quoteIdent, sqlLiteral } from '../../api/real.js'
import { t as $t } from '../../locales/index.js'
import { buildTableBatch } from './table-write-safety.js'
import { qualifiedTableName, canonicalKind } from './db-dialect.js'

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
  function whereClause(row){ const parts=[]
    dataCols.value.forEach((c,i)=>{ const v=row[i]
      if(v===null||v===undefined) parts.push(qi(c)+' IS NULL')
      else if(typeof v==='object') {}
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
      if(opts.requireAffected && aff===0){
        dataMsg.value=label+$t('失败：未影响任何行（可能已被他人修改）')
        return false
      }
      if(!opts.skipReload) await loadPage(page.value)
      dataMsg.value=label+$t('成功')+(aff?$t(' · 影响 ')+aff+$t(' 行'):''); return true
    }catch(e){ dataMsg.value=label+$t('失败：')+errText(e); return false }
  }
  async function confirmLocate(row,action,asset){
    const w=whereClause(row)
    if(!w){ dataMsg.value=$t('该行没有可定位的列值，已取消')+action; return null }
    try{ const res=await dbExecute(asset||writeAsset(),'SELECT COUNT(*) AS c FROM '+qualName()+' WHERE '+w)
      const n=Number(res?.[0]?.rows?.[0]?.[0])
      if(Number.isNaN(n)){ dataMsg.value=$t('无法确认行定位结果，已取消')+action; return null }
      if(n===0){ dataMsg.value=$t('未匹配到该行（数据可能已变更），已刷新'); await loadPage(page.value); return null }
      if(n>1&&!confirm($t('全列匹配命中 ')+n+$t(' 行，')+action+$t('将作用于全部 ')+n+$t(' 行，继续？'))) return null
    }catch(e){ dataMsg.value=$t('定位校验失败：')+errText(e)+$t('，已取消')+action; return null }
    return w
  }
  function addRow(){ if(!dataCols.value.length){ dataMsg.value=$t('请先打开')+cfg.objLabel+$t('再新增行'); return }
    draft.value=dataCols.value.map(()=>''); dataMsg.value=$t('已添加新行，改好后点提交') }
  function delRow(){ if(selData.value===null||!dataRows.value[selData.value]){ dataMsg.value=$t('请先点击选中要删除的行'); return }
    const set=new Set(pendingDelete.value); set.has(selData.value)?set.delete(selData.value):set.add(selData.value)
    pendingDelete.value=set; dataMsg.value=set.has(selData.value)?$t('已标记删除，点提交生效'):$t('已取消删除标记') }
  function startEdit(i,ci){ const v=dataRows.value[i]?.[ci]
    if(v!==null&&typeof v==='object'){ dataMsg.value=$t('对象类型单元格不支持直接编辑'); return }
    selData.value=i; editing.value={r:i,c:ci,val:v===null||v===undefined?'':String(v)} }
  function saveEdit(){ if(!editing.value) return
    const {r,c,val}=editing.value; editing.value=null
    const orig=dataRows.value[r]?.[c], next={...pendingEdits.value}
    if(val===(orig===null||orig===undefined?'':String(orig))) delete next[r+':'+c]; else next[r+':'+c]=val
    pendingEdits.value=next }
  function rollbackPending(){ pendingEdits.value={}; pendingDelete.value=new Set(); draft.value=null; editing.value=null; dataMsg.value='' }
  async function commitPending(){
    if(!hasPending.value) return
    if(!real){
      for(const [k,v] of Object.entries(pendingEdits.value)){ const [r,c]=k.split(':').map(Number); if(dataRows.value[r]) dataRows.value[r][c]=v==='' ? null : v }
      if(pendingDelete.value.size) dataRows.value=dataRows.value.filter((_,i)=>!pendingDelete.value.has(i))
      if(draft.value) dataRows.value.push(draft.value.map(v=>v==='' ? null : v))
      rollbackPending(); dataMsg.value=$t('提交成功（模拟数据）'); return
    }
    // A02: 提交前冻结行快照与目标连接；整批完成后再刷新，避免下标漂移
    const asset = writeAsset()
    const assetId = String(asset?.id ?? props.asset?.id ?? '')
    if(assetId && String(props.asset?.id ?? props.asset?.raw?.id ?? '') !== assetId && String(rawOf(props.asset)?.id ?? '') !== assetId){
      dataMsg.value=$t('连接已切换，已取消提交，请回到原标签重试'); return
    }
    const edits = Object.entries(pendingEdits.value).map(([k,v])=>{
      const [r,c]=k.split(':').map(Number)
      const row=dataRows.value[r]
      return row ? { key:k, c, v, row:[...row] } : null
    }).filter(Boolean)
    const deletes = [...pendingDelete.value].map(r=>{
      const row=dataRows.value[r]
      return row ? { r, row:[...row] } : null
    }).filter(Boolean)
    const draftSnap = draft.value ? [...draft.value] : null
    // SAFE02/05/06：整批一次预览+快照（首个写携带，其余 skipPreview）；
    // 脱敏值混入直接拦截不提交
    let batch
    try {
      batch = buildTableBatch({ asset, qualName, cols: dataCols.value,
        edits, deletes, draft: draftSnap, qi, whereClause })
    } catch (e) { dataMsg.value = e.message; return }
    let firstWrite = true
    const writeOpts = () => {
      const o = firstWrite
        ? { entrypoint: 'table', riskAction: deletes.length && !edits.length ? 'delete_rows' : 'table_edit',
            preview: batch.preview, snapshot: batch.snapshot,
            recoverySupport: batch.snapshot.recoverable ? 'snapshot_restore' : 'unsupported' }
        : { entrypoint: 'table', skipPreview: true, skipSnapshot: true }
      firstWrite = false
      return o
    }
    let ok=0, fail=0, skipped=0
    const failMsgs=[]

    try { qualName() } catch(e){ dataMsg.value=e.message; return }
    for(const e of edits){
      const w=await confirmLocate(e.row,$t('更新'),asset); if(!w){ skipped++; failMsgs.push($t('更新已取消/定位失败')); break }
      const sql='UPDATE '+qualName()+' SET '+qi(dataCols.value[e.c])+' = '+(e.v===''?'NULL':sqlLiteral(e.v))+' WHERE '+w
      if(!await execWrite(sql,$t('更新单元格'),{ asset, skipReload:true, requireAffected:true, ...writeOpts() })){ fail++; break }
      const next={...pendingEdits.value}; delete next[e.key]; pendingEdits.value=next; ok++
    }
    if(fail){
      await loadPage(page.value)
      dataMsg.value=$t('提交部分失败：成功 {0}，失败 {1}', [ok, fail])
      return
    }
    for(const d of deletes){
      const w=await confirmLocate(d.row,$t('删除'),asset); if(!w){ skipped++; failMsgs.push($t('删除已取消/定位失败')); break }
      if(!await execWrite('DELETE FROM '+qualName()+' WHERE '+w,$t('删除行'),{ asset, skipReload:true, requireAffected:true, ...writeOpts() })){ fail++; break }
      const set=new Set(pendingDelete.value); set.delete(d.r); pendingDelete.value=set; ok++
    }
    if(draftSnap && !fail){
      const entries=dataCols.value.map((c,i)=>[c,draftSnap[i]]).filter(([,v])=>v!=='')
      const sqlText=entries.length
        ? 'INSERT INTO '+qualName()+' ('+entries.map(([c])=>qi(c)).join(', ')+') VALUES ('+entries.map(([,v])=>sqlLiteral(v)).join(', ')+')'
        : 'INSERT INTO '+qualName()+' DEFAULT VALUES'
      if(await execWrite(sqlText,$t('新增行'),{ asset, skipReload:true, ...writeOpts() })){ draft.value=null; ok++ }
      else { fail++; /* B02: 保留 draft 可改后重试 */ }
    }
    await loadPage(page.value)
    if(fail) dataMsg.value=$t('提交部分失败：成功 {0}，失败 {1}（新增草稿已保留）', [ok, fail])
    else if(skipped && !ok) dataMsg.value=failMsgs[0]||$t('提交已取消')
    else dataMsg.value=$t('提交成功')+(ok?$t(' · 共 {0} 项', [ok]):'')
  }
  return { qualName, coords, execWrite, addRow, delRow, startEdit, saveEdit, rollbackPending, commitPending }
}
