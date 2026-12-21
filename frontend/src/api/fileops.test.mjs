// node --test src/api/fileops.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { installBrowserStubs } from '../test-helpers.mjs'

installBrowserStubs()
const {
  isArchive, formatFromSaveName, uniqueName, baseName, joinRemote, joinLocal,
  loadFavPaths, saveFavPaths, mockTransferRun,
} = await import('./fileops.js')

test('isArchive / formatFromSaveName：复合扩展名优先', () => {
  assert.equal(isArchive('a.tar.gz'), true)
  assert.equal(isArchive('a.TGZ'), true)
  assert.equal(isArchive('a.txt'), false)
  assert.equal(isArchive(''), false)
  assert.equal(formatFromSaveName('备份.tar.gz'), 'tar.gz')
  assert.equal(formatFromSaveName('a.tbz2'), 'tar.bz2')
  assert.equal(formatFromSaveName('a.txz'), 'tar.xz')
  assert.equal(formatFromSaveName('a.zip'), 'zip')
  assert.equal(formatFromSaveName('a.gz'), 'gz')
  assert.equal(formatFromSaveName('a'), null)
  assert.equal(formatFromSaveName('  A.ZIP '), 'zip')
})

test('uniqueName：重名加序号，扩展名保留，隐藏文件整名作 stem', () => {
  assert.equal(uniqueName('a.txt', []), 'a.txt')
  assert.equal(uniqueName('a.txt', ['a.txt']), 'a-1.txt')
  assert.equal(uniqueName('a.txt', new Set(['a.txt', 'a-1.txt'])), 'a-2.txt')
  assert.equal(uniqueName('README', ['README']), 'README-1')
  assert.equal(uniqueName('.env', ['.env']), '.env-1')
  assert.equal(uniqueName('a.tar.gz', ['a.tar.gz']), 'a.tar-1.gz')
})

test('baseName / joinRemote / joinLocal 路径拼接', () => {
  assert.equal(baseName('/var/log/app.log'), 'app.log')
  assert.equal(baseName('/var/log/'), 'log')
  assert.equal(baseName('C:\\Users\\a.txt'), 'a.txt')
  assert.equal(baseName(''), '')
  assert.equal(joinRemote('/', 'a'), '/a')
  assert.equal(joinRemote('', 'a'), '/a')
  assert.equal(joinRemote('/var/log/', 'a'), '/var/log/a')
  assert.equal(joinLocal('', 'a'), 'a')
  assert.equal(joinLocal('/home/u/', 'a'), '/home/u/a')
  assert.equal(joinLocal('C:\\Users\\u', 'a'), 'C:\\Users\\u\\a')
})

test('收藏路径按连接隔离存取，坏数据回退空数组', () => {
  saveFavPaths('asset-1', ['/var/log', '/etc'])
  saveFavPaths('asset-2', ['/home'])
  assert.deepEqual(loadFavPaths('asset-1'), ['/var/log', '/etc'])
  assert.deepEqual(loadFavPaths('asset-2'), ['/home'])
  assert.deepEqual(loadFavPaths('asset-3'), [])
  localStorage.setItem('lmdesk:fav-paths', '不是 JSON')
  assert.deepEqual(loadFavPaths('asset-1'), [])
})

test('mockTransferRun：推进到完成；取消标记触发拒绝', async () => {
  const task = { total: 0, transferred: 0, speed: 0, _cancelRequested: false }
  const bytes = await mockTransferRun(1000, 10)('id', task)
  assert.equal(bytes, 1000)
  assert.equal(task.transferred, 1000)
  const task2 = { total: 0, transferred: 0, speed: 0, _cancelRequested: true }
  await assert.rejects(mockTransferRun(1000, 60000)('id', task2), /已取消/)
})
