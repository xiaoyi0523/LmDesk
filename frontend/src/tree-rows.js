// 左侧连接树行组装（纯函数，供 app-tree 虚拟滚动与回归测试共用）。
// 串库防护：每个库展开时只渲染属于该库的分类 catsByDb[db]；
// 旧数据只有当前库 cats 时，仅当前库可用，非当前库宁可暂不显示
// 分类（等按库加载回填），绝不把当前库的表挂到别的库下面。

export function catsForDb(tree, db) {
  if (!tree) return []
  if (tree.catsByDb && Object.prototype.hasOwnProperty.call(tree.catsByDb, db)) {
    return tree.catsByDb[db] || []
  }
  return db === tree.db ? (tree.cats || []) : []
}

/* 单个连接的展开行段（asset 行 + 其下 tnode/db/cat/obj）。
 * hasPinnable 标记段内是否有置顶敏感行，供分段缓存判断 pin 变化是否需重建。 */
function assetRows(asset, tree, rowH, sortObjs, isPinned) {
  const rows = [{ kind: 'asset', key: 'a:' + asset.id, asset, h: rowH.asset }]
  let hasPinnable = false
  const canExpand = !!(tree && ((tree.treeRows && tree.treeRows.length) || (tree.dbs && tree.dbs.length)))
  if (canExpand && tree?.expanded && tree.treeRows?.length) for (const n of tree.treeRows) {
    if (n.pinnable) hasPinnable = true
    rows.push({ kind: 'tnode', key: 'tn:' + asset.id + ':' + n.key, assetId: asset.id, h: rowH.asset, ...n,
      pinned: n.pinnable ? isPinned(asset.id, n.db, n.catLabel, n.name) : false })
  }
  else if (canExpand && tree?.expanded) for (const db of tree.dbs || []) {
    const dbExpanded = (tree.expandedDbs || []).includes(db)
    rows.push({ kind: 'db', key: 'db:' + asset.id + ':' + db, assetId: asset.id, db, current: tree.db === db, catCurrent: tree.db === db && !!tree.cat, expanded: dbExpanded, h: rowH.asset })
    if (dbExpanded) for (const cat of catsForDb(tree, db)) {
      const catKey = db + ':' + cat.label
      const catExpanded = (tree.expandedCats || []).includes(catKey)
      // 选中互斥：打开具体表时只高亮 obj，分类列表态才高亮 cat
      rows.push({ kind: 'cat', key: 'cat:' + asset.id + ':' + db + ':' + cat.label, assetId: asset.id, db, cat, current: tree.db === db && tree.cat === cat.label && !tree.table, expanded: catExpanded, expandable: !!cat.expandable || !!(cat.objects && cat.objects.length), h: rowH.asset })
      if (catExpanded) {
        hasPinnable = true
        for (const obj of sortObjs(cat.objects || [], asset.id, db, cat.label))
          rows.push({ kind: 'obj', key: 'obj:' + asset.id + ':' + db + ':' + cat.label + ':' + obj.name, assetId: asset.id, db, cat: cat.label, name: obj.name, icon: obj.icon || 'mdi-table', color: obj.color || '#3E9B8F', objKind: obj.objKind || 'table', current: tree.db === db && tree.table === obj.name, pinned: isPinned(asset.id, db, cat.label, obj.name), h: rowH.asset })
      }
    }
  }
  return { rows, hasPinnable }
}

export function buildFlatRows({ filteredGroups, navMode, collapsed, dbTrees, rowH, sortObjs, isPinned }) {
  const rows = []
  for (const g of filteredGroups) {
    rows.push({ kind: 'group', key: 'g:' + g.name, name: g.name, count: g.assets.length, h: rowH.group })
    if (!navMode && !collapsed[g.name]) for (const asset of g.assets)
      rows.push(...assetRows(asset, dbTrees[asset.id], rowH, sortObjs, isPinned).rows)
  }
  return rows
}

/**
 * P08 分段 memo 版 flatten：按连接分段缓存行数组，段有效性按输入引用判定
 * （asset 对象、该连接的 dbTrees 条目、行高；pin 版本仅对含置顶行段生效）。
 * - 健康更新只换 filteredGroups 外壳、asset/tree 引用不变 → 全段命中，
 *   且段序列与上次全等时直接返回同一 flat 数组引用（下游 computed 不重算）；
 * - 单连接展开/树数据更新只重建该连接段；pin 切换只重建含置顶行的段；
 * - 缓存软上限修剪，避免连接增删后无界驻留。
 * 前提：dbTrees 条目与 asset 以不可变方式更新（app-rail 均整条替换）。
 */
