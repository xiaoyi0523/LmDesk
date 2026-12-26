// node --test src/components/batch1/global-search-files.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseFilePath, transferFileKey, transferFileEntries }
  from './global-search-files.js'

test('POSIX 路径解析：目录与文件名', () => {
  assert.deepEqual(parseFilePath('/var/log/app.log'),
    { name: 'app.log', dir: '/var/log' })
  assert.deepEqual(parseFilePath('/app.log'), { name: 'app.log', dir: '/' })
  assert.deepEqual(parseFilePath('logs/app.log'),
    { name: 'app.log', dir: 'logs' })
  assert.deepEqual(parseFilePath('app.log'), { name: 'app.log', dir: '' })
})

test('Windows 反斜杠路径解析：目录识别正确', () => {
  assert.deepEqual(parseFilePath('C:\\Users\\me\\Downloads\\a.zip'),
    { name: 'a.zip', dir: 'C:\\Users\\me\\Downloads' })
  assert.deepEqual(parseFilePath('C:\\a.zip'), { name: 'a.zip', dir: 'C:\\' })
  assert.deepEqual(parseFilePath('\\\\srv\\share\\dir\\a.zip'),
    { name: 'a.zip', dir: '\\\\srv\\share\\dir' })
  // 混用分隔符、尾部分隔符
  assert.deepEqual(parseFilePath('C:/Users/me\\a.zip'),
    { name: 'a.zip', dir: 'C:/Users/me' })
  assert.deepEqual(parseFilePath('D:\\data\\backup\\'),
    { name: 'backup', dir: 'D:\\data' })
})

test('去重键：连接 ID + 方向 + 路径', () => {
  const p = '/data/report.csv'
  assert.equal(transferFileKey(1, 'remote', p), transferFileKey(1, 'remote', p))
  assert.notEqual(transferFileKey(1, 'remote', p), transferFileKey(2, 'remote', p))
  assert.notEqual(transferFileKey(1, 'remote', p), transferFileKey(1, 'local', p))
  // Windows 路径大小写/分隔符写法不同视为同一路径；POSIX 大小写敏感
  assert.equal(transferFileKey(1, 'local', 'C:\\Data\\A.zip'),
    transferFileKey(1, 'local', 'c:/data/a.zip'))
  assert.notEqual(transferFileKey(1, 'remote', '/Data/A.zip'),
    transferFileKey(1, 'remote', '/data/a.zip'))
})

test('条目去重：同连接同方向同路径合并，异连接/异方向保留', () => {
  const tasks = [
    { assetId: 1, assetName: '甲', localPath: 'C:\\dl\\report.csv',
      remotePath: '/data/report.csv' },
    // 与上一条完全同路径同连接：两边都应去重
    { assetId: 1, assetName: '甲', localPath: 'C:\\dl\\report.csv',
      remotePath: '/data/report.csv' },
    // 同远端路径但不同连接：保留
    { assetId: 2, assetName: '乙', localPath: '', remotePath: '/data/report.csv' },
    // 本地路径与远端路径字符串相同但方向不同：保留
    { assetId: 1, assetName: '甲', localPath: '/data/report.csv', remotePath: '' },
    // 不命中关键词
    { assetId: 3, assetName: '丙', localPath: 'C:\\dl\\other.txt', remotePath: '' },
  ]
  const entries = transferFileEntries(tasks, 'report')
  assert.equal(entries.length, 4)
  assert.deepEqual(entries.map(e => [e.assetId, e.side, e.name, e.dir]), [
    [1, 'local', 'report.csv', 'C:\\dl'],
    [1, 'remote', 'report.csv', '/data'],
    [2, 'remote', 'report.csv', '/data'],
    [1, 'local', 'report.csv', '/data'],
  ])
  assert.deepEqual(transferFileEntries(null, 'x'), [])
  assert.deepEqual(transferFileEntries([{ localPath: null }], ''), [])
})
