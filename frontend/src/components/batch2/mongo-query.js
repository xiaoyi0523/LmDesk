// mongosh 宽松解析（审计 P1-3）：db.<集合>.find({...}) / aggregate([...])
// 后可任意顺序链式 .sort({...}) / .skip(n) / .limit(n)，不支持的操作
// 明确报错而不是静默忽略。纯逻辑无依赖，可单测；错误文案由调用方翻译。
// skip / 投影 / limit(0) 后端 mongo_query 无对应参数，改写为等价
// aggregate 管道（$match/$sort/$skip/$limit/$project）走 mongo_aggregate。

const SUPPORTED = 'Mongo 查询仅支持 db.<集合>.find({...}).sort({...}).skip(n).limit(n) 与 db.<集合>.aggregate([...])'

// 宽松 JS 字面量解析：对象/数组/单双反引号字符串/数字/布尔/null/
// 正则（转 $regex），键可不带引号。构造器（ObjectId 等）明确报错。
export function parseRelaxedLiteral(text) {
  const s = String(text || '')
  let i = 0
  const fail = (msg) => { throw new Error(msg) }
  const ws = () => {
    for (;;) {
      while (i < s.length && /\s/.test(s[i])) i++
      if (s[i] === '/' && s[i + 1] === '/') { const j = s.indexOf('\n', i); i = j < 0 ? s.length : j; continue }
      if (s[i] === '/' && s[i + 1] === '*') { const j = s.indexOf('*/', i + 2); i = j < 0 ? s.length : j + 2; continue }
      return
    }
  }
  function parseString() {
    const quote = s[i++]
    let out = ''
    while (i < s.length) {
      const ch = s[i++]
      if (ch === quote) return out
      if (ch === '\\') {
        const e = s[i++]
        if (e === undefined) break
        if (e === 'n') out += '\n'
        else if (e === 't') out += '\t'
        else if (e === 'r') out += '\r'
        else if (e === 'b') out += '\b'
        else if (e === 'f') out += '\f'
        else if (e === 'v') out += '\v'
        else if (e === '0') out += '\0'
        else if (e === 'x') { out += String.fromCharCode(parseInt(s.slice(i, i + 2), 16)); i += 2 }
        else if (e === 'u') {
          if (s[i] === '{') { const j = s.indexOf('}', i); out += String.fromCodePoint(parseInt(s.slice(i + 1, j), 16)); i = j + 1 }
          else { out += String.fromCharCode(parseInt(s.slice(i, i + 4), 16)); i += 4 }
        } else out += e
        continue
      }
      if (quote === '`' && ch === '$' && s[i] === '{') fail('Mongo 查询不支持模板字符串插值 ${...}')
      out += ch
    }
    fail('字符串未闭合')
  }
  function parseValue() {
    ws()
    const ch = s[i]
    if (ch === '{') return parseObject()
    if (ch === '[') return parseArray()
    if (ch === '"' || ch === "'" || ch === '`') return parseString()
    if (ch === '/') { // 正则字面量 → $regex/$options
      let j = i + 1, inClass = false
      while (j < s.length) {
        if (s[j] === '\\') { j += 2; continue }
        if (s[j] === '[') inClass = true
        else if (s[j] === ']') inClass = false
        else if (s[j] === '/' && !inClass) break
        j++
      }
      if (j >= s.length) fail('正则未闭合')
      const pattern = s.slice(i + 1, j)
      let k = j + 1
      while (k < s.length && /[a-z]/i.test(s[k])) k++
      const options = s.slice(j + 1, k)
      i = k
      return options ? { $regex: pattern, $options: options } : { $regex: pattern }
    }
    const rest = s.slice(i)
    const num = rest.match(/^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?/)
    if (num) { i += num[0].length; return Number(num[0]) }
    const word = rest.match(/^[A-Za-z_$][\w$]*/)
    if (word) {
      const w = word[0]
      i += w.length
      if (w === 'true') return true
      if (w === 'false') return false
      if (w === 'null' || w === 'undefined') return null
      ws()
      if (s[i] === '(' || w === 'new') fail('Mongo 查询暂不支持 ' + w + '(...) 构造器，请改用等价 JSON（如 {"$oid":"..."}）')
      fail('Mongo 查询无法解析标识符：' + w)
    }
    fail('Mongo 查询无法解析：' + rest.slice(0, 24))
  }
  function parseObject() {
    i++ // {
    const obj = {}
    ws()
    if (s[i] === '}') { i++; return obj }
    for (;;) {
      ws()
      let key
      if (s[i] === '"' || s[i] === "'" || s[i] === '`') key = parseString()
      else {
        const m = s.slice(i).match(/^[A-Za-z_$][\w$]*|^[+-]?\d+(\.\d+)?/)
        if (!m) fail('Mongo 查询对象键无法解析：' + s.slice(i, i + 24))
        key = m[0]; i += m[0].length
      }
      ws()
      if (s[i] !== ':') fail('Mongo 查询对象缺少冒号：' + key)
      i++
      obj[key] = parseValue()
      ws()
      if (s[i] === ',') { i++; ws(); if (s[i] === '}') { i++; return obj } continue }
      if (s[i] === '}') { i++; return obj }
      fail('Mongo 查询对象缺少逗号或右花括号')
    }
  }
  function parseArray() {
    i++ // [
    const arr = []
    ws()
    if (s[i] === ']') { i++; return arr }
    for (;;) {
      arr.push(parseValue())
      ws()
      if (s[i] === ',') { i++; ws(); if (s[i] === ']') { i++; return arr } continue }
      if (s[i] === ']') { i++; return arr }
      fail('Mongo 查询数组缺少逗号或右方括号')
    }
  }
  const value = parseValue()
  ws()
  if (i < s.length) fail('Mongo 查询参数后有多余内容：' + s.slice(i, i + 24))
  return value
}

