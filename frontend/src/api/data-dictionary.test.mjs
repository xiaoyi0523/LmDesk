import { test } from 'node:test'
import assert from 'node:assert/strict'
import { commentCoverage, dataDictionaryMarkdown, dictionaryFileName }
  from './data-dictionary.js'

const schema = { database: 'shop', tables: [
  { name: 'orders', comment: '订单', columns: [
    { name: 'id', data_type: 'bigint', nullable: false, primary_key: true, comment: '主键' },
    { name: 'amount', data_type: 'decimal(10,2)', nullable: true, comment: '' },
    { name: 'note', data_type: 'varchar(255)', nullable: true, comment: '  ' },
  ] },
  { name: 'users', comment: '', columns: [
    { name: 'id', data_type: 'bigint', nullable: false, primary_key: true, comment: '用户ID' },
  ] },
] }

test('注释缺失率：表/字段/总体口径与逐表排序', () => {
  const cov = commentCoverage(schema)
  assert.equal(cov.tables, 2)
  assert.equal(cov.missingTables, 1)
  assert.equal(cov.tableMissingRate, 50)
  assert.equal(cov.columns, 4)
  assert.equal(cov.missingColumns, 2)
  assert.equal(cov.columnMissingRate, 50)
  assert.equal(cov.overallMissingRate, 50)
  assert.equal(cov.perTable[0].name, 'orders')
  assert.equal(cov.perTable[0].missingRate, 66.7)
  assert.equal(cov.perTable[1].tableMissing, true)
})

test('空结构不除零、不编造', () => {
  const cov = commentCoverage({})
  assert.equal(cov.overallMissingRate, 0)
  assert.match(dataDictionaryMarkdown({}), /暂无表/)
})

test('Markdown 字典含概览/缺失标记/字段类型主键，不填猜测注释', () => {
  const md = dataDictionaryMarkdown(schema,
    { assetName: '生产库', generatedAt: Date.UTC(2026, 11, 25) })
  assert.match(md, /# 数据字典 · shop/)
  assert.match(md, /连接：生产库/)
  assert.match(md, /总体注释缺失率：50%/)
  assert.match(md, /\| orders \| 订单 \| 3 \| 2 \| 66\.7% \|/)
  assert.match(md, /\| amount \| decimal\(10,2\) \| 是 \| {2}\| ⚠ 缺失 \|/)
  assert.match(md, /## users · ⚠ 缺表注释/)
  assert.match(md, /\| id \| bigint \| 否 \| 是 \| 主键 \|/)
})

test('注释含竖线/换行被转义，文件名清洗', () => {
  const md = dataDictionaryMarkdown({ database: 'a/b', tables: [
    { name: 't', comment: 'x|y\nz', columns: [] }] })
  assert.match(md, /x\\\|y z/)
  assert.equal(dictionaryFileName({ database: 'a/b c' },
    new Date(2026, 0, 5)), '数据字典-a_b_c-20260105.md')
})