export function createFlatRowsCache() {
  const assetSegs = new Map() // assetId -> {asset, tree, rowHAsset, pinsVersion, hasPinnable, rows}
  const headerSegs = new Map() // groupName -> {count, rowHGroup, rows}
  let prevSegList = null, prevFlat = null
  return function buildFlatRowsCached({ filteredGroups, navMode, collapsed, dbTrees, rowH, sortObjs, isPinned, pinsVersion = 0 }) {
    const segList = []
    const seenAssets = new Set(), seenGroups = new Set()
    for (const g of filteredGroups) {
      seenGroups.add(g.name)
      let header = headerSegs.get(g.name)
      if (!header || header.count !== g.assets.length || header.rowHGroup !== rowH.group) {
        header = { count: g.assets.length, rowHGroup: rowH.group,
          rows: [{ kind: 'group', key: 'g:' + g.name, name: g.name, count: g.assets.length, h: rowH.group }] }
        headerSegs.set(g.name, header)
      }
      segList.push(header.rows)
      if (!navMode && !collapsed[g.name]) for (const asset of g.assets) {
        seenAssets.add(asset.id)
        const tree = dbTrees[asset.id]
        let seg = assetSegs.get(asset.id)
        if (!seg || seg.asset !== asset || seg.tree !== tree || seg.rowHAsset !== rowH.asset ||
            (seg.hasPinnable && seg.pinsVersion !== pinsVersion)) {
          const built = assetRows(asset, tree, rowH, sortObjs, isPinned)
          seg = { asset, tree, rowHAsset: rowH.asset, pinsVersion,
            hasPinnable: built.hasPinnable, rows: built.rows }
          assetSegs.set(asset.id, seg)
        } else if (seg.pinsVersion !== pinsVersion) seg.pinsVersion = pinsVersion
        segList.push(seg.rows)
      }
    }
    if (assetSegs.size > Math.max(512, seenAssets.size * 2))
      for (const k of assetSegs.keys()) if (!seenAssets.has(k)) assetSegs.delete(k)
    if (headerSegs.size > Math.max(128, seenGroups.size * 2))
      for (const k of headerSegs.keys()) if (!seenGroups.has(k)) headerSegs.delete(k)
    if (prevSegList && prevSegList.length === segList.length &&
        segList.every((x, i) => x === prevSegList[i])) return prevFlat
    const flat = []
    for (const seg of segList) for (const r of seg) flat.push(r)
    prevSegList = segList; prevFlat = flat
    return flat
  }
}

/**
 * P08 虚拟窗口：行高一致时 floor(scrollTop/rowHeight) 直接定位 O(1)，
 * 不再从头线性累加找深滚动位置。语义与旧线性扫描一致：
 * start=首个底缘 >= scrollTop-buf 的行，end=首个底缘 > 视口底+buf 的行之后。
 */
export function treeWindowRange({ count, rowH, scrollTop, viewportH, buf = 240 }) {
  if (!count || !(rowH > 0)) return { start: 0, end: 0, offsetY: 0 }
  const start = Math.min(count, Math.max(0, Math.ceil((scrollTop - buf) / rowH) - 1))
  const end = Math.min(count, Math.max(start, Math.floor((scrollTop + viewportH + buf) / rowH) + 1))
  return { start, end, offsetY: start * rowH }
}

/* 行高不一致时的兜底：前缀和（按 rows 引用 WeakMap 缓存）+ 二分。 */
const prefixCache = new WeakMap()
export function treeWindowRangeRows(rows, scrollTop, viewportH, buf = 240) {
  let prefix = prefixCache.get(rows)
  if (!prefix) {
    prefix = new Float64Array(rows.length + 1)
    for (let i = 0; i < rows.length; i++) prefix[i + 1] = prefix[i] + rows[i].h
    prefixCache.set(rows, prefix)
  }
  const top = scrollTop - buf, bottom = scrollTop + viewportH + buf
  let lo = 0, hi = rows.length
  while (lo < hi) { const mid = (lo + hi) >> 1; if (prefix[mid + 1] >= top) hi = mid; else lo = mid + 1 }
  const start = lo
  lo = start; hi = rows.length
  while (lo < hi) { const mid = (lo + hi) >> 1; if (prefix[mid + 1] > bottom) hi = mid; else lo = mid + 1 }
  const end = lo < rows.length ? lo + 1 : rows.length
  return { start, end: Math.max(start, end), offsetY: prefix[start] || 0 }
}

