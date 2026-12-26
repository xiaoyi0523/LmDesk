// node --test src/components/batch9/agent/agent-events.test.mjs
// Agent 事件归一化/状态归约：thinking/text/tool/chart/fileChanges/diff/approval
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  createAgentState, applyAgentEvent, normalizeAgentEvent, classifyTool,
  groupBlocks, opSummary, formatDurationParts, normalizeChart, diffStats,
  parseDiffLines, resolveApproval, fileChangeRevertable,
  toolDisplayKind, parseTableName, parseRowCount, countLogErrors, deriveSources,
  summarizeCommandLabel, truncateLabel,
} from './agent-events.js'

test('SQL 工具链：思考→Table DDL→运行中蓝字摘要→结果详情→正文→完成', () => {
  const s = createAgentState(1000)
  applyAgentEvent(s, { kind: 'thinking', text: '先看 orders 表结构' }, { now: 1100 })
  applyAgentEvent(s, { kind: 'tool_start', id: 'a', tool: 'get_table_ddl', args: { table: 'orders' } }, { now: 1200 })
  applyAgentEvent(s, { kind: 'tool_result', id: 'a', tool: 'get_table_ddl', args: { table: 'orders' }, output: 'CREATE TABLE orders (...)' }, { now: 1500 })
  applyAgentEvent(s, { kind: 'tool_start', id: 'b', tool: 'execute_sql',
    args: { sql: 'SELECT * FROM orders ORDER BY created_at DESC LIMIT 5' } }, { now: 1600 })
  const sql = s.blocks.find(b => b.id === 'b')
  assert.equal(sql.status, 'running')
  assert.equal(sql.prefix, 'SQL')
  assert.equal(sql.runningSummary, '正在查询 orders 表最近 5 行')
  assert.equal(sql.isSql, true)
  applyAgentEvent(s, { kind: 'tool_result', id: 'b', tool: 'execute_sql',
    args: { sql: 'SELECT * FROM orders ORDER BY created_at DESC LIMIT 5' }, output: '(5 rows)' }, { now: 2000 })
  assert.equal(sql.status, 'done')
  assert.equal(sql.prefix, 'Tool')
  assert.equal(sql.output, '(5 rows)')
  applyAgentEvent(s, { kind: 'text', text: '查到了' }, { now: 2100 })
  applyAgentEvent(s, { kind: 'done' }, { now: 61000 })
  assert.equal(s.status, 'done')
  assert.deepEqual(s.blocks.map(b => b.type), ['thinking', 'generic', 'generic', 'text'])
  const groups = groupBlocks(s.blocks)
  assert.deepEqual(groups.map(g => g.kind), ['thinking', 'ops', 'text'])
  assert.deepEqual(opSummary(groups[1].cards), { sql: 1, other: 1, total: 2 })
})

