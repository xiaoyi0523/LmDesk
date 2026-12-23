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
      if (canExpand && tree?.expanded && tree.treeRows) for (const n of tree.treeRows)
        rows.push({ kind: 'tnode', key: 'tn:' + asset.id + ':' + n.key, assetId: asset.id, h: rowH.asset, ...n })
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
