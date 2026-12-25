// node --test src/components/shared/canvas-grid-utils.test.mjs
// P07 纯函数：可视列二分、命中二分、LRU、截断/换行与旧算法等价、长字段缓存。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  visibleColRange, colIndexAt, createLruCache,
  ellipsize, wrapLines, cellSpec,
} from './canvas-grid-utils.js'

// 确定性假 ctx：ASCII 6px、宽字符 12px、省略号 6px
function fakeCtx() {
  const ctx = {
    font: '12px test', measures: 0, measuredChars: 0,
    measureText(t) {
      ctx.measures++; ctx.measuredChars += t.length
      let w = 0
      for (const c of t) w += c.charCodeAt(0) > 255 && c !== '…' ? 12 : 6
      return { width: w }
    },
  }
  return ctx
}
// 旧版逐列可见判定（零像素宽的贴边列新版跳过，判定用 <=/>= 对齐）
function bruteRange(colX, colWidths, sl, w, gutter, locked) {
  const out = []
  for (let vi = 0; vi < colX.length; vi++) {
    const x = colX[vi] - sl, cw = colWidths[vi]
    if (x + cw <= gutter || x >= w) continue
    if (sl > 0 && vi < locked) continue // 冻结层单独画
    out.push(vi)
  }
  return out
}

test('P07 可视列二分与逐列判定等价（随机宽表/横滚/冻结列）', () => {
  let seed = 42
  const rnd = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648
  for (let trial = 0; trial < 300; trial++) {
    const n = 1 + Math.floor(rnd() * 120)
    const gutter = [0, 34, 72][Math.floor(rnd() * 3)]
    const colWidths = Array.from({ length: n }, () => 36 + Math.floor(rnd() * 300))
    const colX = []; let x = gutter
    for (const w of colWidths) { colX.push(x); x += w }
    const total = x
    const sl = Math.floor(rnd() * total)
    const w = 200 + Math.floor(rnd() * 1600)
    const locked = Math.floor(rnd() * 4)
    const { start, end } = visibleColRange(colX, colWidths, sl, w, gutter, locked)
    const got = Array.from({ length: end - start }, (_, i) => start + i)
    assert.deepEqual(got, bruteRange(colX, colWidths, sl, w, gutter, locked),
      `trial=${trial} n=${n} sl=${sl} w=${w} gutter=${gutter} locked=${locked}`)
  }
})

test('P07 可视列范围：未横滚含冻结列、横滚后主层排除冻结列、空表安全', () => {
  const colX = [72, 192, 312, 432], colWidths = [120, 120, 120, 120]
  assert.deepEqual(visibleColRange(colX, colWidths, 0, 800, 72, 2), { start: 0, end: 4 })
  assert.deepEqual(visibleColRange(colX, colWidths, 200, 400, 72, 2), { start: 2, end: 4 })
  assert.deepEqual(visibleColRange([], [], 0, 800, 0, 0), { start: 0, end: 0 })
  assert.deepEqual(visibleColRange(colX, colWidths, 100000, 800, 72, 0), { start: 4, end: 4 })
})

test('P07 colIndexAt 二分与线性命中等价', () => {
  const colWidths = [120, 80, 200, 60], colX = [72, 192, 272, 472]
  for (let x = 0; x < 600; x += 7) {
    let want = -1
    for (let vi = 0; vi < 4; vi++) if (x >= colX[vi] && x < colX[vi] + colWidths[vi]) want = vi
    assert.equal(colIndexAt(colX, colWidths, x), want, `x=${x}`)
  }
})

test('P07 LRU 有界淘汰与最近使用序', () => {
  const c = createLruCache(3)
  c.set('a', 1); c.set('b', 2); c.set('c', 3)
  assert.equal(c.get('a'), 1) // a 变最新
  c.set('d', 4) // 淘汰最旧 b
  assert.equal(c.size, 3)
  assert.equal(c.get('b'), undefined)
  assert.equal(c.get('a'), 1)
  c.set('a', 10); assert.equal(c.size, 3); assert.equal(c.get('a'), 10)
})

