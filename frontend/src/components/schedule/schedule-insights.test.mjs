import { test } from 'node:test'
import assert from 'node:assert/strict'
import { lineDiff, detailedDiff, dualTimezone, runProgress,
  workerTrust, retryPlan, checkDependencies, runConfigVersion }
  from './schedule-insights.js'
import { normalizeSchedule } from '../../api/schedule.js'

const task = (patch = {}) => normalizeSchedule({
  id: 't1', name: '备份', kind: 'daily', hour: 3, minute: 0,
  payload: { spec: { steps: [
    { id: 's1', name: '查库', action: 'sql', config: { sql: 'SELECT 1' } },
    { id: 's2', name: '通知', action: 'notify', config: { title: '好' } },
  ], targets: [{ type: 'local', label: '本机' }], ...patch } },
})

test('lineDiff 行级增删', () => {
  const d = lineDiff('a\nb\nc', 'a\nx\nc\nd')
  assert.deepEqual(d.map(l => l.kind),
    ['same', 'del', 'add', 'same', 'add'])
})

test('detailedDiff 步骤配置行级 + 密钥不回显', () => {
  const before = task()
  const after = task()
  after.payload.spec.steps[0].config.sql = 'SELECT 2'
  after.payload.spec.steps.push({ id: 's3', name: '清理',
    action: 'cleanup_files', config: { path: '/tmp', token: 'abc' } })
  after.payload.spec.variables = [{ key: 'pwd', value: 'secret1', secret: true }]
  const rows = detailedDiff(before, after)
  const step = rows.find(r => r.label.includes('查库'))
  assert.equal(step.kind, 'change')
  assert.ok(step.lines.some(l => l.kind === 'del' && l.text.includes('SELECT 1')))
  assert.ok(step.lines.some(l => l.kind === 'add' && l.text.includes('SELECT 2')))
  assert.ok(rows.some(r => r.kind === 'add' && r.label.includes('清理')))
  const all = JSON.stringify(rows)
  assert.ok(!all.includes('secret1') && !all.includes('abc'))
})

test('dualTimezone 双时区与同区', () => {
  const sec = Math.floor(Date.UTC(2026, 0, 1, 0, 0) / 1000)
  const d = dualTimezone(sec, 'Asia/Shanghai', 0)
  assert.equal(d.taskText.includes('08:00'), true)
  assert.equal(d.sameZone, d.localTz === 'Asia/Shanghai')
  assert.equal(dualTimezone(0, 'Asia/Shanghai'), null)
})

test('runProgress 真步骤与推导标注', () => {
  const run = { status: 'running', started_at: 1000, steps: [
    { name: 'a', action: 'sql', status: 'completed' },
    { name: 'b', action: 'notify', status: 'running' },
    { name: 'c', action: 'notify', status: 'queued' }] }
  const p = runProgress(run, null, 11000)
  assert.equal(p.done, 1); assert.equal(p.remaining, 2)
  assert.equal(p.current.name, 'b'); assert.equal(p.elapsedMs, 10000)
  assert.equal(p.derived, false)
  const d = runProgress({ status: 'running', started_at: 0 }, task(), 5000)
  assert.equal(d.derived, true); assert.equal(d.total, 2)
})

test('workerTrust 刷新失败不假装在线、无心跳未知', () => {
  const now = 100000
  assert.equal(workerTrust({ online: true, heartbeat_at_ms: now - 1000 },
    { now }).level, 'online')
  assert.equal(workerTrust({ online: true, heartbeat_at_ms: now - 1000 },
    { now, stale: true, lastSyncAt: 1 }).level, 'stale')
  assert.equal(workerTrust({}, { now }).level, 'unknown')
  assert.equal(workerTrust({ online: true, heartbeat_at_ms: now - 999999 },
    { now }).level, 'stale')
})

test('retryPlan 已完成不重跑、写动作警告重复', () => {
  const plan = retryPlan({ steps: [
    { name: '备份', action: 'backup_db', status: 'completed' },
    { name: '写库', action: 'sql', status: 'failed' },
    { name: '通知', action: 'notify', status: 'unknown' }] })
  assert.deepEqual(plan.done.map(s => s.name), ['备份'])
  assert.equal(plan.repeat.length, 2)
  assert.ok(plan.repeat.every(s => s.mayDuplicate))
  assert.equal(plan.hasUnknown, true)
  assert.equal(retryPlan({}).derived, true)
})

test('checkDependencies 缺失/循环/自依赖', () => {
  const mk = (id, deps) => { const t = task(); t.id = id; t.name = id
    t.payload.spec.dependencies = deps.map(d => ({ task_id: d, on: 'success' }))
    return t }
  assert.equal(checkDependencies([mk('a', ['b']), mk('b', [])]).ok, true)
  const missing = checkDependencies([mk('a', ['ghost'])])
  assert.equal(missing.errors[0].kind, 'missing')
  const cycle = checkDependencies([mk('a', ['b']), mk('b', ['a'])])
  assert.ok(cycle.errors.some(e => e.kind === 'cycle'))
  const self = checkDependencies([mk('a', ['a'])])
  assert.ok(self.errors.some(e => e.kind === 'self'))
})

test('runConfigVersion 真字段优先、历史匹配标注推导', () => {
  assert.deepEqual(runConfigVersion({ config_version: 5 }),
    { version: 5, snapshot: null, derived: false })
  const v = runConfigVersion({ started_at: 5000 },
    [{ version: 1, at: 1000, schedule: { name: '旧' } },
     { version: 2, at: 9000, schedule: { name: '新' } }])
  assert.equal(v.version, 1); assert.equal(v.derived, true)
  assert.equal(runConfigVersion({ started_at: 1 }, []).version, null)
})
