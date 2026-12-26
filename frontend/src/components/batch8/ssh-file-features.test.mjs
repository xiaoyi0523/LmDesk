import { test } from 'node:test'
import assert from 'node:assert/strict'
import { compareSameName, decideConflict, uniqueSiblingName,
  editConflict, conflictCopyName, groupPathsByConnection,
  validateRetarget, disconnectInfo, normalizePolicy }
  from './ssh-file-features.js'

test('同名比较：大小/时间差与新旧判定，未知字段不冒充 0', () => {
  const c = compareSameName({ bytes: 2048, mtimeUnix: 200 },
    { bytes: 1024, mtime_unix: 100 })
  assert.equal(c.sizeDiff, 1024)
  assert.equal(c.freshness, 'newer')
  const u = compareSameName({}, { bytes: 10 })
  assert.equal(u.sourceSize, null)
  assert.equal(u.sizeDiff, null)
  assert.equal(u.freshness, 'unknown')
  assert.equal(compareSameName({ bytes: 5, mtimeUnix: 7 },
    { bytes: 5, mtimeUnix: 7 }).identicalMeta, true)
})

test('冲突策略四种判定：newer 未知时间跳过不静默覆盖', () => {
  const newer = compareSameName({ mtimeUnix: 2 }, { mtimeUnix: 1 })
  const older = compareSameName({ mtimeUnix: 1 }, { mtimeUnix: 2 })
  const unknown = compareSameName({}, {})
  assert.equal(decideConflict('skip', newer).action, 'skip')
  assert.equal(decideConflict('overwrite', older).action, 'overwrite')
  assert.equal(decideConflict('rename', newer).action, 'rename')
  assert.equal(decideConflict('newer', newer).action, 'overwrite')
  assert.equal(decideConflict('newer', older).action, 'skip')
  const u = decideConflict('newer', unknown)
  assert.equal(u.action, 'skip')
  assert.equal(u.reason, 'mtime-unknown')
  assert.equal(normalizePolicy('bogus'), 'overwrite')
})

test('自动改名避开已占名，保留扩展名', () => {
  assert.equal(uniqueSiblingName('a.txt', new Set(['a.txt'])), 'a (1).txt')
  assert.equal(uniqueSiblingName('a.txt',
    new Set(['a.txt', 'a (1).txt'])), 'a (2).txt')
  assert.equal(uniqueSiblingName('README', new Set(['README'])), 'README (1)')
  assert.equal(uniqueSiblingName('b.txt', new Set()), 'b.txt')
})

test('远程编辑冲突：mtime/大小变化即冲突，全未知标 unknown', () => {
  assert.equal(editConflict({ bytes: 10, mtimeUnix: 5 },
    { bytes: 10, mtimeUnix: 5 }).conflict, false)
  assert.equal(editConflict({ bytes: 10, mtimeUnix: 5 },
    { bytes: 10, mtimeUnix: 6 }).conflict, true)
  assert.equal(editConflict({ bytes: 10 }, { bytes: 11 }).sizeChanged, true)
  const u = editConflict({}, {})
  assert.equal(u.conflict, false)
  assert.equal(u.unknown, true)
  assert.match(conflictCopyName('app.conf', 0), /^app\.冲突副本-\d{8}-\d{6}\.conf$/)
})

test('多服务器分组：收藏按连接、当前置顶、同路径候选排除自己', () => {
  const assets = [
    { id: '1', name: '甲机', kind: 'ssh' },
    { id: '2', name: '乙机', kind: 'ssh' },
    { id: '3', name: '库', kind: 'mysql' },
  ]
  const { groups, samePathTargets } = groupPathsByConnection(
    { 2: ['/srv'], 1: ['/home', '/home'] }, assets, '1', '/home')
  assert.equal(groups[0].assetKey, '1')
  assert.deepEqual(groups[0].paths, ['/home'])
  assert.equal(samePathTargets.length, 1)
  assert.equal(samePathTargets[0].asset.id, '2')
  assert.equal(samePathTargets[0].path, '/home')
})

test('改目标校验与断线分类', () => {
  assert.equal(validateRetarget('upload', '/srv/a', '/srv/b').ok, true)
  assert.equal(validateRetarget('upload', 'relative', '/srv/b').reason,
    'remote-absolute')
  assert.equal(validateRetarget('download', '/x', '/x').reason, 'same')
  assert.equal(validateRetarget('download', ' ', '/x').reason, 'empty')
  assert.equal(disconnectInfo({ manual: true }).kind, 'manual')
  assert.equal(disconnectInfo({ reason: '[会话已结束]' }).kind, 'remote-closed')
  assert.equal(disconnectInfo({ reason: 'connect timeout' }).kind, 'timeout')
})
