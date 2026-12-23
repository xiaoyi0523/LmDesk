// node --test src/utils/table-meta.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { fmtCount, fmtBytes, fmtMetaTime, charsetOf, tableMetaCells } from './table-meta.js'

test('行数/自增千分位，缺失显示 —', () => {
  assert.equal(fmtCount(128450), '128,450')
  assert.equal(fmtCount(0), '0')
  assert.equal(fmtCount(null), '—')
  assert.equal(fmtCount(undefined), '—')
  assert.equal(fmtCount(''), '—')
})

test('字节转 KB/MB/GB', () => {
  assert.equal(fmtBytes(0), '0 B')
  assert.equal(fmtBytes(512), '512 B')
  assert.equal(fmtBytes(65536), '64 KB')
  assert.equal(fmtBytes(50528256), '48.2 MB')
  assert.equal(fmtBytes(1073741824), '1 GB')
  assert.equal(fmtBytes(null), '—')
})

test('时间格式化到分钟', () => {
  assert.equal(fmtMetaTime('2026-12-20 09:12:00'), '2026-12-20 09:12')
  assert.equal(fmtMetaTime('2026-12-20T09:12:33'), '2026-12-20 09:12')
  assert.equal(fmtMetaTime(null), '—')
  assert.equal(fmtMetaTime(''), '—')
})

test('编码取排序规则前缀', () => {
  assert.equal(charsetOf('utf8mb4_general_ci'), 'utf8mb4')
  assert.equal(charsetOf('utf8mb4_0900_ai_ci'), 'utf8mb4')
  assert.equal(charsetOf('latin1_swedish_ci'), 'latin1')
  assert.equal(charsetOf(null), '—')
})

test('tableMetaCells 真值填充，视图空统计全 —', () => {
  const cells = tableMetaCells({
    table_rows: 982310, data_length: 404750336, index_length: 100663296,
    auto_increment: 982311, engine: 'InnoDB', collation: 'utf8mb4_general_ci',
    update_time: '2026-12-20 11:40:00', create_time: '2025-08-14 10:21:00',
  })
  assert.equal(cells.rows, '982,310')
  assert.equal(cells.data, '386 MB')
  assert.equal(cells.index, '96 MB')
  assert.equal(cells.autoInc, '982,311')
  assert.equal(cells.engine, 'InnoDB')
  assert.equal(cells.charset, 'utf8mb4')
  assert.equal(cells.updated, '2026-12-20 11:40')
  assert.equal(cells.created, '2025-08-14 10:21')
  const empty = tableMetaCells(null)
  for (const k of ['rows', 'data', 'index', 'autoInc', 'engine', 'charset', 'updated', 'created',
    'owner', 'tablespace', 'pk', 'indexes', 'fks', 'sortKey', 'docCount', 'priSize']) {
    assert.equal(empty[k], '—', k)
  }
})

test('tableMetaCells 通用字段（PG/CH/ES/Mongo 等）', () => {
  const cells = tableMetaCells({
    table_rows: 8642, data_length: 25794969, primary_size: 12897484,
    owner: 'postgres', tablespace: 'pg_default', primary_key: 'user_id, order_id',
    index_count: 3, fk_count: 1, trigger_count: 0,
    sort_key: '(user_id, created_at)', partition_key: 'toYYYYMM(created_at)',
    storage_policy: 'default', is_temporary: false, sample_fields: '_id, name',
  })
  assert.equal(cells.owner, 'postgres')
  assert.equal(cells.tablespace, 'pg_default')
  assert.equal(cells.pk, 'user_id, order_id')
  assert.equal(cells.indexes, '3')
  assert.equal(cells.indexCount, '3')
  assert.equal(cells.fks, '1')
  assert.equal(cells.triggers, '0')
  assert.equal(cells.sortKey, '(user_id, created_at)')
  assert.equal(cells.partitionKey, 'toYYYYMM(created_at)')
  assert.equal(cells.storagePolicy, 'default')
  assert.equal(cells.temp, '否')
  assert.equal(cells.docCount, '8,642')
  assert.equal(cells.estDocs, '8,642')
  assert.equal(cells.storeSize, '24.6 MB')
  assert.equal(cells.priSize, '12.3 MB')
  assert.equal(cells.sampleFields, '_id, name')
  assert.equal(tableMetaCells({ is_temporary: true }).temp, '是')
})
