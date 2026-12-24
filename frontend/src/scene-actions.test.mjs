import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  dbAutomationDrafts, connBackupDraftIntent, connectionInfoText,
  monitorSourceIdForAsset, slowQueryActions, failureActions,
  runFromFeedItem, suggestionIntent, suggestionFromTool,
} from './scene-actions.js'

const asset = { id: 'a1', name: '生产库', type: 'MySQL', host: 'db.example.com',
  port: 3306, raw: { id: 'a1', kind: 'mysql', username: 'root',
    database: 'app', password: 'secret' } }

test('表右键五项草稿：预填连接/库/表，恒停用未授权', () => {
  const drafts = dbAutomationDrafts({ asset, db: 'app', table: 'orders' })
  assert.deepEqual(drafts.map(d => d.key),
    ['backup-table', 'backup-db', 'archive-cleanup', 'growth-monitor',
     'slow-patrol'])
  for (const d of drafts) {
    assert.equal(d.intent.kind, 'open-automation-draft')
    assert.equal(d.intent.mode, 'prefill')
    assert.equal(d.intent.payload.draft.enabled, false)
    assert.equal(d.intent.payload.draft.authorized, false)
    assert.equal(d.intent.payload.draft.targets[0].asset_id, 'a1')
  }
  const backup = drafts[0].intent.payload.draft
  assert.equal(backup.steps[0].action, 'backup_db')
  assert.deepEqual(backup.steps[0].config.tables, ['orders'])
  const cleanup = drafts[2].intent.payload.draft
  assert.equal(cleanup.steps[0].approval, true)
  const growth = drafts[3].intent.payload.draft
  assert.equal(growth.triggers[0].config.event, 'alert_firing')
})

test('连接备份草稿与连接信息脱敏（不含真密码）', () => {
  const intent = connBackupDraftIntent(asset)
  assert.equal(intent.payload.draft.enabled, false)
  const text = connectionInfoText(asset)
  assert.match(text, /mysql:\/\/root:\*\*\*@db\.example\.com:3306\/app/)
  assert.doesNotMatch(text, /secret/)
})

test('监控源 id 与 syncSources 同口径', () => {
  assert.equal(monitorSourceIdForAsset(
    { id: 's1', type: 'SSH', raw: { kind: 'ssh' } }), 'ssh:s1')
  assert.equal(monitorSourceIdForAsset(
    { id: 'd1', type: 'Docker', raw: { kind: 'docker' } }), 'docker:d1')
  assert.equal(monitorSourceIdForAsset(asset), null)
})

test('慢查询下一步：建索引预填/问 AI 带 SQL/建巡检', () => {
  const actions = slowQueryActions({ asset,
    sql: 'SELECT * FROM orders WHERE user_id = 1', evidence: 'avg_ms=900' })
  assert.deepEqual(actions.map(a => a.key), ['add-index', 'ask-ai', 'patrol'])
  const designer = actions[0].intent
  assert.equal(designer.kind, 'open-designer')
  assert.equal(designer.mode, 'prefill')
  assert.equal(designer.target.table, 'orders')
  assert.deepEqual(designer.payload.prefill.indexes[0].columns, ['user_id'])
  assert.match(actions[1].intent.payload.text, /avg_ms=900/)
  assert.equal(actions[2].intent.kind, 'open-automation-draft')
})

test('失败四按钮：重试 confirm-execute 只失败目标、日志/问 AI/改任务', () => {
  const run = { id: 'run1', task_id: 't1', task_name: '每晚备份',
    status: 'partial', error: '连接超时',
    steps: [{ name: '备份', action: 'backup_db', targets: [
      { target: '本机', target_index: 0, status: 'completed' },
      { target: '生产库', target_index: 1, status: 'failed' }] }] }
  const recent = [{ status: 'failed', error: '超时' },
    { status: 'completed' }, { status: 'failed', error: '磁盘满' }]
  const actions = failureActions(run, recent)
  assert.deepEqual(actions.map(a => a.key),
    ['retry', 'log', 'ask-ai', 'edit'])
  assert.equal(actions[0].intent.kind, 'retry-run')
  assert.equal(actions[0].intent.mode, 'confirm-execute')
  assert.deepEqual(actions[0].intent.payload.failedTargets,
    ['备份 → 生产库'])
  assert.equal(actions[1].intent.kind, 'open-run')
  assert.equal(actions[1].intent.target.runId, 'run1')
  assert.match(actions[2].intent.payload.text, /最近三次运行/)
  assert.match(actions[2].intent.payload.text, /磁盘满/)
  assert.equal(actions[3].intent.payload.editTask, true)
})

test('feed 失败卡转 run 形状', () => {
  const run = runFromFeedItem({ id: 'task-failed:t9', title: '备份失败',
    quick: { kind: 'retry-task', payload: 't9' } })
  assert.equal(run.task_id, 't9')
})

test('AI 建议意图恒 prefill，草稿停用未授权', () => {
  const designer = suggestionIntent({ kind: 'designer', asset_id: 'a1',
    schema: 'app', table: 'orders',
    indexes: [{ name: 'idx_o_user', columns: ['user_id'] }] })
  assert.equal(designer.kind, 'open-designer')
  assert.equal(designer.mode, 'prefill')
  assert.equal(designer.payload.prefill.indexes[0].name, 'idx_o_user')
  const auto = suggestionIntent({ kind: 'automation',
    draft: { name: '巡检', enabled: true, authorized: true,
      steps: [{ id: 's1', action: 'patrol', config: {} }] } })
  assert.equal(auto.payload.draft.enabled, false)
  assert.equal(auto.payload.draft.authorized, false)
  const term = suggestionIntent({ kind: 'terminal', command: 'df -h' },
    'builtin:local-terminal')
  assert.equal(term.target.assetId, 'builtin:local-terminal')
  assert.equal(term.mode, 'prefill')
  const fromTool = suggestionFromTool('open_terminal_prefill',
    { command: 'top' })
  assert.equal(fromTool.kind, 'terminal')
  // R14：三个新增工具的工具卡落点都只生成 prefill 意图
  const dTool = suggestionFromTool('open_designer',
    { asset_id: 'a1', schema: 'app', table: 'orders',
      indexes: [{ name: 'idx_o_user', columns: ['user_id'] }] })
  assert.equal(dTool.kind, 'designer')
  assert.equal(suggestionIntent(dTool).kind, 'open-designer')
  assert.equal(suggestionIntent(dTool).mode, 'prefill')
  const aTool = suggestionFromTool('create_automation_draft',
    {}, { suggestion: { kind: 'automation', draft: {
      name: '巡检', enabled: true, authorized: true,
      steps: [{ id: 's1', action: 'patrol', config: {} }] } } })
  assert.equal(aTool.kind, 'automation')
  const aIntent = suggestionIntent(aTool)
  assert.equal(aIntent.payload.draft.enabled, false)
  assert.equal(aIntent.payload.draft.authorized, false)
  assert.equal(suggestionFromTool('no_such_tool', {}), null)
})
