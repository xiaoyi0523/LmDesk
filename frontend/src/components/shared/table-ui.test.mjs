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

test('数字对齐三模式', () => {
  const col = { dataType: 'int' }
  assert.equal(resolveAlign(col, {}, resolveTableUi({})), 'left')
  assert.equal(resolveAlign(col, {}, resolveTableUi({}, { numberAlign: 'right' })), 'right')
  assert.equal(resolveAlign({ ...col, align: 'right' }, {}, resolveTableUi({}, { numberAlign: 'left' })), 'left')
})
