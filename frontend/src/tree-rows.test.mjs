// node --test src/tree-rows.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buildFlatRows, catsForDb } from './tree-rows.js'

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