function oldEllipsize(ctx, text, maxW) {
  if (maxW <= 0) return ''
  if (ctx.measureText(text).width <= maxW) return text
  let lo = 0, hi = text.length
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2)
    if (ctx.measureText(text.slice(0, mid) + '…').width <= maxW) lo = mid; else hi = mid - 1
  }
  return lo ? text.slice(0, lo) + '…' : '…'
}

test('P07 ellipsize 与旧算法结果一致（含长字段/中文/贴边）', () => {
  const texts = ['', 'a', 'hello world', '中文中文中文中文', 'x'.repeat(5000),
    '混合 mixed 文本 '.repeat(50), '短']
  for (const t of texts) for (const maxW of [0, 5, 30, 61, 120, 333, 10000]) {
    assert.equal(ellipsize(fakeCtx(), t, maxW), oldEllipsize(fakeCtx(), t, maxW),
      `len=${t.length} maxW=${maxW}`)
  }
})

test('P07 ellipsize 长字段不整串测量、重复调用走缓存', () => {
  const ctx = fakeCtx()
  const long = 'y'.repeat(100000)
  const out = ellipsize(ctx, long, 120)
  assert.equal(out.length, 20) // 19 字 + 省略号（6px/字）
  assert.ok(ctx.measuredChars < 2000, `measuredChars=${ctx.measuredChars} 应远小于整串`)
  const ctx2 = fakeCtx()
  assert.equal(ellipsize(ctx2, 'cache-me-please', 40), ellipsize(ctx2, 'cache-me-please', 40))
  const after = ctx2.measures
  ellipsize(ctx2, 'cache-me-please', 40)
  assert.equal(ctx2.measures, after) // 第三次零测量
})

function oldWrapLines(ctx, text, maxW, maxLines = 3) {
  const lines = []; let cur = ''
  for (const ch of String(text)) {
    if (ch === '\n') { lines.push(cur); cur = ''; if (lines.length >= maxLines) break; continue }
    if (cur && ctx.measureText(cur + ch).width > maxW) {
      lines.push(cur); cur = ch
      if (lines.length >= maxLines) { cur = ''; break }
    } else cur += ch
  }
  if (cur && lines.length < maxLines) lines.push(cur)
  if (lines.length === maxLines && ctx.measureText(lines[maxLines - 1]).width > maxW)
    lines[maxLines - 1] = oldEllipsize(ctx, lines[maxLines - 1], maxW)
  else if (lines.length === maxLines && String(text).length > lines.join('').length)
    lines[maxLines - 1] = oldEllipsize(ctx, lines[maxLines - 1] + '…', maxW)
  return lines.length ? lines : ['']
}

test('P07 wrapLines 与旧逐字换行结果一致', () => {
  const texts = ['', 'abc', 'a'.repeat(100), '中文中文中文中文中文中文',
    'line1\nline2\nline3\nline4', 'a\n\nb', '\n', 'x'.repeat(30) + '\n' + 'y'.repeat(30),
    '混合 mixed 换行 test '.repeat(6)]
  for (const t of texts) for (const maxW of [24, 60, 121]) {
    assert.deepEqual(wrapLines(fakeCtx(), t, maxW), oldWrapLines(fakeCtx(), t, maxW),
      `text=${JSON.stringify(t.slice(0, 20))} maxW=${maxW}`)
  }
})

test('P07 cellSpec 对象长字段 screen 缓存：同引用命中、换引用失效', () => {
  const col = { key: 'j', title: 'j' }
  const raw = { a: 'x'.repeat(1000) }
  const row = { j: raw }
  const first = cellSpec(row, col, 0, 'screen', null)
  assert.equal(first.text, JSON.stringify(raw))
  raw.a = 'mutated-in-place' // 同引用原地改：缓存按引用命中（已知取舍，行数据不可变前提）
  assert.equal(cellSpec(row, col, 0, 'screen', null).text, first.text)
  row.j = { a: 'new' } // 换引用（编辑回写路径）立即失效
  assert.equal(cellSpec(row, col, 0, 'screen', null).text, '{"a":"new"}')
  // 非 screen 出口不走缓存、读当前原值
  assert.ok(cellSpec(row, col, 0, 'copy', null).text.includes('new'))
})
