// node --test src/tree-rows.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buildFlatRows, catsForDb, normalizeDbState } from './tree-rows.js'

const sortObjs = (list) => list
const isPinned = () => false
const rowH = { group: 30, asset: 30 }
const groups = [{ name: 'g', assets: [{ id: 1, name: 'conn', type: 'MySQL' }] }]
const cat = (label, names) => ({
  label, icon: 'mdi-table', color: '#000', count: names.length, expandable: true,
  objects: names.map(name => ({ name, objKind: 'table' })),
})

function rowsFor(tree) {
  return buildFlatRows({
    filteredGroups: groups, navMode: false, collapsed: {},
    dbTrees: { 1: tree }, rowH, sortObjs, isPinned,
  })
}
const objsUnder = (rows, db) => rows.filter(r => r.kind === 'obj' && r.db === db).map(r => r.name)

test('多库展开各显示自己的表，不串库', () => {
  const tree = {
    expanded: true, db: 'db1', cat: '表',
    dbs: ['db1', 'db2', 'db3'],
    expandedDbs: ['db1', 'db2', 'db3'],
    expandedCats: ['db1:表', 'db2:表', 'db3:表'],
    cats: [cat('表', ['a1', 'a2'])],
    catsByDb: {
      db1: [cat('表', ['a1', 'a2'])],
      db2: [cat('表', ['b1'])],
      db3: [cat('表', ['c1', 'c2', 'c3'])],
    },
  }
  const rows = rowsFor(tree)
  assert.deepEqual(objsUnder(rows, 'db1'), ['a1', 'a2'])
  assert.deepEqual(objsUnder(rows, 'db2'), ['b1'])
  assert.deepEqual(objsUnder(rows, 'db3'), ['c1', 'c2', 'c3'])
})

test('非当前库未加载时不拿当前库表冒充', () => {
  const tree = {
    expanded: true, db: 'db1',
    dbs: ['db1', 'db2'],
    expandedDbs: ['db1', 'db2'],
    expandedCats: ['db1:表', 'db2:表'],
    cats: [cat('表', ['only_db1'])],
    catsByDb: { db1: [cat('表', ['only_db1'])] },
  }
  const rows = rowsFor(tree)
  assert.deepEqual(objsUnder(rows, 'db1'), ['only_db1'])
  assert.deepEqual(objsUnder(rows, 'db2'), [])
  assert.equal(rows.filter(r => r.kind === 'cat' && r.db === 'db2').length, 0)
})

test('旧数据无 catsByDb 时仅当前库显示分类', () => {
  const tree = {
    expanded: true, db: 'db2',
    dbs: ['db1', 'db2'],
    expandedDbs: ['db1', 'db2'],
    expandedCats: ['db1:表', 'db2:表'],
    cats: [cat('表', ['cur'])],
  }
  const rows = rowsFor(tree)
  assert.deepEqual(objsUnder(rows, 'db1'), [])
  assert.deepEqual(objsUnder(rows, 'db2'), ['cur'])
  assert.deepEqual(catsForDb(tree, 'db1'), [])
  assert.equal(catsForDb(tree, 'db2').length, 1)
})

test('catsByDb 空数组表示已加载失败/无表，不回退当前库', () => {
  const tree = { db: 'db1', cats: [cat('表', ['x'])], catsByDb: { db2: [] } }
  assert.deepEqual(catsForDb(tree, 'db2'), [])
})

test('阶段0 db-state 适配层：treeRows 为准，旧值不残留', () => {
  const prev = { dbs: ['old'], db: 'old', cat: '表', table: 't_old',
    cats: [cat('表', ['x'])], expandedDbs: ['old'], expandedCats: [] }
  const merged = normalizeDbState({ assetId: 2,
    treeRows: [{ key: 'k1', label: '键1', depth: 1 }] }, prev)
  assert.equal(merged.treeRows[0].label, '键1')
  assert.deepEqual(merged.dbs, [])
  assert.equal(merged.db, null)
  assert.equal(merged.table, null)
  assert.equal(merged.ssh, false)
})

test('阶段0 db-state 适配层：MySQL cats 合成 treeRows 三层', () => {
  const detail = { assetId: 1, db: 'db1', cat: '表', table: 'a1',
    dbs: ['db1', 'db2'],
    cats: [cat('表', ['a1', 'a2'])],
    catsByDb: { db1: [cat('表', ['a1', 'a2'])], db2: [cat('表', ['b1'])] } }
  const prev = { expandedDbs: ['db1'], expandedCats: ['db1:表'] }
  const merged = normalizeDbState(detail, prev)
  const keys = merged.treeRows.map(r => r.key)
  assert.deepEqual(keys, ['db:db1', 'cat:db1:表', 'obj:db1:表:a1',
    'obj:db1:表:a2', 'db:db2'])
  const obj = merged.treeRows.find(r => r.key === 'obj:db1:表:a1')
  assert.equal(obj.current, true)
  assert.equal(obj.pinnable, true)
  assert.deepEqual(obj.nav, { db: 'db1', cat: '表', table: 'a1', objKind: 'table' })
  assert.equal(merged.treeRows[0].menu, 'db')
  assert.equal(merged.treeRows[1].menu, 'cat')
  // 合成行进 buildFlatRows 不串库
  const rows = buildFlatRows({ filteredGroups: groups, navMode: false,
    collapsed: {}, dbTrees: { 1: merged }, rowH, sortObjs, isPinned })
  assert.deepEqual(rows.filter(r => r.kind === 'tnode').map(r => r.label),
    ['db1', '表', 'a1', 'a2', 'db2'])
})

