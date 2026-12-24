import { test } from 'node:test'
import assert from 'node:assert/strict'
import { installBrowserStubs } from '../../test-helpers.mjs'

installBrowserStubs()
const {
  maskText, maskRowsForExit, classifyCommand, sqlPreview, syncPreview,
  snapshotConflicts, isMaskedValue, defaultPrivacyPolicy,
} = await import('./safety.js')
const {
  loadPrivacy, savePrivacy, maskForCurrentExit, saveSnapshot, listSnapshots,
  updateSnapshot, createLineTracker, confirmTerminalCommand,
} = await import('./safety-runtime.js')
const { buildTableBatch } = await import('../batch2/table-write-safety.js')

test('SAFE05 文本脱敏：手机/邮箱/身份证/银行卡/令牌赋值', () => {
  // 身份证/银行卡用校验位合法的样本（110101199001011237 校验码 7、
  // 6222021234567890128 过 Luhn）；校验不合法的长数字按 ID 放行
  const out = maskText('手机13812345678 邮箱zhang@example.com '
    + '身份证110101199001011237 卡6222021234567890128 password=abc123 token: xyz789')
  assert.ok(!out.includes('13812345678') && out.includes('***[手机号]'), out)
  assert.ok(!out.includes('zhang@example.com'), out)
  assert.ok(!out.includes('19900101'), out)
  assert.ok(!out.includes('6222021234567890128'), out)
  assert.ok(!out.includes('abc123') && !out.includes('xyz789'), out)
})

test('SAFE05 长数字 ID 不误伤：雪花 ID/余额列/hotel 列', async () => {
  const { isSensitiveField, maskCell } = await import('./safety.js')
  const policy = defaultPrivacyPolicy()
  // 18/19 位雪花 ID 出口文本扫描不掩码（校验位/出生日期不合法）
  assert.equal(maskText('187654321098765432'), '187654321098765432')
  assert.equal(maskText('1876543210987654321'), '1876543210987654321')
  assert.equal(maskCell('id', '187654321098765432', 'export', policy),
    '187654321098765432')
  // 分词匹配：余额/酒店不敏感，手机号/银行卡/身份证列仍敏感
  assert.equal(isSensitiveField('balance'), false)
  assert.equal(isSensitiveField('bank_balance'), false)
  assert.equal(isSensitiveField('hotel_name'), false)
  assert.equal(isSensitiveField('phone'), true)
  assert.equal(isSensitiveField('bank_card'), true)
  assert.equal(isSensitiveField('id_card'), true)
  assert.equal(maskCell('bank_balance', '12345.67', 'export', policy), '12345.67')
  assert.equal(maskCell('phone', '13812345678', 'export', policy), '***')
  // 表格屏幕展示不脱敏（cellSpec screen 出口），复制出口仍脱敏
  const { cellSpec } = await import('../shared/canvas-grid-utils.js')
  const row = { id: '187654321098765432', phone: '13812345678' }
  assert.equal(cellSpec(row, { key: 'id', title: 'id' }, 0).text, '187654321098765432')
  assert.equal(cellSpec(row, { key: 'phone', title: 'phone' }, 0).text, '13812345678')
  assert.equal(cellSpec(row, { key: 'phone', title: 'phone' }, 0, 'copy').text, '***')
})

test('SAFE05 行集四出口分别消费开关，原数据不被改写', async () => {
  const cols = ['id', 'phone', 'note']
  const rows = [[1, '13812345678', '联系13812345678']]
  const policy = defaultPrivacyPolicy()
  assert.equal(maskRowsForExit(cols, rows, 'screen', policy)[0][1], '13812345678')
  assert.equal(maskRowsForExit(cols, rows, 'copy', policy)[0][2], '联系***[手机号]')
  assert.equal(maskRowsForExit(cols, rows, 'ai', policy)[0][1], '***')
  assert.equal(maskRowsForExit(cols, rows, 'export', policy)[0][1], '***')
  assert.equal(rows[0][1], '13812345678')
  await savePrivacy({ ...policy, export: true })
  assert.equal(maskForCurrentExit('13812345678', 'export'), '***[手机号]')
  assert.equal(loadPrivacy().export, true)
  await savePrivacy(policy)
})

test('SAFE03 命令分类：危险/写/只读', () => {
  assert.equal(classifyCommand('rm -rf /tmp/x').level, 'dangerous')
  assert.equal(classifyCommand('docker volume rm data').level, 'dangerous')
  assert.equal(classifyCommand('FLUSHDB').level, 'dangerous')
  assert.equal(classifyCommand('sudo systemctl restart nginx').level, 'write')
  assert.equal(classifyCommand('mv a b').level, 'write')
  assert.equal(classifyCommand('ls -la').level, 'read')
  assert.equal(classifyCommand('ps aux | head').level, 'read')
})

