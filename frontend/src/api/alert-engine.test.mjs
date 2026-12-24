import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  canonicalMetric, normalizeAlertRule, ruleFromTriggerConfig,
  triggerConfigFromRule, createAlertEngine, evaluateRuleSamples,
  samplesFromSnapshot, alertCenter, recordAlertEvent, ackIncident,
  silenceIncident, activeIncidents, alertDiagnoseCommand,
  alertTerminalIntent, alertMonitorIntent, alertAutomationDraftIntent,
  alertAskAiIntent, alertFeedItems,
} from './alert-engine.js'

test('canonical 字段迁移：旧 metric/target_id/recovery_threshold', () => {
  assert.equal(canonicalMetric('cpu_percent'), 'cpu')
  assert.equal(canonicalMetric('mem'), 'memory')
  assert.equal(canonicalMetric('disk_percent'), 'disk')
  const r = normalizeAlertRule({ id: 'r1', target_id: 'a1',
    metric: 'memory_percent', threshold: 90, recovery_threshold: 80,
    duration_sec: 60 })
  assert.equal(r.asset_id, 'a1')
  assert.equal(r.metric, 'memory')
  assert.equal(r.hysteresis, 10)
  assert.equal(r.duration_secs, 60)
})

test('触发器 config 与规则互转同一份阈值', () => {
  const rule = ruleFromTriggerConfig({ metric: 'memory', op: '>=',
    threshold: 92, hysteresis: 5, duration_secs: 120 })
  assert.equal(rule.asset_id, 'local')
  assert.equal(rule.metric, 'memory')
  const cfg = triggerConfigFromRule(rule)
  assert.deepEqual(cfg, { metric: 'memory', op: 'ge', threshold: 92,
    hysteresis: 5, duration_secs: 120 })
})

test('状态机：持续时长+连续次数才 firing，回滞带不恢复，静默后 reminder', () => {
  const engine = createAlertEngine()
  const rule = { id: 'r', asset_id: '*', metric: 'cpu', threshold: 90,
    hysteresis: 5, consecutive: 2, duration_secs: 60, silence_secs: 300 }
  const s = (value, at) => ({ asset_id: 'local', metric: 'cpu', value, at })
  assert.equal(engine.ingest(rule, s(95, 0)), null)
  assert.equal(engine.ingest(rule, s(95, 30)), null) // 时长未满
  assert.equal(engine.ingest(rule, s(95, 60))?.kind, 'firing')
  assert.equal(engine.ingest(rule, s(88, 90)), null) // 回滞带内
  assert.equal(engine.ingest(rule, s(96, 200)), null) // 静默期内
  assert.equal(engine.ingest(rule, s(96, 360))?.kind, 'reminder')
  assert.equal(engine.ingest(rule, s(80, 400))?.kind, 'recovered')
  assert.equal(engine.ingest(rule, s(80, 430)), null)
})

test('离线评估与手动评估共用状态机', () => {
  const out = evaluateRuleSamples(
    { id: 'r', metric: 'cpu', threshold: 90, duration_secs: 60,
      hysteresis: 5, silence_secs: 3600 },
    [{ at: 0, value: 80 }, { at: 30, value: 95 },
     { at: 60, value: 96 }, { at: 90, value: 97 }, { at: 120, value: 70 }])
  assert.equal(out.state, 'recovered')
  assert.ok(out.evidence.some(e => e.state === 'firing'))
})

test('samplesFromSnapshot：磁盘取最满挂载，无端口数据不编造', () => {
  const samples = samplesFromSnapshot({ id: 'local', kind: 'local' }, {
    cpu: { usage: 50 }, mem: { usage: 60 },
    disks: [{ usage: 70, mount: '/' }, { usage: 95, mount: '/data' }],
    processes: [{ pid: 7, name: 'node', cpu: 80, memPct: 10 }],
  }, 1000)
  const disk = samples.find(s => s.metric === 'disk')
  assert.equal(disk.value, 95)
  assert.equal(disk.mount, '/data')
  assert.equal(samples.some(s => s.metric === 'port'), false)
})

