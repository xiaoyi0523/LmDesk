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
test('docker abnormal exit from status text', () => {
  assert.equal(r.dockerExitCode({ status: 'Exited (137) 2 hours ago' }), 137)
  assert.ok(r.isAbnormalContainer({ state: 'exited', status: 'Exited (1) x' }))
  assert.ok(!r.isAbnormalContainer({ state: 'exited', status: 'Exited (0) x' }))
  assert.ok(r.isAbnormalContainer({ state: 'restarting', status: 'Restarting' }))
})
test('suggestedCommand is read-only prefill candidate', () => {
  assert.equal(r.suggestedCommand('No space left on device'), 'df -h')
  assert.equal(r.suggestedCommand('something else'), '')
})
test('taskFailure returns fix draft checklist', () => {
  const res = r.taskFailure('connection timeout')
  assert.ok(res.draft.after.includes('- '))
})
