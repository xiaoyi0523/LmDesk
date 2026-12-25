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
    // 行注释
    if (c === '-' && s[i + 1] === '-') {
      let j = i + 2
      while (j < s.length && s[j] !== '\n') j++
      push('tok-meta', s.slice(i, j))
      i = j
      continue
    }
    // 块注释
    if (c === '/' && s[i + 1] === '*') {
      let j = i + 2
      while (j < s.length && !(s[j] === '*' && s[j + 1] === '/')) j++
      j = Math.min(s.length, j + 2)
      push('tok-meta', s.slice(i, j))
      i = j
      continue
    }
    // 字符串
    if (c === "'" || c === '"') {
      let j = i + 1
      while (j < s.length) {
        if (s[j] === '\\') { j += 2; continue }
        if (s[j] === c) { j++; break }
        j++
      }
      push('tok-str', s.slice(i, j))
      i = j
      continue
    }
    // 标识符 `name` / [name]
    if (c === '`' || c === '[') {
      const end = c === '`' ? '`' : ']'
      let j = i + 1
      while (j < s.length && s[j] !== end) j++
      if (j < s.length) j++
      push('tok-def', s.slice(i, j))
      i = j
      continue
    }
    // 数字
    if (/\d/.test(c) || (c === '.' && /\d/.test(s[i + 1] || ''))) {
      let j = i
      while (j < s.length && /[\d.eE+-]/.test(s[j])) j++
      push('tok-num', s.slice(i, j))
      i = j
      continue
    }
    // 标识符 / 关键字 / 类型
    if (/[A-Za-z_]/.test(c)) {
      let j = i + 1
      while (j < s.length && /[A-Za-z0-9_]/.test(s[j])) j++
      const word = s.slice(i, j)
      const up = word.toUpperCase()
      if (KW.has(up)) push('tok-kw', word)
      else if (TYPE.has(up)) push('tok-type', word)
      else if (/^\s*\(/.test(s.slice(j))) push('tok-fn', word)
      else push('', word)
      i = j
      continue
    }
    // 运算符
    if (/[(){},.;=<>!+\-*/%]/.test(c)) {
      push('tok-op', c)
      i++
      continue
    }
    push('', c)
    i++
  }
  return tokens
}

const escHtml = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

/** 高亮层 HTML（token 文本全部转义后拼 span，末尾补换行对齐滚动高度） */
export function highlightSqlHtml(src) {
  return sqlTokens(src)
    .map(t => t.cls ? `<span class="${t.cls}">${escHtml(t.text)}</span>` : escHtml(t.text))
    .join('') + '\n'
}

/**
 * useSqlHighlight(editorRef, getValue)：SQL textarea 叠层高亮。
 * 原 textarea 保留不动（补全/AI 浮条/选区逻辑全依赖它），文字改透明，
 * 背后垫一层同字体同内边距的 <pre> 渲染着色 token，滚动与尺寸同步。
 */
export function useSqlHighlight(editorRef, getValue) {
  let el = null, pre = null, ro = null
  const syncBox = () => {
    if (!el || !pre) return
    const cs = getComputedStyle(el)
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
    pre.scrollTop = el.scrollTop
    pre.scrollLeft = el.scrollLeft
  }
  const render = () => { if (pre) { pre.innerHTML = highlightSqlHtml(getValue()); syncBox() } }
  const onScroll = () => { if (pre && el) { pre.scrollTop = el.scrollTop; pre.scrollLeft = el.scrollLeft } }
  const attach = () => {
    if (pre && el && el !== editorRef.value) { pre.remove(); pre = null; ro?.disconnect() }
    el = editorRef.value
    if (!el || pre || !el.parentElement) return
    if (getComputedStyle(el.parentElement).position === 'static') el.parentElement.style.position = 'relative'
    pre = document.createElement('pre')
    pre.className = 'sql-hl-backdrop'
    pre.setAttribute('aria-hidden', 'true')
    el.parentElement.insertBefore(pre, el)
    el.classList.add('sql-hl-input')
    el.addEventListener('scroll', onScroll)
    el.addEventListener('input', render)
    if (typeof ResizeObserver !== 'undefined') { ro = new ResizeObserver(syncBox); ro.observe(el) }
    render()
  }
  // 查询页常是组件挂载后切 tab 才出现 textarea，必须监听 ref 本身
  onMounted(() => nextTick(attach))
  watch(editorRef, () => nextTick(attach))
  watch(getValue, () => nextTick(render))
  onBeforeUnmount(() => {
    el?.removeEventListener('scroll', onScroll)
    el?.removeEventListener('input', render)
    ro?.disconnect()
    pre?.remove()
    pre = null
  })
  return { refresh: render }
}
