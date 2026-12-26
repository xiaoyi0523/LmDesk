// node --test src/quick-commands.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  QUICK_CMDS_KEY, QUICK_CMDS_BACKUP_KEY,
  validateQuickCmd, loadQuickCmds, saveQuickCmds,
} from './quick-commands.js'

function fakeStorage(init = {}) {
  const map = new Map(Object.entries(init))
  return {
    map,
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => map.set(k, String(v)),
  }
}

test('校验：空命令/纯空白命令被拦（Enter 保存路径同此校验）', () => {
  assert.equal(validateQuickCmd({ name: '查磁盘', command: '' }).ok, false)
  assert.equal(validateQuickCmd({ name: '查磁盘', command: '   ' }).reason,
    'empty-command')
  assert.equal(validateQuickCmd({ name: '查磁盘' }).reason, 'empty-command')
  assert.equal(validateQuickCmd({ name: ' ', command: 'df -h' }).reason,
    'empty-name')
  assert.equal(validateQuickCmd(null).ok, false)
  assert.deepEqual(validateQuickCmd({ name: ' 查磁盘 ', command: ' df -h ' }),
    { ok: true, name: '查磁盘', command: 'df -h' })
})

test('正常读取与保存往返，坏条目被过滤', () => {
  const s = fakeStorage({ [QUICK_CMDS_KEY]: JSON.stringify([
    { id: 'qc-1', name: 'a', command: 'ls' },
    { id: 2, name: 'b', command: 'pwd' },
    { name: 3, command: 'x' }, null, 'junk',
  ]) })
  assert.deepEqual(loadQuickCmds(s), [
    { id: 'qc-1', name: 'a', command: 'ls' },
    { id: '2', name: 'b', command: 'pwd' },
  ])
  saveQuickCmds(s, [{ id: 'qc-9', name: 'n', command: 'top' }])
  assert.deepEqual(loadQuickCmds(s), [{ id: 'qc-9', name: 'n', command: 'top' }])
  assert.deepEqual(loadQuickCmds(fakeStorage()), [])
})

test('JSON 损坏：不抛异常，原始数据备份到独立 key，主 key 重置', () => {
  const s = fakeStorage({ [QUICK_CMDS_KEY]: '{broken json' })
  assert.deepEqual(loadQuickCmds(s), [])
  assert.equal(s.map.get(QUICK_CMDS_BACKUP_KEY), '{broken json')
  assert.deepEqual(loadQuickCmds(s), []) // 主 key 已重置为统一层信封空列表
  // 重置后再次初始化不再重复备份
  assert.deepEqual(loadQuickCmds(s), [])
  assert.equal(s.map.size, 2)
})

test('形态不对（非数组）同样备份恢复；已有备份不被覆盖', () => {
  const s = fakeStorage({
    [QUICK_CMDS_KEY]: '{"not":"array"}',
    [QUICK_CMDS_BACKUP_KEY]: 'older-corrupt',
  })
  assert.deepEqual(loadQuickCmds(s), [])
  assert.equal(s.map.get(QUICK_CMDS_BACKUP_KEY), 'older-corrupt')
  const extra = [...s.map.keys()].filter(k =>
    k.startsWith(QUICK_CMDS_BACKUP_KEY + '-'))
  assert.equal(extra.length, 1)
  assert.equal(s.map.get(extra[0]), '{"not":"array"}')
})

test('storage 抛异常时静默返回空列表', () => {
  const boom = { getItem() { throw new Error('denied') },
    setItem() { throw new Error('denied') } }
  assert.deepEqual(loadQuickCmds(boom), [])
  saveQuickCmds(boom, [])
  assert.deepEqual(loadQuickCmds(null), [])
})
