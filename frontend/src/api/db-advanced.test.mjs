// node --test src/api/db-advanced.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  normalizeTables, relationsFromTables, objectsFromMeta,
  schemaForLint, lineOfOffset, applyFixToText,
} from './db-advanced.js'

test('normalizeTables 合并同名表字段并保留外键', () => {
  const tables = normalizeTables([
    { name: 'orders', children: [{ name: 'id', data_type: 'bigint' }] },
    { name: 'orders', columns: ['id', { name: 'user_id', type: 'bigint' }],
      foreign_keys: [{ name: 'fk', columns: ['user_id'], ref_table: 'users', ref_columns: ['id'] }] },
    { name: 'v_orders', engine: 'VIEW', columns: [] },
    { name: '' },
  ])
  assert.equal(tables.length, 2)
  assert.deepEqual(tables[0].columns, [
    { name: 'id', type: 'bigint' }, { name: 'user_id', type: 'bigint' }])
  assert.equal(tables[1].kind, 'view')
  const rels = relationsFromTables(tables)
  assert.equal(rels.length, 1)
  assert.equal(rels[0].leftTable, 'orders')
  assert.equal(rels[0].rightTable, 'users')
  assert.equal(rels[0].from_columns[0], 'user_id')
})

test('objectsFromMeta 与 schemaForLint', () => {
  const tables = normalizeTables([{ name: 'users', columns: [{ name: 'id' }] }])
  const objs = objectsFromMeta(tables, [
    { name: 'sp_calc', engine: 'PROCEDURE' }, { name: 'fn_x', engine: 'FUNCTION' }])
  assert.deepEqual(objs.map(o => o.kind), ['table', 'procedure', 'function'])
  assert.equal(schemaForLint(tables).tables[0].columns[0].name, 'id')
  assert.equal(schemaForLint([{ name: 't', columns: [] }]), null)
  assert.equal(schemaForLint([]), null)
})

test('applyFixToText 支持对象/字符串 fix，无 fix 返回 null', () => {
  const sql = 'SELEC * FROM users'
  assert.equal(applyFixToText(sql, { start: 0, end: 5, fix: { text: 'SELECT' } }),
    'SELECT * FROM users')
  assert.equal(applyFixToText(sql, { start: 0, end: 5, fix: 'SELECT' }),
    'SELECT * FROM users')
  assert.equal(applyFixToText(sql, { start: 0, end: 5 }), null)
  assert.equal(lineOfOffset('a\nb\nc', 4), 3)
})
