import { test } from 'node:test'
import assert from 'node:assert'
import * as r from './ai-rules.js'

test('explainSql flags select star and missing where', () => {
  const f = r.explainSql('SELECT * FROM users').findings
  assert.ok(f.some(x => x.text.includes('SELECT *')))
  assert.ok(f.some(x => x.text.includes('全表扫描')))
})
test('fixSql repairs FROM typo as draft', () => {
  const res = r.fixSql('SELECT id FORM users', 'syntax error')
  assert.ok(res.draft.after.includes('FROM'))
})
test('optimizeSql adds LIMIT draft', () => {
  assert.ok(r.optimizeSql('SELECT id FROM t WHERE a=1').draft.after.includes('LIMIT'))
})
test('columnProfile counts nulls and outliers', () => {
  const f = r.columnProfile([1, 2, 3, null, 1000, 2, 3, 2], 'amt').findings
  assert.ok(f[0].text.includes('空值 1'))
})
test('dangerousParts flags rm -rf and drop', () => {
  assert.ok(r.dangerousParts('rm -rf /tmp/x').length)
  assert.ok(r.dangerousParts('DROP TABLE t').length)
  assert.equal(r.dangerousParts('ls -la').length, 0)
})
test('dockerExit 137 is OOM hint', () => {
  assert.ok(r.dockerExit({ exitCode: 137 }).findings[0].text.includes('137'))
})
test('diskRisk never for system dirs, safe for cache', () => {
  assert.equal(r.diskRisk('/etc/nginx').level, 'never')
  assert.equal(r.diskRisk('/home/u/.cache/x').level, 'safe')
})
test('composeReview flags privileged and dup ports', () => {
  const f = r.composeReview('services:\n a:\n  privileged: true\n  ports: ["8080:80","8080:81"]').findings
  assert.ok(f.some(x => x.level === 'bad'))
})
test('connFailure classifies refused', () => {
  assert.ok(r.connFailure('connection refused').findings[0].text.includes('端口'))
})

test('frameInterpret flags garble and hex frame', () => {
  assert.ok(r.frameInterpret('abc��def', 'UTF-8').findings[0].text.includes('编码不匹配'))
  assert.ok(r.frameInterpret('AA 55 01 02 FF').findings.some(x => x.text.includes('协议帧')))
  assert.ok(r.frameInterpret('OK').findings.some(x => x.level === 'ok'))
})
test('tunnelDiagnose local bind occupied gives port draft', () => {
  const res = r.tunnelDiagnose({ running: false, error: 'address already in use' },
    { bind_host: '127.0.0.1', bind_port: 13306 })
  assert.ok(res.findings[0].text.includes('本地'))
  assert.equal(res.draft.after, '127.0.0.1:13307')
  const remote = r.tunnelDiagnose({ error: 'channel open failed' },
    { target_host: '10.0.0.2', target_port: 3306 })
  assert.ok(remote.findings[0].text.includes('远端'))
})
test('transferSpeed rate limit and stall', () => {
  const res = r.transferSpeed({ status: 'running', speed: 100 * 1024,
    rateBps: 100 * 1024, total: 1000, transferred: 100 }, [{ status: 'running' }])
  assert.ok(res.findings[0].text.includes('限速'))
  assert.ok(res.draft)
  assert.ok(r.transferSpeed({ status: 'running', speed: 0 }, [])
    .findings[0].text.includes('停滞'))
})
test('taskCenterDiagnose unknown forbids retry', () => {
  const f = r.taskCenterDiagnose({ status: 'unknown', isWrite: true }).findings
  assert.ok(f[0].text.includes('禁止直接重试'))
})
test('modelConnectivity classifies 401/429 and missing key', () => {
  const m = { base_url: 'https://api.example.com/v1', model: 'x', has_api_key: true }
  assert.ok(r.modelConnectivity(m, { ok: false, text: '401 unauthorized' })
    .findings.some(x => x.text.includes('认证失败')))
  assert.ok(r.modelConnectivity(m, { ok: false, text: '429 rate limit' })
    .findings.some(x => x.text.includes('限额')))
  assert.ok(r.modelConnectivity({ ...m, has_api_key: false })
    .findings.some(x => x.text.includes('未设密钥')))
})
test('usageInterpret share, budget, honest missing breakdown', () => {
  const f = r.usageInterpret({ todayTokens: 1000, todayCalls: 10,
    last7dTokens: 7000, todayByModel: [{ modelId: 'a', tokens: 800, calls: 8 }] },
    { dailyTokenLimit: 1000, usedToday: 950, remainingToday: 50 }).findings
  assert.ok(f.some(x => x.text.includes('80%')))
  assert.ok(f.some(x => x.level === 'bad' && x.text.includes('预算')))
  assert.ok(f.some(x => x.text.includes('查不到')))
})
test('mcpPermission and exposure', () => {
  assert.ok(r.mcpPermission({ name: 'write_file', read_only: false,
    policy_reason: '写工具' }, { name: 'fs' }).findings[0].text.includes('已拦截'))
  const f = r.mcpExposure({ running: true, tools: ['a'], allow_sql: true,
    asset_allowlist: [] }, [{ ok: false }, { ok: true }]).findings
  assert.ok(f.some(x => x.text.includes('全部连接')))
  assert.ok(f.some(x => x.text.includes('失败/拦截 1 条')))
})
test('crashClassify panic and redacted feedback draft', () => {
  const res = r.crashClassify('thread panicked at src/main.rs\n/Users/bob/app sk-abc123', 'crash-1.log')
  assert.ok(res.findings[0].text.includes('panic'))
  assert.ok(!res.prefill.text.includes('sk-abc123'))
  assert.ok(!res.prefill.text.includes('/Users/bob'))
})
test('updateSummary groups by used modules, honest without records', () => {
  const f = r.updateSummary('- SSH 终端修复\n- Docker 日志优化', ['SSH']).findings
  assert.ok(f[0].text.includes('你用过'))
  const g = r.updateSummary('- SSH 终端修复', []).findings
  assert.ok(g.some(x => x.text.includes('未按使用模块过滤')))
})
