// node --test src/api/schedule.test.mjs
// 定时任务专项审计 S01/S02/S03/S12/S16/S20 前端契约测试：
// DTO 形状与 Rust Schedule 兼容、秒/毫秒口径、invoke 参数名、
// 维护窗口/变量/动作 config 形状、JS cron、历史状态映射。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  newSchedule, normalizeSchedule, toWireSchedule, emptyStep,
  secOf, msToSec, secToMs, fmtTimeSec, fmtTime, computeNext,
  parseCron, nextCronRuns, scheduleArgs, normalizeRun, runNowToast,
  configToWire, configFromWire, MISSED_POLICIES, CONCURRENCY_POLICIES,
  triggerFromWire, triggerToWire, draftToSchedule,
  validateDagIr, dagScheduleStep, stripAuthorizationFields,
  isExternalDraft, confirmExternalDraft,
} from './schedule.js'

test('S01 新建 DTO 与 Rust Schedule 兼容：枚举字符串 + 时间非 null 数字', () => {
  const wire = toWireSchedule(newSchedule({ name: '新建任务' }))
  assert.ok(MISSED_POLICIES.includes(wire.missed), wire.missed)
  assert.ok(CONCURRENCY_POLICIES.includes(wire.concurrency), wire.concurrency)
  for (const k of ['anchor_at', 'last_run_at', 'next_run_at', 'run_at',
    'timeout_secs', 'interval_minutes', 'hour', 'minute', 'weekday'])
    assert.equal(typeof wire[k], 'number', k)
  const sched = wire.payload.spec.schedule
  for (const k of ['run_at', 'active_from', 'active_to'])
    assert.equal(typeof sched[k], 'number', `spec.schedule.${k}`)
  assert.equal(wire.payload.action, 'pipeline')
  assert.equal(wire.payload.spec.policies.miss, wire.missed)
  // 目标并发是数字，与顶层防重入枚举是两个概念
  assert.equal(typeof wire.payload.spec.policies.concurrency, 'number')
})

test('S01 旧值迁移：latest/all/数字 concurrency 归一为后端枚举', () => {
  assert.equal(normalizeSchedule({ missed: 'latest' }).missed, 'run_once')
  assert.equal(normalizeSchedule({ missed: 'all' }).missed, 'run_all')
  assert.equal(normalizeSchedule({ missed: 'skip' }).missed, 'skip')
  assert.equal(normalizeSchedule({ concurrency: 1 }).concurrency, 'skip_if_running')
  assert.equal(normalizeSchedule({
    payload: { action: 'pipeline', spec: { policies: { overlap: 'parallel' } } },
  }).concurrency, 'allow_parallel')
  const wire = toWireSchedule({ name: 'x', kind: 'daily',
    payload: { action: 'pipeline', spec: { policies: { overlap: 'queue', miss: 'latest' } } } })
  assert.equal(wire.concurrency, 'queue')
  assert.equal(wire.missed, 'run_once')
  assert.equal(wire.payload.spec.policies.overlap, 'queue')
})

test('S01 DTO roundtrip：wire -> normalize -> wire 形状稳定', () => {
  const draft = newSchedule({ name: '备份', kind: 'once' })
  draft.payload.spec.schedule.run_at = 1798027500
  draft.payload.spec.variables = [
    { key: 'dir', value: '/data', secret: false },
    { key: 'token', value: 's3cret', secret: true },
    { key: '', value: '丢弃空键', secret: false },
  ]
  draft.payload.spec.policies.maintenance =
    { enabled: true, from: '02:00', to: '04:00', extra: [{ from: '12:00', to: '13:00' }] }
  const wire1 = toWireSchedule(draft)
  const back = normalizeSchedule(wire1)
  const wire2 = toWireSchedule(back)
  assert.deepEqual(wire2, wire1)
  // 编辑器形状恢复：变量 array（含 secret）、维护窗口 object
  assert.deepEqual(back.payload.spec.variables, [
    { key: 'dir', value: '/data', secret: false },
    { key: 'token', value: 's3cret', secret: true },
  ])
  assert.equal(back.payload.spec.policies.maintenance.enabled, true)
  assert.equal(back.payload.spec.policies.maintenance.from, '02:00')
  assert.deepEqual(back.payload.spec.policies.maintenance.extra,
    [{ from: '12:00', to: '13:00' }])
})