test('全卡片：command/diff/fileChanges/ssh-tunnel/chart/generic 分组与独立卡', () => {
  const s = createAgentState(0)
  const diff = '--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n+more'
  applyAgentEvent(s, { kind: 'tool_start', id: '1', tool: 'shell', args: { command: 'uptime' } })
  applyAgentEvent(s, { kind: 'tool_result', id: '1', tool: 'shell', output: 'load 3.8' })
  applyAgentEvent(s, { kind: 'tool_result', id: '2', tool: 'edit_file', args: { path: '/etc/nginx/nginx.conf' }, diff })
  applyAgentEvent(s, { kind: 'fileChanges', id: '3', files: [
    { path: '/etc/nginx/nginx.conf', additions: 1, deletions: 1, diff },
    { path: '/etc/my.cnf', additions: 11, deletions: 2 }] })
  applyAgentEvent(s, { kind: 'tool_result', id: '4', tool: 'ssh_tunnel',
    args: { local: '127.0.0.1:13306', remote: '127.0.0.1:3306' }, output: 'ok' })
  applyAgentEvent(s, { kind: 'tool_result', id: '5', tool: 'upload', summary: 'app.tar.gz → /opt/app/', output: 'ok' })
  applyAgentEvent(s, { kind: 'chart', id: '6', title: 'CPU', chart: {
    labels: ['mysqld', 'nginx'], series: [{ name: 'CPU %', data: [68, 11] }] } })
  assert.deepEqual(s.blocks.map(b => b.type),
    ['command', 'diff', 'fileChanges', 'ssh-tunnel', 'generic', 'chart'])
  const edit = s.blocks[1]
  assert.equal(edit.prefix, 'Edit')
  assert.equal(edit.additions, 2)
  assert.equal(edit.deletions, 1)
  const files = s.blocks[2]
  assert.equal(files.standalone, true)
  assert.equal(files.additions, 12)
  assert.equal(files.deletions, 3)
  assert.equal(s.blocks[3].summary, '127.0.0.1:13306 → 127.0.0.1:3306')
  assert.equal(s.blocks[3].prefix, 'SSH Tunnel')
  const groups = groupBlocks(s.blocks)
  assert.deepEqual(groups.map(g => g.kind), ['ops', 'fileChanges', 'ops', 'chart'])
  assert.deepEqual(opSummary(groups[2].cards), { sql: 0, other: 2, total: 2 })
})

test('审批：等待行→拒绝 denied / 允许 running，队列清空', () => {
  const s = createAgentState(0)
  const ev = applyAgentEvent(s, { kind: 'approval', id: 'ap1', tool: 'shell',
    approval: { id: 'ap1', tool: 'shell', summary: 'rm -rf /tmp/x', detail: 'rm -rf /tmp/x', reason: '递归删除' } })
  assert.equal(ev.approval.reason, '递归删除')
  assert.equal(s.approvals.length, 1)
  const card = s.blocks.find(b => b.id === 'ap1')
  assert.equal(card.status, 'awaiting')
  assert.equal(card.type, 'command')
  resolveApproval(s, 'ap1', 'deny')
  assert.equal(s.approvals.length, 0)
  assert.equal(card.status, 'denied')

  const s2 = createAgentState(0)
  applyAgentEvent(s2, { type: 'approval_request', approval_id: 'ap2', tool_name: 'edit_file',
    summary: '/etc/my.cnf' })
  applyAgentEvent(s2, { kind: 'approval_resolved', approval_id: 'ap2', decision: 'always_allow' })
  assert.equal(s2.approvals.length, 0)
  assert.equal(s2.blocks[0].status, 'running')
})

test('后端形态变体：type/event 判别、嵌套 payload、snake 字段、旧 ai-chat-data', () => {
  const s = createAgentState(0)
  applyAgentEvent(s, { reasoning_delta: '想一想' })
  applyAgentEvent(s, { delta: '正文' })
  applyAgentEvent(s, { event: 'tool_call', data: { tool_call_id: 'x1', tool_name: 'search',
    arguments: '{"path":"/etc/nginx"}' } })
  applyAgentEvent(s, { type: 'tool_output', tool_call_id: 'x1', result: '/etc/nginx/nginx.conf' })
  applyAgentEvent(s, { kind: 'file_changes', changes: [{ file_path: '/a', add: 2, del: 1 }] })
  assert.deepEqual(s.blocks.map(b => b.type), ['thinking', 'text', 'generic', 'fileChanges'])
  assert.equal(s.blocks[2].prefix, 'Search')
  assert.equal(s.blocks[2].summary, '/etc/nginx')
  assert.equal(s.blocks[2].status, 'done')
  assert.equal(s.blocks[3].files[0].path, '/a')
  assert.equal(normalizeAgentEvent({ kind: 'unknown_thing' }), null)
  assert.equal(normalizeAgentEvent(null), null)
})

