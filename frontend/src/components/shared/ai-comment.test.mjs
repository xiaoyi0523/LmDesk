import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  aiCommentSupported, scanMissingComments, buildAiCommentPrompt,
  parseAiCommentDrafts, parseAiCommentResponse, mockCommentDrafts,
  buildCommentStatements, normalizeCommentTarget, planAiCommentBatches,
  parseMysqlCreateTableColumns, extractCreateTableDdl, assessMysqlColumnWrite, recheckCommentDrafts,
  sqlStringLiteral, dedupCommentDrafts,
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
      { name: 'note', data_type: 'varchar(64)', nullable: true, default: "'x'", comment: '' },
      { name: 'updated_at', data_type: 'timestamp', nullable: false, comment: '',
        extra: 'DEFAULT_GENERATED on update CURRENT_TIMESTAMP' },
    ] },
    { name: 'logs', comment: '日志表', columns: [
      { name: 'id', data_type: 'bigint', comment: '主键' },
    ] },
  ],
}
const target = (over = {}) => normalizeCommentTarget({
  kind: 'mysql', database: 'shop', schema: 'shop', assetId: 'asset-1', assetName: '本地MySQL', ...over,
}).target
const mysqlDefs = {
  orders: parseMysqlCreateTableColumns(
    "CREATE TABLE `orders` (\n" +
    "  `id` bigint NOT NULL AUTO_INCREMENT,\n" +
    "  `amount` decimal(12,2) NOT NULL DEFAULT '0.00' COMMENT '金额',\n" +
    "  `note` varchar(64) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin DEFAULT 'x',\n" +
    "  `updated_at` timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,\n" +
    "  PRIMARY KEY (`id`)\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"),
  users: parseMysqlCreateTableColumns(
    "CREATE TABLE `users` (`id` bigint NOT NULL AUTO_INCREMENT COMMENT '主键', " +
    "`email` varchar(128) DEFAULT NULL, PRIMARY KEY (`id`)) ENGINE=InnoDB"),
}

test('scan 只收无注释表与无注释字段，重复表/字段去重', () => {
  const scan = scanMissingComments(schema)
  assert.equal(scan.totalTables, 3)
  assert.equal(scan.missingTables, 1)
  assert.equal(scan.missingColumns, 4)
  assert.deepEqual(scan.tables.map(t => t.name), ['users', 'orders'])
  const tableOnly = scanMissingComments(schema, { includeColumns: false })
  assert.deepEqual(tableOnly.tables.map(t => t.name), ['orders'])
  assert.equal(tableOnly.missingColumns, 0)
  const dup = scanMissingComments({ database: 'shop', tables: [
    schema.tables[1], schema.tables[1],
    { name: 'x', comment: '', columns: [
      { name: 'a', data_type: 'int', comment: '' }, { name: 'a', data_type: 'int', comment: '' }] },
    { name: 42, columns: [] }, null,
  ] })
  assert.deepEqual(dup.tables.map(t => t.name), ['orders', 'x'])
  assert.equal(dup.tables[1].columns.length, 1)
})

test('prompt 只带最少必要结构与已有表注释，要求 JSON', () => {
  const prompt = buildAiCommentPrompt(scanMissingComments(schema),
    { dialect: 'MySQL', database: 'shop', schema: 'shop' })
  assert.match(prompt, /orders/)
  assert.match(prompt, /已有注释：用户表/)
  assert.match(prompt, /只输出 JSON/)
  assert.match(prompt, /目标库\/模式：shop/)
  // 已有注释字段 amount 不进上下文（最少必要），主键保留
  assert.doesNotMatch(prompt, /amount/)
  assert.match(prompt, /id bigint PK/)
})