// 从 '(' 处提取平衡参数文本，返回 { arg, end }（end 为右括号下标）
function extractArg(text, openIdx) {
  let depth = 0, inStr = null, prev = ''
  for (let i = openIdx; i < text.length; i++) {
    const ch = text[i]
    if (inStr) {
      if (ch === '\\') i++
      else if (ch === inStr) { inStr = null; prev = ch }
      continue
    }
    if (ch === '"' || ch === "'" || ch === '`') { inStr = ch; continue }
    // 正则字面量/注释里的括号不计数：/ 前是分隔符才按正则跳过
    if (ch === '/' && '([{,:=!&|?+-*%<>^~;'.includes(prev)) {
      if (text[i + 1] === '/') { const j = text.indexOf('\n', i); i = (j < 0 ? text.length : j) - 1; continue }
      if (text[i + 1] === '*') { const j = text.indexOf('*/', i + 2); i = (j < 0 ? text.length : j + 2) - 1; continue }
      let j = i + 1, inClass = false
      while (j < text.length) {
        if (text[j] === '\\') { j += 2; continue }
        if (text[j] === '[') inClass = true
        else if (text[j] === ']') inClass = false
        else if (text[j] === '/' && !inClass) break
        else if (text[j] === '\n') break
        j++
      }
      if (j < text.length && text[j] === '/') { i = j; prev = '/'; continue }
    }
    if ('([{'.includes(ch)) depth++
    else if (')]}'.includes(ch)) {
      depth--
      if (depth === 0) return { arg: text.slice(openIdx + 1, i), end: i }
      if (depth < 0) break
    }
    if (!/\s/.test(ch)) prev = ch
  }
  throw new Error('括号不匹配')
}

// 顶层逗号拆分参数（find 的 filter, projection）
function splitArgs(arg) {
  const parts = []
  let depth = 0, inStr = null, start = 0
  for (let i = 0; i < arg.length; i++) {
    const ch = arg[i]
    if (inStr) { if (ch === '\\') i++; else if (ch === inStr) inStr = null; continue }
    if (ch === '"' || ch === "'" || ch === '`') inStr = ch
    else if ('([{'.includes(ch)) depth++
    else if (')]}'.includes(ch)) depth--
    else if (ch === ',' && depth === 0) { parts.push(arg.slice(start, i)); start = i + 1 }
  }
  parts.push(arg.slice(start))
  return parts.map((p) => p.trim()).filter((p) => p !== '')
}

