import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseMongosh } from './mongo-query.js'
import { planSavedQueryMigration, verifySavedQueryMigration } from './saved-query-migration.js'

// 审计 P1-3：内置默认示例必须能解析（原 .sort() 偏移 bug）
test('Mongo 内置默认示例', () => {
  const q = parseMongosh('db.users.find({ age: { $gte: 18 } }).sort({ created_at: -1 }).limit(100)')
  assert.equal(q.coll, 'users')
  assert.equal(q.method, 'find')
  assert.deepEqual(q.arg, { age: { $gte: 18 } })
  assert.deepEqual(q.sort, { created_at: -1 })
  assert.equal(q.limit, 100)
  assert.equal(q.skip, 0)
  assert.equal(q.pipeline, null)
})

test('Mongo 链式任意顺序组合', () => {
  const a = parseMongosh('db.users.find({}).limit(10).skip(20).sort({ name: 1 })')
  assert.deepEqual(a.sort, { name: 1 })
  assert.equal(a.skip, 20)
  assert.equal(a.limit, 10)
  // skip 走等价管道：$match(空省略)/$sort/$skip/$limit 顺序正确
  assert.deepEqual(a.pipeline, [{ $sort: { name: 1 } }, { $skip: 20 }, { $limit: 10 }])
  const b = parseMongosh("db.orders.find({ status: 'paid' }).skip(5)")
  assert.deepEqual(b.pipeline, [{ $match: { status: 'paid' } }, { $skip: 5 }, { $limit: 50 }])
  const c = parseMongosh('db.users.find()')
  assert.deepEqual(c.arg, {})
  assert.equal(c.limit, 50)
  // 重复链式以最后一次为准
  assert.equal(parseMongosh('db.users.find({}).limit(10).limit(3)').limit, 3)
})

test('Mongo aggregate 与链式追加阶段', () => {
  const q = parseMongosh('db.users.aggregate([{ $match: { age: { $gte: 18 } } }, { $group: { _id: "$city" } }]).sort({ _id: 1 }).limit(5)')
  assert.equal(q.method, 'aggregate')
  assert.deepEqual(q.pipeline, [
    { $match: { age: { $gte: 18 } } }, { $group: { _id: '$city' } },
    { $sort: { _id: 1 } }, { $limit: 5 },
  ])
  // 无链式 limit 时不擅自加限量
  assert.deepEqual(parseMongosh('db.users.aggregate([])').pipeline, [])
})

test('Mongo 投影与 limit(0) 走管道', () => {
  const q = parseMongosh('db.users.find({ age: 18 }, { name: 1, _id: 0 }).limit(0)')
  assert.deepEqual(q.projection, { name: 1, _id: 0 })
  assert.deepEqual(q.pipeline, [{ $match: { age: 18 } }, { $project: { name: 1, _id: 0 } }])
})

test('Mongo 宽松字面量：单引号/正则/嵌套字符串括号', () => {
  const q = parseMongosh("db.users.find({ name: /a(b/i, note: 'x)y', tags: ['a', \"b\"] })")
  assert.deepEqual(q.arg, { name: { $regex: 'a(b', $options: 'i' }, note: 'x)y', tags: ['a', 'b'] })
  const g = parseMongosh('db.getCollection("my coll").find({})')
  assert.equal(g.coll, 'my coll')
})

test('Mongo 不支持操作明确报错', () => {
  assert.throws(() => parseMongosh('db.users.find({}).count()'), /暂不支持 \.count\(\)/)
  assert.throws(() => parseMongosh('db.users.find({}).explain("executionStats")'), /暂不支持 \.explain\(\)/)
  assert.throws(() => parseMongosh('db.users.updateOne({}, {})'), /仅支持/)
  assert.throws(() => parseMongosh('db.users.find({}).limit(-1)'), /非负整数/)
  assert.throws(() => parseMongosh('db.users.find({}).skip(1.5)'), /非负整数/)
  assert.throws(() => parseMongosh('db.users.find({ _id: ObjectId("abc") })'), /ObjectId/)
  assert.throws(() => parseMongosh('db.users.find({}) garbage'), /尾部无法解析/)
  assert.throws(() => parseMongosh('SELECT * FROM users'), /仅支持/)
})

// 审计 P1-8：迁移同名不同内容保留冲突副本，核验无丢失才删旧
const CAT = 'saved-query:asset-1'

test('迁移：同名不同内容保留冲突副本', () => {
  const legacy = [
    { name: '查用户', stmt: 'SELECT 1' },
    { name: '查订单', stmt: 'SELECT 2' },
  ]
  const snippets = [{ name: '查用户', category: CAT, sql: 'SELECT 旧' }]
  const plan = planSavedQueryMigration(legacy, snippets, CAT)
  assert.deepEqual(plan.toSave, [
    { name: '查用户（迁移冲突）', sql: 'SELECT 1' },
    { name: '查订单', sql: 'SELECT 2' },
  ])
  assert.deepEqual(plan.conflicts, [{ from: '查用户', to: '查用户（迁移冲突）' }])
  const after = [...snippets, ...plan.toSave.map((x) => ({ ...x, category: CAT }))]
  assert.deepEqual(verifySavedQueryMigration(plan.expected, after, CAT), [])
})

test('迁移：同名同内容幂等、连接隔离、旧数据内部重名', () => {
  const snippets = [
    { name: 'A', category: CAT, sql: 'SELECT 1' },
    { name: 'B', category: 'saved-query:other', sql: 'SELECT 9' },
  ]
  const legacy = [
    { name: 'A', stmt: 'SELECT 1' }, // 已迁移
    { name: 'B', stmt: 'SELECT 2' }, // 别的连接同名不算冲突
    { name: 'B', stmt: 'SELECT 3' }, // 旧数据内部同名不同内容
  ]
  const plan = planSavedQueryMigration(legacy, snippets, CAT)
  assert.deepEqual(plan.toSave, [
    { name: 'B', sql: 'SELECT 2' },
    { name: 'B（迁移冲突）', sql: 'SELECT 3' },
  ])
  // 重跑（已落库）不再重复建
  const after = [...snippets, ...plan.toSave.map((x) => ({ ...x, category: CAT }))]
  assert.deepEqual(planSavedQueryMigration(legacy, after, CAT).toSave, [])
})

test('迁移核验：缺失/内容不符/串连接都报缺失', () => {
  const expected = [{ name: 'A', sql: 'SELECT 1' }]
  assert.equal(verifySavedQueryMigration(expected, [], CAT).length, 1)
  assert.equal(verifySavedQueryMigration(expected,
    [{ name: 'A', category: CAT, sql: 'SELECT 2' }], CAT).length, 1)
  assert.equal(verifySavedQueryMigration(expected,
    [{ name: 'A', category: 'saved-query:other', sql: 'SELECT 1' }], CAT).length, 1)
  assert.deepEqual(verifySavedQueryMigration(expected,
    [{ name: 'A', category: CAT, sql: 'SELECT 1' }], CAT), [])
})