test('R06 严格校验：object 响应不崩、类型/长度/未知字段拒绝', () => {
  const scan = scanMissingComments(schema)
  for (const bad of [
    '{"tables":{"orders":{}}}',
    '{"tables":[{"name":"orders","columns":{"id":{}}}]}',
    '{"tables":[{"name":123,"comment":"x"}]}',
    '{"tables":[{"name":"orders","comment":123}]}',
    `{"tables":[{"name":"orders","comment":"${'长'.repeat(201)}"}]}`,
    '{"tables":[{"name":"orders","comment":"订单表","reason":"多余字段"}]}',
    '[]', 'null', '{"tables":"orders"}',
  ]) {
    const r = parseAiCommentResponse(bad, scan)
    assert.deepEqual(r.drafts, [], bad)
    assert.ok(r.errors.length > 0, bad)
  }
  assert.deepEqual(parseAiCommentDrafts('没有 JSON', scan), [])
  assert.deepEqual(parseAiCommentDrafts('{坏了', scan), [])
})

test('parse 丢弃编造表字段与已有注释项，重复表/字段去重先到为准', () => {
  const scan = scanMissingComments(schema)
  const text = '好的：```json\n{"tables":[' +
    '{"name":"orders","comment":"订单表","columns":[{"name":"id","comment":"主键ID"},{"name":"id","comment":"重复"},{"name":"ghost","comment":"x"},{"name":"amount","comment":"不应覆盖"}]},' +
    '{"name":"orders","comment":"重复表注释","columns":[{"name":"note","comment":"备注"}]},' +
    '{"name":"users","comment":"不应覆盖","columns":[{"name":"email","comment":"邮箱"}]},' +
    '{"name":"ghost_table","comment":"编造"}]}\n```'
  const drafts = parseAiCommentDrafts(text, scan)
  assert.deepEqual(drafts.map(d => d.key), ['t:orders', 'c:orders.id', 'c:orders.note', 'c:users.email'])
  assert.equal(drafts[0].comment, '订单表')
  assert.ok(drafts.every(d => d.checked))
  assert.equal(dedupCommentDrafts([...drafts, ...drafts]).length, drafts.length)
})

test('R06 分批：1000 表按 context 预算分批，每批不超限', () => {
  const big = { database: 'shop', tables: Array.from({ length: 1000 }, (_, i) => ({
    name: `table_${i}`, comment: '',
    columns: Array.from({ length: 40 }, (_, j) => ({
      name: `col_${j}`, data_type: 'varchar(255)', comment: '',
    })),
  })) }
  const scan = scanMissingComments(big)
  const batches = planAiCommentBatches(scan, { dialect: 'MySQL', database: 'shop', schema: 'shop' })
  assert.ok(batches.length > 1, `应分批，实际 ${batches.length}`)
  for (const b of batches) {
    assert.ok(b.chars <= 24000, `批 ${b.index} 超预算 ${b.chars}`)
    assert.ok(b.tables.length <= 40)
    assert.match(b.prompt, new RegExp(`第 ${b.index + 1}/${batches.length} 批`))
  }
  const covered = new Set(batches.flatMap(b => b.tables.map(t => t.name)))
  assert.equal(covered.size, 1000)
})

test('mock 草稿覆盖全部缺失项', () => {
  const drafts = mockCommentDrafts(scanMissingComments(schema))
  assert.deepEqual(drafts.map(d => d.key),
    ['c:users.email', 't:orders', 'c:orders.id', 'c:orders.note', 'c:orders.updated_at'])
})

test('R07 目标锁定：无 scope/无资产身份不生成未限定表名', () => {
  const scan = scanMissingComments(schema)
  const d = [{ key: 't:orders', table: 'orders', column: null, comment: '订单表', checked: true }]
  for (const bad of [
    { kind: 'mysql', assetId: 'a1' },
    { kind: 'mysql', database: 'shop' },
    { kind: 'postgres', database: 'shop', assetId: 'a1' },
    { kind: 'postgres', schema: 'public', assetId: 'a1' },
    { kind: 'sql_server', schema: 'dbo', assetId: 'a1' },
    { kind: 'duckdb', schema: 'main', assetId: 'a1' },
    { kind: 'mongo', database: 'shop', schema: 'shop', assetId: 'a1' },
    {},
  ]) {
    const r = buildCommentStatements(bad, d, scan)
    assert.deepEqual(r.statements, [], JSON.stringify(bad))
    assert.equal(r.rejected.length, 1)
    assert.match(r.rejected[0].reason, /目标未锁定|不支持/)
  }
  assert.equal(normalizeCommentTarget({ kind: 'mysql', database: 'shop', assetId: 'a1' }).ok, true)
})

