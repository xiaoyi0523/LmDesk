// node --test src/utils/hotkeys.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  ACTIONS, GROUPS, defaultBindings, parseCombo, normalizeCombo,
  formatCombo, formatComboKeys, eventToCombo, matchEvent,
  findConflicts, findCrossGroupConflicts, auditRegistry,
} from './hotkeys.js'

test('注册表：五组齐全，id 不重复，清屏只有一个动作', () => {
  assert.deepEqual(GROUPS.map(g => g.group), ['basic', 'editor', 'ssh', 'db', 'docker'])
  assert.equal(new Set(ACTIONS.map(a => a.id)).size, ACTIONS.length)
  for (const a of ACTIONS) {
    assert.ok(GROUPS.some(g => g.group === a.group), a.id)
    assert.ok(parseCombo(a.default), `${a.id} 默认值可解析: ${a.default}`)
  }
  assert.equal(ACTIONS.filter(a => a.label === '清屏').length, 1)
  assert.ok(!ACTIONS.some(a => a.id === 'terminalClear'))
})

test('默认值无同组冲突；已知跨组同键被检出', () => {
  const d = defaultBindings()
  assert.deepEqual(findConflicts(d), {})
  const cross = findCrossGroupConflicts(d)
  assert.equal(cross.refreshTables.label, '刷新容器列表')
  assert.equal(cross.dockerRefresh.label, '刷新表列表')
  assert.equal(cross.executeQuery.label, '打开容器终端')
  assert.equal(cross.saveQuery.label, '启动容器')
  // 原冲突默认值已改掉
  assert.equal(d.newTerminal, 'Mod+T')
  assert.equal(d.newQuery, 'Mod+Shift+T')
  assert.equal(d.save, 'Mod+S')
  assert.equal(d.saveQuery, 'Mod+Shift+S')
})

test('parseCombo / normalizeCombo', () => {
  assert.deepEqual(parseCombo('Mod+Shift+F'), { mod: true, ctrl: false, meta: false, alt: false, shift: true, key: 'F' })
  assert.deepEqual(parseCombo('Ctrl+L'), { mod: false, ctrl: true, meta: false, alt: false, shift: false, key: 'L' })
  assert.equal(parseCombo(''), null)
  assert.equal(parseCombo('None'), null)
  assert.equal(parseCombo('Mod+Shift'), null) // 无主键
  assert.equal(normalizeCombo('Shift+Alt+F'), 'Alt+Shift+F')
  assert.equal(normalizeCombo('cmd+enter'), 'Mod+Enter')
  assert.equal(normalizeCombo('⌘+⌫'), 'Mod+Backspace')
  assert.equal(normalizeCombo('Mod+/'), 'Mod+/')
  assert.equal(normalizeCombo(''), '')
})

test('formatCombo 显示符号', () => {
  assert.equal(formatCombo('Mod+Shift+F', 'mac'), '⌘⇧F')
  assert.equal(formatCombo('Ctrl+L', 'mac'), '⌃L')
  assert.equal(formatCombo('Alt+Home', 'mac'), '⌥Home')
  assert.equal(formatCombo('Mod+Backspace', 'mac'), '⌘⌫')
  assert.equal(formatCombo('Mod+Shift+F', 'other'), 'Ctrl+Shift+F')
  assert.equal(formatCombo('Ctrl+G', 'other'), 'Ctrl+G')
  assert.equal(formatCombo('', 'mac'), 'None')
  assert.deepEqual(formatComboKeys('Mod+Enter', 'mac'), ['⌘', 'Enter'])
  assert.deepEqual(formatComboKeys('', 'mac'), ['None'])
})

const ev = (o) => ({ metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...o })

test('eventToCombo：mac Cmd 为 Mod，非 mac Ctrl 为 Mod', () => {
  assert.equal(eventToCombo(ev({ metaKey: true, shiftKey: true, key: 'F', code: 'KeyF' }), 'mac'), 'Mod+Shift+F')
  assert.equal(eventToCombo(ev({ ctrlKey: true, key: 'l', code: 'KeyL' }), 'mac'), 'Ctrl+L')
  assert.equal(eventToCombo(ev({ ctrlKey: true, shiftKey: true, key: 'F', code: 'KeyF' }), 'other'), 'Mod+Shift+F')
  assert.equal(eventToCombo(ev({ altKey: true, key: 'Home', code: 'Home' }), 'mac'), 'Alt+Home')
  assert.equal(eventToCombo(ev({ metaKey: true, key: 'Meta', code: 'MetaLeft' }), 'mac'), null)
  // Shift+/ 的 e.key 是 '?'，靠 code 还原为 '/'
  assert.equal(eventToCombo(ev({ metaKey: true, shiftKey: true, key: '?', code: 'Slash' }), 'mac'), 'Mod+Shift+/')
})

