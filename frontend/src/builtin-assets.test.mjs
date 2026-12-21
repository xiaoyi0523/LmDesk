// 回归：内置默认本地终端——连接库为空/未解锁时列表恒有一条，
// 已有连接时置于「本地」分组首位且不重复注入，条目标记 builtin 不可删。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  BUILTIN_LOCAL_TERMINAL_ID, isBuiltinAsset, withBuiltinLocalTerminal,
} from './builtin-assets.js'

const flat = (groups) => groups.flatMap(g => g.assets)

test('连接库为空时注入一条内置本地终端', () => {
  const groups = withBuiltinLocalTerminal([])
  assert.equal(flat(groups).length, 1)
  const a = flat(groups)[0]
  assert.equal(a.id, BUILTIN_LOCAL_TERMINAL_ID)
  assert.equal(a.kind, 'local_terminal')
  assert.equal(a.builtin, true)
  assert.equal(a.raw, undefined) // 无 raw：不误调连接库后端命令
  assert.ok(isBuiltinAsset(a))
})

test('已有连接时合并进本地分组首位且不改入参', () => {
  const real = [
    { name: '生产环境', assets: [{ id: '1', name: '订单库', type: 'MySQL', raw: { id: '1', kind: 'mysql' } }] },
    { name: '本地', assets: [{ id: '2', name: '我的终端', type: '本地终端', raw: { id: '2', kind: 'local_terminal' } }] },
  ]
  const groups = withBuiltinLocalTerminal(real)
  assert.equal(groups.length, 2)
  const local = groups.find(g => g.name === '本地')
  assert.equal(local.assets[0].id, BUILTIN_LOCAL_TERMINAL_ID)
  assert.equal(local.assets[1].id, '2') // 用户自建本地终端保留
  assert.equal(real[1].assets.length, 1) // 入参未被修改
})

test('重复注入只留一份', () => {
  const once = withBuiltinLocalTerminal([])
  const twice = withBuiltinLocalTerminal(once)
  assert.equal(flat(twice).filter(isBuiltinAsset).length, 1)
})

test('普通连接不是内置条目', () => {
  assert.equal(isBuiltinAsset({ id: '1', raw: { id: '1' } }), false)
  assert.equal(isBuiltinAsset(null), false)
})