test('方言语句：表注释全限定 + 差异与风险', () => {
  const scan = scanMissingComments(schema)
  const d = [{ key: 't:orders', table: 'orders', column: null, comment: "订单'表", checked: true }]
  const my = buildCommentStatements(target(), d, scan).statements[0]
  assert.equal(my.sql, "ALTER TABLE `shop`.`orders` COMMENT = '订单''表';")
  assert.equal(my.before, '')
  assert.equal(my.after, "订单'表")
  assert.match(my.risk, /元数据锁/)
  assert.equal(buildCommentStatements(
    target({ kind: 'postgres', database: 'appdb', schema: 'public' }), d, scan).statements[0].sql,
    `COMMENT ON TABLE "public"."orders" IS '订单''表';`)
  assert.equal(buildCommentStatements(
    target({ kind: 'clickhouse' }), d, scan).statements[0].sql,
    "ALTER TABLE `shop`.`orders` MODIFY COMMENT '订单\\'表';")
  assert.equal(buildCommentStatements(
    target({ kind: 'duckdb', database: 'analytics', schema: 'main' }), d, scan).statements[0].sql,
    `COMMENT ON TABLE "analytics"."main"."orders" IS '订单''表';`)
  const ss = buildCommentStatements(
    target({ kind: 'sql_server', database: 'erp', schema: 'dbo' }), d, scan).statements[0].sql
  assert.match(ss, /sp_updateextendedproperty/)
  assert.match(ss, /sp_addextendedproperty/)
  assert.match(ss, /@level0name = N'dbo'/)
  assert.match(ss, /@level1name = N'orders'/)
})

test('R07 字符串引用按 SQL mode 编码', () => {
  assert.equal(sqlStringLiteral('mysql', "a'b\\c", ''), "'a\\'b\\\\c'")
  assert.equal(sqlStringLiteral('mysql', "a'b\\c", 'NO_BACKSLASH_ESCAPES,STRICT_ALL_TABLES'),
    "'a''b\\c'")
  // 未知 mode：反斜杠双写 + 引号双写，两种模式都不破串
  assert.equal(sqlStringLiteral('mysql', "a'b\\c", null), "'a''b\\\\c'")
  assert.equal(sqlStringLiteral('postgres', "a'b\\c"), "'a''b\\c'")
})

test('R05 MySQL 字段：无完整定义拒绝写字段（含 ON UPDATE 列），表注释仍可写', () => {
  const scan = scanMissingComments(schema)
  const drafts = [
    { key: 't:orders', table: 'orders', column: null, comment: '订单表', checked: true },
    { key: 'c:orders.updated_at', table: 'orders', column: 'updated_at', comment: '更新时间', checked: true },
    { key: 'c:orders.id', table: 'orders', column: 'id', comment: '主键ID', checked: true },
  ]
  const r = buildCommentStatements(target(), drafts, scan)
  assert.deepEqual(r.statements.map(s => s.key), ['t:orders'])
  assert.deepEqual(r.rejected.map(s => s.key), ['c:orders.updated_at', 'c:orders.id'])
  assert.match(r.rejected[0].reason, /ON UPDATE/)
  assert.match(r.rejected[0].reason, /拒绝写字段/)
  assert.ok(!JSON.stringify(r).includes('varchar(255)'), '不得默认 varchar(255) 拼定义')
})

