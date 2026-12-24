import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  truncateLog, erTableActions, designerSavedActions,
  dockerContainerActions, monitorContainerIntent, transferFailureActions,
  diskDirActions, pathFromSelection, terminalPathIntent, redisKeyActions,
  redisBigKeyActions, redisConsoleErrorIntent, queryKindFill,
  aiQueryPrompt, extractQueryForKind, connFailureActions,
  searchNextSteps, parseSettingTarget, settingIntent,
  settingTargetForFeedItem, crossModuleMenuItems,
  serverAdminMonitorIntent, monitorServerAdminIntent, loadSceneUsage,
  recordSceneUsage, orderByUsage, usageBasisText, predictionNextStep,
} from './scene-actions2.js'

const mysql = { id: 'a1', name: '生产库', type: 'MySQL',
  host: 'db.example.com', port: 3306, raw: { id: 'a1', kind: 'mysql' } }
const docker = { id: 'd1', name: 'Docker 主机', type: 'Docker',
  host: '10.0.0.2', port: 2375, raw: { id: 'd1', kind: 'docker' } }
const redis = { id: 'r1', name: '缓存', type: 'Redis', host: '10.0.0.3',
  port: 6379, raw: { id: 'r1', kind: 'redis' } }
const ssh = { id: 's1', name: '服务器', type: 'SSH', host: '10.0.0.4',
  port: 22, raw: { id: 's1', kind: 'ssh' } }

test('日志截断保留尾部并标注', () => {
  const log = Array.from({ length: 200 }, (_, i) => 'line' + i).join('\n')
  const r = truncateLog(log, { maxLines: 10, maxChars: 10000 })
  assert.equal(r.truncated, true)
  assert.match(r.text, /line199/)
  assert.doesNotMatch(r.text, /line0\n/)
  assert.match(r.note, /共 200 行/)
  assert.equal(truncateLog('a\nb').truncated, false)
})

test('ER 节点五出口 + 设计器保存回跳', () => {
  const acts = erTableActions({ asset: mysql, db: 'app', table: 'orders',
    columns: [{ name: 'id', data_type: 'bigint' }] })
  assert.deepEqual(acts.map(a => a.key),
    ['open-data', 'new-query', 'design', 'ask-ai', 'export-ddl'])
  assert.equal(acts[0].intent.kind, 'open-table')
  assert.match(acts[1].intent.payload.sql, /FROM orders/)
  assert.equal(acts[1].intent.mode, 'prefill')
  assert.match(acts[3].intent.payload.text, /id bigint/)
  assert.equal(acts[4].intent, null)
  const saved = designerSavedActions({ asset: mysql, db: 'app',
    table: 'orders' })
  assert.deepEqual(saved.map(a => a.intent.kind),
    ['open-er', 'open-table'])
  assert.equal(saved[0].intent.payload.highlight, 'orders')
})

test('Docker 容器：监控高亮/问 AI 带截断日志/重启清理草稿停用', () => {
  const logs = Array.from({ length: 300 }, (_, i) => 'log' + i).join('\n')
  const acts = dockerContainerActions({ asset: docker,
    container: { id: 'c1', name: 'web', image: 'nginx', state: 'running' },
    logs })
  assert.equal(acts[0].intent.target.monitorSourceId, 'docker:d1')
  assert.equal(acts[0].intent.payload.highlight, 'web')
  assert.match(acts[1].intent.payload.text, /日志已截断/)
  assert.match(acts[1].intent.payload.text, /log299/)
  for (const a of acts.slice(2)) {
    assert.equal(a.intent.payload.draft.enabled, false)
    assert.equal(a.intent.payload.draft.authorized, false)
    assert.equal(a.intent.payload.draft.steps[0].approval, true)
    assert.equal(a.intent.payload.draft.targets[0].container, 'web')
  }
  assert.equal(acts[2].intent.payload.draft.steps[0].action,
    'restart_service')
  const back = monitorContainerIntent({ asset: docker,
    container: { id: 'c1', name: 'web' }, tab: 'log' })
  assert.equal(back.target.containerId, 'c1')
  assert.equal(back.payload.containerTab, 'log')
})

test('传输失败：重试 confirm/打开目标目录/问 AI 带错误', () => {
  const acts = transferFailureActions({ name: 'a.zip', direction: 'upload',
    assetId: 's1', assetName: '服务器', localPath: '/tmp/a.zip',
    remotePath: '/srv/data/a.zip', error: 'permission denied' })
  assert.equal(acts[0].confirm, true)
  assert.equal(acts[1].intent.kind, 'open-files')
  assert.equal(acts[1].intent.target.path, '/srv/data')
  assert.match(acts[2].intent.payload.text, /permission denied/)
})