test('S01 旧 remind/script payload 不被 normalize/toWire 删除', () => {
  const legacy = { id: 'old-1', name: '旧提醒', kind: 'daily', hour: 9,
    payload: { action: 'remind', body: '喝水', target_asset_id: 'a1' } }
  const draft = normalizeSchedule(legacy)
  assert.equal(draft.payload.action, 'remind')
  assert.equal(draft.payload.body, '喝水')
  assert.ok(draft.payload.spec, '编辑器占位 spec 存在')
  const wire = toWireSchedule(draft)
  assert.deepEqual(wire.payload,
    { action: 'remind', body: '喝水', target_asset_id: 'a1' })
  const script = toWireSchedule({ name: '旧脚本', kind: 'interval',
    payload: { action: 'script', body: 'echo hi', timeout_secs: 30 } })
  assert.equal(script.payload.action, 'script')
  assert.equal(script.payload.body, 'echo hi')
})

test('S02 秒/毫秒：wire 秒、显示乘 1000、输入除 1000、毫秒旧值归一', () => {
  // 后端秒值 1798027500 = 2026-12-23 12:05 UTC（本地时区只验往返不验墙钟）
  assert.equal(secToMs(1798027500), 1798027500000)
  assert.equal(msToSec(1798027500000), 1798027500)
  assert.equal(secOf(1798027500), 1798027500)
  assert.equal(secOf(1798027500000), 1798027500)
  assert.equal(secOf(null), 0)
  assert.equal(secOf(''), 0)
  assert.equal(fmtTimeSec(1798027500), fmtTime(1798027500000))
  assert.notEqual(fmtTimeSec(1798027500).slice(0, 4), '1970')
  // 草稿里误填毫秒（如旧版 getTime()）保存时归一为秒，不发 1000 倍
  const wire = toWireSchedule({ name: 'x', kind: 'once', anchor_at: 1798027500000,
    payload: { action: 'pipeline', spec: { schedule: {
      run_at: 1798027500000, active_from: 1798027500000, active_to: null } } } })
  assert.equal(wire.anchor_at, 1798027500)
  assert.equal(wire.run_at, 1798027500)
  assert.equal(wire.payload.spec.schedule.run_at, 1798027500)
  assert.equal(wire.payload.spec.schedule.active_from, 1798027500)
  assert.equal(wire.payload.spec.schedule.active_to, 0)
  // computeNext 入参秒、返回毫秒（日历口径）
  const at = computeNext({ name: 'x', kind: 'once', enabled: true,
    payload: { action: 'pipeline', spec: { schedule: { run_at: 1798027500 } } } },
    1798027400000)
  assert.equal(at, 1798027500000)
})

