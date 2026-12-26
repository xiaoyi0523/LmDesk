import { test } from 'node:test'
import assert from 'node:assert/strict'
import { extractQueryParams, bindQueryParams, paramLiteral } from './query-params.js'
import { compareResults, inferKeyColumn } from './result-compare.js'
import { estimateResultBytes, formatBytes, csvChunks, jsonChunks } from './result-export.js'

test('参数识别：:name/? 去重，跳过字符串/注释/::转换', () => {
  const sql = "SELECT ':x', a::int FROM t WHERE id=:id AND n=? AND m=:id -- :no\n/* ? */ AND k=?"
  const defs = extractQueryParams(sql)
  assert.deepEqual(defs.map((d) => d.key), [':id', '?1', '?2'])
  assert.equal(defs[0].occurrences, 2)
})

test('参数替换：文本引号转义、数字校验、日期/布尔、预览即执行', () => {
  const sql = 'SELECT * FROM t WHERE name=:name AND age>? AND d>=:d AND ok=:ok'
  const { sql: bound } = bindQueryParams(sql, {
    ':name': { value: "O'Brien", type: 'text' },
    '?1': { value: '18', type: 'number' },
    ':d': { value: '2026-12-01', type: 'date' },
    ':ok': { value: 'true', type: 'boolean' },
  })
  assert.equal(bound, "SELECT * FROM t WHERE name='O''Brien' AND age>18 AND d>='2026-12-01' AND ok=TRUE")
  assert.throws(() => bindQueryParams('SELECT :n', { ':n': { value: '1; DROP', type: 'number' } }), /参数 :n/)
  assert.throws(() => bindQueryParams('SELECT :n', {}), /参数未填写/)
  assert.equal(paramLiteral({ value: 'a\\b', type: 'text' }, 'mysql'), "'a\\\\b'")
  assert.equal(bindQueryParams('SELECT 1', {}).sql, 'SELECT 1')
})

test('结果对比：主键对齐的增删改与列差异', () => {
  const a = { columns: ['id', 'name', 'old'], rows: [[1, '甲', 'x'], [2, '乙', 'y'], [3, '丙', 'z']] }
  const b = { columns: ['id', 'name', 'new'], rows: [[1, '甲', 'n'], [2, '乙改', 'n'], [4, '丁', 'n']] }
  assert.equal(inferKeyColumn(a, b), 'id')
  const d = compareResults(a, b)
  assert.equal(d.mode, 'key')
  assert.deepEqual(d.columns.onlyA, ['old'])
  assert.deepEqual(d.columns.onlyB, ['new'])
  assert.equal(d.changed.length, 1)
  assert.deepEqual(d.changed[0].cells, [{ column: 'name', a: '乙', b: '乙改' }])
  assert.equal(d.added[0].key, '4')
  assert.equal(d.removed[0].key, '3')
  assert.equal(d.unchanged, 1)
})

test('结果对比：无主键按行序并标注', () => {
  const a = { columns: ['name'], rows: [['甲'], ['乙']] }
  const b = { columns: ['name'], rows: [['甲'], ['丙'], ['丁']] }
  const d = compareResults(a, b)
  assert.equal(d.mode, 'row-order')
  assert.equal(d.changed.length, 1)
  assert.equal(d.added.length, 1)
  assert.equal(d.rowCounts.delta, 1)
})

test('超大结果：内存估算与分片导出拼接正确', () => {
  const r = { columns: ['id', 'name'], rows: Array.from({ length: 2500 }, (_, i) => [i, 'n' + i]) }
  assert.ok(estimateResultBytes(r) > 2500 * 30)
  assert.equal(formatBytes(1536), '1.5 KB')
  const csv = [...csvChunks(r, 1000)]
  assert.equal(csv.length, 4) // 表头 + 3 片
  assert.ok(csv.join('').includes('2499,n2499'))
  const parsed = JSON.parse([...jsonChunks(r, 1000)].join(''))
  assert.equal(parsed.length, 2500)
  assert.deepEqual(parsed[2499], { id: 2499, name: 'n2499' })
  assert.deepEqual(JSON.parse([...jsonChunks({ columns: ['a'], rows: [] })].join('')), [])
})