test('错误与取消：运行中卡片收尾，状态落位', () => {
  const s = createAgentState(0)
  applyAgentEvent(s, { kind: 'tool_start', id: 'e1', tool: 'shell', args: { command: 'false' } })
  applyAgentEvent(s, { kind: 'tool_result', id: 'e1', tool: 'shell', error: 'exit 1' })
  assert.equal(s.blocks[0].status, 'error')
  assert.equal(s.blocks[0].error, 'exit 1')
  applyAgentEvent(s, { kind: 'error', error: '模型超时' }, { now: 5000 })
  assert.equal(s.status, 'error')
  assert.equal(s.endedAt, 5000)
})

test('classifyTool / diffStats / parseDiffLines / 时长格式', () => {
  assert.equal(classifyTool('shell'), 'command')
  assert.equal(classifyTool('ssh_tunnel'), 'ssh-tunnel')
  assert.equal(classifyTool('edit_file'), 'diff')
  assert.equal(classifyTool('make_chart'), 'chart')
  assert.equal(classifyTool('whatever', 'ssh_tunnel'), 'ssh-tunnel')
  assert.deepEqual(diffStats('+++ b\n--- a\n+x\n+y\n-z\n ctx'), { additions: 2, deletions: 1 })
  assert.deepEqual(parseDiffLines('@@ -1 +1 @@\n+a\n-b\n c').map(l => l.kind),
    ['hunk', 'add', 'del', 'ctx'])
  assert.deepEqual(formatDurationParts(47000), [{ v: 47, unit: '秒' }])
  assert.deepEqual(formatDurationParts(60000), [{ v: 1, unit: '分' }])
  assert.deepEqual(formatDurationParts(190000), [{ v: 3, unit: '分' }, { v: 10, unit: '秒' }])
})

test('normalizeChart 多形态', () => {
  const a = normalizeChart({ labels: ['a', 'b'], values: [1, 2], series_name: 'CPU %' })
  assert.deepEqual(a.labels, ['a', 'b'])
  assert.deepEqual(a.series[0].data, [1, 2])
  const b = normalizeChart([{ label: 'x', value: 3 }, { label: 'y', value: 4 }])
  assert.deepEqual(b.labels, ['x', 'y'])
  assert.deepEqual(b.series[0].data, [3, 4])
  const c = normalizeChart({ option: { title: { text: 'T' }, xAxis: { data: ['m'], name: '进程' },
    yAxis: { name: 'CPU %' }, series: [{ name: 'CPU %', type: 'line', data: [9] }] } })
  assert.equal(c.title, 'T')
  assert.equal(c.chartType, 'line')
  assert.equal(c.xName, '进程')
})

