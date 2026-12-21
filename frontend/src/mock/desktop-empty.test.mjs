// 回归：Tauri 桌面端 mock 数据必须为空（真数据/空状态），浏览器预览保留模拟。
// mock/data.js 在模块加载时按 window.__TAURI_INTERNALS__ 判定，故用子进程分别导入。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'

function load(desktop) {
  const code = `
    ${desktop ? "globalThis.window = { __TAURI_INTERNALS__: {} };" : ''}
    const m = await import('./src/mock/data.js');
    console.log(JSON.stringify({
      assetGroups: m.assetGroups.length, allAssets: m.allAssets.length,
      tables: m.tables.length, containers: m.containers.length,
      redisKeys: m.redisKeys.length, sampleRows: m.sampleRows.length,
      serverMetrics: Object.keys(m.serverMetrics).length,
      typeIcon: Object.keys(m.typeIcon).length,
    }));`
  return JSON.parse(execFileSync(process.execPath,
    ['--input-type=module', '-e', code], { cwd: new URL('../..', import.meta.url), encoding: 'utf8' }))
}

test('桌面端 mock 数据为空、图标映射保留', () => {
  const d = load(true)
  assert.deepEqual(
    [d.assetGroups, d.allAssets, d.tables, d.containers, d.redisKeys, d.sampleRows, d.serverMetrics],
    [0, 0, 0, 0, 0, 0, 0])
  assert.ok(d.typeIcon > 0)
})

test('浏览器预览保留模拟数据', () => {
  const d = load(false)
  assert.ok(d.assetGroups > 0 && d.allAssets > 0 && d.tables > 0)
})
