// 路线图任务D 前端逻辑测试：与后端 lm-monitor/lm-ai 同口径的兜底逻辑。
import test from 'node:test'
import assert from 'node:assert/strict'
import {
  rankSlow, alignMetrics, healthReport, evaluateRule, classifyObservations,
  mergeIncidents, diskForecast, certLevel, emptySpaceStore, spaceApply,
  evaluateCheck, diffReports, exportCheckMarkdown, runChecks,
  aiSqlInsight, aiHealth, aiPlan, aiDoc, redactText,
} from './roadmap-d.js'

test('DIAG01 慢SQL排名与时间窗', () => {
  const rows = [
    { digest: 'a', total_ms: 500, avg_ms: 50, exec_count: 10, rows_examined: 100, last_seen_ms: 1000 },
    { digest: 'b', total_ms: 300, avg_ms: 3, exec_count: 100, rows_examined: 9999, last_seen_ms: 2000 },
    { digest: 'c', total_ms: 900, avg_ms: 900, exec_count: 1, rows_examined: 5, last_seen_ms: 99999 },
  ]
  assert.equal(rankSlow(rows, 'total_ms')[0].digest, 'c')
  assert.equal(rankSlow(rows, 'exec_count')[0].digest, 'b')
  assert.equal(rankSlow(rows, 'avg_ms', [0, 5000])[0].digest, 'a')
})

test('DIAG03 对齐缺失空白 DIAG06 未知不判健康', () => {
  const aligned = alignMetrics([
    { ts_ms: 0, qps: 10 }, { ts_ms: 500, qps: 20 }, { ts_ms: 3000, qps: 30 },
  ], 0, 3000, 1000)
  assert.equal(aligned[0].qps, 15)
  assert.equal(aligned[1].qps, null)
  const report = healthReport([
    { title: '无权限', severity: 'info', evidence: 'e', deduction: 0, status: 'unknown' },
  ])
  assert.equal(report.grade, 'unknown')
  assert.equal(report.score, 100)
})

test('ALERT01 尖峰不报警持续只报一次并恢复', () => {
  const rule = {
    id: 'r1', name: 'CPU高', target_id: 'h1', metric: 'cpu_percent',
    threshold: 90, duration_secs: 60, recovery_threshold: 80, recovery_duration_secs: 30, enabled: true,
  }
  const s = (ts_ms, value) => ({ target_id: 'h1', metric: 'cpu_percent', ts_ms, value })
  assert.equal(evaluateRule(rule, [s(0, 95), s(30000, 95), s(40000, 10)]).length, 0)
  const events = evaluateRule(rule, [
    s(0, 95), s(60000, 96), s(120000, 97), s(180000, 85), s(240000, 70), s(270000, 70),
  ])
  assert.deepEqual(events.map((e) => e.kind), ['firing', 'recovered'])
})

test('ALERT02 分类区分与合并 ALERT04 预测与证书', () => {
  const o = (kind, status, value, threshold) => ({
    target_id: 'h1', target_name: '生产机', kind, status, ts_ms: 1000, detail: 'd', value, threshold,
  })
  const incidents = classifyObservations([
    o('server_offline', 'target_fault'), o('database_unavailable', 'collect_failed'),
    o('slow_query', 'permission_denied'), o('backup_overdue', 'target_fault', 48, 24),
    o('container_exited', 'ok'),
  ])
  assert.equal(incidents.length, 4)
  assert.equal(incidents[0].severity, 'critical')
  assert.equal(incidents[1].severity, 'unknown')
  const merged = mergeIncidents([...incidents, { ...incidents[0], id: 'x2', first_seen_ms: 2000 }])
  assert.equal(merged[0].count, 2)
  assert.equal(diskForecast([[0, 100], [86400000, 200]], 1000).status, 'insufficient_history')
  const pts = [0, 1, 2, 3, 4].map((d) => [d * 86400000, 100 + d * 100])
  assert.equal(diskForecast(pts, 1000).status, 'exhausting')
  assert.equal(certLevel(-1), 'expired')
  assert.equal(certLevel(3), 'critical')
  assert.ok(!redactText('host 10.0.0.1 password=x').includes('10.0.0.1'))
  assert.ok(!redactText('password=x').includes('password=x'))
})