test('后端 lm-ai AgentEvent 确切形态', () => {
  const s = createAgentState(0)
  applyAgentEvent(s, { kind: 'thinking', delta: '想' })
  applyAgentEvent(s, { kind: 'tool_args', index: 0, tool_call_id: 'c1', name: 'bash', arguments_delta: '{"comm' })
  applyAgentEvent(s, { kind: 'tool_start', tool_call_id: 'c1', name: 'bash', arguments: { command: 'uptime' } })
  let card = s.blocks.find(b => b.id === 'c1')
  assert.equal(card.type, 'command')
  assert.equal(card.prefix, 'Shell')
  assert.equal(card.summary, 'uptime')
  applyAgentEvent(s, { kind: 'tool_result', tool_call_id: 'c1', name: 'bash',
    content: 'load 3.8', is_error: false, duration_ms: 42, card: { command: 'uptime', exit_code: 0 } })
  assert.equal(card.status, 'done')
  assert.equal(card.output, 'load 3.8')
  assert.equal(card.durationMs, 42)
  // 审批：name+arguments 派生摘要/详情，卡 id 用 tool_call_id
  const ev = applyAgentEvent(s, { kind: 'approval_request', approval_id: 'ap9', tool_call_id: 'c2',
    name: 'execute_sql', arguments: { sql: 'DELETE FROM users' }, reason: '写语句需审批', timeout_secs: 120 })
  assert.equal(ev.approval.summary, 'DELETE FROM users')
  assert.equal(ev.approval.detail, 'DELETE FROM users')
  assert.equal(s.blocks.find(b => b.id === 'c2').status, 'awaiting')
  applyAgentEvent(s, { kind: 'approval_resolved', approval_id: 'ap9', tool_call_id: 'c2',
    name: 'execute_sql', approved: false, timed_out: true })
  assert.equal(s.approvals.length, 0)
  assert.equal(s.blocks.find(b => b.id === 'c2').status, 'denied')
  // fileChanges changes 数组无增删数 → null；diff 事件合并统计
  applyAgentEvent(s, { kind: 'fileChanges', changes: [{ path: '/etc/my.cnf', action: 'modified', bytes: 100 }] })
  let files = s.blocks.find(b => b.type === 'fileChanges')
  assert.equal(files.additions, null)
  applyAgentEvent(s, { kind: 'diff', path: '/etc/my.cnf', diff: '--- a\n+++ b\n@@ -1 +1 @@\n-old\n+new\n+more' })
  assert.equal(files.additions, 2)
  assert.equal(files.deletions, 1)
  assert.ok(files.files[0].diff.includes('+more'))
  // 第二次 fileChanges 合并进同一卡
  applyAgentEvent(s, { kind: 'fileChanges', changes: [{ path: '/etc/nginx/nginx.conf', action: 'modified', bytes: 50 }] })
  assert.equal(s.blocks.filter(b => b.type === 'fileChanges').length, 1)
  assert.equal(files.files.length, 2)
  // chart / ssh-tunnel / todo / done cancelled
  applyAgentEvent(s, { kind: 'chart', chart: { title: '销量', chart_type: 'pie',
    labels: ['a', 'b'], series: [{ name: 's', data: [1, 2] }] } })
  assert.equal(s.blocks.find(b => b.type === 'chart').title, '销量')
  applyAgentEvent(s, { kind: 'ssh-tunnel', tunnel: { local: '127.0.0.1:13306', remote: '127.0.0.1:3306', status: 'running' } })
  assert.equal(s.blocks.find(b => b.type === 'ssh-tunnel').summary, '127.0.0.1:13306 → 127.0.0.1:3306')
  applyAgentEvent(s, { kind: 'todo', todos: [{ content: '排查', status: 'completed' }, { content: '改配置', status: 'in_progress' }] })
  assert.match(s.blocks.find(b => b.tool === 'todo_write').output, /☑ 排查/)
  applyAgentEvent(s, { kind: 'content', delta: '完了' })
  applyAgentEvent(s, { kind: 'done', steps: 2, tool_calls: 3, stopped_reason: 'cancelled' }, { now: 9000 })
  assert.equal(s.status, 'cancelled')
})

test('A07 step_limit：保留 stoppedReason，running 卡标 unknown 不标 done', () => {
  const s = createAgentState(0)
  applyAgentEvent(s, { kind: 'tool_start', tool_call_id: 'c1', name: 'bash', arguments: { command: 'sleep 9' } })
  applyAgentEvent(s, { kind: 'done', steps: 11, tool_calls: 1, stopped_reason: 'step_limit',
    usage: { prompt_tokens: 9000, completion_tokens: 300, total_tokens: 9300 } }, { now: 5000 })
  assert.equal(s.status, 'step_limit')
  assert.equal(s.stoppedReason, 'step_limit')
  assert.equal(s.usage.prompt_tokens, 9000)
  const card = s.blocks.find(b => b.id === 'c1')
  assert.equal(card.status, 'unknown')
  assert.equal(card.endReason, 'step_limit')
  // 合成普通 done 不得覆盖真实终局
  applyAgentEvent(s, { kind: 'done' }, { now: 6000 })
  assert.equal(s.status, 'step_limit')
  assert.equal(s.endedAt, 5000)
})

