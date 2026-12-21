import { t as $t } from '../locales/index.js'
// 编辑器语言扩展（无新依赖）：YAML/Markdown/Shell/Python/CSS/HTML 的
// 行级分词器，CodeEditor 用 StreamLanguage 适配；SQL/JS/TS/JSON 走官方包。
// token 类型与 CodeMirror legacy 名称对齐（keyword/string/number/comment/
// property/tag/attribute/builtin/atom/meta/heading/link/emphasis/strong/def）。

export const LANGUAGE_OPTIONS = [
  { v: 'sql', label: 'SQL' }, { v: 'javascript', label: 'JavaScript' },
  { v: 'typescript', label: 'TypeScript' }, { v: 'json', label: 'JSON' },
  { v: 'yaml', label: 'YAML' }, { v: 'markdown', label: 'Markdown' },
  { v: 'shell', label: 'Shell' }, { v: 'python', label: 'Python' },
  { v: 'css', label: 'CSS' }, { v: 'html', label: 'HTML' },
  { v: 'text', get label() { return $t('纯文本') } },
]
export const STREAM_LANGS = ['yaml', 'markdown', 'shell', 'python', 'css', 'html']
export const COMMENT_TOKENS = {
  sql: '-- ', javascript: '// ', typescript: '// ', shell: '# ', python: '# ',
  yaml: '# ', css: '/* ', html: '<!-- ', markdown: '<!-- ', json: '// ', text: '// ',
}
export function langOfFile(name) {
  const n = String(name || '').toLowerCase()
  if (n.endsWith('.sql')) return 'sql'
  if (n.endsWith('.json') || n.endsWith('.jsonc')) return 'json'
  if (/\.(ts|tsx|mts|cts)$/.test(n)) return 'typescript'
  if (/\.(js|jsx|mjs|cjs)$/.test(n)) return 'javascript'
  if (/\.(yml|yaml)$/.test(n)) return 'yaml'
  if (/\.(md|markdown)$/.test(n)) return 'markdown'
  if (/\.(sh|bash|zsh)$/.test(n)) return 'shell'
  if (n.endsWith('.py')) return 'python'
  if (/\.(css|scss|less)$/.test(n)) return 'css'
  if (/\.(html|htm|vue|xml)$/.test(n)) return 'html'
  return 'text'
}
export function iconOfLang(lang) {
  return { sql: 'mdi-database-outline', javascript: 'mdi-language-javascript',
    typescript: 'mdi-language-typescript', json: 'mdi-code-json', yaml: 'mdi-file-code-outline',
    markdown: 'mdi-language-markdown', shell: 'mdi-console', python: 'mdi-language-python',
    css: 'mdi-language-css3', html: 'mdi-language-html5', text: 'mdi-file-document-outline' }[lang]
    || 'mdi-file-document-outline'
}

const KW = {
  python: new Set(('and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield True False None').split(' ')),
  shell: new Set(('if then else elif fi for while until do done case esac function in select time coproc echo cd export local readonly return exit set shift source test printf read let declare typeset trap umask wait exec eval').split(' ')),
}
const BUILTIN = {
  python: new Set(('print len range str int float bool list dict set tuple type isinstance enumerate zip map filter sum min max open super self cls Exception ValueError TypeError KeyError RuntimeError').split(' ')),
}
const NUM = /^-?(0x[\da-fA-F]+|\d[\d_]*(\.\d+)?([eE][+-]?\d+)?)(px|em|rem|%|s|ms|vh|vw|fr)?\b/

function push(out, text, type) { if (text) out.push({ text, type: type || null }) }