const isPlainObject = (v) => v !== null && typeof v === 'object' && !Array.isArray(v)

/**
 * 解析 mongosh 查询。返回 { coll, method, arg, sort, skip, limit,
 * projection, pipeline }：pipeline 非空时调用方走 aggregate 通道
 * （skip/投影/limit(0)/aggregate 链式），否则走 mongo_query。
 * 默认 limit 50（与后端一致）；limit(0) 表示不限量。
 */
export function parseMongosh(text) {
  const src = String(text || '').trim().replace(/;\s*$/, '')
  let coll, method, pos
  const m = src.match(/^db\.([A-Za-z0-9_$][\w$-]*)\.(find|aggregate)\s*\(/)
  const gc = src.match(/^db\.getCollection\(\s*(['"`])((?:\\.|(?!\1).)*)\1\s*\)\.(find|aggregate)\s*\(/)
  if (m) { coll = m[1]; method = m[2]; pos = m[0].length - 1 }
  else if (gc) { coll = gc[2]; method = gc[3]; pos = gc[0].length - 1 }
  else throw new Error(SUPPORTED)

  const first = extractArg(src, pos)
  let arg, projection = null
  if (method === 'aggregate') {
    arg = first.arg.trim() ? parseRelaxedLiteral(first.arg) : []
    if (!Array.isArray(arg)) throw new Error('Mongo aggregate 参数必须是管道数组 [...]')
  } else {
    const parts = splitArgs(first.arg)
    if (parts.length > 2) throw new Error('Mongo find 最多接受 (filter, projection) 两个参数')
    arg = parts.length ? parseRelaxedLiteral(parts[0]) : {}
    if (!isPlainObject(arg)) throw new Error('Mongo find 的 filter 必须是对象 {...}')
    if (parts.length === 2) {
      projection = parseRelaxedLiteral(parts[1])
      if (!isPlainObject(projection)) throw new Error('Mongo find 的 projection 必须是对象 {...}')
    }
  }

  // 链式调用：任意顺序、重复以最后一次为准，不支持的明确报错
  let sort = null, skip = 0, limit = 50, limitSet = false
  let rest = src.slice(first.end + 1)
  while (rest.trim()) {
    const cm = rest.match(/^\s*\.([A-Za-z_$][\w$]*)\s*\(/)
    if (!cm) throw new Error('Mongo 查询尾部无法解析：' + rest.trim().slice(0, 24) + '。' + SUPPORTED)
    const name = cm[1]
    const call = extractArg(rest, cm[0].length - 1)
    if (name === 'sort') {
      sort = call.arg.trim() ? parseRelaxedLiteral(call.arg) : null
      if (sort !== null && !isPlainObject(sort)) throw new Error('Mongo sort 参数必须是对象 {...}')
    } else if (name === 'skip' || name === 'limit') {
      const raw = call.arg.trim()
      if (!/^\d+$/.test(raw)) throw new Error('Mongo ' + name + ' 参数必须是非负整数，收到：' + (raw || '空'))
      if (name === 'skip') skip = Number(raw)
      else { limit = Number(raw); limitSet = true }
    } else {
      throw new Error('Mongo 查询暂不支持 .' + name + '()，仅支持 .sort() / .skip() / .limit() 链式调用')
    }
    rest = rest.slice(call.end + 1)
  }

  // 组装管道：aggregate 本体或 find 的 skip/投影/limit(0) 情形
  let pipeline = null
  if (method === 'aggregate') {
    pipeline = [...arg]
    if (sort) pipeline.push({ $sort: sort })
    if (skip) pipeline.push({ $skip: skip })
    if (limitSet && limit > 0) pipeline.push({ $limit: limit })
  } else if (skip > 0 || projection || limit === 0) {
    pipeline = []
    if (Object.keys(arg).length) pipeline.push({ $match: arg })
    if (sort) pipeline.push({ $sort: sort })
    if (skip) pipeline.push({ $skip: skip })
    if (limit > 0) pipeline.push({ $limit: limit })
    if (projection) pipeline.push({ $project: projection })
  }
  return { coll, method, arg, sort, skip, limit, projection, pipeline }
}
