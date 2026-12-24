// TableDesigner 浏览器模拟模式的本地 DDL 预览生成（由 TableDesigner.vue 内联拆出，
// 纯函数：入参为库类型/原设计/新设计，返回 { statements, warnings }）。
import { t as $t } from '../../locales/index.js'

export function localPreview(k, orig, d) {
  const warnings = [$t('浏览器模拟生成，真实执行时由后端生成 SQL')]
  const q = s => k === 'sql_server' ? '[' + String(s).replace(/]/g, ']]') + ']'
    : ['mysql', 'doris', 'starrocks', 'tdengine'].includes(k) ? '`' + String(s).replace(/`/g, '``') + '`'
    : '"' + String(s).replace(/"/g, '""') + '"'
  const qual = (schema, name) => (schema && k !== 'sqlite' ? q(schema) + '.' : '') + q(name)
  const lit = s => "'" + String(s).replace(/'/g, "''") + "'"
  const typeSql = c => c.data_type + (c.length && !/\(/.test(c.data_type) ? '(' + c.length + ')' : '')
  const colSql = c => {
    let s = q(c.name) + ' ' + typeSql(c)
    if (c.auto_increment) s += k === 'mysql' || k === 'doris' || k === 'starrocks' ? ' AUTO_INCREMENT'
      : k === 'sqlite' ? ' AUTOINCREMENT' : k === 'sql_server' ? ' IDENTITY(1,1)' : ''
    s += c.nullable && !c.primary_key ? '' : ' NOT NULL'
    if (c.default) s += ' DEFAULT ' + c.default
    if (c.comment && ['mysql', 'doris', 'starrocks'].includes(k)) s += ' COMMENT ' + lit(c.comment)
    return s
  }
  const pkCols = d.columns.filter(c => c.primary_key).map(c => c.name)
  const statements = []
  if (!orig) {
    const parts = d.columns.map(colSql)
    if (pkCols.length && k !== 'clickhouse' && k !== 'tdengine')
      parts.push('PRIMARY KEY (' + pkCols.map(q).join(', ') + ')')
    for (const fk of d.foreign_keys)
      parts.push('CONSTRAINT ' + q(fk.name) + ' FOREIGN KEY (' + fk.columns.map(q).join(', ') + ') REFERENCES '
        + q(fk.ref_table) + ' (' + fk.ref_columns.map(q).join(', ') + ') ON DELETE ' + fk.on_delete + ' ON UPDATE ' + fk.on_update)
    let sql = 'CREATE TABLE ' + qual(d.schema, d.name) + ' (\n  ' + parts.join(',\n  ') + '\n)'
    if (k === 'tdengine' && d.tdengine_mode !== 'normal' && d.tags.length)
      sql += ' TAGS (' + d.tags.map(colSql).join(', ') + ')'
    if (k === 'mysql') {
      if (d.engine) sql += ' ENGINE=' + d.engine
      if (d.charset) sql += ' DEFAULT CHARSET=' + d.charset
      if (d.collation) sql += ' COLLATE=' + d.collation
      if (d.comment) sql += ' COMMENT=' + lit(d.comment)
    }
    if (k === 'clickhouse') {
      sql += ' ENGINE = ' + (d.engine || 'MergeTree')
      if (d.partition_by) sql += ' PARTITION BY ' + d.partition_by
      sql += ' ORDER BY ' + (d.order_by || pkCols.join(', ') || d.columns[0]?.name || 'tuple()')
    }
    if (k === 'doris' || k === 'starrocks') {
      const keyCols = pkCols.length ? pkCols : d.columns.slice(0, 1).map(c => c.name)
      sql += ' ' + (d.model || 'DUPLICATE') + ' KEY(' + keyCols.map(q).join(', ') + ')'
      if (d.distributed_by.length) sql += ' DISTRIBUTED BY HASH(' + d.distributed_by.map(q).join(', ') + ') BUCKETS ' + (d.buckets || 10)
      if (d.replication) sql += ' PROPERTIES ("replication_num" = "' + d.replication + '")'
    }
    statements.push(sql + ';')
    for (const ix of d.indexes) {
      if (k === 'clickhouse') { warnings.push($t('ClickHouse 索引需在建表语句内声明，模拟预览未生成：') + ix.name); continue }
      statements.push('CREATE ' + (ix.unique ? 'UNIQUE ' : '') + 'INDEX ' + q(ix.name) + ' ON '
        + qual(d.schema, d.name) + ' (' + ix.columns.map(q).join(', ') + ');')
    }
    if (d.comment && ['postgres', 'duckdb'].includes(k))
      statements.push('COMMENT ON TABLE ' + qual(d.schema, d.name) + ' IS ' + lit(d.comment) + ';')
    return { statements, warnings }
  }
  // 改表：按 original_name 对比
  const tbl = qual(orig.schema, orig.name)
  if (d.name !== orig.name)
    statements.push(k === 'mysql' ? 'RENAME TABLE ' + tbl + ' TO ' + qual(d.schema, d.name) + ';'
      : 'ALTER TABLE ' + tbl + ' RENAME TO ' + q(d.name) + ';')
  const cur = qual(d.schema, d.name)
  const origByName = Object.fromEntries(orig.columns.map(c => [c.original_name || c.name, c]))
  const kept = new Set()
  for (const c of d.columns) {
    const o = c.original_name ? origByName[c.original_name] : null
    if (!o) { statements.push('ALTER TABLE ' + cur + ' ADD COLUMN ' + colSql(c) + ';'); continue }
    kept.add(c.original_name)
    const changed = o.data_type !== c.data_type || o.length !== c.length || o.nullable !== c.nullable
      || o.default !== c.default || o.comment !== c.comment || o.name !== c.name
    if (!changed) continue
    if (k === 'sqlite') { warnings.push($t('SQLite 修改字段 ') + c.name + $t(' 需要重建表，模拟预览未生成对应语句')); continue }
    if (k === 'mysql' || k === 'doris' || k === 'starrocks')
      statements.push('ALTER TABLE ' + cur + ' CHANGE COLUMN ' + q(o.name) + ' ' + colSql(c) + ';')
    else if (k === 'sql_server') {
      if (o.name !== c.name) statements.push("EXEC sp_rename '" + (d.schema ? d.schema + '.' : '') + d.name + '.' + o.name + "', '" + c.name + "', 'COLUMN';")
      statements.push('ALTER TABLE ' + cur + ' ALTER COLUMN ' + q(c.name) + ' ' + typeSql(c) + (c.nullable ? ' NULL' : ' NOT NULL') + ';')
    } else if (k === 'clickhouse')
      statements.push('ALTER TABLE ' + cur + ' MODIFY COLUMN ' + q(c.name) + ' ' + typeSql(c) + ';')
    else {
      if (o.name !== c.name) statements.push('ALTER TABLE ' + cur + ' RENAME COLUMN ' + q(o.name) + ' TO ' + q(c.name) + ';')
      if (o.data_type !== c.data_type || o.length !== c.length)
        statements.push('ALTER TABLE ' + cur + ' ALTER COLUMN ' + q(c.name) + ' TYPE ' + typeSql(c) + ';')
      if (o.nullable !== c.nullable)
        statements.push('ALTER TABLE ' + cur + ' ALTER COLUMN ' + q(c.name) + (c.nullable ? ' DROP NOT NULL' : ' SET NOT NULL') + ';')
      if (o.default !== c.default)
        statements.push('ALTER TABLE ' + cur + ' ALTER COLUMN ' + q(c.name) + (c.default ? ' SET DEFAULT ' + c.default : ' DROP DEFAULT') + ';')
    }
  }
  for (const o of orig.columns) {
    if (kept.has(o.original_name || o.name)) continue
    if (k === 'sqlite') warnings.push($t('SQLite 删除字段 ') + o.name + $t(' 视版本可能需要重建表，模拟预览按 DROP COLUMN 生成'))
    statements.push('ALTER TABLE ' + cur + ' DROP COLUMN ' + q(o.name) + ';')
  }
  const origIx = Object.fromEntries(orig.indexes.map(ix => [ix.original_name || ix.name, ix]))
  const keptIx = new Set()
  for (const ix of d.indexes) {
    const o = ix.original_name ? origIx[ix.original_name] : null
    if (o && o.name === ix.name && o.unique === ix.unique && o.columns.join() === ix.columns.join()) { keptIx.add(ix.original_name); continue }
    if (o) keptIx.add(ix.original_name)
    if (k === 'clickhouse') { warnings.push($t('ClickHouse 索引变更模拟预览未生成：') + ix.name); continue }
    if (o) statements.push(k === 'mysql' ? 'ALTER TABLE ' + cur + ' DROP INDEX ' + q(o.name) + ';'
      : 'DROP INDEX ' + (d.schema && k !== 'sqlite' ? q(d.schema) + '.' : '') + q(o.name) + ';')
    statements.push('CREATE ' + (ix.unique ? 'UNIQUE ' : '') + 'INDEX ' + q(ix.name) + ' ON ' + cur
      + ' (' + ix.columns.map(q).join(', ') + ');')
  }
  for (const o of orig.indexes) {
    if (keptIx.has(o.original_name || o.name) || k === 'clickhouse') continue
    statements.push(k === 'mysql' ? 'ALTER TABLE ' + cur + ' DROP INDEX ' + q(o.name) + ';'
      : 'DROP INDEX ' + (d.schema && k !== 'sqlite' ? q(d.schema) + '.' : '') + q(o.name) + ';')
  }
  const origFk = Object.fromEntries(orig.foreign_keys.map(fk => [fk.original_name || fk.name, fk]))
  const keptFk = new Set()
  for (const fk of d.foreign_keys) {
    const o = fk.original_name ? origFk[fk.original_name] : null
    if (o && JSON.stringify({ ...o, original_name: '' }) === JSON.stringify({ ...fk, original_name: '' })) { keptFk.add(fk.original_name); continue }
    if (o) keptFk.add(fk.original_name)
    if (k === 'sqlite') { warnings.push($t('SQLite 增删外键需要重建表，模拟预览未生成：') + fk.name); continue }
    if (o) statements.push('ALTER TABLE ' + cur + (k === 'mysql' ? ' DROP FOREIGN KEY ' : ' DROP CONSTRAINT ') + q(o.name) + ';')
    statements.push('ALTER TABLE ' + cur + ' ADD CONSTRAINT ' + q(fk.name) + ' FOREIGN KEY ('
      + fk.columns.map(q).join(', ') + ') REFERENCES ' + q(fk.ref_table) + ' (' + fk.ref_columns.map(q).join(', ')
      + ') ON DELETE ' + fk.on_delete + ' ON UPDATE ' + fk.on_update + ';')
  }
  for (const o of orig.foreign_keys) {
    if (keptFk.has(o.original_name || o.name) || k === 'sqlite') continue
    statements.push('ALTER TABLE ' + cur + (k === 'mysql' ? ' DROP FOREIGN KEY ' : ' DROP CONSTRAINT ') + q(o.name) + ';')
  }
  if (d.comment !== orig.comment) {
    if (k === 'mysql') statements.push('ALTER TABLE ' + cur + ' COMMENT=' + lit(d.comment) + ';')
    else if (['postgres', 'duckdb'].includes(k)) statements.push('COMMENT ON TABLE ' + cur + ' IS ' + lit(d.comment) + ';')
    else warnings.push($t('表注释变更模拟预览未生成（') + k + '）')
  }
  if (k === 'mysql' && (d.engine !== orig.engine || d.charset !== orig.charset || d.collation !== orig.collation))
    warnings.push($t('引擎 / 字符集 / 排序规则变更模拟预览未生成，真实执行由后端处理'))
  if (k === 'clickhouse' && (d.engine !== orig.engine || d.order_by !== orig.order_by || d.partition_by !== orig.partition_by))
    warnings.push($t('ClickHouse 引擎 / ORDER BY / PARTITION BY 不能直接 ALTER，通常需要新建表迁移'))
  return { statements, warnings }
}