test('R05 MySQL 字段：SHOW CREATE 原样定义只换 COMMENT，属性全保留', () => {
  const scan = scanMissingComments(schema)
  const drafts = [
    { key: 'c:orders.id', table: 'orders', column: 'id', comment: '主键ID', checked: true },
    { key: 'c:orders.note', table: 'orders', column: 'note', comment: '备注', checked: true },
    { key: 'c:orders.updated_at', table: 'orders', column: 'updated_at', comment: '更新时间', checked: true },
    { key: 'c:users.email', table: 'users', column: 'email', comment: '邮箱', checked: true },
  ]
  const r = buildCommentStatements(target(), drafts, scan, { definitions: mysqlDefs })
  assert.deepEqual(r.rejected, [])
  assert.equal(r.statements[0].sql,
    "ALTER TABLE `shop`.`orders` MODIFY COLUMN `id` bigint NOT NULL AUTO_INCREMENT COMMENT '主键ID';")
  assert.match(r.statements[1].sql, /CHARACTER SET utf8mb4 COLLATE utf8mb4_bin/)
  assert.match(r.statements[2].sql, /ON UPDATE CURRENT_TIMESTAMP COMMENT '更新时间'/)
  assert.match(r.statements[2].risk, /表重建/)
  // 生成列/不可见列原样保留
  const defs = parseMysqlCreateTableColumns(
    "CREATE TABLE `t` (`a` int DEFAULT NULL, " +
    "`b` int GENERATED ALWAYS AS (`a` + 1) STORED, `c` varchar(8) INVISIBLE, " +
    "`d` enum('x,y','z') DEFAULT 'x,y' COMMENT '旧', PRIMARY KEY (`a`)) ENGINE=InnoDB")
  assert.match(defs.b.baseDefinition, /GENERATED ALWAYS AS \(`a` \+ 1\) STORED/)
  assert.match(defs.c.baseDefinition, /INVISIBLE/)
  assert.equal(defs.d.originalComment, '旧')
  assert.doesNotMatch(defs.d.baseDefinition, /COMMENT/)
  assert.equal(assessMysqlColumnWrite({ name: 'b' }, defs.b).writable, true)
  assert.equal(assessMysqlColumnWrite({ name: 'b', extra: 'STORED GENERATED' }, null).writable, false)
})

test('字段注释其他方言 + 重复草稿去重回显', () => {
  const scan = scanMissingComments(schema)
  const drafts = [
    { key: 'c:users.email', table: 'users', column: 'email', comment: '邮箱', checked: true },
    { key: 'c:users.email', table: 'users', column: 'email', comment: '重复邮箱', checked: true },
  ]
  const pg = buildCommentStatements(
    target({ kind: 'postgres', database: 'appdb', schema: 'public' }), drafts, scan)
  assert.equal(pg.statements.length, 1)
  assert.equal(pg.statements[0].sql, `COMMENT ON COLUMN "public"."users"."email" IS '邮箱';`)
  assert.equal(pg.rejected.length, 1)
  assert.match(pg.rejected[0].reason, /重复/)
  assert.equal(buildCommentStatements(target({ kind: 'clickhouse' }), drafts, scan).statements[0].sql,
    "ALTER TABLE `shop`.`users` COMMENT COLUMN `email` '邮箱';")
  const ss = buildCommentStatements(
    target({ kind: 'sql_server', database: 'erp', schema: 'dbo' }), drafts, scan).statements[0].sql
  assert.match(ss, /@level2type = N'COLUMN', @level2name = N'email'/)
})