test('告警中心去重/静默/确认/恢复', () => {
  alertCenter.incidents = []
  const ev = { kind: 'firing', rule_id: 'r', rule_name: 'CPU 高',
    asset_id: 'local', metric: 'cpu', value: 95, threshold: 90, at: 1000 }
  const ctx = { source_id: 'local', source_name: '本机', source_kind: 'local' }
  assert.equal(recordAlertEvent(ev, ctx).notify, true)
  const again = recordAlertEvent({ ...ev, at: 1030 }, ctx)
  assert.equal(again.notify, false)
  assert.equal(again.incident.count, 2)
  ackIncident(again.incident.id)
  assert.equal(activeIncidents()[0].state, 'acked')
  silenceIncident(again.incident.id, 3600, 1100)
  assert.equal(recordAlertEvent({ ...ev, kind: 'reminder', at: 1200 }, ctx)
    .notify, false)
  const rec = recordAlertEvent({ ...ev, kind: 'recovered', value: 50,
    at: 1300 }, ctx)
  assert.equal(rec.notify, true)
  assert.equal(activeIncidents().length, 0)
})

const incident = (over = {}) => ({
  id: 'r|local|cpu', rule_id: 'r', rule_name: 'CPU 高', asset_id: 'local',
  source_id: 'local', source_name: '本机', source_kind: 'local',
  metric: 'cpu', state: 'firing', value: 95, threshold: 90, count: 1,
  snapshot: { cpu: 95, memory: 60, disk: 70, mount: '/',
    top_process: { pid: 42, name: 'node', cpu: 88, mem_pct: 5 } },
  ...over,
})

test('下一步命令：磁盘 df+大目录（mount 转义）/CPU top/内存排序/端口 ss', () => {
  assert.match(alertDiagnoseCommand(incident({ metric: 'disk',
    snapshot: { mount: "/data'x" } })), /df -h && du -xh --max-depth=1 '\/data'\\''x'/)
  assert.equal(alertDiagnoseCommand(incident()), 'top -o %CPU')
  assert.match(alertDiagnoseCommand(incident({ metric: 'memory' })),
    /ps aux --sort=-%mem/)
  assert.equal(alertDiagnoseCommand(incident({ metric: 'port' })), 'ss -tlnp')
})

test('终端意图：本机跳本地终端、SSH 跳对应连接、Docker 无落点', () => {
  const local = alertTerminalIntent(incident(), 'builtin:local-terminal')
  assert.equal(local.kind, 'open-terminal')
  assert.equal(local.mode, 'prefill')
  assert.equal(local.target.assetId, 'builtin:local-terminal')
  const ssh = alertTerminalIntent(incident({ source_id: 'ssh:a9',
    source_kind: 'ssh', ssh_asset_id: 'a9' }), 'builtin:local-terminal')
  assert.equal(ssh.target.assetId, 'a9')
  assert.equal(alertTerminalIntent(incident({ source_id: 'docker:c1',
    source_kind: 'docker' }), 'builtin:local-terminal'), null)
})

test('看进程高亮 pid、建巡检停用未授权、问 AI 带快照、feed 卡形状', () => {
  const mon = alertMonitorIntent(incident())
  assert.equal(mon.kind, 'open-monitor')
  assert.equal(String(mon.payload.highlight), '42')
  const draft = alertAutomationDraftIntent(incident())
  assert.equal(draft.kind, 'open-automation-draft')
  assert.equal(draft.payload.draft.enabled, false)
  assert.equal(draft.payload.draft.authorized, false)
  const ask = alertAskAiIntent(incident())
  assert.match(ask.payload.text, /CPU 95%/)
  assert.match(ask.payload.text, /node（PID 42/)
  const items = alertFeedItems([incident()])
  assert.equal(items[0].kind, 'alert')
  assert.equal(items[0].incident.metric, 'cpu')
})
