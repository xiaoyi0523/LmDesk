// MysqlView 表数据写入：全列 WHERE 定位、新增/编辑/删除/提交。
// A01/A02/B02/B03/B04：冻结连接与行快照；布尔字面量正确；定位失败不写；新增失败保留草稿。
import { dbExecute } from '../../api/tauri.js'
import { rawOf, quoteIdent, sqlLiteral, fmtCell, isObjectCell, isBigIntCell, isValidBigIntEdit } from '../../api/real.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
import { buildTableBatch, buildRowUpdate, pkQueryFor, parsePkRows, parsePkMeta,
  insertPkCapture, extractInsertedIdentity, settleVerified } from './table-write-safety.js'
import { updateSnapshot } from '../safety/safety-runtime.js'
import { rowIdsFor, parsePendingKey, pendingKey } from './table-draft.js'

export function useMysqlDataWrite({ props, real, dataCols, dataRows, selData, editing, draft, dataMsg, pendingEdits, pendingDelete, hasPending, page, qualName, loadPage, logHook }) {
  const boolLit = v => (v ? 'TRUE' : 'FALSE')
  const qi = (s) => quoteIdent(s, 'mysql')
  function writeAsset(){ return rawOf(props.asset) }
  // R09：cols 可冻结传入，提交期间切表/刷新不改变定位列
  function whereClause(row, cols = dataCols.value) {
    const parts = []
    cols.forEach((c, i) => {
      const v = row[i]
      if (v === null || v === undefined) parts.push(qi(c) + ' IS NULL')
      else if (typeof v === 'boolean') parts.push(qi(c) + ' = ' + boolLit(v))
      else if (isObjectCell(v)) { /* 真对象列无法安全定位，跳过；bigint 标签走 sqlLiteral 裸十进制（R04） */ }
      else if (v === '') parts.push(qi(c) + " = ''")
      else parts.push(qi(c) + ' = ' + sqlLiteral(v))
    })
    return parts.join(' AND ')
  }
  async function execWrite(sqlText, label, opts = {}) {
    const asset = opts.asset || writeAsset()
    const t0 = performance.now()
    try {
      const res = await dbExecute(asset, sqlText, opts)
      const sets = Array.isArray(res) ? res : [res]
      const aff = sets.reduce((a, s) => a + (s?.affected || 0), 0)
      logHook(sqlText, true, Math.round(performance.now() - t0), '', $t('表数据编辑'))
      if (opts.onResult) opts.onResult(res)
      // DB-02/04：影响行数严格等于预期（聚合更新/删除/新增恰 1 行）
      const expect = opts.expectAffected !== undefined ? opts.expectAffected
        : (opts.requireAffected ? 1 : null)
      if (expect !== null && aff !== expect) {
        dataMsg.value = label + $t('失败：影响 {0} 行，预期 {1} 行（可能已被他人修改）', [aff, expect])
        return false
      }
      if (!opts.skipReload) await loadPage(page.value, { preserveDrafts: true })
      dataMsg.value = label + $t('成功') + (aff ? $t(' · 影响 ') + aff + $t(' 行') : '')
      return true
    } catch (e) {
      dataMsg.value = label + $t('失败：') + errText(e)
      logHook(sqlText, false, Math.round(performance.now() - t0), errText(e), $t('表数据编辑'))
      return false
    }
  }
  async function confirmLocate(row, action, asset, target = null) {
    const w = whereClause(row, target?.cols)
    if (!w) { dataMsg.value = $t('该行没有可定位的列值（全为对象列），无法安全定位，已取消') + action; return null }
    try {
      const res = await dbExecute(asset || writeAsset(), 'SELECT COUNT(*) AS c FROM ' + (target?.table || qualName()) + ' WHERE ' + w)
      const n = Number(res?.[0]?.rows?.[0]?.[0])
      if (Number.isNaN(n)) { dataMsg.value = $t('无法确认行定位结果，已取消') + action; return null }
      if (n === 0) { dataMsg.value = $t('未匹配到该行（数据可能已变更），已刷新'); await loadPage(page.value, { preserveDrafts: true }); return null }
      // DB-02：定位必须恰 1 行；重复行无法唯一定位，禁止整批作用于多行
      if (n !== 1) { dataMsg.value = $t('全列匹配命中 {0} 行，无法唯一定位，已取消', [n]) + action; return null }
    } catch (e) {
      dataMsg.value = $t('定位校验失败：') + errText(e) + $t('，已取消') + action
      return null
    }
    return w
  }
  function addRow() {
    if (!dataCols.value.length) { dataMsg.value = $t('请先打开一张表再新增行'); return }
    draft.value = dataCols.value.map(() => '')
    dataMsg.value = $t('已添加新行，改好后点提交')
  }
  function delRow() {
    if (selData.value === null || !dataRows.value[selData.value]) { dataMsg.value = $t('请先点击选中要删除的行'); return }
    // R09：删除标记按稳定行 ID 记录，刷新/排序后不绑到别的行
    const rowId = rowIdsFor(dataCols.value, dataRows.value)[selData.value]
    const set=new Set(pendingDelete.value); set.has(rowId)?set.delete(rowId):set.add(rowId)
    pendingDelete.value=set; dataMsg.value=set.has(rowId)?$t('已标记删除，点提交生效'):$t('已取消删除标记')
  }
  function startEdit(i, ci) {
    const v = dataRows.value[i]?.[ci]
    if (isObjectCell(v)) { dataMsg.value = $t('对象类型单元格不支持直接编辑'); return }
    selData.value = i
    editing.value = { r: i, c: ci, val: v === null || v === undefined ? '' : fmtCell(v) }
  }
  function saveEdit() {
    if (!editing.value) return
    const { r, c, val } = editing.value; editing.value = null
    const orig = dataRows.value[r]?.[c]
    const next={...pendingEdits.value}
    if (isBigIntCell(orig) && !isValidBigIntEdit(val)) { dataMsg.value = $t('大整数只能填十进制整数'); return }
    const key = pendingKey(rowIdsFor(dataCols.value, dataRows.value)[r], c)
    if (val === (orig === null || orig === undefined ? '' : fmtCell(orig))) delete next[key]
    else next[key]=val
    pendingEdits.value=next
  }
  function rollbackPending(){ pendingEdits.value={}; pendingDelete.value=new Set(); draft.value=null; editing.value=null; dataMsg.value='' }
  let committing = false
  async function commitPending(){
    if(!hasPending.value || committing) return
    committing = true
    try { await commitPendingInner() } finally { committing = false }
  }
  async function commitPendingInner(){
    if(!real){
      const ids = rowIdsFor(dataCols.value, dataRows.value)
      for(const [k,v] of Object.entries(pendingEdits.value)){ const pk=parsePendingKey(k); const r=pk?ids.indexOf(pk.rowId):-1; if(r>=0) dataRows.value[r][pk.c]=v==='' ? null : v }
      if(pendingDelete.value.size) dataRows.value=dataRows.value.filter((_,i)=>!pendingDelete.value.has(ids[i]))
      if(draft.value) dataRows.value.push(draft.value.map(v=>v==='' ? null : v))
      rollbackPending(); dataMsg.value=$t('提交成功（模拟数据）'); return
    }
    const asset = writeAsset()
    const assetId = String(asset?.id ?? props.asset?.id ?? '')
    // R09：冻结列/表坐标，草稿按稳定行 ID 解析原始行快照；
    // 未绑定项保留草稿并拦截整批，绝不按行号绑到另一条记录。
    const frozenCols = [...dataCols.value]
    let frozenTable
    try { frozenTable = qualName() } catch (e) { dataMsg.value = e.message; return }
    const target = { table: frozenTable, cols: frozenCols }
    const rowIds = rowIdsFor(frozenCols, dataRows.value)
    const edits = []; const deletes = []; let unbound = 0
    for (const [k, v] of Object.entries(pendingEdits.value)) {
      const pk = parsePendingKey(k); const r = pk ? rowIds.indexOf(pk.rowId) : -1
      if (r < 0 || pk.c >= frozenCols.length) { unbound++; continue }
      edits.push({ key: k, r, rowId: pk.rowId, c: pk.c, v, row: [...dataRows.value[r]] })
    }
    for (const rowId of pendingDelete.value) {
      const r = rowIds.indexOf(rowId)
      if (r < 0) { unbound++; continue }
      deletes.push({ r, rowId, row: [...dataRows.value[r]] })
    }
    if (unbound) { dataMsg.value = $t('有 {0} 项草稿的原行已变化或不在当前页，草稿已保留，请回原页核对或回滚后重试', [unbound]); return }
    const draftSnap = draft.value ? [...draft.value] : null
    // DB-01：提交前查真实主键（qualName 形如 `db`.`table`）；查不到按未知处理，
    // 新增撤销禁用，绝不按输入值猜删
    let pkCols = null
    let pkMeta = null
    try {
      const qm = String(frozenTable).match(/^`((?:[^`]|``)+)`\.`((?:[^`]|``)+)`$/)
      const pkSql = qm && pkQueryFor('mysql', {
        database: qm[1].replace(/``/g, '`'), table: qm[2].replace(/``/g, '`') })
      if (pkSql) {
        const res = await dbExecute(asset, pkSql)
        pkCols = parsePkRows('mysql', res?.[0]?.rows)
        pkMeta = parsePkMeta('mysql', res?.[0]?.rows)
      }
    } catch { pkCols = null; pkMeta = null }
    // SAFE02/05/06：整批一次预览+快照（首个写携带，其余 skipPreview）；
    // 脱敏值混入直接拦截不提交
    let batch
    try {
      batch = buildTableBatch({ asset, qualName: () => frozenTable, cols: frozenCols,
        edits, deletes, draft: draftSnap, qi,
        whereClause: (row) => whereClause(row, frozenCols), pkCols, dialect: 'mysql', pkMeta })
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
    // DB-02：同行多列聚合为一条 UPDATE（整行旧值乐观锁），任一失败即停整批
    for(const [gi, g] of batch.groups.entries()){
      const opId = 'edit:' + gi
      const w=await confirmLocate(g.row,$t('更新'),asset,target)
      if(!w){ fail++; opStates[opId]='failed'; break }
      const sql=buildRowUpdate({ table: frozenTable, cols: frozenCols, group: g, qi, whereClause: () => w })
      attempted=true
      if(!await execWrite(sql,$t('更新单元格'),{ asset, skipReload:true, expectAffected:1, ...writeOpts() })){ fail++; opStates[opId]='unknown'; break }
      const next={...pendingEdits.value}; for(const k of g.keys) delete next[k]; pendingEdits.value=next; ok++; appliedOps.push(opId)
    }
    for(const [di, d] of deletes.entries()){
      if(fail) break
      const opId = 'delete:' + di
      const w=await confirmLocate(d.row,$t('删除'),asset,target)
      if(!w){ fail++; opStates[opId]='failed'; break }
      attempted=true
      if(!await execWrite('DELETE FROM '+frozenTable+' WHERE '+w,$t('删除行'),{ asset, skipReload:true, expectAffected:1, ...writeOpts() })){ fail++; opStates[opId]='unknown'; break }
      const set=new Set(pendingDelete.value); set.delete(d.rowId); pendingDelete.value=set; ok++; appliedOps.push(opId)
    }
    if(draftSnap && !fail){
      const entries=frozenCols.map((c,i)=>[c,draftSnap[i]]).filter(([,v])=>v!=='')
      let sqlText=entries.length
        ? 'INSERT INTO '+frozenTable+' ('+entries.map(([c])=>qi(c)).join(', ')+') VALUES ('+entries.map(([,v])=>sqlLiteral(v)).join(', ')+')'
        : 'INSERT INTO '+frozenTable+' () VALUES ()'
      // R01：仅已确认 AUTO_INCREMENT 主键才同连接紧跟 LAST_INSERT_ID()
      // 取真实主键回填撤销计划，未确认时撤销禁用、插入照常
      const capture = batch.insertUndo.state === 'pending-pk'
        ? insertPkCapture('mysql', pkCols, qi,
          { cols: dataCols.value, pkMeta, missingPk: batch.insertUndo.missingPk }) : null
      if(capture) sqlText += '; ' + capture.sql
      attempted=true
      const done = await execWrite(sqlText,$t('新增行'),{ asset, skipReload:true, expectAffected:1,
        onResult: (res) => { if(capture) insertedIdentity = extractInsertedIdentity('mysql', pkCols, batch.insertUndo.missingPk, res, { cols: frozenCols, pkMeta }) },
        ...writeOpts() })
      if(done){ if(draft.value&&draftSnap.every((v,i)=>draft.value[i]===v)) draft.value=null; ok++; appliedOps.push('insert'); insertOutcome='applied' }
      else { fail++; insertOutcome='failed'; opStates.insert='unknown' }
    }
    // DB-01/04：按实际执行结果结算快照（真实主键/未执行的新增不进撤销计划）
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
    const stillCurrent = String(rawOf(props.asset)?.id ?? props.asset?.id ?? '') === assetId
      && (() => { try { return qualName() === frozenTable } catch { return false } })()
    if (stillCurrent) await loadPage(page.value, { preserveDrafts: true })
    if(fail) dataMsg.value=$t('提交部分失败：成功 {0}，失败 {1}（失败项草稿已保留）', [ok, fail])
    else dataMsg.value=$t('提交成功')+(ok?$t(' · 共 {0} 项', [ok]):'')
      + (draftSnap && insertOutcome==='applied' && batch.insertUndo.state==='pending-pk' && !insertedIdentity
        ? $t('；未取得新增行真实主键，该行不可自动撤销') : '')
  }
  return { execWrite, addRow, delRow, startEdit, saveEdit, rollbackPending, commitPending, whereClause }
}