test('S03 invoke 参数名：camelCase 对齐 Rust 参数', () => {
  const s = newSchedule({ name: 'x' })
  assert.deepEqual(Object.keys(scheduleArgs.upsert(s)), ['schedule'])
  assert.deepEqual(scheduleArgs.runs('', 50), { taskId: '', limit: 50 })
  assert.deepEqual(scheduleArgs.runs(null, 50), { taskId: '', limit: 50 })
  assert.deepEqual(scheduleArgs.runs('t1', 10), { taskId: 't1', limit: 10 })
  assert.deepEqual(scheduleArgs.import('{}'), { jsonText: '{}' })
  assert.deepEqual(scheduleArgs.globalVarsSet([{ key: 'a', value: '1' }]),
    { variables: [{ key: 'a', value: '1' }] })
  assert.deepEqual(scheduleArgs.templateSave('t1', '名'), { taskId: 't1', name: '名' })
  assert.deepEqual(scheduleArgs.approve('r1', true), { runId: 'r1', approved: true })
  assert.deepEqual(scheduleArgs.replay('r1'), { runId: 'r1' })
  assert.deepEqual(scheduleArgs.calendar(1000, 2000), { from: 1000, to: 2000 })
  assert.deepEqual(scheduleArgs.nextRuns('0 3 * * *', 5),
    { expr: '0 3 * * *', n: 5 })
  assert.deepEqual(scheduleArgs.rollback('t1', 2), { id: 't1', version: 2 })
  assert.deepEqual(scheduleArgs.export(['a']), { ids: ['a'] })
  // 所有参数名不得出现 snake_case（Tauri 默认 camelCase）
  const all = [scheduleArgs.list(), scheduleArgs.delete('x'),
    scheduleArgs.runNow('x'), scheduleArgs.dryRun(s), scheduleArgs.runs('x'),
    scheduleArgs.calendar(1, 2), scheduleArgs.nextRuns('* * * * *'),
    scheduleArgs.templates(), scheduleArgs.templateSave('x', ''),
    scheduleArgs.export([]), scheduleArgs.import(''), scheduleArgs.versions('x'),
    scheduleArgs.rollback('x', 1), scheduleArgs.trashList(),
    scheduleArgs.trashRestore('x'), scheduleArgs.approve('x', false),
    scheduleArgs.health(), scheduleArgs.replay('x'),
    scheduleArgs.globalVarsGet(), scheduleArgs.globalVarsSet([])]
  for (const args of all)
    for (const k of Object.keys(args)) assert.ok(!k.includes('_'), k)
  // upsert 发的是 wire DTO 而非草稿形状
  const wire = scheduleArgs.upsert(s).schedule
  assert.ok(Array.isArray(wire.payload.spec.policies.maintenance))
  assert.equal(typeof wire.payload.spec.variables, 'object')
})

test('S12 维护窗口 array、任务变量 object（保留 secret）、timeout 0 语义', () => {
  const draft = newSchedule({ name: 'x' })
  draft.payload.spec.policies.maintenance =
    { enabled: false, from: '02:00', to: '04:00', extra: [] }
  assert.deepEqual(toWireSchedule(draft).payload.spec.policies.maintenance, [])
  draft.payload.spec.policies.maintenance.enabled = true
  assert.deepEqual(toWireSchedule(draft).payload.spec.policies.maintenance,
    [{ from: '02:00', to: '04:00' }])
  draft.payload.spec.variables = [{ key: 'token', value: 'v', secret: true }]
  assert.deepEqual(toWireSchedule(draft).payload.spec.variables,
    { token: { value: 'v', secret: true } })
  // 后端 object 变量读回编辑器不被清空（审计复现项）
  const back = normalizeSchedule({ name: 'x', payload: { action: 'pipeline',
    spec: { variables: { token: { value: 'v', secret: true }, plain: 'p' } } } })
  assert.deepEqual(back.payload.spec.variables, [
    { key: 'token', value: 'v', secret: true },
    { key: 'plain', value: 'p', secret: false },
  ])
  // step timeout 0 = 默认 600，不发 0 让后端 clamp 成 1 秒
  assert.equal(emptyStep().timeout_secs, 600)
  const d2 = newSchedule({ name: 'x' })
  d2.payload.spec.steps[0].timeout_secs = 0
  assert.equal(toWireSchedule(d2).payload.spec.steps[0].timeout_secs, 600)
  // url/port_probe config timeout 0 删除走后端默认
  assert.ok(!('timeout_secs' in configToWire('url', { url: 'https://x', timeout_secs: 0 })))
  assert.ok(!('timeout_secs' in configToWire('port_probe', { host: 'h', timeout_secs: '0' })))
})

