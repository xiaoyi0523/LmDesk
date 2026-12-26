// 保存查询旧 localStorage → wb_snippets 迁移计划（审计 P1-8）：
// 按 名称+内容+连接(category) 核验，同名不同内容保留冲突副本
// （改名后缀）绝不丢弃；同名同内容视为已迁移（幂等重跑不重复建）。
// 纯逻辑无依赖，可单测；落库与备份/删旧由 db-generic-query.js 执行。

const normName = (q) => String(q?.name || '').trim() || '未命名查询'
const normSql = (q) => String(q?.stmt ?? q?.sql ?? '')

/**
 * legacy: [{name, stmt}]；snippets: [{name, category, sql}]（全量或已过滤均可）；
 * category: 本连接的 saved-query 分类（连接核验维度）。
 * 返回 { toSave: [{name, sql}], conflicts: [{from, to}], expected: [{name, sql}] }
 * expected 为迁移后本连接应存在的全部条目，供落库后逐条核验。
 */
export function planSavedQueryMigration(legacy, snippets, category) {
  const mine = (snippets || []).filter((x) => x.category === category)
  const taken = new Map() // name -> Set(sql)
  for (const x of mine) {
    if (!taken.has(x.name)) taken.set(x.name, new Set())
    taken.get(x.name).add(normSql(x))
  }
  const toSave = []
  const conflicts = []
  const expected = []
  const seenExpected = new Set()
  const expect = (name, sql) => {
    const key = name + '\u0000' + sql
    if (!seenExpected.has(key)) { seenExpected.add(key); expected.push({ name, sql }) }
  }
  for (const q of legacy || []) {
    const name = normName(q)
    const sql = normSql(q)
    if (taken.get(name)?.has(sql)) { expect(name, sql); continue } // 已迁移
    if (!taken.has(name)) {
      toSave.push({ name, sql })
      taken.set(name, new Set([sql]))
      expect(name, sql)
      continue
    }
    // 同名不同内容：冲突副本改名保留；后缀名同内容已存在则幂等复用
    let renamed = null
    for (let n = 1; ; n++) {
      const candidate = name + (n === 1 ? '（迁移冲突）' : '（迁移冲突 ' + n + '）')
      if (taken.get(candidate)?.has(sql)) { renamed = candidate; break }
      if (!taken.has(candidate)) {
        renamed = candidate
        toSave.push({ name: candidate, sql })
        taken.set(candidate, new Set([sql]))
        break
      }
    }
    conflicts.push({ from: name, to: renamed })
    expect(renamed, sql)
  }
  return { toSave, conflicts, expected }
}

/**
 * 落库后核验：expected 每条都须在本连接 snippets 中以
 * 名称+内容+category 精确存在。返回缺失条目（空数组 = 无丢失）。
 */
export function verifySavedQueryMigration(expected, snippets, category) {
  const mine = (snippets || []).filter((x) => x.category === category)
  return (expected || []).filter(
    (e) => !mine.some((x) => x.name === e.name && normSql(x) === e.sql))
}
