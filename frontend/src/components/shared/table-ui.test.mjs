import { test } from 'node:test'
import assert from 'node:assert/strict'
import { resolveTableUi, headerSubText, formatDisplayValue, resolveAlign, TABLE_UI_KEYS } from './table-ui.js'
import { cellSpec } from './canvas-grid-utils.js'
import { SETTING_DEFAULTS } from '../../api/app-settings.js'

test('表格 UI 默认值与现状一致且每个键都有默认值', () => {
  for (const key of Object.values(TABLE_UI_KEYS)) assert.ok(key in SETTING_DEFAULTS, key)
  const ui = resolveTableUi({})
  assert.equal(ui.showType, true)
  assert.equal(ui.stripe, 'third')
  assert.equal(ui.rowHeight, 30)
  assert.equal(ui.rememberWidths, true)
  assert.equal(ui.nullText, 'NULL')
})

test('按连接覆盖只改覆盖字段', () => {
  const ui = resolveTableUi({}, { showComment: false, density: 'compact' })
  assert.equal(ui.showComment, false)
  assert.equal(ui.showType, true)
  assert.equal(ui.rowHeight, 24)
})

test('表头副行按类型/注释/主键开关拼装，全关为空', () => {
  const col = { subType: 'bigint', subComment: '用户主键', subSuffix: '主键' }
  assert.equal(headerSubText(col, resolveTableUi({})), 'bigint · 用户主键  主键')
  assert.equal(headerSubText(col, resolveTableUi({}, { showComment: false })), 'bigint  主键')
  assert.equal(headerSubText(col, resolveTableUi({}, { showType: false, showPk: false })), '用户主键')
  assert.equal(headerSubText(col, resolveTableUi({}, { showType: false, showComment: false, showPk: false })), '')
})

test('显示格式化：千分位/日期/布尔/空标记', () => {
  const ui = resolveTableUi({}, { thousands: true, dateFormat: 'date', boolFormat: 'yesno', emptyMark: 'empty' })
  assert.equal(formatDisplayValue(1234567.5, { dataType: 'decimal' }, ui), '1,234,567.5')
  assert.equal(formatDisplayValue('2026-12-24 23:03:20', { dataType: 'datetime' }, ui), '2026-12-24')
  assert.equal(formatDisplayValue(true, {}, ui), '是')
  assert.equal(formatDisplayValue('', {}, ui), '(empty)')
  assert.equal(formatDisplayValue('不是日期', { dataType: 'varchar' }, ui), null)
})

test('红线：格式化只在 screen 出口，copy 出口是原值', () => {
  const ui = resolveTableUi({}, { thousands: true, nullText: '(null)', emptyMark: 'empty' })
  const col = { key: 0, title: 'amount', dataType: 'decimal',
    format: r => ({ text: String(r[0]), raw: r[0] }) }
  assert.equal(cellSpec([1234567], col, 0, 'screen', ui).text, '1,234,567')
  assert.equal(cellSpec([1234567], col, 0, 'copy', ui).text, '1234567')
  const nullCol = { key: 0, title: 'x', format: () => ({ text: 'NULL', null: true, raw: null }) }
  assert.equal(cellSpec([null], nullCol, 0, 'screen', ui).text, '(null)')
  assert.equal(cellSpec([null], nullCol, 0, 'copy', ui).text, 'NULL')
  assert.equal(cellSpec([''], { key: 0, title: 'x' }, 0, 'screen', ui).text, '(empty)')
  assert.equal(cellSpec([''], { key: 0, title: 'x' }, 0, 'copy', ui).text, '')
})

test('R12：普通文本不被日期格式化截断（列类型优先）', () => {
  const ui = resolveTableUi({}, { dateFormat: 'date' })
  // 审计原例：varchar 以日期开头 + 后续文本，整串原样（null=不格式化）
  assert.equal(formatDisplayValue('2026-12-24 order notes', { dataType: 'varchar(255)' }, ui), null)
  // 即使整串恰好是日期，varchar 列也不格式化
  assert.equal(formatDisplayValue('2026-12-24 23:03:20', { dataType: 'varchar(255)' }, ui), null)
  assert.equal(formatDisplayValue('2026-12-24', { dataType: 'text' }, ui), null)
  // 长文本 / JSON / UUID 列
  const long = '2026-12-24 ' + '订单备注'.repeat(200)
  assert.equal(formatDisplayValue(long, { dataType: 'longtext' }, ui), null)
  assert.equal(formatDisplayValue('{"d":"2026-12-24","n":1}', { dataType: 'jsonb' }, ui), null)
  assert.equal(formatDisplayValue('20261224-1234-5678-9abc-def012345678', { dataType: 'uuid' }, ui), null)
  // 无列类型时也只认严格完整解析：前缀/JSON/UUID/长文本都不截断
  assert.equal(formatDisplayValue('2026-12-24 order notes', {}, ui), null)
  assert.equal(formatDisplayValue('{"d":"2026-12-24"}', {}, ui), null)
  assert.equal(formatDisplayValue('550e8400-e29b-41d4-a716-446655440000', {}, ui), null)
  assert.equal(formatDisplayValue(long, {}, ui), null)
  assert.equal(formatDisplayValue('2026-12-24 23:03:20', {}, ui), '2026-12-24')
})

