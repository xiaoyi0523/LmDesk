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

export function buildFlatRows({ filteredGroups, navMode, collapsed, dbTrees, rowH, sortObjs, isPinned }) {
  const rows = []
  for (const g of filteredGroups) {
    rows.push({ kind: 'group', key: 'g:' + g.name, name: g.name, count: g.assets.length, h: rowH.group })
    if (!navMode && !collapsed[g.name]) for (const asset of g.assets) {
      rows.push({ kind: 'asset', key: 'a:' + asset.id, asset, h: rowH.asset })
      const tree = dbTrees[asset.id]
      const canExpand = !!(tree && ((tree.treeRows && tree.treeRows.length) || (tree.dbs && tree.dbs.length)))
      if (canExpand && tree?.expanded && tree.treeRows?.length) for (const n of tree.treeRows)
        rows.push({ kind: 'tnode', key: 'tn:' + asset.id + ':' + n.key, assetId: asset.id, h: rowH.asset, ...n,
          pinned: n.pinnable ? isPinned(asset.id, n.db, n.catLabel, n.name) : false })
      else if (canExpand && tree?.expanded) for (const db of tree.dbs || []) {
        const dbExpanded = (tree.expandedDbs || []).includes(db)
        rows.push({ kind: 'db', key: 'db:' + asset.id + ':' + db, assetId: asset.id, db, current: tree.db === db, catCurrent: tree.db === db && !!tree.cat, expanded: dbExpanded, h: rowH.asset })
        if (dbExpanded) for (const cat of catsForDb(tree, db)) {
          const catKey = db + ':' + cat.label
          const catExpanded = (tree.expandedCats || []).includes(catKey)
          // 选中互斥：打开具体表时只高亮 obj，分类列表态才高亮 cat
          rows.push({ kind: 'cat', key: 'cat:' + asset.id + ':' + db + ':' + cat.label, assetId: asset.id, db, cat, current: tree.db === db && tree.cat === cat.label && !tree.table, expanded: catExpanded, expandable: !!cat.expandable || !!(cat.objects && cat.objects.length), h: rowH.asset })
          if (catExpanded) {
            for (const obj of sortObjs(cat.objects || [], asset.id, db, cat.label))
              rows.push({ kind: 'obj', key: 'obj:' + asset.id + ':' + db + ':' + cat.label + ':' + obj.name, assetId: asset.id, db, cat: cat.label, name: obj.name, icon: obj.icon || 'mdi-table', color: obj.color || '#3E9B8F', objKind: obj.objKind || 'table', current: tree.db === db && tree.table === obj.name, pinned: isPinned(asset.id, db, cat.label, obj.name), h: rowH.asset })
          }
        }
      }
    }
  }
  return rows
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
