// node --test src/utils/editor-languages.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { langOfFile, tokenizeLine, LANGUAGE_OPTIONS } from './editor-languages.js'

const types = (lang, line, state) =>
  tokenizeLine(lang, line, state).tokens.filter(t => t.type).map(t => [t.text, t.type])
const joined = (lang, line, state) =>
  tokenizeLine(lang, line, state).tokens.map(t => t.text).join('')

test('扩展名映射覆盖 JSON/YAML/Markdown/Shell/Python/JS/TS/CSS/HTML', () => {
  const cases = { 'a.sql': 'sql', 'a.json': 'json', 'a.yaml': 'yaml', 'a.yml': 'yaml',
    'a.md': 'markdown', 'a.sh': 'shell', 'a.py': 'python', 'a.js': 'javascript',
    'a.ts': 'typescript', 'a.tsx': 'typescript', 'a.css': 'css', 'a.html': 'html', 'a.txt': 'text' }
  for (const [f, l] of Object.entries(cases)) assert.equal(langOfFile(f), l, f)
  assert.ok(LANGUAGE_OPTIONS.length >= 11)
})

test('Python 关键字/字符串/注释/装饰器/三引号跨行', () => {
  assert.deepEqual(types('python', 'def f(x): # 注'),
    [['def', 'keyword'], ['f', 'variableName.definition'], ['# 注', 'comment']])
  assert.deepEqual(types('python', '@app.route("/x")'),
    [['@app.route', 'meta'], ['"/x"', 'string']])
  const a = tokenizeLine('python', 's = """abc')
  assert.equal(a.state.triple, '"""')
  const b = tokenizeLine('python', 'def""" + "y"', a.state)
  assert.equal(b.tokens[0].type, 'string')
  assert.equal(joined('python', 'x = 1 + len(y)'), 'x = 1 + len(y)')
})

test('Shell/YAML/Markdown/CSS/HTML 分词且不丢字', () => {
  assert.deepEqual(types('shell', 'export A=$HOME # 注'),
    [['export', 'keyword'], ['$HOME', 'variableName'], ['# 注', 'comment']])
  assert.deepEqual(types('yaml', 'port: 8080 # 注'),
    [['port', 'propertyName'], [':', 'operator'], ['8080', 'number'], ['# 注', 'comment']])
  assert.deepEqual(types('yaml', 'debug: true'), [['debug', 'propertyName'], [':', 'operator'], ['true', 'atom']])
  assert.deepEqual(types('markdown', '# 标题'), [['# 标题', 'heading']])
  assert.ok(types('markdown', '看 [文档](https://x) 与 **重点**')
    .some(([t, ty]) => ty === 'link' && t.includes('文档')))
  const fence = tokenizeLine('markdown', '```js')
  assert.equal(fence.state.fence, true)
  assert.deepEqual(types('css', 'color: #fff; /* 注 */'),
    [['color', 'propertyName'], [':', 'operator'], ['#fff', 'number'], ['/* 注 */', 'comment']])
  assert.deepEqual(types('html', '<a href="/x">链</a>'),
    [['<a', 'tagName'], ['href', 'attributeName'], ['"/x"', 'string'], ['>', 'tagName'], ['</a', 'tagName'], ['>', 'tagName']])
  for (const [lang, line] of [['shell', 'echo "a b" | grep -n x'], ['yaml', '- name: 张三'],
    ['css', '.a:hover { margin: 0 auto; }'], ['html', '<!-- c --><p>hi</p>']])
    assert.equal(joined(lang, line), line, lang)
})