test('A07 stop 但有未收结果卡 → partial；审批 pending 终局标 cancelled 并清空队列', () => {
  const s = createAgentState(0)
  applyAgentEvent(s, { kind: 'tool_start', tool_call_id: 'c1', name: 'bash', arguments: {} })
  applyAgentEvent(s, { kind: 'approval_request', approval_id: 'ap1', tool_call_id: 'c2',
    name: 'bash', arguments: { command: 'rm x' }, reason: '危险', timeout_secs: 60 })
  applyAgentEvent(s, { kind: 'done', stopped_reason: 'stop' })
  assert.equal(s.status, 'partial')
  assert.equal(s.stoppedReason, 'stop')
  assert.equal(s.blocks.find(b => b.id === 'c1').status, 'unknown')
  assert.equal(s.blocks.find(b => b.id === 'c1').endReason, 'no_tool_result')
  assert.equal(s.blocks.find(b => b.id === 'c2').status, 'cancelled')
  assert.equal(s.blocks.find(b => b.id === 'c2').endReason, 'approval_cancelled')
  assert.equal(s.approvals.length, 0)
})

test('A07 cancelled/error 终局：running 卡 cancelled/unknown，状态区分', () => {
  const s = createAgentState(0)
  applyAgentEvent(s, { kind: 'tool_start', tool_call_id: 'c1', name: 'bash', arguments: {} })
  applyAgentEvent(s, { kind: 'done', stopped_reason: 'cancelled' })
  assert.equal(s.status, 'cancelled')
  assert.equal(s.blocks[0].status, 'cancelled')
  assert.equal(s.blocks[0].endReason, 'cancelled')

  const s2 = createAgentState(0)
  applyAgentEvent(s2, { kind: 'tool_start', tool_call_id: 'c1', name: 'bash', arguments: {} })
  applyAgentEvent(s2, { kind: 'error', message: '模型超时' })
  assert.equal(s2.status, 'error')
  assert.equal(s2.stoppedReason, 'error')
  assert.equal(s2.blocks[0].status, 'unknown')
  assert.equal(s2.blocks[0].endReason, 'error')
})

test('A08 无 id tool_args 分片按 index 复用，补 id 的 start/result 绑定同卡', () => {
  const s = createAgentState(0)
  applyAgentEvent(s, { kind: 'step', step: 1, max_steps: 10 })
  applyAgentEvent(s, { kind: 'tool_args', index: 0, tool_call_id: '', name: 'bash', arguments_delta: '{"comm' })
  applyAgentEvent(s, { kind: 'tool_args', index: 0, tool_call_id: '', name: 'bash', arguments_delta: 'and":"uptime"}' })
  let tools = s.blocks.filter(b => b.type === 'command')
  assert.equal(tools.length, 1)
  assert.equal(tools[0].id, 'pending-index-0')
  assert.equal(tools[0].argsText, '{"command":"uptime"}')
  // 后端补 id（tool_start 不带 index）：映射到 pending 卡并更新 id，不新建
  applyAgentEvent(s, { kind: 'tool_start', tool_call_id: 'call_1_0', name: 'bash', arguments: { command: 'uptime' } })
  tools = s.blocks.filter(b => b.type === 'command')
  assert.equal(tools.length, 1)
  assert.equal(tools[0].id, 'call_1_0')
  assert.equal(tools[0].providerId, 'call_1_0')
  applyAgentEvent(s, { kind: 'tool_result', tool_call_id: 'call_1_0', name: 'bash', content: 'ok', is_error: false })
  assert.equal(tools[0].status, 'done')
  assert.equal(s.blocks.filter(b => b.type === 'command').length, 1)
})

test('A08 多 index 并行分片互不串卡，result 按顺序绑定最早 pending', () => {
  const s = createAgentState(0)
  applyAgentEvent(s, { kind: 'step', step: 1, max_steps: 10 })
  applyAgentEvent(s, { kind: 'tool_args', index: 0, tool_call_id: '', name: 'bash', arguments_delta: '{}' })
  applyAgentEvent(s, { kind: 'tool_args', index: 1, tool_call_id: '', name: 'read', arguments_delta: '{}' })
  applyAgentEvent(s, { kind: 'tool_args', index: 0, tool_call_id: '', name: 'bash', arguments_delta: '' })
  assert.equal(s.blocks.length, 2)
  applyAgentEvent(s, { kind: 'tool_start', tool_call_id: 'id-a', name: 'bash', arguments: {} })
  applyAgentEvent(s, { kind: 'tool_result', tool_call_id: 'id-a', name: 'bash', content: 'a', is_error: false })
  applyAgentEvent(s, { kind: 'tool_start', tool_call_id: 'id-b', name: 'read', arguments: {} })
  assert.equal(s.blocks.find(b => b.id === 'id-a').tool, 'bash')
  assert.equal(s.blocks.find(b => b.id === 'id-b').tool, 'read')
  assert.equal(s.blocks.length, 2)
})