test('S12 动作字段与后端执行器对齐', () => {
  assert.deepEqual(
    configToWire('backup_db', { dest: '/bak', database: 'orders', tables: 'a, b', keep: '7' }),
    { dir: '/bak', schema: 'orders', tables: ['a', 'b'], keep: 7 })
  assert.deepEqual(configFromWire('backup_db', { dir: '/bak', tables: ['a', 'b'] }),
    { dir: '/bak', tables: 'a,b' })
  assert.equal(configToWire('compress', { source: '/a', dest: '/a.tgz' }).path, '/a')
  assert.equal(configToWire('notify', { title: 't', body: '正文' }).text, '正文')
  assert.deepEqual(configToWire('sync', { items: '[{"id":"1","sql":"SELECT 1"}]' }).items,
    [{ id: '1', sql: 'SELECT 1' }])
  assert.throws(() => configToWire('sync', { items: '不是JSON' }), /JSON/)
  const loop = configToWire('loop',
    { items: '["a","b"]', inner_action: 'local_command', inner_command: 'echo {{item}}' })
  assert.deepEqual(loop.items, ['a', 'b'])
  assert.deepEqual(loop.inner,
    { action: 'local_command', config: { command: 'echo {{item}}' } })
  const url = configToWire('url', { url: 'https://x', headers: 'X-A: 1\nX-B: 2',
    query: 'a=1&b=2', expect_text: 'ok', expect_status: '200' })
  assert.deepEqual(url.headers, { 'X-A': '1', 'X-B': '2' })
  assert.deepEqual(url.query, { a: '1', b: '2' })
  assert.equal(url.contains, 'ok')
  assert.equal(url.expect_status, 200)
  const notify = configToWire('notify',
    { title: 't', channels: 'feed,email', email_to: 'a@b.c', email_host: 'smtp.x' })
  assert.deepEqual(notify.channels, ['feed', 'email'])
  assert.deepEqual(notify.email, { to: 'a@b.c', host: 'smtp.x' })
  // 通知策略 email 字符串旧形状 -> object
  const wire = toWireSchedule({ name: 'x', payload: { action: 'pipeline', spec: {
    policies: { notify: { email: 'ops@example.com', channels: ['email'] } } } } })
  assert.equal(wire.payload.spec.policies.notify.email.to, 'ops@example.com')
  // 旧任务自带 SMTP 归一保留（后端回退读取），新任务只带收件人走全局
  const legacy = toWireSchedule({ name: 'x', payload: { action: 'pipeline', spec: {
    policies: { notify: { channels: ['email'],
      email: { host: 'mail.old.com', port: 587, to: 'old@example.com' } } } } } })
  assert.equal(legacy.payload.spec.policies.notify.email.host, 'mail.old.com')
  assert.equal(legacy.payload.spec.policies.notify.email.port, 587)
  assert.equal(configToWire('cleanup_data', { table: 't', condition: 'id>1', batch: '500' }).where, 'id>1')
  assert.equal(configToWire('cleanup_data', { table: 't', batch: '500' }).batch_size, 500)
  assert.equal(configToWire('disk_analysis', { path: '/', threshold: '85' }).threshold_percent, 85)
  assert.equal(configToWire('cert_check', { domain: 'example.com' }).host, 'example.com')
  assert.equal(configToWire('redis_bigkeys', { threshold_kb: '1024' }).threshold_bytes, 1048576)
  assert.equal(configFromWire('redis_bigkeys', { threshold_bytes: 1048576 }).threshold_kb, 1024)
  assert.equal(configToWire('dns', { domain: 'x.com', record: 'TXT', expect: 'v=spf' }).record_type, 'TXT')
  assert.equal(configToWire('js_script', { code: 'console.log(1)' }).body, 'console.log(1)')
  assert.equal(configFromWire('python', { body: 'print(1)' }).code, 'print(1)')
  assert.deepEqual(
    configToWire('subtask', { task_id: 't2', params: 'a=1\nb=2' }).variables,
    { a: '1', b: '2' })
  assert.deepEqual(
    configToWire('local_command', { command: 'ls', workdir: '/tmp', env: 'A=1' }),
    { command: 'ls', cwd: '/tmp', env: { A: '1' } })
})