test('磁盘大目录：文件浏览器/清理草稿/终端 du 预填；禁删禁用清理', () => {
  const acts = diskDirActions({ source: { kind: 'ssh', asset: ssh },
    path: '/var/log', level: 'safe' })
  assert.equal(acts[0].intent.target.assetId, 's1')
  assert.equal(acts[0].intent.target.path, '/var/log')
  assert.equal(acts[1].intent.payload.draft.enabled, false)
  assert.equal(acts[1].intent.payload.draft.steps[0].action,
    'cleanup_files')
  assert.match(acts[2].intent.payload.command, /du -h -d 1 '\/var\/log'/)
  assert.equal(acts[2].intent.mode, 'prefill')
  const forbidden = diskDirActions({ source: { kind: 'local' },
    path: '/etc', level: 'forbidden' })
  assert.equal(forbidden[1].disabled, true)
  assert.match(forbidden[1].reason, /禁删/)
  assert.equal(forbidden[1].intent, null)
  assert.equal(forbidden[2].intent.target.assetId,
    'builtin:local-terminal')
})

test('终端选中路径解析与打开目录', () => {
  assert.equal(pathFromSelection('/var/log/app.log:12'), '/var/log/app.log')
  assert.equal(pathFromSelection('hello world'), null)
  const intent = terminalPathIntent({ asset: ssh,
    selection: '/var/log/app.log' })
  assert.equal(intent.kind, 'open-files')
  assert.equal(intent.target.path, '/var/log')
  assert.equal(terminalPathIntent({ asset: ssh, selection: 'abc' }), null)
})

test('Redis 键/大 key/控制台报错补链', () => {
  const key = redisKeyActions({ asset: redis, db: 0,
    key: { key: 'session:1', type: 'string', ttl: 60, size: '1KB' } })
  assert.match(key[0].intent.payload.text, /session:1/)
  assert.equal(key[1].intent.payload.draft.steps[0].action,
    'redis_bigkeys')
  assert.equal(key[1].intent.payload.draft.enabled, false)
  assert.equal(key[2].disabled, true)
  assert.match(key[2].reason, /没有监控数据源/)
  const big = redisBigKeyActions({ asset: redis, db: 2,
    row: { key: 'cache:all', type: 'hash', memory: 99999999,
      length: 1000, ttl: -1 } })
  assert.equal(big[0].intent.target.table, 'cache:all')
  assert.equal(big[0].intent.target.db, '2')
  assert.equal(big[1].intent.payload.draft.steps[0].action, 'approval')
  assert.match(big[2].intent.payload.text, /cache:all/)
  const err = redisConsoleErrorIntent({ asset: redis, command: 'GET x',
    error: 'WRONGTYPE' })
  assert.match(err.payload.text, /WRONGTYPE/)
})

test('fill 按 queryKind 分发：mongo/es 拒绝 SQL', () => {
  assert.equal(queryKindFill('mongo', 'db.users.find({})').ok, true)
  assert.equal(queryKindFill('mongo', 'SELECT * FROM users').ok, false)
  assert.equal(queryKindFill('es', '{"query":{"match_all":{}}}').ok, true)
  assert.equal(queryKindFill('es', 'SELECT 1').ok, false)
  assert.equal(queryKindFill('es', 'not json').ok, false)
  assert.equal(queryKindFill('sql', 'SELECT 1').ok, true)
  assert.match(aiQueryPrompt('mongo', '查用户'), /mongosh/)
  assert.match(aiQueryPrompt('es', '查日志'), /DSL/)
  assert.equal(extractQueryForKind('mongo',
    '```js\ndb.users.aggregate([])\n```'), 'db.users.aggregate([])')
  assert.equal(extractQueryForKind('es', '结果 {"query":{}} 完毕'),
    '{"query":{}}')
  assert.equal(extractQueryForKind('es', '没有 json'), '')
})

test('连接失败排查链四按钮', () => {
  const acts = connFailureActions({ asset: mysql, error: 'timeout' })
  assert.deepEqual(acts.map(a => a.key),
    ['tunnel', 'terminal-probe', 'ask-ai', 'edit'])
  assert.equal(acts[0].intent.kind, 'open-tunnel')
  assert.match(acts[1].intent.payload.command, /ping -c 3 db\.example\.com/)
  assert.match(acts[1].intent.payload.command, /telnet db\.example\.com 3306/)
  assert.equal(acts[1].intent.target.assetId, 'builtin:local-terminal')
  assert.equal(acts[1].intent.mode, 'prefill')
  assert.match(acts[2].intent.payload.text, /timeout/)
  assert.equal(acts[3].intent.kind, 'edit-conn')
  const noHost = connFailureActions({ asset: { id: 'x', name: '本地' } })
  assert.equal(noHost[1].disabled, true)
})

