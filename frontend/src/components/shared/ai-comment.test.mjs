import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  aiCommentSupported, scanMissingComments, buildAiCommentPrompt,
  parseAiCommentDrafts, mockCommentDrafts, buildCommentStatements,
} from './ai-comment.js'

const schema = {
  database: 'shop',
  tables: [
    { name: 'users', comment: '用户表', columns: [
      { name: 'id', data_type: 'bigint', nullable: false, primary_key: true, auto_increment: true, comment: '主键' },
      { name: 'email', data_type: 'varchar(128)', nullable: true, comment: '' },
    ] },
    { name: 'orders', comment: '', columns: [
      { name: 'id', data_type: 'bigint', nullable: false, primary_key: true, auto_increment: true, comment: null },
      { name: 'amount', data_type: 'decimal(12,2)', nullable: false, default: '0.00', comment: '金额' },
      { name: 'note', data_type: "varchar(64)", nullable: true, default: "'x'", comment: '' },
    ] },
    { name: 'logs', comment: '日志表', columns: [
      { name: 'id', data_type: 'bigint', comment: '主键' },
    ] },
  ],
}

test('scan 只收无注释表与无注释字段', () => {
  const scan = scanMissingComments(schema)
  assert.equal(scan.totalTables, 3)
  assert.equal(scan.missingTables, 1)
  assert.equal(scan.missingColumns, 3)
  assert.deepEqual(scan.tables.map(t => t.name), ['users', 'orders'])
  const tableOnly = scanMissingComments(schema, { includeColumns: false })
  assert.deepEqual(tableOnly.tables.map(t => t.name), ['orders'])
  assert.equal(tableOnly.missingColumns, 0)
})

test('prompt 只带结构与已有注释，要求 JSON', () => {
  const prompt = buildAiCommentPrompt(scanMissingComments(schema), { dialect: 'MySQL', database: 'shop' })
  assert.match(prompt, /orders/)
  assert.match(prompt, /已有注释：用户表/)
  assert.match(prompt, /只输出 JSON/)
})

test('parse 丢弃编造表字段与已有注释项', () => {
  const scan = scanMissingComments(schema)
  const text = '好的：```json\n{"tables":[' +
    '{"name":"orders","comment":"订单表","columns":[{"name":"id","comment":"主键ID"},{"name":"ghost","comment":"x"},{"name":"amount","comment":"不应覆盖"}]},' +
    '{"name":"users","comment":"不应覆盖","columns":[{"name":"email","comment":"邮箱"}]},' +
    '{"name":"ghost_table","comment":"编造"}]}\n```'
  const drafts = parseAiCommentDrafts(text, scan)
  assert.deepEqual(drafts.map(d => d.key), ['t:orders', 'c:orders.id', 'c:users.email'])
  assert.ok(drafts.every(d => d.checked))
  assert.deepEqual(parseAiCommentDrafts('没有 JSON', scan), [])
  assert.deepEqual(parseAiCommentDrafts('{坏了', scan), [])
})

test('mock 草稿覆盖全部缺失项', () => {
  const drafts = mockCommentDrafts(scanMissingComments(schema))
  assert.deepEqual(drafts.map(d => d.key), ['c:users.email', 't:orders', 'c:orders.id', 'c:orders.note'])
})

test('方言语句：表注释', () => {
  const scan = scanMissingComments(schema)
  const d = [{ key: 't:orders', table: 'orders', column: null, comment: "订单'表", checked: true }]
  assert.equal(buildCommentStatements('mysql', 'shop', d, scan)[0].sql,
    "ALTER TABLE `shop`.`orders` COMMENT = '订单\\'表';")
  assert.equal(buildCommentStatements('postgres', 'public', d, scan)[0].sql,
    `COMMENT ON TABLE "public"."orders" IS '订单''表';`)
  assert.equal(buildCommentStatements('clickhouse', 'shop', d, scan)[0].sql,
    "ALTER TABLE `shop`.`orders` MODIFY COMMENT '订单\\'表';")
  const ss = buildCommentStatements('sql_server', 'dbo', d, scan)[0].sql
  assert.match(ss, /sp_updateextendedproperty/)
  assert.match(ss, /sp_addextendedproperty/)
  assert.match(ss, /@level1name = N'orders'/)
})

test('方言语句：字段注释与 MySQL 列定义还原', () => {
  const scan = scanMissingComments(schema)
  const drafts = [
    { key: 'c:orders.id', table: 'orders', column: 'id', comment: '主键ID', checked: true },
    { key: 'c:orders.note', table: 'orders', column: 'note', comment: '备注', checked: true },
    { key: 'c:users.email', table: 'users', column: 'email', comment: '邮箱', checked: true },
  ]
  const mysql = buildCommentStatements('mysql', 'shop', drafts, scan).map(s => s.sql)
  assert.equal(mysql[0], "ALTER TABLE `shop`.`orders` MODIFY COLUMN `id` bigint NOT NULL AUTO_INCREMENT COMMENT '主键ID';")
  assert.equal(mysql[1], "ALTER TABLE `shop`.`orders` MODIFY COLUMN `note` varchar(64) NULL DEFAULT 'x' COMMENT '备注';")
  assert.equal(buildCommentStatements('postgres', 'public', drafts, scan)[2].sql,
    `COMMENT ON COLUMN "public"."users"."email" IS '邮箱';`)
  assert.equal(buildCommentStatements('clickhouse', 'shop', drafts, scan)[2].sql,
    "ALTER TABLE `shop`.`users` COMMENT COLUMN `email` '邮箱';")
  const ss = buildCommentStatements('sql_server', 'dbo', drafts, scan)[2].sql
  assert.match(ss, /@level2type = N'COLUMN', @level2name = N'email'/)
})

test('不支持的方言与空注释不生成语句', () => {
  assert.equal(aiCommentSupported('mysql'), true)
  assert.equal(aiCommentSupported('mongo'), false)
  assert.equal(aiCommentSupported('sqlite'), false)
  const scan = scanMissingComments(schema)
  assert.deepEqual(buildCommentStatements('mysql', 'shop',
    [{ key: 't:orders', table: 'orders', column: null, comment: '  ', checked: true }], scan), [])
})