test('SPACE01-04 引用/恢复/关联/搜索', async () => {
  let store = emptySpaceStore()
  const assets = [{ id: 'a1', name: '主库', kind: 'mysql', host: '10.0.0.9', port: 3306, database: 'app' }]
  store = (await spaceApply(store, 'add_project', { id: 'p1', name: '灵萌', created_at_ms: 0 }, assets)).store
  store = (await spaceApply(store, 'add_project', { id: 'p2', name: '报表', created_at_ms: 0 }, assets)).store
  store = (await spaceApply(store, 'link', { project_id: 'p1', asset_id: 'a1', env: '生产', role: '主库' }, assets)).store
  store = (await spaceApply(store, 'link', { project_id: 'p2', asset_id: 'a1', env: '生产', role: '主库' }, assets)).store
  const resolved = (await spaceApply(store, 'resolve', { project_id: 'p1' }, assets)).result
  assert.equal(resolved[0].target_label, 'mysql://10.0.0.9:3306/app')
  store = (await spaceApply(store, 'save_session', {
    project_id: 'p1', active_tab_id: 't1', terminal_layout: '{}', saved_at_ms: 1,
    tabs: [{ id: 't1', kind: 'sql', title: '查询', asset_id: 'a1', sql_draft: 'DELETE FROM t', filter: '' }],
  }, assets)).store
  const plan = (await spaceApply(store, 'restore', { project_id: 'p1' }, assets)).result
  assert.equal(plan.tabs[0].auto_run, false)
  assert.equal(plan.tabs[0].reconnect_available, true)
  store = (await spaceApply(store, 'add_relation', { kind: 'database_host', from_id: 'a1', to_id: 'host1', note: '' }, assets)).store
  const jump = (await spaceApply(store, 'jump', { database_asset_id: 'a1', at_ms: 1000000, window_ms: 300000 }, assets)).result
  assert.deepEqual(jump.host_asset_ids, ['host1'])
  const hits = (await spaceApply(store, 'search', {
    query: 'orders', project_id: 'p1',
    items: [{ id: '1', kind: 'table', title: 'orders', project_id: 'p1', project_name: '灵萌', env: '生产', asset_id: 'a1', keywords: '' }],
  }, assets)).result
  assert.equal(hits[0].item.project_name, '灵萌')
  store = (await spaceApply(store, 'delete_project', { project_id: 'p1' }, assets)).store
  assert.equal(store.refs.length, 1, '删项目只移除关联')
})

test('CHECK01-04 状态/对比/脱敏导出/并发超时隔离', async () => {
  const item = (id) => ({
    id, name: `检查${id}`, project_id: 'p1', env: '生产', target_id: 'h1',
    target_name: '10.0.0.1 主机', metric: 'cpu', warn_threshold: 80, fail_threshold: 95,
    unit: '%', detail_ref: 'monitor:h1',
  })
  const obs = (item_id, value, status) => ({ item_id, sampled_at_ms: 1000, value, status, detail: 'password=x' })
  const items = [item('a'), item('b'), item('c')]
  const prev = evaluateCheck(items, [obs('a', 90, 'collected'), obs('b', 90, 'collected'), obs('c', 10, 'collected')], 'r0', 'manual', 0, 1)
  const curr = evaluateCheck(items, [obs('a', 99, 'collected'), obs('b', 10, 'collected'), obs('c', null, 'permission_denied')], 'r1', 'scheduled', 2, 3)
  assert.deepEqual(curr.conclusions.map((c) => c.status), ['fail', 'ok', 'permission_denied'])
  const diff = diffReports(prev, curr)
  assert.deepEqual(diff.map((d) => d.change), ['persistent', 'recovered', 'unknown'])
  const md = exportCheckMarkdown(curr, diff)
  assert.ok(md.includes('持续') && !md.includes('10.0.0.1') && !md.includes('password=x'))
  let peak = 0; let running = 0
  const got = await runChecks(items, 2, 100, async (i) => {
    running += 1; peak = Math.max(peak, running)
    await new Promise((r) => setTimeout(r, i.id === 'b' ? 500 : 20))
    running -= 1
    return obs(i.id, 10, 'collected')
  })
  assert.equal(got.length, 3)
  assert.equal(got.filter((o) => o.status === 'timeout').length, 1)
  assert.ok(peak <= 2)
})

test('AI01-05 事实推断/关联/审批失效/文档/摘要兜底', async () => {
  const insight = await aiSqlInsight({
    sql: "SELECT * FROM orders WHERE user_id = 1 AND status = 'x'",
    schema: 'orders(id,user_id,status)', plan: 'Seq Scan on orders',
    slow_samples: ['password=abc'], existing_indexes: ['orders:user_id'],
  })
  assert.ok(insight.inferences.some((i) => i.includes('status')))
  assert.ok(!insight.user_prompt.includes('password=abc'))
  const health = await aiHealth({
    project_name: '灵萌', check_lines: ['CPU 92% 10.0.0.1 password=x'],
    problem_count: 1, unknown_count: 1, trend_lines: ['新增 1'], todo_items: ['处理 CPU'],
  }, [
    { id: '1', kind: 'host', ts_ms: 0, title: '主机异常', detail: '', source_ref: 'ref:1' },
    { id: '2', kind: 'database', ts_ms: 60000, title: '慢查询', detail: '', source_ref: 'ref:2' },
  ], null)
  assert.equal(health.summary.model_fallback, true)
  assert.equal(health.summary.raw_check_lines.length, 1)
  assert.ok(!health.summary.redacted_preview.includes('10.0.0.1'))
  assert.equal(health.correlations[0].evidence_ids.length, 2)
  const step = (target) => ({
    id: 's1', target, action: '重启容器', impact_scope: '单容器',
    recoverable: '可回滚', approval: 'approved',
  })
  const approved = await aiPlan([step('host-a')], null, [])
  const valid = await aiPlan([step('host-a')], approved.plan.fingerprint, [])
  assert.equal(valid.approval_valid, true)
  const changed = await aiPlan([step('host-b')], approved.plan.fingerprint, [])
  assert.equal(changed.approval_valid, false, '换目标原审批失效')
  const doc = await aiDoc({
    materials: [
      { id: 'm1', kind: 'schema', title: 'orders 表', content: 'id 主键', source: '连接 生产主库', selected: true },
      { id: 'm2', kind: 'incident', title: '故障', content: '不应出现', source: '工单', selected: false },
    ],
  }, '数据库文档')
  assert.ok(doc.markdown.includes('orders 表') && !doc.markdown.includes('不应出现'))
})
