// node --test src/api/search-engines.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { installBrowserStubs } from '../test-helpers.mjs'

const { store } = installBrowserStubs()
const { BUILTIN_ENGINES, buildSearchUrl, customSearchEngine, resolveSearchUrl } =
  await import('./search-engines.js')

const KEY = (name) => `setting:ai-search/自定义搜索引擎/${name}`
function setCustom({ name, template, isDefault }) {
  store.set('lmdesk-settings', JSON.stringify({
    [KEY('引擎名称')]: name,
    [KEY('搜索地址')]: template,
    [KEY('设为默认搜索引擎')]: isDefault,
  }))
}

test('buildSearchUrl：{keyword} 全替换并编码，无占位符拼末尾', () => {
  assert.equal(buildSearchUrl('https://x.test/s?q={keyword}', 'a b&c'),
    'https://x.test/s?q=a%20b%26c')
  assert.equal(buildSearchUrl('https://x.test/{keyword}/{keyword}', '中文'),
    `https://x.test/${encodeURIComponent('中文')}/${encodeURIComponent('中文')}`)
  assert.equal(buildSearchUrl('https://x.test/s?q=', '  hi '), 'https://x.test/s?q=hi')
  assert.equal(buildSearchUrl('https://x.test/s?q={keyword}', null), 'https://x.test/s?q=')
})

test('内置引擎齐全且模板带占位符', () => {
  assert.deepEqual(BUILTIN_ENGINES.map(e => e.id),
    ['google', 'baidu', 'github', 'stackoverflow'])
  for (const e of BUILTIN_ENGINES) assert.ok(e.template.includes('{keyword}'), e.id)
})

test('customSearchEngine：设为默认且地址合法才启用', async () => {
  store.clear()
  assert.equal(await customSearchEngine(), null)
  setCustom({ name: '必应', template: 'https://www.bing.com/search?q={keyword}', isDefault: true })
  assert.deepEqual(await customSearchEngine(),
    { id: 'custom', label: '必应', template: 'https://www.bing.com/search?q={keyword}' })
  // JSON 字符串形态（真环境 setting_get 返回值）同样可读
  setCustom({ name: '"必应"', template: '"https://www.bing.com/search?q={keyword}"', isDefault: 'true' })
  assert.equal((await customSearchEngine()).label, '必应')
  // 未设为默认 / 地址不合法 → 走内置
  setCustom({ name: '必应', template: 'https://www.bing.com/search?q={keyword}', isDefault: false })
  assert.equal(await customSearchEngine(), null)
  setCustom({ name: 'x', template: 'javascript:alert(1)', isDefault: true })
  assert.equal(await customSearchEngine(), null)
  setCustom({ name: '  ', template: 'https://x.test/?q={keyword}', isDefault: true })
  assert.equal((await customSearchEngine()).label, '自定义搜索引擎')
})

test('resolveSearchUrl：点名内置优先，默认入口优先自定义，否则 Google', async () => {
  setCustom({ name: '必应', template: 'https://www.bing.com/search?q={keyword}', isDefault: true })
  assert.deepEqual(await resolveSearchUrl('vue'),
    { url: 'https://www.bing.com/search?q=vue', label: '必应', custom: true })
  assert.deepEqual(await resolveSearchUrl('vue', 'github'),
    { url: 'https://github.com/search?q=vue', label: 'Github', custom: false })
  // 未知 builtinId 回退 Google
  assert.equal((await resolveSearchUrl('vue', 'nope')).label, 'Google')
  store.clear()
  assert.deepEqual(await resolveSearchUrl('vue'),
    { url: 'https://www.google.com/search?q=vue', label: 'Google', custom: false })
})
