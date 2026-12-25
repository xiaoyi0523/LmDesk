/** SQL 高亮：sqlTokens 返回 token 分段（配 theme --tok-*）；useSqlHighlight 给查询编辑器 textarea 垫高亮层 */
import { watch, onMounted, onBeforeUnmount, nextTick } from 'vue'

const KW = new Set((
  'ADD ALTER AND AS ASC AUTO_INCREMENT BEGIN BETWEEN BY CASCADE CASE CHARSET CHECK ' +
  'COLLATE COLUMN COMMENT CONSTRAINT CREATE CROSS CURRENT_TIMESTAMP DATABASE DEFAULT ' +
  'DELETE DESC DISTINCT DROP ELSE END ENGINE EXISTS FALSE FOREIGN FROM FULL GROUP ' +
  'HAVING IF IN INDEX INNER INSERT INTO IS JOIN KEY LEFT LIKE LIMIT NOT NULL ON ' +
  'OR ORDER OUTER PARTITION PRIMARY REFERENCES RIGHT SELECT SET SHOW TABLE THEN ' +
  'TRUE UNION UNIQUE UPDATE USING VALUES VIEW WHEN WHERE WITH WITHOUT'
).split(/\s+/))

const TYPE = new Set((
  'BIGINT BINARY BIT BLOB BOOL BOOLEAN CHAR DATE DATETIME DECIMAL DOUBLE ENUM FLOAT ' +
  'GEOMETRY INT INTEGER JSON LONGBLOB LONGTEXT MEDIUMBLOB MEDIUMINT MEDIUMTEXT ' +
  'NUMERIC REAL SERIAL SET SMALLINT TEXT TIME TIMESTAMP TINYBLOB TINYINT TINYTEXT ' +
  'UNSIGNED UUID VARBINARY VARCHAR YEAR INT4 INT8 FLOAT4 FLOAT8 NUMBER NVARCHAR ' +
  'NTEXT MONEY SMALLMONEY UNIQUEIDENTIFIER XML'
).split(/\s+/))

/**
 * 全文高亮的字符上限（审计 F01）：超过后降级为纯文本垫层。
 * 6 万字符全文分词约生成 8450 个 span、单生成中位 22ms（本机 Node 实测），
 * 再加 WebView 的 DOM 解析与绘制，每次输入都会掉帧；纯文本只剩一次转义。
 */
export const SQL_HIGHLIGHT_MAX_CHARS = 30000

const isDigit = code => code >= 48 && code <= 57
const isAlpha = code =>
  (code >= 65 && code <= 90) || (code >= 97 && code <= 122) || code === 95 || code >= 128
const isAlnum = code => isAlpha(code) || isDigit(code) || code === 36 // 标识符内可含 $
const isHex = code => isDigit(code) || (code >= 65 && code <= 70) || (code >= 97 && code <= 102)
const isSpace = c => c === ' ' || c === '\t' || c === '\n' || c === '\r' || c === '\f' || c === '\v'

/** 扫引号串：'' / `` / ]] 双写转义；' 与 " 另认反斜杠转义（MySQL）。返回结束下标（不含） */
function scanQuoted(s, i, quote, end) {
  let j = i + 1
  while (j < s.length) {
    const c = s[j]
    if (c === '\\' && (quote === "'" || quote === '"')) { j += 2; continue }
    if (c === end) {
      if (s[j + 1] === end) { j += 2; continue } // 双写为转义后的引号本身
      return j + 1
    }
    j++
  }
  return s.length
}

/** 扫数字：整数/小数/科学计数（1e-2 整体、1-2 拆开）/0x 十六进制。返回结束下标 */
function scanNumber(s, i) {
  let j = i
  if (s[j] === '0' && (s[j + 1] === 'x' || s[j + 1] === 'X') && isHex(s.charCodeAt(j + 2))) {
    j += 2
    while (j < s.length && isHex(s.charCodeAt(j))) j++
    return j
  }
  while (j < s.length && isDigit(s.charCodeAt(j))) j++
  if (s[j] === '.' && isDigit(s.charCodeAt(j + 1))) {
    j++
    while (j < s.length && isDigit(s.charCodeAt(j))) j++
  }
  if (s[j] === 'e' || s[j] === 'E') {
    let k = j + 1
    if (s[k] === '+' || s[k] === '-') k++
    if (isDigit(s.charCodeAt(k))) {
      j = k
      while (j < s.length && isDigit(s.charCodeAt(j))) j++
    }
  }
  return j
}

