import { test } from 'node:test'
import assert from 'node:assert/strict'
import { targetFingerprint, targetDescriptor, verifyTargetIdentity }
  from './target-identity.js'

const base = { id: 'a1', name: '测试机', kind: 'ssh', host: 'Test-A',
  port: 22, username: 'ops', password: 'secret-1', database: 'app',
  extra: { config: { env: 'test', readonly: false } } }

test('R08 指纹不含密码，改名/改密码/只读开关不改变指纹', () => {
  const fp = targetFingerprint(base, { protocol: 'sftp', database: '' })
  assert.equal(targetFingerprint({ ...base, name: '改名', password: 'secret-2',
    extra: { config: { env: 'test', readonly: true } } },
    { protocol: 'sftp', database: '' }), fp)
  assert.ok(!JSON.stringify(targetDescriptor(base)).includes('secret'))
})

test('R08 host/port/username/env 变更改变指纹', () => {
  const fp = targetFingerprint(base, { protocol: 'sftp', database: '' })
  for (const changed of [{ host: 'prod-b' }, { port: 2222 }, { username: 'root' },
      { extra: { config: { env: 'production' } } }]) {
    assert.notEqual(targetFingerprint({ ...base, ...changed },
      { protocol: 'sftp', database: '' }), fp)
  }
})

test('R08 verifyTargetIdentity：匹配/变更/旧记录无指纹', () => {
  const fp = targetFingerprint(base, { database: 'app' })
  assert.equal(verifyTargetIdentity(fp, base, { database: 'app' }).ok, true)
  assert.equal(verifyTargetIdentity(fp, { ...base, host: 'prod' },
    { database: 'app' }).ok, false)
  const legacy = verifyTargetIdentity('', base, { database: 'app' })
  assert.equal(legacy.ok, false)
  assert.equal(legacy.legacy, true)
  // 数据库不同也算目标不同（快照恢复）
  assert.equal(verifyTargetIdentity(fp, base, { database: 'other' }).ok, false)
})