test('R12：无效日期不格式化，合法闰日格式化', () => {
  const ui = resolveTableUi({}, { dateFormat: 'datetime' })
  const col = { dataType: 'timestamp without time zone' }
  for (const bad of ['2026-02-30 10:00:00', '2026-13-01 10:00:00', '2026-12-32',
    '2023-02-29', '2026-12-24 25:00:00', '2026-12-24 23:60:00', '2026-12-24T23:03:60',
    '2026-12-24 23:03:20+15:00', '2026-12-24abc', ' 2026-12-24', '2026/12/24']) {
    assert.equal(formatDisplayValue(bad, col, ui), null, bad)
  }
  assert.equal(formatDisplayValue('2024-02-29', { dataType: 'date' }, ui), '2024-02-29 00:00:00')
  assert.equal(formatDisplayValue('2026-12-24T23:03', col, ui), '2026-12-24 23:03:00')
})

test('R12：时区与小数秒保留，不静默丢弃/换算', () => {
  const col = { dataType: 'timestamptz' }
  const dt = resolveTableUi({}, { dateFormat: 'datetime' })
  const d = resolveTableUi({}, { dateFormat: 'date' })
  const sh = resolveTableUi({}, { dateFormat: 'short' })
  assert.equal(formatDisplayValue('2026-12-24T23:03:20.123456+08:00', col, dt),
    '2026-12-24 23:03:20.123456+08:00')
  assert.equal(formatDisplayValue('2026-12-24T15:03:20Z', col, dt), '2026-12-24 15:03:20Z')
  assert.equal(formatDisplayValue('2026-12-24T23:03:20+08:00', col, d), '2026-12-24+08:00')
  assert.equal(formatDisplayValue('2026-12-24T23:03:20-05:00', col, sh), '12-24 23:03-05:00')
  // 无时区值不凭空加时区
  assert.equal(formatDisplayValue('2026-12-24 23:03:20', col, dt), '2026-12-24 23:03:20')
})

test('R12：高精度 decimal 千分位逐位保留，文本列数字串不动', () => {
  const ui = resolveTableUi({}, { thousands: true, dateFormat: 'date' })
  assert.equal(formatDisplayValue('12345678901234567890.123456789',
    { dataType: 'decimal(38,9)' }, ui), '12,345,678,901,234,567,890.123456789')
  assert.equal(formatDisplayValue('-98765432109876543210.000000001',
    { dataType: 'numeric(38,9)' }, ui), '-98,765,432,109,876,543,210.000000001')
  // varchar 里的数字串不加千分位；point 等含 int 子串的类型不误判数字列
  assert.equal(formatDisplayValue('1234567.50', { dataType: 'varchar(32)' }, ui), null)
  assert.equal(formatDisplayValue('1234567', { dataType: 'point' }, ui), null)
})

test('R12：纯时间列按格式显示，date 格式保持原值', () => {
  const col = { dataType: 'time(6)' }
  assert.equal(formatDisplayValue('23:03:20.123456', col,
    resolveTableUi({}, { dateFormat: 'datetime' })), '23:03:20.123456')
  assert.equal(formatDisplayValue('23:03:20', col,
    resolveTableUi({}, { dateFormat: 'short' })), '23:03')
  assert.equal(formatDisplayValue('23:03:20', col,
    resolveTableUi({}, { dateFormat: 'date' })), null)
  assert.equal(formatDisplayValue('25:03:20', col,
    resolveTableUi({}, { dateFormat: 'short' })), null)
  // 方言类型名：DateTime64/datetimeoffset 认日期，Int64/Decimal128 认数字
  const dt = resolveTableUi({}, { dateFormat: 'date', thousands: true })
  assert.equal(formatDisplayValue('2026-12-24 23:03:20.123', { dataType: 'DateTime64(3)' }, dt), '2026-12-24')
  assert.equal(formatDisplayValue('2026-12-24 23:03:20+08:00', { dataType: 'datetimeoffset' }, dt), '2026-12-24+08:00')
  assert.equal(formatDisplayValue('1234567890123', { dataType: 'Int64' }, dt), '1,234,567,890,123')
  assert.equal(formatDisplayValue('1234567.89', { dataType: 'Decimal128(20,2)' }, dt), '1,234,567.89')
})

test('数字对齐三模式', () => {
  const col = { dataType: 'int' }
  assert.equal(resolveAlign(col, {}, resolveTableUi({})), 'left')
  assert.equal(resolveAlign(col, {}, resolveTableUi({}, { numberAlign: 'right' })), 'right')
  assert.equal(resolveAlign({ ...col, align: 'right' }, {}, resolveTableUi({}, { numberAlign: 'left' })), 'left')
})
