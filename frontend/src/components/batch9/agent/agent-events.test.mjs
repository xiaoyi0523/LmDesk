// node --test src/components/batch9/agent/agent-events.test.mjs
// Agent 事件归一化/状态归约：thinking/text/tool/chart/fileChanges/diff/approval
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  createAgentState, applyAgentEvent, normalizeAgentEvent, classifyTool,
  groupBlocks, opSummary, formatDurationParts, normalizeChart, diffStats,
  parseDiffLines, resolveApproval,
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