test('R06 写入前复核：原注释被补/目标消失/定义变更冲突跳过', () => {
  const drafts = [
    { key: 't:orders', table: 'orders', column: null, comment: '订单表', checked: true },
    { key: 'c:orders.id', table: 'orders', column: 'id', comment: '主键ID', checked: true },
    { key: 'c:users.email', table: 'users', column: 'email', comment: '邮箱', checked: true },
  ]
  const fresh = { database: 'shop', tables: [
    { name: 'orders', comment: '别人补的', columns: [
      { name: 'id', data_type: 'bigint', comment: '' }] },
    { name: 'users', comment: '用户表', columns: [
      { name: 'email', data_type: 'varchar(128)', comment: '已有邮箱注释' }] },
  ] }
  const r = recheckCommentDrafts(drafts, fresh, {
    kind: 'mysql', previewDefinitions: mysqlDefs, freshDefinitions: mysqlDefs,
  })
  assert.deepEqual(r.ready.map(d => d.key), ['c:orders.id'])
  assert.deepEqual(r.conflicts.map(c => c.key), ['t:orders', 'c:users.email'])
  assert.equal(r.conflicts[0].current, '别人补的')
  // 定义变更冲突
  const changed = { orders: { id: { baseDefinition: '`id` bigint NOT NULL' } } }
  const r2 = recheckCommentDrafts([drafts[1]],
    { tables: [{ name: 'orders', comment: '', columns: [{ name: 'id', comment: '' }] }] },
    { kind: 'mysql', previewDefinitions: mysqlDefs, freshDefinitions: changed })
  assert.equal(r2.ready.length, 0)
  assert.match(r2.conflicts[0].reason, /列定义.*变更/)
  // 目标消失
  const r3 = recheckCommentDrafts(drafts, { tables: [] }, { kind: 'mysql' })
  assert.equal(r3.conflicts.length, 3)
})

test('不支持的方言与空注释不生成语句', () => {
  assert.equal(aiCommentSupported('mysql'), true)
  assert.equal(aiCommentSupported('mongo'), false)
  assert.equal(aiCommentSupported('sqlite'), false)
  const scan = scanMissingComments(schema)
  const r = buildCommentStatements(target(), [
    { key: 't:orders', table: 'orders', column: null, comment: '  ', checked: true },
    { key: 't:users', table: 'users', column: null, comment: '覆盖已有', checked: true },
  ], scan)
  assert.deepEqual(r.statements, [])
  assert.equal(r.rejected.length, 2)
})

test('extractCreateTableDdl 全扫结果形态，不认固定下标', () => {
  const ddl = "CREATE TABLE `feature_flags` (`id` bigint NOT NULL AUTO_INCREMENT, " +
    "`flag_key` varchar(128) NOT NULL, PRIMARY KEY (`id`)) ENGINE=InnoDB"
  // 标准形态
  assert.equal(extractCreateTableDdl(
    [{ columns: ['Table', 'Create Table'], rows: [['feature_flags', ddl]] }]), ddl)
  // 前置 SET 结果未剔除时第二结果集才是 DDL
  assert.equal(extractCreateTableDdl(
    [{ columns: [], rows: [], affected: 0 },
     { columns: ['Table', 'Create Table'], rows: [['feature_flags', ddl]] }]), ddl)
  // 行以对象形态回来
  assert.equal(extractCreateTableDdl(
    [{ rows: [{ Table: 'feature_flags', 'Create Table': ddl }] }]), ddl)
  // 文本列按字节返回（base64: 前缀）
  const b64 = 'base64:' + Buffer.from(ddl, 'utf8').toString('base64')
  assert.equal(extractCreateTableDdl([{ rows: [['feature_flags', b64]] }]), ddl)
  // 空/无关结果返回空串，调用方据此重试并回显原因
  assert.equal(extractCreateTableDdl([]), '')
  assert.equal(extractCreateTableDdl([{ rows: [['feature_flags', '']] }]), '')
  assert.equal(extractCreateTableDdl(null), '')
  // 提取后能解析出列定义，字段注释可写（93 条被拒回归）
  const cols = parseMysqlCreateTableColumns(extractCreateTableDdl(
    [{ rows: [], affected: 0 }, { rows: [['feature_flags', ddl]] }]))
  assert.equal(assessMysqlColumnWrite({ name: 'id' }, cols.id).writable, true)
  assert.equal(assessMysqlColumnWrite({ name: 'flag_key' }, cols.flag_key).writable, true)
})