test('A08 重复 provider call id 产生第二张独立卡，不合并已完成卡', () => {
  const s = createAgentState(0)
  applyAgentEvent(s, { kind: 'tool_start', tool_call_id: 'dup', name: 'bash', arguments: { command: 'one' } })
  applyAgentEvent(s, { kind: 'tool_result', tool_call_id: 'dup', name: 'bash', content: '1', is_error: false })
  applyAgentEvent(s, { kind: 'tool_start', tool_call_id: 'dup', name: 'bash', arguments: { command: 'two' } })
  const cards = s.blocks.filter(b => b.providerId === 'dup')
  assert.equal(cards.length, 2)
  assert.equal(cards[0].id, 'dup')
  assert.equal(cards[0].status, 'done')
  assert.equal(cards[0].output, '1')
  assert.equal(cards[1].id, 'dup#2')
  assert.equal(cards[1].status, 'running')
  applyAgentEvent(s, { kind: 'tool_result', tool_call_id: 'dup', name: 'bash', content: '2', is_error: false })
  assert.equal(cards[1].status, 'done')
  assert.equal(cards[1].output, '2')
  assert.equal(cards[0].output, '1')
})

test('A09 normalizeChart 保留 pie，无效数值保留 null 不伪造 0', () => {
  const pie = normalizeChart({ chart_type: 'pie', labels: ['a', 'b', 'c'],
    series: [{ name: '占比', data: [3, null, 'x'] }] })
  assert.equal(pie.chartType, 'pie')
  assert.deepEqual(pie.series[0].data, [3, null, null])
  const zero = normalizeChart({ chart_type: 'pie', labels: ['a', 'b'],
    series: [{ data: [0, 2] }] })
  assert.deepEqual(zero.series[0].data, [0, 2])
  // ECharts pie 形态 {name,value}
  const echarts = normalizeChart({ series: [{ type: 'pie',
    data: [{ name: '甲', value: 5 }, { name: '乙', value: null }] }] })
  assert.equal(echarts.chartType, 'pie')
  assert.deepEqual(echarts.labels, ['甲', '乙'])
  assert.deepEqual(echarts.series[0].data, [5, null])
  // bar/line 不回归，未知类型原样保留待组件明示
  assert.equal(normalizeChart({ chart_type: 'bar', labels: ['a'], series: [{ data: [1] }] }).chartType, 'bar')
  assert.equal(normalizeChart({ chart_type: 'line', labels: ['a'], series: [{ data: [1] }] }).chartType, 'line')
  assert.equal(normalizeChart({ chart_type: 'scatter', labels: ['a'], series: [{ data: [1] }] }).chartType, 'scatter')
  const s = createAgentState(0)
  applyAgentEvent(s, { kind: 'chart', chart: { chart_type: 'pie', labels: ['a'],
    series: [{ data: [1] }] } })
  assert.equal(s.blocks.find(b => b.type === 'chart').chartType, 'pie')
})