test('S16 JS cron：月份/周名称、2/5 步长、拒绝 */0 与越界', () => {
  const jan = parseCron('0 9 * JAN MON')
  assert.deepEqual([...jan.mon], [1])
  assert.deepEqual([...jan.dow], [1])
  assert.deepEqual([...parseCron('0 9 * jan mon-fri').dow], [1, 2, 3, 4, 5])
  assert.deepEqual([...parseCron('2/5 * * * *').min],
    [2, 7, 12, 17, 22, 27, 32, 37, 42, 47, 52, 57])
  assert.deepEqual([...parseCron('0 9 * * 7').dow], [0])
  assert.ok(parseCron('@daily'))
  assert.ok(parseCron('0 9 ? * MON'))
  for (const bad of ['*/0 * * * *', '60 * * * *', '0 24 * * *', '0 9 32 * *',
    '0 9 * 13 *', '0 9 * * 8', '0 9 * FOO *', '5-2 * * * *', '1,,2 * * * *',
    '*/x * * * *', '0 9 * *', '0 9 * * * * *', '', 'a b c d e',
    '0 9 * JANUARY *', '1-2-3 * * * *'])
    assert.equal(parseCron(bad), null, bad)
  // 下次执行：周一 9 点（本地时区构造，避免时区假设）
  const from = new Date(2026, 0, 4, 12, 0, 0).getTime() // 2026-01-04 周日
  const next = nextCronRuns('0 9 * * MON', 1, from)[0]
  const d = new Date(next)
  assert.equal(d.getDay(), 1)
  assert.equal(d.getHours(), 9)
  assert.equal(nextCronRuns('*/0 * * * *', 5, from).length, 0)
  // n 上限与无解表达式不死循环
  assert.ok(nextCronRuns('* * * * *', 10000, from).length <= 100)
  assert.equal(nextCronRuns('0 0 30 2 *', 1, from).length, 0)
})

test('S20 历史状态映射与立即执行 toast 区分 queued', () => {
  const run = normalizeRun({ id: 'r1', status: 'success',
    started_at: 1798027500000, finished_at: 0, duration_ms: 0,
    steps: [{ id: 's1', status: 'success' }] })
  assert.equal(run.status, 'completed')
  assert.equal(run.steps[0].status, 'completed')
  // 历史时间后端已是毫秒，不重复乘
  assert.equal(run.started_at, 1798027500000)
  assert.equal(run.finished_at, null)
  assert.equal(normalizeRun({ status: 'completed' }).status, 'completed')
  assert.match(runNowToast({ status: 'queued' }, '任务'), /已入队/)
  assert.match(runNowToast({ status: 'running' }, '任务'), /已开始执行/)
  assert.match(runNowToast({ status: 'completed' }, '任务'), /已执行完成/)
  assert.match(runNowToast({ status: 'success' }, '任务'), /已执行完成/)
  assert.match(runNowToast({ status: 'cancelled' }, '任务'), /已取消/)
  assert.match(runNowToast({ status: 'awaiting_approval' }, '任务'), /等待审批/)
  assert.doesNotMatch(runNowToast({ status: 'queued' }, '任务'), /已执行/)
})

test('阶段0 触发器旧形状迁移 canonical（保存不再被后端拒）', () => {
  const conn = triggerFromWire({ type: 'connection',
    config: { event: 'offline', threshold_ms: '500' } })
  assert.equal(conn.type, 'conn')
  assert.equal(conn.config.on, 'offline')
  assert.equal(conn.config.event, undefined)
  assert.equal(conn.config.threshold_ms, 500)
  const metric = triggerFromWire({ type: 'metric',
    config: { metric: 'mem', duration_sec: 60, threshold: '90' } })
  assert.equal(metric.config.metric, 'memory')
  assert.equal(metric.config.duration_secs, 60)
  assert.equal(metric.config.duration_sec, undefined)
  const hb = triggerFromWire({ type: 'heartbeat',
    config: { interval_min: 10, grace_min: 5 } })
  assert.equal(hb.config.interval_sec, 600)
  assert.equal(hb.config.interval_min, undefined)
  const file = triggerFromWire({ type: 'file',
    config: { path: '/tmp/x', threshold_mb: 2 } })
  assert.equal(file.config.size_threshold_bytes, 2 * 1024 * 1024)
  // conn 缺 asset_id 时从 targets 首个填充（后端运行时按此匹配）
  const wired = triggerToWire({ type: 'connection', config: { event: 'online' } },
    [{ type: 'ssh', asset_id: 'a1' }])
  assert.equal(wired.type, 'conn')
  assert.equal(wired.config.asset_id, 'a1')
})

