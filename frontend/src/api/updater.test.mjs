// 自动更新适配层测试：归一化、进度、浏览器预览模拟、下载事件聚合、重启。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { checkForUpdate, downloadAndInstall, normalizeUpdate,
  progressPercent, formatBytes, relaunchApp } from './updater.js'

test('normalizeUpdate / progressPercent / formatBytes', () => {
  assert.equal(normalizeUpdate(null), null)
  const u = normalizeUpdate({ version: '0.2.0', currentVersion: '0.1.0', date: '2026-12-22', body: '修复若干问题' })
  assert.equal(u.version, '0.2.0')
  assert.equal(u.notes, '修复若干问题')
  assert.equal(progressPercent(50, 200), 25)
  assert.equal(progressPercent(10, 0), null)
  assert.equal(progressPercent(999, 100), 100)
  assert.equal(formatBytes(512), '512 B')
  assert.equal(formatBytes(1536), '1.5 KB')
  assert.equal(formatBytes(10 * 1024 * 1024), '10 MB')
})

test('checkForUpdate: 浏览器预览模拟不崩', async () => {
  const r = await checkForUpdate({ inTauri: false })
  assert.equal(r.status, 'preview')
  assert.equal(r.update, null)
})

test('checkForUpdate: 无更新与有更新', async () => {
  assert.equal((await checkForUpdate({ inTauri: true, check: async () => null })).status, 'latest')
  const r = await checkForUpdate({
    inTauri: true,
    check: async () => ({ version: '0.2.0', currentVersion: '0.1.0', body: '新功能' }),
  })
  assert.equal(r.status, 'available')
  assert.equal(r.update.version, '0.2.0')
  assert.equal(r.update.notes, '新功能')
})

test('checkForUpdate: 失败向上抛不假装最新', async () => {
  await assert.rejects(
    checkForUpdate({ inTauri: true, check: async () => { throw new Error('network down') } }),
    /network down/)
})

test('downloadAndInstall: 聚合 Started/Progress/Finished', async () => {
  const seen = []
  const raw = {
    downloadAndInstall: async (cb) => {
      cb({ event: 'Started', data: { contentLength: 1000 } })
      cb({ event: 'Progress', data: { chunkLength: 400 } })
      cb({ event: 'Progress', data: { chunkLength: 600 } })
      cb({ event: 'Finished' })
    },
  }
  const r = await downloadAndInstall({ raw }, (p) => seen.push(p))
  assert.equal(r.downloaded, 1000)
  assert.deepEqual(seen.map((p) => p.percent), [0, 40, 100, 100])
  assert.equal(seen.at(-1).finished, true)
  await assert.rejects(downloadAndInstall(null), /重新检查/)
})

test('relaunchApp: 预览不重启，桌面走 relaunch', async () => {
  assert.equal(await relaunchApp({ inTauri: false }), false)
  let called = false
  assert.equal(await relaunchApp({ inTauri: true, relaunch: async () => { called = true } }), true)
  assert.equal(called, true)
})
