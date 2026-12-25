import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  buildSchemaIndex, formatSchemaIndex, getSchemaIndex, clearSchemaIndexCache,
} from './schema-index.js'

const res = {
  database: 'shop',
  tables: [
    {
      name: 'orders',
      columns: [
        { name: 'id', data_type: 'bigint', primary_key: true },
        { name: 'user_id', data_type: 'bigint' },
        { name: 'status', data_type: 'tinyint' },
      ],
      foreign_keys: [{ columns: ['user_id'], ref_table: 'users', ref_columns: ['id'] }],
    },
    ...Array.from({ length: 60 }, (_, i) => ({
      name: `t${i}`,
      columns: Array.from({ length: 20 }, (_, j) => ({ name: `c${j}`, data_type: 'varchar(255)' })),
      foreign_keys: [],
    })),
  ],
}

test('索引紧凑格式：聚焦表全列展开，其余超限只列名', () => {
  const index = buildSchemaIndex(res)
  const text = formatSchemaIndex(index, { dialect: 'mysql', focusText: 'orders 慢查询', maxChars: 800 })
  assert.match(text, /共 61 张表/)
  assert.match(text, /orders\(id bigint PK, user_id bigint, status tinyint\) FK user_id->users\.id/)
  assert.match(text, /其余表（仅列名/)
  assert.ok(text.length < 1600, `len=${text.length}`)
})

test('索引缓存：TTL 内不重拉', async () => {
  clearSchemaIndexCache()
  let calls = 0
  const loader = async () => { calls++; return res }
  const a = await getSchemaIndex('a1:shop', loader, 1000)
  const b = await getSchemaIndex('a1:shop', loader, 2000)
  assert.equal(calls, 1)
  assert.equal(a.cached, false)
  assert.equal(b.cached, true)
  const c = await getSchemaIndex('a1:shop', loader, 1000 + 11 * 60 * 1000)
  assert.equal(calls, 2)
  assert.equal(c.cached, false)
})