test('阶段0 draftToSchedule 三种入参恒停用未授权', () => {
  const ai = draftToSchedule({ name: '备份', cron: '0 3 * * *',
    target_asset_id: 'db1',
    nodes: [{ id: 'n1', action: 'backup_db', name: '备份',
      config: { preauthorized: true }, parallel_group: 'g1', rollback: 'undo' }],
    edges: [] })
  assert.equal(ai.id, '')
  assert.equal(ai.enabled, false)
  assert.equal(ai.payload.spec.steps[0].action, 'backup_db')
  assert.equal(ai.payload.spec.steps[0].config.preauthorized, undefined)
  assert.equal(ai.payload.spec.steps[0].parallel_group, 'g1')
  assert.equal(ai.payload.spec.targets[0].asset_id, 'db1')
  const dag = draftToSchedule({ name: '编排',
    nodes: [{ id: 'n1', action: 'patrol' }, { id: 'n2', action: 'notify' }],
    edges: [{ from: 'n1', to: 'n2', condition: 'success' }] })
  assert.equal(dag.enabled, false)
  assert.equal(dag.payload.spec.steps.length, 2)
  assert.equal(dag.payload.spec.steps[1].condition, 'success')
  const spec = draftToSchedule({ name: '骨架', enabled: true,
    targets: [], steps: [], triggers: [{ type: 'connection',
      config: { event: 'offline' } }] })
  assert.equal(spec.enabled, false)
  assert.equal(spec.payload.spec.triggers[0].type, 'conn')
  assert.ok(spec.payload.spec.steps.length >= 1)
})

test('R01 DAG IR：[second,first,third] 边保留、按依赖调度不按数组序', () => {
  const task = draftToSchedule({ name: '编排',
    nodes: [
      { id: 'second', action: 'notify', target_asset_id: 'ssh-1',
        target_type: 'ssh', approval: true },
      { id: 'first', action: 'health', target_asset_id: 'db-1',
        target_type: 'db' },
      { id: 'third', action: 'notify', target_asset_id: 'redis-1',
        target_type: 'redis' },
    ],
    edges: [
      { id: 'e-ok', from: 'first', to: 'second', condition: 'success' },
      { id: 'e-bad', from: 'first', to: 'third', condition: 'failure' },
    ] })
  const spec = task.payload.spec
  // 节点顺序原样保留（IR），边完整持久化且 id 不变
  assert.deepEqual(spec.steps.map(s => s.id), ['second', 'first', 'third'])
  assert.deepEqual(spec.edges, [
    { id: 'e-ok', from: 'first', to: 'second', condition: 'success' },
    { id: 'e-bad', from: 'first', to: 'third', condition: 'failure' },
  ])
  // 节点各自目标不被压成首个资产，approval 屏障保留
  assert.deepEqual(spec.steps.map(s => s.target_asset_id),
    ['ssh-1', 'db-1', 'redis-1'])
  assert.deepEqual(spec.targets.map(t => t.asset_id).sort(),
    ['db-1', 'redis-1', 'ssh-1'])
  assert.equal(spec.steps[0].approval, true)
  // 调度：first 未终结时只有 first 就绪；成功→second 就绪 third 跳过；
  // 失败→third 就绪 second 跳过
  assert.deepEqual(dagScheduleStep(spec.steps, spec.edges, {}),
    { ready: ['first'], skipped: [] })
  assert.deepEqual(
    dagScheduleStep(spec.steps, spec.edges, { first: 'success' }),
    { ready: ['second'], skipped: ['third'] })
  assert.deepEqual(
    dagScheduleStep(spec.steps, spec.edges, { first: 'failure' }),
    { ready: ['third'], skipped: ['second'] })
  // wire 往返不丢边/目标/审批
  const wire = toWireSchedule(task)
  assert.deepEqual(wire.payload.spec.edges, spec.edges)
  assert.equal(wire.payload.spec.steps[0].target_asset_id, 'ssh-1')
  assert.equal(wire.payload.spec.steps[0].approval, true)
  const back = normalizeSchedule(wire)
  assert.deepEqual(back.payload.spec.edges, spec.edges)
})