/** PG 美元引号 $$...$$ / $tag$...$tag$ 的定界符长度，非定界符返回 0（$1 占位符不算） */
function dollarQuoteLen(s, i) {
  let j = i + 1
  if (s[j] !== '$') {
    if (!isAlpha(s.charCodeAt(j)) || s.charCodeAt(j) >= 128) return 0
    while (j < s.length && isAlnum(s.charCodeAt(j)) && s[j] !== '$') j++
  }
  return s[j] === '$' ? j - i + 1 : 0
}

/**
 * @param {string} src
 * @returns {{ cls: string, text: string }[]} token 分段，cls 空串为普通文本
 */
export function sqlTokens(src) {
  const s = String(src ?? '')
  if (!s) return []
  const tokens = []
  let i = 0
  const push = (cls, text) => {
    if (!text) return
    const last = tokens[tokens.length - 1]
    if (last && last.cls === cls) last.text += text
    else tokens.push({ cls, text })
  }
  while (i < s.length) {
    const c = s[i]
    // 行注释 --（标准 SQL）与行首 #（MySQL；行中 # 留给 PG 的 #> 等运算符）
    if ((c === '-' && s[i + 1] === '-') ||
        (c === '#' && (i === 0 || s.slice(s.lastIndexOf('\n', i - 1) + 1, i).trim() === ''))) {
      let j = i + 2
      while (j < s.length && s[j] !== '\n') j++
      push('tok-meta', s.slice(i, j))
      i = j
      continue
    }
    // 块注释（PG 允许嵌套，按深度配对）
    if (c === '/' && s[i + 1] === '*') {
      let j = i + 2, depth = 1
      while (j < s.length && depth > 0) {
        if (s[j] === '/' && s[j + 1] === '*') { depth++; j += 2 }
        else if (s[j] === '*' && s[j + 1] === '/') { depth--; j += 2 }
        else j++
      }
      push('tok-meta', s.slice(i, j))
      i = j
      continue
    }
    // 字符串
    if (c === "'" || c === '"') {
      const j = scanQuoted(s, i, c, c)
      push('tok-str', s.slice(i, j))
      i = j
      continue
    }
    // PG 美元引号字符串
    if (c === '$') {
      const len = dollarQuoteLen(s, i)
      if (len) {
        const delim = s.slice(i, i + len)
        const close = s.indexOf(delim, i + len)
        if (close !== -1) {
          push('tok-str', s.slice(i, close + len))
          i = close + len
          continue
        }
      }
    }
    // 标识符 `name` / [name]
    if (c === '`' || c === '[') {
      const j = scanQuoted(s, i, c, c === '`' ? '`' : ']')
      push('tok-def', s.slice(i, j))
      i = j
      continue
    }
    // 数字
    if (isDigit(s.charCodeAt(i)) || (c === '.' && isDigit(s.charCodeAt(i + 1)))) {
      const j = scanNumber(s, i)
      push('tok-num', s.slice(i, j))
      i = j
      continue
    }
    // 标识符 / 关键字 / 类型 / 前缀字符串 E'...' N'...' X'...' B'...'
    if (isAlpha(s.charCodeAt(i))) {
      let j = i + 1
      while (j < s.length && isAlnum(s.charCodeAt(j))) j++
      const word = s.slice(i, j)
      if (word.length === 1 && 'ENXB'.includes(word.toUpperCase()) && s[j] === "'") {
        const k = scanQuoted(s, j, "'", "'")
        push('tok-str', s.slice(i, k))
        i = k
        continue
      }
      const up = word.toUpperCase()
      if (KW.has(up)) push('tok-kw', word)
      else if (TYPE.has(up)) push('tok-type', word)
      else {
        // 函数名：后跟可选空白 + 左括号（手动扫，不 slice 全文）
        let k = j
        while (k < s.length && isSpace(s[k])) k++
        push(s[k] === '(' ? 'tok-fn' : '', word)
      }
      i = j
      continue
    }
    // 运算符
    if ('(){},.;=<>!+-*/%'.includes(c)) {
      push('tok-op', c)
      i++
      continue
    }
    push('', c)
    i++
  }
  return tokens
}

const ESC = { '&': '&amp;', '<': '&lt;', '>': '&gt;' }
const escHtml = s => (/[&<>]/.test(s) ? s.replace(/[&<>]/g, c => ESC[c]) : s)

/**
 * 高亮层 HTML（token 文本全部转义后拼 span，末尾补换行对齐滚动高度）。
 * 超过 maxChars 降级纯文本（只转义不分词），避免长 SQL 每次输入全文重排。
 */
