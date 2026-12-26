// node --test src/utils/storage.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createStorage, isSensitiveKey } from './storage.js'

function fakeBackend(init = {}) {
  const map = new Map(Object.entries(init))
  return {
    map,
    get length() { return map.size },
    key: (i) => [...map.keys()][i] ?? null,
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => map.set(k, String(v)),
    removeItem: (k) => map.delete(k),
  }
}

test('读写往返走信封，旧无信封 JSON 兼容读出', () => {
  const b = fakeBackend({ old: JSON.stringify([1, 2]) })
  const s = createStorage({ backend: b })
  assert.deepEqual(s.read('old', []), [1, 2])
  assert.equal(s.write('k', { a: 1 }), true)
  assert.deepEqual(s.read('k'), { a: 1 })
  assert.match(b.map.get('k'), /__lmdesk_v/)
})

test('结构校验不过：备份损坏副本并重置 fallback', () => {
  const b = fakeBackend({ k: JSON.stringify({ bad: true }) })
  const errors = []
  const s = createStorage({ backend: b, onError: (e) => errors.push(e.reason) })
  const v = s.read('k', [], { validate: Array.isArray })
  assert.deepEqual(v, [])
  assert.equal(b.map.get('k.corrupt-backup'), JSON.stringify({ bad: true }))
  assert.deepEqual(errors, ['invalid'])
  assert.deepEqual(s.read('k', [], { validate: Array.isArray }), [])
})

test('JSON 损坏：备份原始串、重置、回调 corrupt', () => {
  const b = fakeBackend({ k: '{oops' })
  const errors = []
  const s = createStorage({ backend: b, onError: (e) => errors.push(e.reason) })
  assert.equal(s.read('k', 'fb'), 'fb')
  assert.equal(b.map.get('k.corrupt-backup'), '{oops')
  assert.deepEqual(errors, ['corrupt'])
})

test('版本迁移：v0 旧数据经 migrate 升级读出', () => {
  const b = fakeBackend({ k: JSON.stringify(['a']) })
  const s = createStorage({ backend: b })
  s.register('k', { version: 2, migrate: (d, v) => ({ items: d, from: v }) })
  assert.deepEqual(s.read('k'), { items: ['a'], from: 0 })
})

test('敏感键拒绝明文落盘并回调，allowSensitive 显式放行', () => {
  const b = fakeBackend()
  const errors = []
  const s = createStorage({ backend: b, onError: (e) => errors.push(e.reason) })
  assert.equal(isSensitiveKey('lmdesk-lock-hash'), true)
  assert.equal(s.write('my-api-key', 'sk-123'), false)
  assert.equal(b.map.has('my-api-key'), false)
  assert.equal(s.writeString('user-password', 'x'), false)
  assert.deepEqual(errors, ['sensitive', 'sensitive'])
  assert.equal(s.write('my-api-key', 'hash', { allowSensitive: true }), true)
})

test('连接隔离命名空间：同 key 不同连接互不串扰', () => {
  const b = fakeBackend()
  const s = createStorage({ backend: b })
  s.forConnection('a').write('draft', '甲')
  s.forConnection('b').write('draft', '乙')
  assert.equal(s.forConnection('a').read('draft'), '甲')
  assert.equal(s.forConnection('b').read('draft'), '乙')
  assert.ok(b.map.has('conn:a:draft'))
})

test('容量管理：超配额先清旧损坏备份，仍超则报错不写', () => {
  const b = fakeBackend({
    'x.corrupt-backup-1': 'y'.repeat(500),
    'x.corrupt-backup-2': 'y'.repeat(500),
  })
  const errors = []
  const s = createStorage({
    backend: b, quotaBytes: 600, onError: (e) => errors.push(e.reason),
  })
  assert.equal(s.write('k', 'v'), true) // 清掉备份后写得下
  assert.equal(b.map.has('x.corrupt-backup-1'), false)
  const s2 = createStorage({
    backend: b, quotaBytes: 10, onError: (e) => errors.push(e.reason),
  })
  assert.equal(s2.write('big', 'z'.repeat(100)), false)
  assert.ok(errors.includes('quota'))
})

test('纯字符串键原样存取（主题等旧形态不变）', () => {
  const b = fakeBackend({ 'lm-theme': 'dark' })
  const s = createStorage({ backend: b })
  assert.equal(s.readString('lm-theme'), 'dark')
  s.writeString('lm-theme', 'light')
  assert.equal(b.map.get('lm-theme'), 'light')
  assert.equal(s.readString('missing', 'dft'), 'dft')
})

test('keys 枚举与锁屏哈希敏感键登记（allowSensitive 才可写）', () => {
  const b = fakeBackend({ 'lmdesk-cache-a': '1', other: '2' })
  const s = createStorage({ backend: b })
  assert.deepEqual(s.keys().sort(), ['lmdesk-cache-a', 'other'])
  // 未登记 allowSensitive：敏感键拒绝明文落盘
  assert.equal(s.writeString('lmdesk-lock-hash', 'abc'), false)
  assert.equal(b.map.has('lmdesk-lock-hash'), false)
  // 显式登记后可写哈希（只存哈希不存明文由调用方保证）
  assert.equal(s.writeString('lmdesk-lock-hash', 'deadbeef',
    { allowSensitive: true }), true)
  assert.equal(s.readString('lmdesk-lock-hash'), 'deadbeef')
})
