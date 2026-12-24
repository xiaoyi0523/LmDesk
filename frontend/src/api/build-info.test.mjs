import { test } from 'node:test'
import assert from 'node:assert/strict'
import { normalizeBuildInfo, buildInfoSummary } from './build-info.js'

test('完整构建信息：commit 截短、摘要拼接', () => {
  const info = { name: 'LmDesk', version: '0.1.5',
    commit: 'f512524ec7cc9e98a3c5d45f14dfd509100eb6f2',
    build_time: '2026-12-25 04:00:00 +08:00', profile: 'release',
    target: 'aarch64-apple-darwin' }
  const b = normalizeBuildInfo(info)
  assert.equal(b.commitShort, 'f512524')
  assert.equal(b.commitMissingReason, '')
  assert.equal(buildInfoSummary(info),
    'LmDesk 0.1.5 · f512524 · release · 2026-12-25 04:00:00 +08:00')
})

test('commit 未注入如实标注，区分浏览器预览与桌面包', () => {
  assert.equal(normalizeBuildInfo({ version: '0.1.5' }).commitMissingReason,
    'not-injected')
  assert.equal(normalizeBuildInfo({}, { preview: true }).commitMissingReason,
    'preview')
  assert.equal(normalizeBuildInfo({ commit: 'unknown' }).commit, '')
  assert.match(buildInfoSummary({ version: '0.1.5' }), /commit 未注入/)
})