test('全局搜索下一步按类型', () => {
  const table = searchNextSteps({ name: 'orders', table: 'orders',
    db: 'app', asset: mysql })
  assert.deepEqual(table.map(a => a.key), ['open-data', 'design', 'er'])
  const key = searchNextSteps({ name: 'k1', table: 'k1', objKind: 'key',
    asset: redis })
  assert.equal(key[0].key, 'open-key')
  const cont = searchNextSteps({ kind: 'container', name: 'web',
    containerId: 'c1', asset: docker })
  assert.deepEqual(cont.map(a => a.key), ['detail', 'logs'])
  assert.equal(cont[1].intent.payload.containerTab, 'log')
  const task = searchNextSteps({ kind: 'task', name: '备份', taskId: 't1' })
  assert.equal(task[0].intent.kind, 'open-run')
  const file = searchNextSteps({ kind: 'file', name: 'a.log',
    path: '/var/log', asset: ssh })
  assert.equal(file[0].intent.kind, 'open-files')
})

test('设置深链解析与首页卡推断', () => {
  assert.deepEqual(parseSettingTarget('general/安静时段'),
    { page: 'general', row: '安静时段' })
  assert.deepEqual(parseSettingTarget(''), { page: 'general', row: '' })
  const intent = settingIntent({ page: 'general', row: '安静时段' })
  assert.equal(intent.kind, 'open-settings')
  assert.equal(intent.target.settingRow, '安静时段')
  assert.deepEqual(settingTargetForFeedItem({ title: '安静时段已开启',
    action: { kind: 'setting', target: '' } }),
    { page: 'general', row: '安静时段' })
})

test('右键跨模块五类：适用性与禁用原因', () => {
  const table = crossModuleMenuItems('table',
    { asset: mysql, db: 'app', table: 'orders' })
  assert.deepEqual(table.map(a => a.key),
    ['build-task', 'ask-ai', 'open-er', 'open-monitor'])
  assert.equal(table[0].submenu.length, 5)
  assert.equal(table[3].disabled, true) // MySQL 无监控源
  assert.match(table[3].reason, /没有监控数据源/)
  const key = crossModuleMenuItems('key',
    { asset: redis, key: { key: 'k1', type: 'string' } })
  assert.equal(key[2].disabled, true)
  const cont = crossModuleMenuItems('container',
    { asset: docker, container: { name: 'web' } })
  assert.equal(cont[2].disabled, false)
  assert.equal(cont[2].intent.payload.highlight, 'web')
  const file = crossModuleMenuItems('file',
    { asset: ssh, path: '/var/log/app.log' })
  assert.equal(file[0].intent.payload.draft.enabled, false)
  assert.equal(file[2].disabled, false) // SSH 有监控源
  const conn = crossModuleMenuItems('connection', { asset: ssh })
  assert.deepEqual(conn.map(a => a.key),
    ['build-task', 'ask-ai', 'open-monitor', 'tunnel', 'via-tunnel'])
  assert.equal(conn[4].intent.payload.viaTunnel, true)
})

test('ServerAdmin 与监控互跳', () => {
  assert.equal(serverAdminMonitorIntent(ssh).target.monitorSourceId,
    'ssh:s1')
  const back = monitorServerAdminIntent({ id: 'ssh:s1', name: '服务器',
    asset: ssh })
  assert.equal(back.target.assetId, 's1')
  assert.equal(back.payload.openServerAdmin, true)
})

test('动态学习：使用计数排序与依据文案', () => {
  const store = new Map()
  const storage = { getItem: k => store.get(k) || null,
    setItem: (k, v) => store.set(k, v) }
  recordSceneUsage('retry', storage)
  recordSceneUsage('retry', storage)
  recordSceneUsage('log', storage)
  const usage = loadSceneUsage(storage)
  assert.equal(usage.retry, 2)
  const acts = [{ key: 'log', label: '看日志' },
    { key: 'retry', label: '重试' }, { key: 'edit', label: '改任务' }]
  assert.deepEqual(orderByUsage(acts, usage).map(a => a.key),
    ['retry', 'log', 'edit'])
  assert.match(usageBasisText(acts, usage), /重试×2/)
  assert.equal(usageBasisText(acts, {}), '')
})

test('预测卡推荐下一步', () => {
  const disk = predictionNextStep({ kind: 'disk', prediction: '磁盘将满',
    action: { kind: 'monitor', target: 'local' } })
  assert.equal(disk.intent.target.monitorTab, 'disk')
  const offline = predictionNextStep({ kind: 'offline',
    prediction: '连接将离线', asset_id: 'a1', body: 'timeout' }, [mysql])
  assert.equal(offline.key, 'pred-probe')
  assert.equal(predictionNextStep({ kind: 'info' }), null)
})