/** 通用扫描：rules 为 [正则(锚定), type|fn(match)]，未命中吃一个词/字符 */
function scan(line, rules, out, start = 0) {
  let i = start
  while (i < line.length) {
    const rest = line.slice(i)
    let hit = false
    for (const [re, type] of rules) {
      const m = rest.match(re)
      if (m) {
        push(out, m[0], typeof type === 'function' ? type(m) : type)
        i += m[0].length; hit = true; break
      }
    }
    if (!hit) { push(out, line[i]); i++ }
  }
  return out
}
const STRING_RE = /^("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')/

function tokenizePython(line, state, out) {
  let i = 0
  if (state.triple) {
    const end = line.indexOf(state.triple)
    if (end < 0) { push(out, line, 'string'); return state }
    push(out, line.slice(0, end + 3), 'string'); i = end + 3; state = { ...state, triple: '' }
  }
  const rest = () => line.slice(i)
  while (i < line.length) {
    const r = rest(); let m
    if ((m = r.match(/^\s+/))) { push(out, m[0]); i += m[0].length }
    else if (r.startsWith('#')) { push(out, r, 'comment'); break }
    else if ((m = r.match(/^[rbfu]{0,2}("""|''')/i))) {
      const q = m[1], after = r.slice(m[0].length), end = after.indexOf(q)
      if (end < 0) { push(out, r, 'string'); return { ...state, triple: q } }
      push(out, r.slice(0, m[0].length + end + 3), 'string'); i += m[0].length + end + 3
    } else if ((m = r.match(/^[rbfu]{0,2}("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')/i))) {
      push(out, m[0], 'string'); i += m[0].length
    } else if ((m = r.match(/^@[\w.]+/))) { push(out, m[0], 'meta'); i += m[0].length }
    else if ((m = r.match(NUM))) { push(out, m[0], 'number'); i += m[0].length }
    else if ((m = r.match(/^[A-Za-z_]\w*/))) {
      const w = m[0]
      const type = KW.python.has(w) ? 'keyword' : BUILTIN.python.has(w) ? 'variableName.standard'
        : state.expectDef ? 'variableName.definition' : null
      push(out, w, type); i += w.length
      state = { ...state, expectDef: w === 'def' || w === 'class' }
    } else { push(out, r[0]); i++ }
  }
  return state
}

function tokenizeShell(line, state, out) {
  scan(line, [
    [/^\s+/, null],
    [/^#.*/, 'comment'],
    [STRING_RE, 'string'],
    [/^\$\{[^}]*\}|^\$[\w@*#?$!-]+/, 'variableName'],
    [/^--?[\w-]+/, 'attributeName'],
    [NUM, 'number'],
    [/^[A-Za-z_][\w-]*/, m => KW.shell.has(m[0]) ? 'keyword' : null],
    [/^(&&|\|\||>>?|<<<?|\||;|&)/, 'operator'],
  ], out)
  return state
}

function tokenizeYaml(line, state, out) {
  const m = line.match(/^(\s*-?\s*)([^:#\s][^:]*?)(\s*:)(\s|$)/)
  if (m && !line.trimStart().startsWith('#')) {
    push(out, m[1]); push(out, m[2], 'propertyName'); push(out, m[3], 'operator')
    scan(line, [
      [/^\s+/, null], [/^#.*/, 'comment'], [STRING_RE, 'string'],
      [/^(true|false|null|~|yes|no|on|off)\b/i, 'atom'],
      [NUM, 'number'], [/^[&*!][\w-]+/, 'meta'],
    ], out, m[1].length + m[2].length + m[3].length)
    return state
  }
  scan(line, [
    [/^\s*-?\s*/, null], [/^#.*/, 'comment'], [STRING_RE, 'string'],
    [/^(true|false|null|~)\b/i, 'atom'], [NUM, 'number'],
  ], out)
  return state
}

function tokenizeMarkdown(line, state, out) {
  if (state.fence) {
    push(out, line, line.trimStart().startsWith('```') ? 'meta' : 'string')
    return line.trimStart().startsWith('```') ? { ...state, fence: false } : state
  }
  if (line.trimStart().startsWith('```')) {
    push(out, line, 'meta'); return { ...state, fence: true }
  }
  if (/^#{1,6}\s/.test(line)) { push(out, line, 'heading'); return state }
  if (/^\s*>/.test(line)) { push(out, line, 'comment'); return state }
  scan(line, [
    [/^`[^`]*`/, 'string'],
    [/^!?\[[^\]]*\]\([^)]*\)/, 'link'],
    [/^\*\*[^*]+\*\*|^__[^_]+__/, 'strong'],
    [/^\*[^*\s][^*]*\*|^_[^_\s][^_]*_/, 'emphasis'],
    [/^\s*([-*+]|\d+\.)\s/, 'meta'],
    [/^https?:\/\/\S+/, 'link'],
  ], out)
  return state
}

function tokenizeCss(line, state, out) {
  const rules = [
    [/^\s+/, null], [STRING_RE, 'string'],
    [/^#[0-9a-fA-F]{3,8}\b/, 'number'],
    [/^@[\w-]+/, 'keyword'],
    [/^[.#][\w-]+/, 'tagName'],
    [NUM, 'number'],
    [/^--[\w-]+/, 'variableName'],
    [/^[a-z-]+(?=\()/, 'variableName.standard'],
    [/^!important\b/, 'keyword'],
  ]
  let i = 0
  if (state.block) {
    const end = line.indexOf('*/')
    if (end < 0) { push(out, line, 'comment'); return state }
    push(out, line.slice(0, end + 2), 'comment'); i = end + 2; state = { ...state, block: false }
  }
  // 行内块注释：注释前按普通规则扫，注释后继续
  const cIdx = line.indexOf('/*', i)
  const segEnd = cIdx >= 0 ? cIdx : line.length
  const prop = line.slice(i, segEnd).match(/^(\s*)(--[\w-]+|[a-z-]+)(\s*:)/)
  if (prop && !line.slice(i, segEnd).includes('{')) {
    push(out, prop[1]); push(out, prop[2], 'propertyName'); push(out, prop[3], 'operator')
    scan(line.slice(0, segEnd), rules, out, i + prop[0].length)
  } else {
    scan(line.slice(0, segEnd), rules, out, i)
  }
  if (cIdx < 0) return state
  const end = line.indexOf('*/', cIdx + 2)
  if (end < 0) { push(out, line.slice(cIdx), 'comment'); return { ...state, block: true } }
  push(out, line.slice(cIdx, end + 2), 'comment')
  return tokenizeCss(line.slice(end + 2), state, out) && state
}

function tokenizeHtml(line, state, out) {
  let i = 0
  if (state.comment) {
    const end = line.indexOf('-->')
    if (end < 0) { push(out, line, 'comment'); return state }
    push(out, line.slice(0, end + 3), 'comment'); i = end + 3; state = { ...state, comment: false }
  }
  while (i < line.length) {
    const r = line.slice(i); let m
    if (r.startsWith('<!--')) {
      const end = r.indexOf('-->', 4)
      if (end < 0) { push(out, r, 'comment'); return { ...state, comment: true } }
      push(out, r.slice(0, end + 3), 'comment'); i += end + 3
    } else if ((m = r.match(/^<!DOCTYPE[^>]*>/i))) { push(out, m[0], 'meta'); i += m[0].length }
    else if ((m = r.match(/^<\/?[A-Za-z][\w-]*/))) {
      push(out, m[0], 'tagName'); i += m[0].length; state = { ...state, inTag: true }
    } else if (state.inTag && (m = r.match(/^\/?>/))) {
      push(out, m[0], 'tagName'); i += m[0].length; state = { ...state, inTag: false }
    } else if (state.inTag && (m = r.match(STRING_RE))) { push(out, m[0], 'string'); i += m[0].length }
    else if (state.inTag && (m = r.match(/^[A-Za-z_:][\w:.-]*/))) { push(out, m[0], 'attributeName'); i += m[0].length }
    else { push(out, r[0]); i++ }
  }
  return state
}

const TOKENIZERS = {
  python: tokenizePython, shell: tokenizeShell, yaml: tokenizeYaml,
  markdown: tokenizeMarkdown, css: tokenizeCss, html: tokenizeHtml,
}
/** tokenizeLine(lang, line, state) -> { tokens:[{text,type}], state } */
export function tokenizeLine(lang, line, state = {}) {
  const fn = TOKENIZERS[lang]
  if (!fn) return { tokens: line ? [{ text: line, type: null }] : [], state }
  const out = []
  const next = fn(String(line ?? ''), { ...state }, out) || state
  return { tokens: out, state: next }
}
