import { test } from 'node:test'
import assert from 'node:assert/strict'
import { rowIdsFor, pendingKey, parsePendingKey, findRowIndex }
  from './table-draft.js'

const cols = ['id', 'name']
const rows = [[1, 'a'], [2, 'b'], [3, 'c']]

test('R09 稳定行 ID：刷新后行序变化仍绑原行，不绑同下标的另一行', () => {
  const ids = rowIdsFor(cols, rows)
  const key = pendingKey(ids[1], 1)
  // 刷新后第一行被删，[2,'b'] 从下标 1 移到 0
  const refreshed = [[2, 'b'], [3, 'c']]
  const pk = parsePendingKey(key)
  assert.equal(findRowIndex(cols, refreshed, pk.rowId), 0)
  assert.equal(refreshed[findRowIndex(cols, refreshed, pk.rowId)][0], 2)
})

test('R09 原行被他人改动后 ID 不重绑（草稿保留为未绑定）', () => {
  const ids = rowIdsFor(cols, rows)
  const changed = [[1, 'a'], [2, 'b-changed'], [3, 'c']]
  assert.equal(findRowIndex(cols, changed, ids[1]), -1)
})

test('R09 同内容行按出现序区分；换列不重绑；类型敏感', () => {
  const dup = rowIdsFor(cols, [[1, 'a'], [1, 'a']])
  assert.notEqual(dup[0], dup[1])
  assert.equal(findRowIndex(cols, [[1, 'a']], dup[0]), 0)
  assert.equal(findRowIndex(['id', 'title'], rows, rowIdsFor(cols, rows)[0]), -1)
  assert.notEqual(rowIdsFor(cols, [[1, 'a']])[0], rowIdsFor(cols, [['1', 'a']])[0])
  assert.notEqual(rowIdsFor(cols, [[null, 'a']])[0], rowIdsFor(cols, [['', 'a']])[0])
  // bigint 标签与普通数字/字符串区分
  assert.notEqual(rowIdsFor(cols, [[{ $lm_bigint: '9007199254740993' }, 'a']])[0],
    rowIdsFor(cols, [[9007199254740992, 'a']])[0])
})