test('matchEvent：Mod 随平台解析，修饰键须精确一致', () => {
  assert.ok(matchEvent('Mod+Shift+F', ev({ metaKey: true, shiftKey: true, key: 'F', code: 'KeyF' }), 'mac'))
  assert.ok(!matchEvent('Mod+Shift+F', ev({ ctrlKey: true, shiftKey: true, key: 'F', code: 'KeyF' }), 'mac'))
  assert.ok(matchEvent('Mod+Shift+F', ev({ ctrlKey: true, shiftKey: true, key: 'F', code: 'KeyF' }), 'other'))
  assert.ok(matchEvent('Ctrl+L', ev({ ctrlKey: true, key: 'l', code: 'KeyL' }), 'mac'))
  assert.ok(!matchEvent('Mod+F', ev({ metaKey: true, shiftKey: true, key: 'F', code: 'KeyF' }), 'mac')) // 多按 Shift 不匹配
  assert.ok(matchEvent('Mod+/', ev({ metaKey: true, key: '/', code: 'Slash' }), 'mac'))
  assert.ok(matchEvent('Mod+Tab', ev({ metaKey: true, key: 'Tab', code: 'Tab' }), 'mac'))
  assert.ok(!matchEvent('', ev({ key: 'F', code: 'KeyF' }), 'mac'))
})

test('findConflicts：只报同组重复，跨组不报，清除绑定不报', () => {
  const b = defaultBindings()
  b.find = 'Mod+S' // 与 editor 组 save 同键
  const c = findConflicts(b)
  assert.equal(c.find, '保存')
  assert.equal(c.save, '查找')

  const b2 = defaultBindings()
  b2.dockerLogs = 'Mod+R' // docker 组内与 dockerRefresh 同键；与 db 组 refreshTables 跨组
  const c2 = findConflicts(b2)
  assert.equal(c2.dockerLogs, '刷新容器列表')
  assert.equal(c2.refreshTables, undefined)

  const b3 = defaultBindings()
  b3.find = ''
  b3.save = ''
  assert.deepEqual(findConflicts(b3), {})
})

import {
  getBinding, setBinding, resetBindings, matchAction, formatActionBinding,
  splitSqlStatements, statementAtCursor, pickSqlToExecute, sqlHasCode,
} from './hotkeys.js'

test('toggleAgent / toggleTree：basic 组默认 Ctrl+Shift+A/B，无同组冲突', () => {
  const d = defaultBindings()
  assert.equal(d.toggleAgent, 'Ctrl+Shift+A')
  assert.equal(d.toggleTree, 'Ctrl+Shift+B')
  assert.deepEqual(findConflicts(d), {})
  assert.ok(matchEvent(d.toggleAgent, ev({ ctrlKey: true, shiftKey: true, key: 'A', code: 'KeyA' }), 'mac'))
  assert.ok(matchEvent(d.toggleTree, ev({ ctrlKey: true, shiftKey: true, key: 'B', code: 'KeyB' }), 'other'))
  // Ctrl 字面绑定在 mac 上不被 Cmd 触发（与 Mod 区分）
  assert.ok(!matchEvent(d.toggleAgent, ev({ metaKey: true, shiftKey: true, key: 'A', code: 'KeyA' }), 'mac'))
})

test('executeQuery / executeSelected / saveQuery 绑定互不串扰', () => {
  const d = defaultBindings()
  assert.equal(d.executeQuery, 'Mod+Enter')
  assert.equal(d.executeSelected, 'Mod+Shift+Enter')
  assert.equal(d.saveQuery, 'Mod+Shift+S')
  const enter = ev({ metaKey: true, key: 'Enter', code: 'Enter' })
  const shiftEnter = ev({ metaKey: true, shiftKey: true, key: 'Enter', code: 'Enter' })
  assert.ok(matchEvent(d.executeQuery, enter, 'mac'))
  assert.ok(!matchEvent(d.executeSelected, enter, 'mac'))
  assert.ok(matchEvent(d.executeSelected, shiftEnter, 'mac'))
  assert.ok(!matchEvent(d.executeQuery, shiftEnter, 'mac'))
  const save = ev({ metaKey: true, key: 's', code: 'KeyS' })
  const saveQ = ev({ metaKey: true, shiftKey: true, key: 'S', code: 'KeyS' })
  assert.ok(matchEvent(d.save, save, 'mac'))
  assert.ok(!matchEvent(d.saveQuery, save, 'mac'))
  assert.ok(matchEvent(d.saveQuery, saveQ, 'mac'))
  assert.ok(!matchEvent(d.save, saveQ, 'mac'))
})