/* ---------- P08：窗口定位与分段 memo ---------- */
import { createFlatRowsCache, treeWindowRange, treeWindowRangeRows } from './tree-rows.js'

function bruteWindow(rows, scrollTop, viewportH, buf = 240) {
  // 独立参考：逐行累加底缘，按旧线性扫描语义直接判定
  const bottoms = []; let acc = 0
  for (const r of rows) { acc += r.h; bottoms.push(acc) }
  let start = rows.length
  for (let i = 0; i < rows.length; i++) if (bottoms[i] >= scrollTop - buf) { start = i; break }
  let end = rows.length
  for (let i = start; i < rows.length; i++) if (bottoms[i] > scrollTop + viewportH + buf) { end = i + 1; break }
  return { start, end, offsetY: start ? bottoms[start - 1] : 0 }
}

test('P08 treeWindowRange O(1) 与旧线性扫描等价（随机深滚动）', () => {
  let seed = 7
  const rnd = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648
  for (let trial = 0; trial < 300; trial++) {
    const count = Math.floor(rnd() * 5000)
    const rowH = [30, 34, 40][Math.floor(rnd() * 3)]
    const rows = Array.from({ length: count }, () => ({ h: rowH }))
    const scrollTop = Math.floor(rnd() * (count * rowH + 2000))
    const viewportH = 200 + Math.floor(rnd() * 1200)
    assert.deepEqual(
      treeWindowRange({ count, rowH, scrollTop, viewportH }),
      bruteWindow(rows, scrollTop, viewportH),
      `trial=${trial} count=${count} rowH=${rowH} st=${scrollTop} vh=${viewportH}`)
  }
  assert.deepEqual(treeWindowRange({ count: 0, rowH: 30, scrollTop: 0, viewportH: 600 }),
    { start: 0, end: 0, offsetY: 0 })
})

test('P08 treeWindowRangeRows 前缀二分与线性扫描等价（混合行高）', () => {
  let seed = 13
  const rnd = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648
  for (let trial = 0; trial < 200; trial++) {
    const count = Math.floor(rnd() * 800)
    const rows = Array.from({ length: count }, () => ({ h: 20 + Math.floor(rnd() * 30) }))
    const total = rows.reduce((n, r) => n + r.h, 0)
    const scrollTop = Math.floor(rnd() * (total + 1000))
    const viewportH = 200 + Math.floor(rnd() * 1000)
    assert.deepEqual(treeWindowRangeRows(rows, scrollTop, viewportH),
      bruteWindow(rows, scrollTop, viewportH), `trial=${trial}`)
  }
})

test('P08 分段 memo：健康外壳更新同引用、单连接更新只重建该段、pin 只重建置顶段', () => {
  const build = createFlatRowsCache()
  const a1 = { id: 1, name: 'c1' }, a2 = { id: 2, name: 'c2' }
  const tree1 = { expanded: true, db: 'd', dbs: ['d'], expandedDbs: ['d'],
    expandedCats: ['d:表'], catsByDb: { d: [cat('表', ['t1'])] } }
  const args = (over = {}) => ({
    filteredGroups: [{ name: 'g', assets: [a1, a2] }], navMode: false, collapsed: {},
    dbTrees: { 1: tree1 }, rowH, sortObjs, isPinned: () => false, pinsVersion: 0, ...over,
  })
  const first = build(args())
  assert.deepEqual(first.map(r => r.kind), ['group', 'asset', 'db', 'cat', 'obj', 'asset'])
  // 健康更新：filteredGroups/dbTrees 外壳全换、内部引用不变 → 同一 flat 引用
  assert.equal(build(args()), first)
  // pin 版本变化但 isPinned 结果段含 obj（置顶敏感）→ 重建，行对象换新
  const pinned = build(args({ pinsVersion: 1, isPinned: () => true }))
  assert.notEqual(pinned, first)
  assert.equal(pinned.find(r => r.kind === 'obj').pinned, true)
  // 无置顶段（a2 段）行对象在 pin 重建后仍复用
  assert.equal(pinned[pinned.length - 1], first[first.length - 1])
  // 单连接树更新（a1 收起）：a2 段与组头复用
  const collapsedTree = build(args({ pinsVersion: 1, isPinned: () => true,
    dbTrees: { 1: { ...tree1, expanded: false } } }))
  assert.deepEqual(collapsedTree.map(r => r.kind), ['group', 'asset', 'asset'])
  assert.equal(collapsedTree[0], pinned[0])
  assert.equal(collapsedTree[2], pinned[pinned.length - 1])
  // 组折叠：只剩组头；再展开恢复（段缓存仍在）
  assert.deepEqual(build(args({ collapsed: { g: true } })).map(r => r.kind), ['group'])
})

test('P08 分段 memo 与 buildFlatRows 输出一致', () => {
  const build = createFlatRowsCache()
  const tree = { expanded: true, db: 'db1', cat: '表',
    dbs: ['db1', 'db2'], expandedDbs: ['db1', 'db2'],
    expandedCats: ['db1:表', 'db2:表'],
    catsByDb: { db1: [cat('表', ['a1'])], db2: [cat('表', ['b1', 'b2'])] } }
  const input = { filteredGroups: groups, navMode: false, collapsed: {},
    dbTrees: { 1: tree }, rowH, sortObjs, isPinned }
  assert.deepEqual(build({ ...input, pinsVersion: 0 }), buildFlatRows(input))
})