/**
 * db-state schema 收口适配层（阶段 0）：各视图自报形状不一
 * （MySQL 旧式 cats/catsByDb、DbGeneric/Redis/Docker 新式 treeRows、
 * SSH 标志、终端面包屑），统一归一为 canonical 形状，treeRows 为准：
 * - 视图报了 treeRows：原样采用，旧字段只作定位信息保留；
 * - 只报 dbs/cats/catsByDb（MySQL）：按面板展开态合成 treeRows
 *   （db/cat/obj 三层，nav 带 db/cat/table，菜单/置顶标记齐全）；
 * - 未报字段一律落默认值，不再靠浅合并残留旧值串状态；
 * - expanded/expandedDbs/expandedCats 是面板状态，从 prev 继承，
 *   视图 emit 不覆盖。
 */
export function normalizeDbState(detail = {}, prev = {}) {
  const d = detail || {}
  const expandedDbs = prev.expandedDbs?.length
    ? prev.expandedDbs : (d.db ? [d.db] : [])
  const expandedCats = prev.expandedCats || []
  const base = {
    assetId: d.assetId,
    treeRows: [],
    breadcrumb: Array.isArray(d.breadcrumb) ? d.breadcrumb : [],
    tabLabel: d.tabLabel || null,
    tabHidden: !!d.tabHidden,
    connDetail: d.connDetail || null,
    ssh: !!d.ssh,
    backToList: !!d.backToList,
    moreAction: d.moreAction || null,
    dbs: Array.isArray(d.dbs) ? d.dbs : [],
    db: d.db || null,
    schema: d.schema || null,
    cat: d.cat || '',
    table: d.table || null,
    cats: Array.isArray(d.cats) ? d.cats : [],
    catsByDb: d.catsByDb || null,
    expanded: prev.expanded === false ? false : true,
    expandedDbs,
    expandedCats,
  }
  if (Array.isArray(d.treeRows)) {
    base.treeRows = d.treeRows
    return base
  }
  if (!base.dbs.length) return base
  const rows = []
  for (const dbName of base.dbs) {
    const dbExpanded = expandedDbs.includes(dbName)
    rows.push({
      key: 'db:' + dbName, label: dbName, icon: 'mdi-database',
      color: '#5B9E46', depth: 1, db: dbName,
      current: base.db === dbName, hasChildren: true,
      expanded: dbExpanded, menu: 'db', nav: { db: dbName },
    })
    if (!dbExpanded) continue
    for (const cat of catsForDb(base, dbName)) {
      const catKey = dbName + ':' + cat.label
      const catExpanded = expandedCats.includes(catKey)
      rows.push({
        key: 'cat:' + catKey, label: cat.label, icon: cat.icon,
        color: cat.color, depth: 2, db: dbName, catLabel: cat.label,
        count: cat.count, countOn: base.db === dbName && base.cat === cat.label,
        current: base.db === dbName && base.cat === cat.label && !base.table,
        hasChildren: !!cat.expandable, expanded: catExpanded,
        menu: 'cat', nav: { db: dbName, cat: cat.label },
      })
      if (!catExpanded) continue
      for (const obj of cat.objects || []) {
        rows.push({
          key: 'obj:' + catKey + ':' + obj.name, label: obj.name,
          icon: obj.icon || 'mdi-table', color: obj.color || '#3E9B8F',
          depth: 3, db: dbName, catLabel: cat.label, name: obj.name,
          objKind: obj.objKind || 'table', pinnable: true,
          current: base.db === dbName && base.table === obj.name,
          nav: { db: dbName, cat: cat.label, table: obj.name,
            objKind: obj.objKind || 'table' },
        })
      }
    }
  }
  base.treeRows = rows
  return base
}