test('R01 DAG 校验：环/悬空边/不可表达条件/重复 id 拒绝保存不丢弃', () => {
  assert.throws(() => draftToSchedule({ name: 'x',
    nodes: [{ id: 'a', action: 'health' }, { id: 'b', action: 'notify' }],
    edges: [{ from: 'a', to: 'b', condition: 'cpu>90' }] }), /不可表达/)
  assert.throws(() => draftToSchedule({ name: 'x',
    nodes: [{ id: 'a', action: 'health' }, { id: 'b', action: 'notify' }],
    edges: [{ from: 'a', to: 'b' }, { from: 'b', to: 'a' }] }), /环/)
  assert.throws(() => draftToSchedule({ name: 'x',
    nodes: [{ id: 'a', action: 'health' }],
    edges: [{ from: 'a', to: 'ghost' }] }), /不存在的节点/)
  assert.equal(validateDagIr(
    [{ id: 'a' }, { id: 'a' }], []).ok, false)
  // join any：任一入边满足即就绪；all：须全部满足
  const nodes = [{ id: 'a' }, { id: 'b' }, { id: 'c', join_policy: 'any' },
    { id: 'd', join_policy: 'all' }]
  const edges = [
    { from: 'a', to: 'c', condition: 'success' },
    { from: 'b', to: 'c', condition: 'success' },
    { from: 'a', to: 'd', condition: 'success' },
    { from: 'b', to: 'd', condition: 'success' },
  ]
  assert.deepEqual(dagScheduleStep(nodes, edges,
    { a: 'success', b: 'failure' }), { ready: ['c'], skipped: ['d'] })
})

test('R02 外部草稿嵌套预授权全部剥除：顶层/loop/rollback/subtask 参数', () => {
  const task = draftToSchedule({ name: '外部', enabled: true,
    preauthorized: true, authorized: true,
    payload: { action: 'pipeline', preauthorized: true, spec: {
      preauthorized: true, pre_authorized: true,
      targets: [{ type: 'db', asset_id: 'db-1', label: '库' }],
      steps: [
        { id: 's1', action: 'loop', config: { preauthorized: true,
          inner: { action: 'sql', config: { sql: 'delete',
            preauthorized: true, pre_authorized: true } } },
          rollback: { action: 'sql', config: { preauthorized: true } } },
        { id: 's2', action: 'subtask', config: { task_id: 't1',
          params: 'preauthorized=true\nfoo=bar',
          variables: { preauthorized: 'true', keep: '1' } } },
      ],
      triggers: [], schedule: { cron: '0 3 * * *' },
    } } })
  assert.equal(task.enabled, false)
  assert.equal(isExternalDraft(task), true)
  const text = JSON.stringify(task.payload)
  assert.ok(!text.includes('preauthorized'), text)
  assert.ok(!text.includes('pre_authorized'), text)
  assert.ok(!text.includes('"authorized"'), text)
  // subtask 合法参数保留（variables 形态归一为 params 文本）
  assert.ok(text.includes('keep=1'), text)
  // 未确认时即使改成启用落 wire，授权仍被剥、标记仍在
  const sneaky = JSON.parse(JSON.stringify(task))
  sneaky.enabled = true
  sneaky.payload.spec.steps[0].config.preauthorized = true
  sneaky.payload.spec.preauthorized = true
  const wire = toWireSchedule(sneaky)
  assert.ok(!JSON.stringify(wire.payload).includes('preauthorized'))
  assert.equal(wire.payload.spec.external_draft, true)
  // 用户审查确认后标记清除，自己勾选的预授权才保留
  confirmExternalDraft(sneaky)
  const confirmed = toWireSchedule(sneaky)
  assert.equal(confirmed.payload.spec.external_draft, undefined)
  assert.equal(confirmed.payload.spec.steps[0].config.preauthorized, true)
  // DAG 草稿形态同样递归剥除（节点 config 与 rollback 对象内）
  const dag = draftToSchedule({ name: 'dag', preauthorized: true,
    nodes: [{ id: 'n1', action: 'sql',
      config: { sql: 'delete', preauthorized: true },
      rollback: { action: 'sql', config: { preauthorized: true } } }],
    edges: [] })
  assert.ok(!JSON.stringify(dag.payload).includes('preauthorized'))
  assert.equal(isExternalDraft(dag), true)
  // stripAuthorizationFields 本身递归数组/对象
  const raw = stripAuthorizationFields(
    { a: [{ preauthorized: 1, b: { skip_approval: true, c: 2 } }] })
  assert.deepEqual(raw, { a: [{ b: { c: 2 } }] })
})