test('matchAction / formatActionBinding 跟随当前绑定', () => {
  resetBindings()
  assert.equal(getBinding('executeSelected'), 'Mod+Shift+Enter')
  assert.equal(formatActionBinding('saveQuery', 'mac'), '⌘⇧S')
  assert.equal(formatActionBinding('saveQuery', 'other'), 'Ctrl+Shift+S')
  assert.ok(matchAction('executeSelected', ev({ metaKey: true, shiftKey: true, key: 'Enter', code: 'Enter' }), 'mac'))
  setBinding('executeSelected', 'Alt+Enter')
  assert.ok(matchAction('executeSelected', ev({ altKey: true, key: 'Enter', code: 'Enter' }), 'mac'))
  assert.ok(!matchAction('executeSelected', ev({ metaKey: true, shiftKey: true, key: 'Enter', code: 'Enter' }), 'mac'))
  setBinding('executeSelected', '')
  assert.equal(formatActionBinding('executeSelected', 'mac'), 'None')
  resetBindings()
})

test('splitSqlStatements：尊重字符串/注释/标识符/美元引用里的分号', () => {
  const sql = [
    "SELECT 'a;b', 'it''s;ok', 'x\\';y';",
    '-- 注释 ; 里有分号',
    'SELECT `col;1`, "dq;2", [br;3] FROM t;',
    '/* 块 ; 注释 /* 嵌套 ; */ 仍注释 ; */ SELECT 2;',
    'CREATE FUNCTION f() RETURNS void AS $$ BEGIN RAISE NOTICE \'a;b\'; END; $$ LANGUAGE plpgsql;',
    'SELECT $1, $2',
  ].join('\n')
  const segs = splitSqlStatements(sql).filter(s => sqlHasCode(s.text))
  assert.equal(segs.length, 5)
  assert.match(segs[0].text, /a;b/)
  assert.match(segs[1].text, /col;1/)
  assert.match(segs[2].text, /SELECT 2;/)
  assert.match(segs[3].text, /CREATE FUNCTION/)
  assert.equal(segs[4].text, 'SELECT $1, $2')
  assert.deepEqual(splitSqlStatements(''), [])
  assert.equal(splitSqlStatements('SELECT 1').length, 1)
})

test('pickSqlToExecute：选区只执行选区，无选区执行光标语句，空选区拒绝', () => {
  const sql = "SELECT 'a;b';\nDELETE FROM t WHERE id = 1;\nSELECT 3;"
  // 选区 = 第二条
  const a = sql.indexOf('DELETE')
  const b = sql.indexOf(';', a) + 1
  assert.deepEqual(pickSqlToExecute(sql, a, b),
    { sql: 'DELETE FROM t WHERE id = 1;', source: 'selection' })
  // 无选区，光标在第二条内
  assert.deepEqual(pickSqlToExecute(sql, a + 3, a + 3),
    { sql: 'DELETE FROM t WHERE id = 1;', source: 'cursor' })
  // 光标恰在第一条分号之后归第一条（字符串里的分号不算边界）
  const firstEnd = sql.indexOf('\n')
  assert.equal(pickSqlToExecute(sql, firstEnd, firstEnd).sql, "SELECT 'a;b';")
  // 空白/纯注释选区拒绝，绝不回退全量
  assert.deepEqual(pickSqlToExecute(sql, firstEnd, firstEnd + 1),
    { sql: null, reason: 'empty-selection' })
  assert.deepEqual(pickSqlToExecute('-- 只有注释 ;\n', 3, 3),
    { sql: null, reason: 'no-statement' })
  assert.deepEqual(pickSqlToExecute('', 0, 0), { sql: null, reason: 'no-statement' })
  assert.equal(statementAtCursor(sql, 0).text, "SELECT 'a;b';")
})

test('auditRegistry 注册表自检：现行无冲突，重复/保留键/同组冲突可检出', () => {
  assert.deepEqual(auditRegistry(), [])
  const bad = auditRegistry([
    { id: 'a', label: '甲', group: 'basic', default: 'Escape' },
    { id: 'a', label: '乙', group: 'basic', default: 'Mod+K' },
    { id: 'b', label: '丙', group: 'basic', default: 'Mod+K' },
  ])
  assert.ok(bad.some(p => p.kind === 'duplicate-id'))
  assert.ok(bad.some(p => p.kind === 'reserved'))
  assert.ok(bad.some(p => p.kind === 'conflict'))
})