export function highlightSqlHtml(src, { maxChars = SQL_HIGHLIGHT_MAX_CHARS } = {}) {
  const s = String(src ?? '')
  if (s.length > maxChars) return escHtml(s) + '\n'
  const parts = []
  for (const t of sqlTokens(s)) {
    parts.push(t.cls ? `<span class="${t.cls}">${escHtml(t.text)}</span>` : escHtml(t.text))
  }
  return parts.join('') + '\n'
}

/**
 * useSqlHighlight(editorRef, getValue)：SQL textarea 叠层高亮。
 * 原 textarea 保留不动（补全/AI 浮条/选区逻辑全依赖它），文字改透明，
 * 背后垫一层同字体同内边距的 <pre> 渲染着色 token，滚动与尺寸同步。
 * 同帧内的 input 与 watch 变更合并为一次 rAF 渲染，值未变不重写 innerHTML；
 * 编辑器节点被替换/移除时旧节点的监听、观察器与垫层一并清理（审计 F01）。
 */
export function useSqlHighlight(editorRef, getValue) {
  let el = null, pre = null, ro = null, rafId = null
  let lastValue = null, lastBoxSig = ''
  const syncScroll = () => {
    if (pre && el) { pre.scrollTop = el.scrollTop; pre.scrollLeft = el.scrollLeft }
  }
  // 量测在写 innerHTML 之前做，避免写后读布局强制重排；签名未变不写样式
  const syncBox = () => {
    if (!el || !pre) return
    const cs = getComputedStyle(el)
    const sig = [el.offsetLeft, el.offsetTop, el.offsetWidth, el.offsetHeight,
      cs.fontFamily, cs.fontSize, cs.lineHeight, cs.letterSpacing, cs.tabSize,
      cs.padding, cs.borderWidth].join('|')
    if (sig === lastBoxSig) return
    lastBoxSig = sig
    pre.style.left = el.offsetLeft + 'px'
    pre.style.top = el.offsetTop + 'px'
    pre.style.width = el.offsetWidth + 'px'
    pre.style.height = el.offsetHeight + 'px'
    pre.style.fontFamily = cs.fontFamily
    pre.style.fontSize = cs.fontSize
    pre.style.lineHeight = cs.lineHeight
    pre.style.letterSpacing = cs.letterSpacing
    pre.style.tabSize = cs.tabSize
    pre.style.padding = cs.padding
    pre.style.borderWidth = cs.borderWidth
  }
  const render = () => {
    rafId = null
    if (!pre || !el) return
    const value = String(getValue() ?? '')
    syncBox()
    if (value !== lastValue) {
      lastValue = value
      pre.dataset.highlight = value.length > SQL_HIGHLIGHT_MAX_CHARS ? 'plain' : 'full'
      pre.innerHTML = highlightSqlHtml(value)
    }
    syncScroll()
  }
  const schedule = () => {
    if (rafId !== null) return // 同帧已排队，input 与 watch 只渲染一次
    if (typeof requestAnimationFrame === 'undefined') { render(); return }
    rafId = requestAnimationFrame(render)
  }
  const onScroll = syncScroll
  const detach = () => {
    if (rafId !== null && typeof cancelAnimationFrame !== 'undefined') cancelAnimationFrame(rafId)
    rafId = null
    if (el) {
      el.removeEventListener('scroll', onScroll)
      el.removeEventListener('input', schedule)
      el.classList.remove('sql-hl-input')
    }
    ro?.disconnect()
    pre?.remove()
    el = null; pre = null; ro = null; lastValue = null; lastBoxSig = ''
  }
  const attach = () => {
    const next = editorRef.value
    if (next && next === el && pre) { schedule(); return }
    if (el && next !== el) detach() // 旧节点监听/垫层先清干净，再挂新节点
    el = next
    if (!el || !el.parentElement) { el = null; return }
    if (getComputedStyle(el.parentElement).position === 'static') el.parentElement.style.position = 'relative'
    pre = document.createElement('pre')
    pre.className = 'sql-hl-backdrop'
    pre.setAttribute('aria-hidden', 'true')
    el.parentElement.insertBefore(pre, el)
    el.classList.add('sql-hl-input')
    el.addEventListener('scroll', onScroll)
    el.addEventListener('input', schedule)
    if (typeof ResizeObserver !== 'undefined') {
      ro = new ResizeObserver(() => { syncBox(); syncScroll() })
      ro.observe(el)
    }
    render()
  }
  // 查询页常是组件挂载后切 tab 才出现 textarea，必须监听 ref 本身
  onMounted(() => nextTick(attach))
  watch(editorRef, () => nextTick(attach))
  watch(getValue, schedule)
  onBeforeUnmount(detach)
  return { refresh: () => { if (pre && editorRef.value === el) render(); else attach() } }
}
