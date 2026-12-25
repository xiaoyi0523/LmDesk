import { test } from 'node:test'
import assert from 'node:assert'
import * as r from './ai-p1-rules.js'

test('fieldAdvice suggests snake name, bigint fk and index', () => {
  const res = r.fieldAdvice({ name: 'userId', data_type: 'varchar', length: 64 }, { indexes: [] })
  assert.equal(res.patch.name, 'user_id')
  assert.equal(res.patch.data_type, 'bigint')
  assert.ok(res.findings.some(f => f.text.includes('索引')))
  assert.ok(res.draft.after.includes('bigint'))
})
test('designImpact flags drop and type change, notes missing refs', () => {
  const orig = { columns: [{ name: 'id', data_type: 'bigint' }, { name: 'old', data_type: 'varchar', length: 10 }] }
  const cur = { columns: [{ name: 'id', original_name: 'id', data_type: 'int' }] }
  const f = r.designImpact(orig, cur, ['ALTER TABLE t'], []).findings
  assert.ok(f.some(x => x.level === 'bad' && x.text.includes('删除字段 old')))
  assert.ok(f.some(x => x.text.includes('引用清单')))
})
test('erTable orphan and erJoin by fk / inferred / none', () => {
  const a = { name: 'orders', columns: [{ name: 'id', primary_key: true }, { name: 'user_id' }],
    foreign_keys: [{ name: 'fk1', columns: ['user_id'], ref_table: 'users', ref_columns: ['id'] }] }
  const b = { name: 'users', columns: [{ name: 'id', primary_key: true }], foreign_keys: [] }
  assert.ok(r.erJoin(a, b, []).draft.after.includes('a.user_id = b.id'))
  const orphan = { name: 'tmp', columns: [], foreign_keys: [] }
  assert.ok(r.erTable(orphan, [orphan], []).findings.some(f => f.text.includes('孤儿表')))
  const noFk = { ...a, foreign_keys: [] }
  assert.ok(r.erJoin(noFk, b, []).findings[0].text.includes('推断'))
  assert.equal(r.erJoin(b, orphan, []).draft, undefined)
})
test('problemFix applies rule fix as draft, advice without fix', () => {
  const res = r.problemFix('SELECT * FROM t', { message: 'x', code: 'select-star',
    fix: { start: 7, end: 8, text: 'id', label: '展开' } })
  assert.equal(res.draft.after, 'SELECT id FROM t')
  const noFix = r.problemFix('SELECT a FROM t', { message: '字段不存在', code: 'unknown-column' })
  assert.ok(noFix.findings.some(f => f.text.includes('核对字段')))
})
test('depNode and gitSummary destructive detection', () => {
  const f = r.depNode('v1', [{ depth: 1, names: ['t'] }],
    [{ depth: 1, names: ['a', 'b'] }], [{ from: 'v1', ref: 'gone' }]).findings
  assert.ok(f.some(x => x.level === 'bad'))
  const g = r.gitSummary([{ path: 'a.sql', status: 'M' }], 'DROP TABLE users;')
  assert.ok(g.findings.some(x => x.level === 'bad'))
  assert.ok(g.draft.after.includes('users'))
})
test('redis/doc/file/transfer/sync rules', () => {
  assert.ok(r.redisKeyExplain({ key: 'k', type: 'hash', ttl: -1 }).findings
    .some(f => f.text.includes('TTL')))
  assert.ok(r.bigKeyRow({ key: 'big', type: 'zset', memory: 2e7 }).draft.after.includes('UNLINK'))
  assert.ok(r.docQuery('mongo', 'db.u.find({})').draft.after.includes('limit(100)'))
  assert.ok(r.docQuery('es', 'SELECT * FROM idx').draft.after.includes('LIMIT 100'))
  assert.equal(r.fileExplain({ name: 'x.log', size: '1 MB' }, '/var/log').level, 'safe')
  assert.ok(r.transferFailure({ error: 'permission denied' }).draft.after.includes('权限'))
  assert.ok(r.syncDiff({ conflict: 1, delete: 2 }, [{ action: 'conflict', rel_path: 'a' }])
    .findings.some(f => f.level === 'bad'))
})
test('monitor/home/search rules label unknown evidence', () => {
  assert.ok(r.monitorRange([{ cpu: 95, mem: 50 }], [{}]).findings
    .some(f => f.text.includes('未与该时间轴对齐')))
  assert.ok(r.processExplain({ name: 'x', pid: 1, status: 'zombie' }).findings
    .some(f => f.level === 'bad'))
  assert.ok(r.portExplain({ proto: 'tcp', localAddr: '0.0.0.0', localPort: 6379, state: 'LISTEN' })
    .findings.some(f => f.text.includes('Redis')))
  assert.ok(r.alertExplain({ metric: 'cpu', value: 99, threshold: 90, state: 'firing' })
    .findings[0].level === 'bad')
  assert.ok(r.homeCard({ title: '离线', kind: 'offline', body: 'connection refused' })
    .findings.some(f => f.text.includes('端口')))
  assert.ok(r.searchStatus({ name: 'users', type: 'MySQL', table: 'users' })
    .findings.some(f => f.text.includes('未实时采集')))
})
