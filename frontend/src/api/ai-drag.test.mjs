import { test } from 'node:test'
import assert from 'node:assert/strict'
import { dragPayloadFromRow, dragRefKey, queueAiDrop, takeQueuedAiDrops } from './ai-drag.js'

const mysql = { id: 1, name: '订单库 MySQL', type: 'MySQL' }
const redis = { id: 3, name: '缓存 Redis', type: 'Redis' }
const docker = { id: 5, name: '容器主机 Docker', type: 'Docker' }
const ssh = { id: 4, name: '应用服务器 SSH', type: 'SSH' }

test('连接行按类型分引用类别', () => {
  assert.equal(dragPayloadFromRow({ kind: 'asset' }, mysql).kind, 'connection')
  assert.equal(dragPayloadFromRow({ kind: 'asset' }, ssh).kind, 'terminal')
  assert.equal(dragPayloadFromRow({ kind: 'asset' }, redis).kind, 'redis')
  assert.equal(dragPayloadFromRow({ kind: 'asset' }, docker).kind, 'docker')
})

test('数据库与数据表带 selection', () => {
  const db = dragPayloadFromRow({ kind: 'db', db: 'order_db' }, mysql)
  assert.deepEqual(db.selection, { db: 'order_db' })
  const tbl = dragPayloadFromRow(
    { kind: 'obj', db: 'order_db', cat: '表', name: 'orders', objKind: 'table' }, mysql)
  assert.equal(tbl.kind, 'table')
  assert.deepEqual(tbl.selection, { db: 'order_db', table: 'orders', obj_kind: 'table' })
  assert.equal(tbl.asset_id, '1')
})

test('tnode: 通用库表 / Redis 库 / Docker 容器', () => {
  const tbl = dragPayloadFromRow({ kind: 'tnode', label: 'users',
    nav: { db: 'app', schema: 'public', cat: '表', table: 'users', objKind: 'table' } },
    { id: 2, name: '用户中心 PostgreSQL', type: 'PostgreSQL' })
  assert.deepEqual(tbl.selection,
    { db: 'app', schema: 'public', table: 'users', obj_kind: 'table' })
  const rdb = dragPayloadFromRow({ kind: 'tnode', label: 'db0', nav: { redisDb: 0 } }, redis)
  assert.equal(rdb.kind, 'redis-db')
  assert.deepEqual(rdb.selection, { db: 'db0', redis_db: '0' })
  const cont = dragPayloadFromRow({ kind: 'tnode', label: 'api',
    nav: { dockerContainer: 'abc123' } }, docker)
  assert.equal(cont.kind, 'container')
  assert.deepEqual(cont.selection, { container_id: 'abc123' })
})

test('分组与加载行不可拖，去重键稳定，排队可取走', () => {
  assert.equal(dragPayloadFromRow({ kind: 'group', name: '生产环境' }, mysql), null)
  assert.equal(dragPayloadFromRow({ kind: 'tnode', key: 'loading:x', label: '加载中…' }, mysql), null)
  const a = dragPayloadFromRow({ kind: 'obj', db: 'd', name: 't', objKind: 'table' }, mysql)
  const b = dragPayloadFromRow({ kind: 'obj', db: 'd', name: 't', objKind: 'table' }, mysql)
  assert.equal(dragRefKey(a), dragRefKey(b))
  queueAiDrop(a)
  assert.deepEqual(takeQueuedAiDrops(), [a])
  assert.deepEqual(takeQueuedAiDrops(), [])
})