test('SAFE02 SQL/同步预览：未知不显零、删除数与目标齐全', () => {
  const asset = { id: 'a1', name: '订单库', database: 'app', extra: { config: { env: '生产' } } }
  const p = sqlPreview(asset, 'DELETE FROM users')
  assert.equal(p.table, 'users')
  assert.equal(p.estimatedRows, null)
  assert.equal(p.deleteCount, null)
  assert.ok(p.summary.includes('无 WHERE'))
  const s = syncPreview(asset, [
    { id: '1', category: 'insert_row', table: 'users', description: '新增' },
    { id: '2', category: 'delete_row', table: 'users', description: '删除' },
  ], 'app')
  assert.equal(s.estimatedRows, 2)
  assert.equal(s.deleteCount, 1)
  assert.equal(s.database, 'app')
})

test('SAFE06 快照存储/状态更新/冲突检测', async () => {
  const snap = await saveSnapshot({
    kind: 'redis-string', key: 'k', before: 'old', after: 'new', existed: true,
  })
  assert.ok((await listSnapshots()).some(x => x.id === snap.id))
  await updateSnapshot(snap.id, { status: 'completed' })
  assert.equal((await listSnapshots()).find(x => x.id === snap.id).status, 'completed')
  assert.deepEqual(snapshotConflicts(snap, 'new'), [])
  assert.deepEqual(snapshotConflicts(snap, 'old'), [])
  assert.deepEqual(snapshotConflicts(snap, 'changed-by-other'), ['k'])
  // 加密快照库单条上限 8MiB，300KB 可完整保存（超限后端明确拒绝）
  const big = await saveSnapshot({ kind: 'local-file', path: '/tmp/x', before: 'x'.repeat(300000), after: 'y' })
  assert.equal(big.recoverable, true)
})

test('SAFE02/05/06 表格整批：预览计数、逆向 SQL、脱敏值禁存', () => {
  const asset = { id: 'a1', name: '订单库', database: 'app' }
  const cols = ['id', 'phone', 'status']
  const qi = (s) => '`' + s + '`'
  const whereClause = (row) => cols.map((c, i) => qi(c) + ' = ' + JSON.stringify(row[i])).join(' AND ')
  // R05：有真实主键才生成新增撤销 DELETE；无主键分支见下方
  const { preview, snapshot } = buildTableBatch({
    asset, qualName: () => '`users`', cols, qi, whereClause,
    edits: [{ c: 2, v: '已取消', row: [1, '13812345678', '待支付'] }],
    deletes: [{ row: [2, '13912345678', '待支付'] }],
    draft: ['3', '13712345678', '新建'],
    pkCols: ['id'], dialect: 'mysql',
  })
  assert.equal(preview.estimatedRows, 3)
  assert.equal(preview.deleteCount, 1)
  assert.equal(preview.changes.length, 3)
  assert.ok(snapshot.restoreSql.some(sql => sql.startsWith('UPDATE')))
  assert.ok(snapshot.restoreSql.some(sql => sql.startsWith('INSERT')))
  assert.ok(snapshot.restoreSql.some(sql => sql.startsWith('DELETE')))
  // R03：计划完整但结算前不可恢复，结算后才 recoverable
  assert.equal(snapshot.planComplete, true)
  assert.equal(snapshot.recoverable, false)
  // 无主键/未知主键：不猜 DELETE，整批不可自动撤销（R01/R05 保护不回退）
  const noPk = buildTableBatch({
    asset, qualName: () => '`users`', cols, qi, whereClause,
    edits: [{ c: 2, v: '已取消', row: [1, '13812345678', '待支付'] }],
    deletes: [], draft: ['3', '13712345678', '新建'],
  })
  assert.ok(!noPk.snapshot.restoreSql.some(sql => sql.startsWith('DELETE')))
  assert.equal(noPk.snapshot.recoverable, false)
  assert.equal(noPk.snapshot.insertUndo.state, 'unavailable')
  assert.throws(() => buildTableBatch({
    asset, qualName: () => '`users`', cols, qi, whereClause,
    edits: [{ c: 1, v: '138****5678', row: [1, '13812345678', '待支付'] }],
    deletes: [], draft: null,
  }), /脱敏/)
  assert.equal(isMaskedValue('phone', '13812345678', '138****5678'), true)
})

test('SAFE03 终端行追踪与危险命令确认（无宿主降级）', async () => {
  const tracker = createLineTracker()
  for (const ch of 'rm -rf /tmp/x') assert.equal(tracker.feed(ch), null)
  tracker.feed('\x7f')
  assert.equal(tracker.feed('\r'), 'rm -rf /tmp/')
  assert.equal(await confirmTerminalCommand({ name: '本机' }, 'ls -la'), true)
  globalThis.confirm = () => false
  assert.equal(await confirmTerminalCommand({ name: '本机' }, 'rm -rf /tmp/x'), false)
  globalThis.confirm = () => true
  assert.equal(await confirmTerminalCommand({ name: '本机' }, 'rm -rf /tmp/x'), true)
  delete globalThis.confirm
})