test('A10 同路径不同 asset/ledger 分行保留身份，远端不可撤销', () => {
  const s = createAgentState(0)
  applyAgentEvent(s, { kind: 'fileChanges', changes: [
    { path: '/etc/app.conf', action: 'modified', ledger_id: 'led-1', asset_id: '', remote: false },
    { path: '/etc/app.conf', action: 'modified', ledger_id: 'led-2', asset_id: 'srv-a', remote: true, scope: 'remote' },
    { path: '/etc/app.conf', action: 'modified', asset_id: 'srv-b', remote: true },
  ] })
  const block = s.blocks.find(b => b.type === 'fileChanges')
  assert.equal(block.files.length, 3)
  assert.deepEqual(block.files.map(f => f.ledger_id), ['led-1', 'led-2', ''])
  assert.deepEqual(block.files.map(f => f.asset_id), ['', 'srv-a', 'srv-b'])
  assert.equal(new Set(block.files.map(f => f.key)).size, 3)
  assert.equal(fileChangeRevertable(block.files[0]), true)
  assert.equal(fileChangeRevertable(block.files[1]), true)
  assert.equal(fileChangeRevertable(block.files[2]), false)
  // 同 ledger 重发只更新不累加、不新增行
  applyAgentEvent(s, { kind: 'fileChanges', changes: [
    { path: '/etc/app.conf', ledger_id: 'led-1', additions: 4, deletions: 1 }] })
  applyAgentEvent(s, { kind: 'fileChanges', changes: [
    { path: '/etc/app.conf', ledger_id: 'led-1', additions: 4, deletions: 1 }] })
  assert.equal(block.files.length, 3)
  assert.equal(block.files[0].additions, 4)
  // 无身份同 asset+path 多次编辑累加
  const s2 = createAgentState(0)
  applyAgentEvent(s2, { kind: 'fileChanges', changes: [{ path: '/a', additions: 1, deletions: 0 }] })
  applyAgentEvent(s2, { kind: 'fileChanges', changes: [{ path: '/a', additions: 2, deletions: 1 }] })
  const b2 = s2.blocks.find(b => b.type === 'fileChanges')
  assert.equal(b2.files.length, 1)
  assert.equal(b2.files[0].additions, 3)
  // 身份后到并入无身份行
  applyAgentEvent(s2, { kind: 'fileChanges', changes: [{ path: '/a', ledger_id: 'led-9', additions: 3, deletions: 1 }] })
  assert.equal(b2.files.length, 1)
  assert.equal(b2.files[0].ledger_id, 'led-9')
  assert.equal(b2.files[0].additions, 3)
})

test('场景链建议工具结果出独立建议卡（折叠不藏）', () => {
  const s = createAgentState(1000)
  applyAgentEvent(s, { kind: 'tool_start', id: 'sg1',
    tool: 'open_designer', args: { asset_id: 'a1', table: 'orders' } },
    { now: 1100 })
  applyAgentEvent(s, { kind: 'tool_result', id: 'sg1',
    tool: 'open_designer', output: '已生成建议卡（只预填，未执行）',
    card: { suggestion: { kind: 'designer', asset_id: 'a1',
      table: 'orders', indexes: [{ name: 'idx_o_user',
        columns: ['user_id'] }] } } }, { now: 1200 })
  const block = s.blocks.find(b => b.type === 'suggestion')
  assert.ok(block)
  assert.equal(block.standalone, true)
  assert.equal(block.suggestion.table, 'orders')
  assert.ok(groupBlocks(s.blocks).some(g => g.kind === 'suggestion'))
})

