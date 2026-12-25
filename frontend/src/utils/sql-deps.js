// 数据库对象依赖分析的纯逻辑：依赖图、影响面、失效引用。
//
// objects: [{name, kind:'table'|'view'|'procedure'|'function'|'trigger', sql}]
//   sql 可以是完整 CREATE 语句，也可以只是视图的 SELECT / 过程体。
//
// buildDepGraph(objects) -> {nodes:[{name,kind}], edges:[{from,to}]}
//   edge from->to 表示 from 引用 to。只保留指向已知对象的边（引用了
//   不存在的表由 findBrokenRefs 报告）；CTE 名、CREATE 目标本身、
//   自引用不算边。过程/函数之间的调用（CALL p()、SELECT fn()）也算边。
//
// impactOf(graph, name)       谁（传递地）引用它 —— 改它会影响谁
// dependenciesOf(graph, name) 它（传递地）引用谁 —— 它依赖什么
//   两者都返回 [{name, kind, depth}]，depth 从 1 起（直接关系为 1），
//   按 depth、name 排序；环安全（每个对象只出现一次，取最短深度）。
//   name 不在图中返回 []。
//
// findBrokenRefs(objects, knownTables) -> [{object, missing}]
//   knownTables 为表名数组（或 [{name}]）；objects 自身的名字也视为
//   已知。引用了两者之外的表即失效引用，按 object、missing 排序去重。

import { parseSql, tokenizeSql } from './sql-ast.js'

const lower = (s) => String(s || '').toLowerCase()

function normObjects(objects) {
  const seen = new Map()
  for (const obj of objects || []) {
    if (!obj?.name) continue
    const key = lower(obj.name)
    if (!seen.has(key)) {
      seen.set(key, { name: String(obj.name), kind: obj.kind || 'table', sql: String(obj.sql ?? '') })
    }
  }
  return [...seen.values()]
}

// 一个对象 SQL 里引用的表名（排除 CTE、CREATE 目标与自引用）
function referencedTables(obj) {
  const refs = []
  const { statements } = parseSql(obj.sql)
  for (const stmt of statements) {
    const cteSet = new Set(stmt.ctes.map(lower))
    for (const t of stmt.tables) {
      if (t.definition || cteSet.has(lower(t.name))) continue
      if (lower(t.name) === lower(obj.name)) continue
      refs.push(t.name)
    }
  }
  return refs
}

// 过程/函数调用引用：CALL proc(...)、SELECT fn(...) 中与已知对象同名的调用
function referencedCalls(obj, knownByLower) {
  const refs = []
  const toks = tokenizeSql(obj.sql).filter(t => t.type !== 'comment')
  for (let k = 0; k < toks.length; k++) {
    const t = toks[k]
    if (t.type === 'keyword' && t.value.toUpperCase() === 'CALL') {
      const nameTok = toks[k + 1]?.type === 'ident' ? toks[k + 1] : null
      // CALL schema.proc() 取最后一段
      let last = nameTok
      let m = k + 1
      while (toks[m + 1]?.type === 'punct' && toks[m + 1].value === '.' && toks[m + 2]?.type === 'ident') {
        last = toks[m + 2]
        m += 2
      }
      if (last && knownByLower.has(lower(last.value))) refs.push(last.value)
      continue
    }
    if (t.type === 'ident' && toks[k + 1]?.type === 'punct' && toks[k + 1].value === '(' &&
        knownByLower.has(lower(t.value))) {
      const target = knownByLower.get(lower(t.value))
      if (target.kind === 'procedure' || target.kind === 'function') refs.push(t.value)
    }
  }
  return refs
}

export function buildDepGraph(objects) {
  const objs = normObjects(objects)
  const knownByLower = new Map(objs.map(o => [lower(o.name), o]))
  const nodes = objs.map(o => ({ name: o.name, kind: o.kind }))
  const edgeSet = new Set()
  const edges = []
  for (const obj of objs) {
    const refs = [...referencedTables(obj), ...referencedCalls(obj, knownByLower)]
    for (const ref of refs) {
      const target = knownByLower.get(lower(ref))
      if (!target || lower(target.name) === lower(obj.name)) continue
      const key = lower(obj.name) + '->' + lower(target.name)
      if (edgeSet.has(key)) continue
      edgeSet.add(key)
      edges.push({ from: obj.name, to: target.name })
    }
  }
  edges.sort((a, b) => a.from.localeCompare(b.from) || a.to.localeCompare(b.to))
  return { nodes, edges }
}

function traverse(graph, name, direction) {
  const nodes = graph?.nodes || []
  const byLower = new Map(nodes.map(n => [lower(n.name), n]))
  const start = byLower.get(lower(name))
  if (!start) return []
  const adjacency = new Map()
  for (const e of graph.edges || []) {
    const [a, b] = direction === 'impact' ? [e.to, e.from] : [e.from, e.to]
    const key = lower(a)
    if (!adjacency.has(key)) adjacency.set(key, [])
    adjacency.get(key).push(b)
  }
  const visited = new Map([[lower(start.name), 0]])
  const queue = [{ name: start.name, depth: 0 }]
  const out = []
  while (queue.length) {
    const cur = queue.shift()
    for (const nextName of adjacency.get(lower(cur.name)) || []) {
      const key = lower(nextName)
      if (visited.has(key)) continue
      visited.set(key, cur.depth + 1)
      const node = byLower.get(key)
      out.push({ name: node ? node.name : nextName, kind: node ? node.kind : 'table', depth: cur.depth + 1 })
      queue.push({ name: nextName, depth: cur.depth + 1 })
    }
  }
  out.sort((a, b) => a.depth - b.depth || a.name.localeCompare(b.name))
  return out
}

export function impactOf(graph, name) {
  return traverse(graph, name, 'impact')
}

export function dependenciesOf(graph, name) {
  return traverse(graph, name, 'dependencies')
}

export function findBrokenRefs(objects, knownTables) {
  const objs = normObjects(objects)
  const known = new Set(objs.map(o => lower(o.name)))
  for (const t of knownTables || []) {
    const name = typeof t === 'string' ? t : t?.name
    if (name) known.add(lower(name))
  }
  const seen = new Set()
  const out = []
  for (const obj of objs) {
    for (const ref of referencedTables(obj)) {
      if (known.has(lower(ref))) continue
      const key = lower(obj.name) + ':' + lower(ref)
      if (seen.has(key)) continue
      seen.add(key)
      out.push({ object: obj.name, missing: ref })
    }
  }
  out.sort((a, b) => a.object.localeCompare(b.object) || a.missing.localeCompare(b.missing))
  return out
}
