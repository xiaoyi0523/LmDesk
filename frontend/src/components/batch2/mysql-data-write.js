// MysqlView 表数据写入：全列 WHERE 定位、新增/编辑/删除/提交。
// A01/A02/B02/B03/B04：冻结连接与行快照；布尔字面量正确；定位失败不写；新增失败保留草稿。
import { dbExecute } from '../../api/tauri.js'
import { rawOf, quoteIdent, sqlLiteral, fmtCell } from '../../api/real.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
import { buildTableBatch, buildRowUpdate, pkQueryFor, parsePkRows,
  insertPkCapture, extractInsertedPk, settleVerified } from './table-write-safety.js'
import { updateSnapshot } from '../safety/safety-runtime.js'

export function useMysqlDataWrite({ props, real, dataCols, dataRows, selData, editing, draft, dataMsg, pendingEdits, pendingDelete, hasPending, page, qualName, loadPage, logHook }) {
  const boolLit = v => (v ? 'TRUE' : 'FALSE')
  const qi = (s) => quoteIdent(s, 'mysql')
  function writeAsset(){ return rawOf(props.asset) }
  function whereClause(row) {
    const parts = []
    dataCols.value.forEach((c, i) => {
      const v = row[i]
      if (v === null || v === undefined) parts.push(qi(c) + ' IS NULL')
      else if (typeof v === 'boolean') parts.push(qi(c) + ' = ' + boolLit(v))
      else if (typeof v === 'object') { /* 对象列无法安全定位，跳过 */ }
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
      if (!opts.skipReload) await loadPage(page.value)
      dataMsg.value = label + $t('成功') + (aff ? $t(' · 影响 ') + aff + $t(' 行') : '')
      return true
    } catch (e) {
      dataMsg.value = label + $t('失败：') + errText(e)
      logHook(sqlText, false, Math.round(performance.now() - t0), errText(e), $t('表数据编辑'))
      return false
    }
  }
  async function confirmLocate(row, action, asset) {
    const w = whereClause(row)
    if (!w) { dataMsg.value = $t('该行没有可定位的列值（全为对象列），无法安全定位，已取消') + action; return null }
    try {
      const res = await dbExecute(asset || writeAsset(), 'SELECT COUNT(*) AS c FROM ' + qualName() + ' WHERE ' + w)
      const n = Number(res?.[0]?.rows?.[0]?.[0])
      if (Number.isNaN(n)) { dataMsg.value = $t('无法确认行定位结果，已取消') + action; return null }
      if (n === 0) { dataMsg.value = $t('未匹配到该行（数据可能已变更），已刷新'); await loadPage(page.value); return null }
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
    const set=new Set(pendingDelete.value); set.has(selData.value)?set.delete(selData.value):set.add(selData.value)
    pendingDelete.value=set; dataMsg.value=set.has(selData.value)?$t('已标记删除，点提交生效'):$t('已取消删除标记')
  }
  function startEdit(i, ci) {
    const v = dataRows.value[i]?.[ci]
    if (v !== null && typeof v === 'object') { dataMsg.value = $t('对象类型单元格不支持直接编辑'); return }
    selData.value = i
    editing.value = { r: i, c: ci, val: v === null || v === undefined ? '' : fmtCell(v) }
  }
  function saveEdit() {
    if (!editing.value) return
    const { r, c, val } = editing.value; editing.value = null
    const orig = dataRows.value[r]?.[c]
    const next={...pendingEdits.value}
    if (val === (orig === null || orig === undefined ? '' : String(orig))) delete next[r+':'+c]
    else next[r+':'+c]=val
    pendingEdits.value=next
  }
  function rollbackPending(){ pendingEdits.value={}; pendingDelete.value=new Set(); draft.value=null; editing.value=null; dataMsg.value='' }
  async function commitPending(){
    if(!hasPending.value) return
    if(!real){
      for(const [k,v] of Object.entries(pendingEdits.value)){ const [r,c]=k.split(':').map(Number); if(dataRows.value[r]) dataRows.value[r][c]=v==='' ? null : v }
      if(pendingDelete.value.size) dataRows.value=dataRows.value.filter((_,i)=>!pendingDelete.value.has(i))
      if(draft.value) dataRows.value.push(draft.value.map(v=>v==='' ? null : v))
      rollbackPending(); dataMsg.value=$t('提交成功（模拟数据）'); return
    }
    const asset = writeAsset()
    const edits = Object.entries(pendingEdits.value).map(([k,v])=>{
      const [r,c]=k.split(':').map(Number)
      const row=dataRows.value[r]
      return row ? { key:k, r, c, v, row:[...row] } : null
    }).filter(Boolean)
    const deletes = [...pendingDelete.value].map(r=>{
      const row=dataRows.value[r]
      return row ? { r, row:[...row] } : null
    }).filter(Boolean)
    const draftSnap = draft.value ? [...draft.value] : null
    // DB-01：提交前查真实主键（qualName 形如 `db`.`table`）；查不到按未知处理，
    // 新增撤销禁用，绝不按输入值猜删
    let pkCols = null
    try {
      const qm = String(qualName()).match(/^`((?:[^`]|``)+)`\.`((?:[^`]|``)+)`$/)
      const pkSql = qm && pkQueryFor('mysql', {
        database: qm[1].replace(/``/g, '`'), table: qm[2].replace(/``/g, '`') })
      if (pkSql) {
        const res = await dbExecute(asset, pkSql)
        pkCols = parsePkRows('mysql', res?.[0]?.rows)
      }
    } catch { pkCols = null }
    // SAFE02/05/06：整批一次预览+快照（首个写携带，其余 skipPreview）；
    // 脱敏值混入直接拦截不提交
    let batch
    try {
      batch = buildTableBatch({ asset, qualName, cols: dataCols.value,
        edits, deletes, draft: draftSnap, qi, whereClause, pkCols, dialect: 'mysql' })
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
    let ok=0, fail=0, attempted=false
    let insertOutcome = draftSnap ? 'not-attempted' : 'none'
    let insertedPk = null
    // DB-02：同行多列聚合为一条 UPDATE（整行旧值乐观锁），任一失败即停整批
    for(const g of batch.groups){
      const w=await confirmLocate(g.row,$t('更新'),asset); if(!w){ fail++; break }
      const sql=buildRowUpdate({ table: qualName(), cols: dataCols.value, group: g, qi, whereClause: () => w })
      attempted=true
      if(!await execWrite(sql,$t('更新单元格'),{ asset, skipReload:true, expectAffected:1, ...writeOpts() })){ fail++; break }
      const next={...pendingEdits.value}; for(const k of g.keys) delete next[k]; pendingEdits.value=next; ok++
    }
    for(const d of deletes){
      if(fail) break
      const w=await confirmLocate(d.row,$t('删除'),asset); if(!w){ fail++; break }
      attempted=true
      if(!await execWrite('DELETE FROM '+qualName()+' WHERE '+w,$t('删除行'),{ asset, skipReload:true, expectAffected:1, ...writeOpts() })){ fail++; break }
      const set=new Set(pendingDelete.value); set.delete(d.r); pendingDelete.value=set; ok++
    }
    if(draftSnap && !fail){
      const entries=dataCols.value.map((c,i)=>[c,draftSnap[i]]).filter(([,v])=>v!=='')
      let sqlText=entries.length
        ? 'INSERT INTO '+qualName()+' ('+entries.map(([c])=>qi(c)).join(', ')+') VALUES ('+entries.map(([,v])=>sqlLiteral(v)).join(', ')+')'
        : 'INSERT INTO '+qualName()+' () VALUES ()'
      // DB-01：缺主键时同连接紧跟 LAST_INSERT_ID() 取真实主键回填撤销计划
      const capture = batch.insertUndo.state === 'pending-pk'
        ? insertPkCapture('mysql', pkCols, qi) : null
      if(capture) sqlText += '; ' + capture.sql
      attempted=true
      const done = await execWrite(sqlText,$t('新增行'),{ asset, skipReload:true, expectAffected:1,
        onResult: (res) => { if(capture) insertedPk = extractInsertedPk('mysql', pkCols, batch.insertUndo.missingPk, res) },
        ...writeOpts() })
      if(done){ draft.value=null; ok++; insertOutcome='applied' }
      else { fail++; insertOutcome='failed' }
    }
    // DB-01/04：按实际执行结果结算快照（真实主键/未执行的新增不进撤销计划）
    if(attempted){
      await updateSnapshot(batch.snapshot.id, await settleVerified(batch.snapshot,
        { insertOutcome, pkValues: insertedPk, applied: ok, qi },
        async (sql) => Number((await dbExecute(asset, sql))?.[0]?.rows?.[0]?.[0]))).catch(() => {})
    }
    await loadPage(page.value)
    if(fail) dataMsg.value=$t('提交部分失败：成功 {0}，失败 {1}（失败项草稿已保留）', [ok, fail])
    else dataMsg.value=$t('提交成功')+(ok?$t(' · 共 {0} 项', [ok]):'')
      + (draftSnap && insertOutcome==='applied' && batch.insertUndo.state==='pending-pk' && !insertedPk
        ? $t('；未取得新增行真实主键，该行不可自动撤销') : '')
  }
  return { execWrite, addRow, delRow, startEdit, saveEdit, rollbackPending, commitPending }
}