test('过程展示：上下文注入→技能→表卡/日志/进度→来源去重', () => {
  const s = createAgentState(1000)
  applyAgentEvent(s, { kind: 'context', status: 'running',
    items: [{ kind: 'database', label: '生产库', source: '生产库' }] }, { now: 1000 })
  applyAgentEvent(s, { kind: 'skill', skills: [{ id: 'caveman', name: 'caveman', level: 'full' }] }, { now: 1000 })
  applyAgentEvent(s, { kind: 'context', status: 'done',
    items: [{ kind: 'database', label: '生产库（12 张表结构）', source: '生产库' }] }, { now: 1400 })
  assert.equal(s.blocks[0].type, 'context')
  assert.equal(s.blocks[0].status, 'done')
  assert.equal(s.blocks[1].type, 'skill')
  assert.equal(s.blocks[1].skills[0].level, 'full')

  applyAgentEvent(s, { kind: 'tool_start', id: 'q1', tool: 'execute_sql',
    args: { sql: 'SELECT * FROM orders LIMIT 5', database: 'shop' } }, { now: 1500 })
  applyAgentEvent(s, { kind: 'tool_result', id: 'q1', tool: 'execute_sql',
    args: { sql: 'SELECT * FROM orders LIMIT 5', database: 'shop' },
    output: 'id | amount\n1 | 9\n(5 rows)' }, { now: 1900 })
  const sql = s.blocks.find(b => b.id === 'q1')
  assert.equal(toolDisplayKind(sql), 'database')
  assert.equal(parseTableName(sql), 'orders')
  assert.equal(parseRowCount(sql), 5)

  applyAgentEvent(s, { kind: 'tool_result', id: 'l1', tool: 'docker_logs',
    args: { container: 'lmdesk-web' }, output: 'ok\nERROR boom\nfailed x' }, { now: 2000 })
  const logs = s.blocks.find(b => b.id === 'l1')
  assert.equal(toolDisplayKind(logs), 'logs')
  assert.equal(countLogErrors(logs.output), 2)

  applyAgentEvent(s, { kind: 'tool_start', id: 'u1', tool: 'upload', summary: 'a.tgz' }, { now: 2100 })
  applyAgentEvent(s, { kind: 'tool_update', id: 'u1', tool: 'upload', progress: 68 }, { now: 2200 })
  const up = s.blocks.find(b => b.id === 'u1')
  assert.equal(up.progress, 68)
  assert.equal(toolDisplayKind(up), 'progress')
  applyAgentEvent(s, { kind: 'tool_result', id: 'u1', tool: 'upload', output: 'done' }, { now: 2300 })
  assert.equal(up.progress, 100)

  assert.deepEqual(deriveSources(s).map(x => x.label),
    ['生产库', 'orders 表', 'lmdesk-web 日志'])
})

test('来源胶囊：长命令压成摘要、EVAL 不带脚本、全文进 detail', () => {
  const scan = Array(6).fill('SCAN 0 COUNT 200 MATCH bull*').join('\n')
  assert.equal(summarizeCommandLabel(scan), 'SCAN ×6')
  assert.equal(summarizeCommandLabel('DBSIZE INFO memory INFO keyspace'), 'DBSIZE · INFO ×2')
  assert.equal(summarizeCommandLabel('GET user_status:1'), 'GET user_status:1')
  const lua = 'EVAL "local c={} repeat local r=redis.call(\'SCAN\',cur) until cur==\'0\' return c" 0'
  const evalLabel = summarizeCommandLabel(lua)
  assert.match(evalLabel, /^EVAL · Lua 脚本 \d+ 字$/)
  assert.ok(!evalLabel.includes('redis.call'))
  assert.ok(truncateLabel('x'.repeat(100)).length <= 42)

  const s = createAgentState(1000)
  applyAgentEvent(s, { kind: 'context', status: 'done',
    items: [{ kind: 'database', label: '本机 Redis', source: '本机 Redis' }] }, { now: 1000 })
  applyAgentEvent(s, { kind: 'tool_result', id: 'r1', tool: 'redis_command',
    args: { command: scan }, output: 'ok' }, { now: 1100 })
  applyAgentEvent(s, { kind: 'tool_result', id: 'r2', tool: 'redis_command',
    args: { command: lua }, output: 'ok' }, { now: 1200 })
  const sources = deriveSources(s)
  assert.deepEqual(sources.map(x => x.label),
    ['本机 Redis', 'SCAN ×6', evalLabel])
  assert.equal(sources[1].detail, scan)
  assert.equal(sources[2].detail, lua)
  for (const src of sources) assert.ok(src.label.length <= 42)
  // 工具卡 summary 同样是短摘要，不再整段命令
  assert.equal(s.blocks.find(b => b.id === 'r1').summary, 'SCAN ×6')
})
