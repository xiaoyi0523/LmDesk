//! 表设计器子模块：alter（由 designer.rs 按功能拆分，行为不变）。

use super::*;

// ---------------------------------------------------------------------------
// 改表 SQL
// ---------------------------------------------------------------------------

/// 列对应关系：old 为 None 表示新增列。
pub(super) struct ColumnMatch<'a> {
    pub(super) old: Option<&'a DesignColumn>,
    pub(super) new: &'a DesignColumn,
}

pub(super) fn match_columns<'a>(
    original: &'a [DesignColumn],
    design: &'a [DesignColumn],
    label: &str,
) -> Result<Vec<ColumnMatch<'a>>> {
    let mut matches = Vec::new();
    for new in design {
        match clean(new.original_name.as_deref()) {
            None => matches.push(ColumnMatch { old: None, new }),
            Some(original_name) => {
                let old = original
                    .iter()
                    .find(|c| eq_ci(&c.name, original_name))
                    .ok_or_else(|| {
                        err(format!("原{label} {original_name} 不存在，结构可能已被修改，请刷新后重试"))
                    })?;
                matches.push(ColumnMatch {
                    old: Some(old),
                    new,
                });
            }
        }
    }
    Ok(matches)
}

pub(super) fn dropped_columns<'a>(
    original: &'a [DesignColumn],
    matches: &[ColumnMatch<'_>],
) -> Vec<&'a DesignColumn> {
    original
        .iter()
        .filter(|old| {
            !matches
                .iter()
                .any(|m| m.old.map(|o| eq_ci(&o.name, &old.name)).unwrap_or(false))
        })
        .collect()
}

/// 旧列名 -> 新列名（改名映射，索引/外键/主键对比时用）。
pub(super) fn rename_map(matches: &[ColumnMatch<'_>]) -> Vec<(String, String)> {
    matches
        .iter()
        .filter_map(|m| {
            m.old.and_then(|old| {
                if eq_ci(&old.name, &m.new.name) {
                    None
                } else {
                    Some((old.name.trim().to_string(), m.new.name.trim().to_string()))
                }
            })
        })
        .collect()
}

pub(super) fn map_name(name: &str, renames: &[(String, String)]) -> String {
    renames
        .iter()
        .find(|(old, _)| eq_ci(old, name))
        .map(|(_, new)| new.clone())
        .unwrap_or_else(|| name.trim().to_string())
}

pub(super) fn names_eq(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| eq_ci(x, y))
}

pub(super) fn action_key(kind: &str, action: Option<&str>) -> String {
    let action = normalize_action(action).unwrap_or_else(|| "NO ACTION".to_string());
    if kind == "mysql" && action == "RESTRICT" {
        "NO ACTION".to_string()
    } else if kind == "duckdb"
        && matches!(action.as_str(), "CASCADE" | "SET NULL" | "SET DEFAULT")
    {
        "NO ACTION".to_string()
    } else {
        action
    }
}

pub(super) fn index_changed(
    old: &DesignIndex,
    new: &DesignIndex,
    renames: &[(String, String)],
) -> bool {
    let old_columns: Vec<String> = old.columns.iter().map(|c| map_name(c, renames)).collect();
    !names_eq(&old_columns, &new.columns) || old.unique != new.unique
}

pub(super) fn fk_changed(
    kind: &str,
    old: &DesignForeignKey,
    new: &DesignForeignKey,
    renames: &[(String, String)],
) -> bool {
    let old_columns: Vec<String> = old.columns.iter().map(|c| map_name(c, renames)).collect();
    !names_eq(&old_columns, &new.columns)
        || !eq_ci(&old.ref_table, &new.ref_table)
        || !names_eq(&old.ref_columns, &new.ref_columns)
        || action_key(kind, old.on_delete.as_deref()) != action_key(kind, new.on_delete.as_deref())
        || action_key(kind, old.on_update.as_deref()) != action_key(kind, new.on_update.as_deref())
}

/// 生成改表 SQL。无变更返回空 statements + warning「无变更」；
/// 不支持的变更进 warnings 且不生成假 SQL。
pub fn build_alter_sql(
    kind: &str,
    original: &TableDesign,
    design: &TableDesign,
) -> Result<DesignPreview> {
    let kind = design_kind(kind)?;
    if kind == "cassandra" {
        return super::cassandra::build_alter_cassandra(original, design);
    }
    if kind == "mongo" || kind == "elasticsearch" {
        return build_create_sql(kind, design);
    }
    if original.name.trim().is_empty() {
        return Err(err("原表名不能为空"));
    }
    // SQL Server：原表 schema 是真实 schema（回填），设计里可能混入库名，
    // 以原表为准，避免生成 [库名].[表]；schema 变更不支持（见下）。
    let owned_design;
    let design = if kind == "sql_server" {
        owned_design = TableDesign {
            schema: original.schema.clone(),
            ..design.clone()
        };
        &owned_design
    } else {
        design
    };
    // 前端改名列后索引/外键/分桶键里可能仍是旧列名，映射到新名再校验
    let owned_refs;
    let design = {
        let renames: Vec<(String, String)> = design
            .columns
            .iter()
            .filter_map(|c| {
                clean(c.original_name.as_deref()).and_then(|original_name| {
                    if eq_ci(original_name, &c.name) {
                        None
                    } else {
                        Some((original_name.to_string(), c.name.trim().to_string()))
                    }
                })
            })
            .collect();
        if renames.is_empty() {
            design
        } else {
            let mut cloned = design.clone();
            for index in &mut cloned.indexes {
                index.columns = index.columns.iter().map(|c| map_name(c, &renames)).collect();
            }
            for fk in &mut cloned.foreign_keys {
                fk.columns = fk.columns.iter().map(|c| map_name(c, &renames)).collect();
            }
            cloned.distributed_by = cloned
                .distributed_by
                .iter()
                .map(|c| map_name(c, &renames))
                .collect();
            owned_refs = cloned;
            &owned_refs
        }
    };
    let mut warnings = validate_design(kind, design)?;
    let mut statements: Vec<String> = Vec::new();
    let mut changed = false;

    let matches = match_columns(&original.columns, &design.columns, "字段")?;
    let dropped = dropped_columns(&original.columns, &matches);
    let renames = rename_map(&matches);
    let tag_matches = match_columns(&original.tags, &design.tags, "标签列")?;
    let dropped_tags = dropped_columns(&original.tags, &tag_matches);

    // 索引/外键对应关系
    let mut index_pairs: Vec<(Option<&DesignIndex>, &DesignIndex)> = Vec::new();
    for new in &design.indexes {
        match clean(new.original_name.as_deref()) {
            None => index_pairs.push((None, new)),
            Some(original_name) => {
                let old = original
                    .indexes
                    .iter()
                    .find(|i| eq_ci(&i.name, original_name))
                    .ok_or_else(|| {
                        err(format!("原索引 {original_name} 不存在，结构可能已被修改，请刷新后重试"))
                    })?;
                index_pairs.push((Some(old), new));
            }
        }
    }
    let dropped_indexes: Vec<&DesignIndex> = original
        .indexes
        .iter()
        .filter(|old| {
            !index_pairs
                .iter()
                .any(|(o, _)| o.map(|o| eq_ci(&o.name, &old.name)).unwrap_or(false))
        })
        .collect();
    let mut fk_pairs: Vec<(Option<&DesignForeignKey>, &DesignForeignKey)> = Vec::new();
    for new in &design.foreign_keys {
        match clean(new.original_name.as_deref()) {
            None => fk_pairs.push((None, new)),
            Some(original_name) => {
                let old = original
                    .foreign_keys
                    .iter()
                    .find(|f| eq_ci(&f.name, original_name))
                    .ok_or_else(|| {
                        err(format!("原外键 {original_name} 不存在，结构可能已被修改，请刷新后重试"))
                    })?;
                fk_pairs.push((Some(old), new));
            }
        }
    }
    let dropped_fks: Vec<&DesignForeignKey> = original
        .foreign_keys
        .iter()
        .filter(|old| {
            !fk_pairs
                .iter()
                .any(|(o, _)| o.map(|o| eq_ci(&o.name, &old.name)).unwrap_or(false))
        })
        .collect();

    let old_pk_mapped: Vec<String> = pk_columns(original)
        .iter()
        .map(|c| map_name(c, &renames))
        .collect();
    let new_pk = pk_columns(design);
    let pk_changed = !names_eq(&old_pk_mapped, &new_pk);
    let table_renamed = !eq_ci(&original.name, &design.name);
    let schema_changed = !opt_eq_ci(original.schema.as_deref(), design.schema.as_deref())
        && kind != "sql_server";

    // TDengine 子表：结构由超级表决定，除改名外一律不支持
    if kind == "tdengine" && tdengine_is_child(original) {
        let structural = !dropped.is_empty()
            || matches.iter().any(|m| {
                m.old.is_none()
                    || !eq_ci(&m.old.unwrap().name, &m.new.name)
                    || column_def_changed(kind, m.old.unwrap(), m.new)
            })
            || !dropped_tags.is_empty()
            || tag_matches.iter().any(|m| m.old.is_none());
        if structural {
            warnings.push(
                "TDengine 子表结构由超级表决定，不能单独增删改字段/标签，请修改超级表".to_string(),
            );
            changed = true;
        }
        if table_renamed {
            statements.push(format!(
                "ALTER TABLE {} RENAME {};",
                qualified(kind, original.schema.as_deref(), &original.name),
                q(kind, &design.name)
            ));
            changed = true;
        }
        if !changed {
            warnings.push("无变更".to_string());
        }
        return Ok(DesignPreview {
            statements,
            warnings,
        });
    }

    // SQLite 复杂变更走重建表
    if kind == "sqlite" {
        if let Some(preview) = sqlite_alter(
            original,
            design,
            &matches,
            &dropped,
            &index_pairs,
            &dropped_indexes,
            &fk_pairs,
            &dropped_fks,
            pk_changed,
            table_renamed,
            warnings,
        )? {
            return Ok(preview);
        }
        // 简单变更继续走通用路径（warnings 已被 move，重新校验取警告）
        warnings = validate_design(kind, design)?;
    }

    // ---- 结构性变更走迁移计划（建新表→拷贝→校验→改名交换，旧表保留）----
    // CH/Doris/SR/DuckDB 改主键、DuckDB 增删外键、TD 超级表改名、
    // 不支持原地改 schema 的方言改 schema：不再只警告忽略。
    let fk_structural = kind == "duckdb"
        && (!dropped_fks.is_empty()
            || fk_pairs.iter().any(|(old, new)| {
                old.is_none()
                    || fk_changed(kind, old.unwrap(), new, &renames)
            }));
    let pk_structural = pk_changed
        && matches!(kind, "clickhouse" | "doris" | "starrocks" | "duckdb");
    let td_super_rename =
        kind == "tdengine" && tdengine_is_super(original) && table_renamed;
    let schema_structural = schema_changed
        && !matches!(kind, "postgres" | "mysql");
    if pk_structural || fk_structural || td_super_rename || schema_structural {
        if td_super_rename {
            warnings.push(
                "TDengine 超级表改名走迁移计划：新超级表建好后子表需按新超级表重建并迁数据，旧超级表保留核对".to_string(),
            );
        }
        migration_plan(kind, original, design, &mut statements, &mut warnings);
        return Ok(DesignPreview {
            statements,
            warnings,
        });
    }

    let old_table = qualified(kind, original.schema.as_deref(), &original.name);
    let new_table = design_table(kind, design);

    // ---- schema 变更 / 表改名 ----
    if schema_changed {
        changed = true;
        match kind {
            "postgres" => {
                if let Some(schema) = clean(design.schema.as_deref()) {
                    statements.push(format!(
                        "ALTER TABLE {old_table} SET SCHEMA {};",
                        q(kind, schema)
                    ));
                } else {
                    warnings.push("Postgres 移出 schema 不支持，请指定目标 schema".to_string());
                }
            }
            "mysql" if !table_renamed => {
                statements.push(format!("RENAME TABLE {old_table} TO {new_table};"));
            }
            _ => warnings.push(format!(
                "{kind} 不支持修改表所属库/schema，已忽略（原 {} -> 新 {}）",
                clean(original.schema.as_deref()).unwrap_or("（无）"),
                clean(design.schema.as_deref()).unwrap_or("（无）")
            )),
        }
    }
    if table_renamed {
        changed = true;
        match kind {
            "mysql" => statements.push(format!("RENAME TABLE {old_table} TO {new_table};")),
            "sql_server" => {
                let schema = clean(original.schema.as_deref()).unwrap_or("dbo");
                statements.push(format!(
                    "EXEC sp_rename N{}, N{};",
                    sql_literal(kind, &format!("{schema}.{}", original.name.trim())),
                    sql_literal(kind, design.name.trim())
                ));
            }
            "clickhouse" => {
                statements.push(format!("RENAME TABLE {old_table} TO {new_table};"));
            }
            "doris" | "starrocks" | "tdengine" => {
                if kind == "tdengine" && tdengine_is_super(original) {
                    warnings.push("TDengine 超级表不支持改名，已忽略".to_string());
                } else {
                    statements.push(format!(
                        "ALTER TABLE {old_table} RENAME {};",
                        q(kind, &design.name)
                    ));
                }
            }
            _ => statements.push(format!(
                "ALTER TABLE {old_table} RENAME TO {};",
                q(kind, &design.name)
            )),
        }
    }
    // 改名后后续语句用新表名（TDengine 超级表改名被忽略时仍用旧名）
    let table = if kind == "tdengine" && tdengine_is_super(original) && table_renamed {
        old_table.clone()
    } else {
        new_table.clone()
    };

    // ---- 删外键（删除或变更的） ----
    for fk in dropped_fks.iter().copied().chain(
        fk_pairs
            .iter()
            .filter(|(old, new)| old.map(|o| fk_changed(kind, o, new, &renames)).unwrap_or(false))
            .map(|(old, _)| old.unwrap()),
    ) {
        changed = true;
        match kind {
            "mysql" => statements.push(format!(
                "ALTER TABLE {table} DROP FOREIGN KEY {};",
                q(kind, &fk.name)
            )),
            "postgres" | "sql_server" => statements.push(format!(
                "ALTER TABLE {table} DROP CONSTRAINT {};",
                q(kind, &fk.name)
            )),
            "duckdb" => warnings.push(format!(
                "DuckDB 不支持通过 ALTER 删除外键 {}，如需变更请重建表",
                fk.name
            )),
            _ => warnings.push(format!("{kind} 不支持外键，删除外键 {} 已忽略", fk.name)),
        }
    }

    // ---- 删索引（删除或变更的；仅改名且方言支持改名时走改名） ----
    let index_rename_supported = matches!(kind, "mysql" | "postgres" | "sql_server");
    // DuckDB 改名列/改列类型会被依赖索引挡住：先删索引、改完重建
    let mut duckdb_recreate_indexes: Vec<String> = Vec::new();
    if kind == "duckdb" {
        let touched_columns: Vec<String> = matches
            .iter()
            .filter_map(|m| {
                m.old.and_then(|old| {
                    // 有外键的表改名列会被 DuckDB 拒绝（见改名处警告），不算触碰
                    let rename_only = !eq_ci(&old.name, &m.new.name)
                        && !column_def_changed(kind, old, m.new);
                    if (!eq_ci(&old.name, &m.new.name)
                        || column_def_changed(kind, old, m.new))
                        && !(rename_only && !original.foreign_keys.is_empty())
                    {
                        Some(old.name.trim().to_string())
                    } else {
                        None
                    }
                })
            })
            .collect();
        if !touched_columns.is_empty() {
            for (old, new) in &index_pairs {
                let Some(old) = old else { continue };
                if index_changed(old, new, &renames) {
                    continue; // 变更索引走下面的删+建
                }
                if old
                    .columns
                    .iter()
                    .any(|c| touched_columns.iter().any(|t| eq_ci(t, c)))
                {
                    changed = true;
                    statements.push(drop_index_sql(kind, &table, design, old));
                    duckdb_recreate_indexes.push(new.name.trim().to_ascii_lowercase());
                }
            }
        }
    }
    for index in dropped_indexes.iter().copied().chain(
        index_pairs
            .iter()
            .filter(|(old, new)| {
                old.map(|o| {
                    index_changed(o, new, &renames)
                        || (!eq_ci(&o.name, &new.name) && !index_rename_supported)
                })
                .unwrap_or(false)
            })
            .map(|(old, _)| old.unwrap()),
    ) {
        changed = true;
        if kind == "tdengine" {
            warnings.push(format!("TDengine 不支持二级索引，删除索引 {} 已忽略", index.name));
        } else {
            statements.push(drop_index_sql(kind, &table, design, index));
        }
    }

    // ---- 主键删除（先于改列，避免自增/主键冲突） ----
    let pk_dropped_first = pk_changed && !old_pk_mapped.is_empty();
    if pk_changed {
        changed = true;
        match kind {
            "mysql" => {
                if pk_dropped_first {
                    statements.push(format!("ALTER TABLE {table} DROP PRIMARY KEY;"));
                }
            }
            "postgres" | "sql_server" => {
                if pk_dropped_first {
                    let constraint = if kind == "postgres" {
                        format!("{}_pkey", original.name.trim())
                    } else {
                        format!("PK_{}", original.name.trim())
                    };
                    warnings.push(format!(
                        "删除主键按约束名 {constraint} 生成，若实际约束名不同请改 SQL"
                    ));
                    statements.push(format!(
                        "ALTER TABLE {table} DROP CONSTRAINT {};",
                        q(kind, &constraint)
                    ));
                }
            }
            "clickhouse" => warnings
                .push("ClickHouse 不支持修改主键/排序键，如需变更请重建表".to_string()),
            "doris" | "starrocks" => warnings
                .push("Doris/StarRocks 不支持修改键列/数据模型，如需变更请重建表".to_string()),
            "duckdb" => warnings.push("DuckDB 不支持修改主键，如需变更请重建表".to_string()),
            "tdengine" => warnings.push("TDengine 无主键概念，主键变更已忽略".to_string()),
            _ => {}
        }
    }

    // ---- 删列 ----
    for column in &dropped {
        changed = true;
        if kind == "tdengine" && tdengine_is_super(original) {
            statements.push(format!(
                "ALTER STABLE {table} DROP COLUMN {};",
                q(kind, &column.name)
            ));
        } else {
            statements.push(format!(
                "ALTER TABLE {table} DROP COLUMN {};",
                q(kind, &column.name)
            ));
        }
    }
    // ---- 删标签 ----
    for tag in &dropped_tags {
        changed = true;
        if kind == "tdengine" && tdengine_is_super(original) {
            statements.push(format!(
                "ALTER STABLE {table} DROP TAG {};",
                q(kind, &tag.name)
            ));
        } else {
            warnings.push(format!("标签列 {} 的删除仅 TDengine 超级表支持，已忽略", tag.name));
        }
    }

    // ---- 列改名（MySQL 用 CHANGE 一并带新定义，后面不再单独改） ----
    let mut mysql_change_done: Vec<String> = Vec::new();
    for m in &matches {
        let Some(old) = m.old else { continue };
        if eq_ci(&old.name, &m.new.name) {
            continue;
        }
        changed = true;
        match kind {
            "mysql" => {
                statements.push(format!(
                    "ALTER TABLE {table} CHANGE COLUMN {} {};",
                    q(kind, &old.name),
                    column_def(kind, design, m.new, ColumnContext::Modify, &mut warnings)
                ));
                mysql_change_done.push(m.new.name.trim().to_ascii_lowercase());
            }
            "sql_server" => {
                let schema = clean(original.schema.as_deref()).unwrap_or("dbo");
                statements.push(format!(
                    "EXEC sp_rename N{}, N{}, N'COLUMN';",
                    sql_literal(
                        kind,
                        &format!("{schema}.{}.{}", design.name.trim(), old.name.trim())
                    ),
                    sql_literal(kind, m.new.name.trim())
                ));
            }
            "tdengine" if tdengine_is_super(original) => {
                statements.push(format!(
                    "ALTER STABLE {table} RENAME COLUMN {} {};",
                    q(kind, &old.name),
                    q(kind, &m.new.name)
                ));
            }
            "duckdb" if !original.foreign_keys.is_empty() => {
                warnings.push(format!(
                    "DuckDB 表存在外键时不支持改名列，字段 {} 改名为 {} 已忽略，如需变更请重建表",
                    old.name, m.new.name
                ));
            }
            "doris" | "starrocks" | "clickhouse" | "tdengine" => {
                statements.push(format!(
                    "ALTER TABLE {table} RENAME COLUMN {} {};",
                    q(kind, &old.name),
                    q(kind, &m.new.name)
                ));
            }
            _ => statements.push(format!(
                "ALTER TABLE {table} RENAME COLUMN {} TO {};",
                q(kind, &old.name),
                q(kind, &m.new.name)
            )),
        }
    }
    // 标签改名
    for m in &tag_matches {
        let Some(old) = m.old else { continue };
        if eq_ci(&old.name, &m.new.name) {
            continue;
        }
        changed = true;
        if kind == "tdengine" && tdengine_is_super(original) {
            statements.push(format!(
                "ALTER STABLE {table} RENAME TAG {} {};",
                q(kind, &old.name),
                q(kind, &m.new.name)
            ));
        } else {
            warnings.push(format!("标签列 {} 改名仅 TDengine 超级表支持，已忽略", old.name));
        }
    }

    // ---- 加列 / 加标签 ----
    for m in &matches {
        if m.old.is_some() {
            continue;
        }
        changed = true;
        if kind == "duckdb" && effective_auto(kind, m.new) {
            statements.push(format!(
                "CREATE SEQUENCE IF NOT EXISTS {};",
                q(kind, &duckdb_sequence_name(design, m.new))
            ));
        }
        if kind == "tdengine" && tdengine_is_super(original) {
            statements.push(format!(
                "ALTER STABLE {table} ADD COLUMN {};",
                column_def(kind, design, m.new, ColumnContext::Add, &mut warnings)
            ));
        } else {
            statements.push(format!(
                "ALTER TABLE {table} ADD COLUMN {};",
                column_def(kind, design, m.new, ColumnContext::Add, &mut warnings)
            ));
        }
    }
    for m in &tag_matches {
        if m.old.is_some() {
            continue;
        }
        changed = true;
        if kind == "tdengine" && tdengine_is_super(original) {
            statements.push(format!(
                "ALTER STABLE {table} ADD TAG {};",
                column_def(kind, design, m.new, ColumnContext::Add, &mut warnings)
            ));
        } else {
            warnings.push(format!("新增标签列 {} 仅 TDengine 超级表支持，已忽略", m.new.name));
        }
    }

    // ---- 改列定义 ----
    for m in &matches {
        let Some(old) = m.old else { continue };
        if mysql_change_done.contains(&m.new.name.trim().to_ascii_lowercase()) {
            continue;
        }
        if !column_def_changed(kind, old, m.new) {
            continue;
        }
        changed = true;
        modify_column_sql(kind, original, design, &table, old, m.new, &mut statements, &mut warnings);
    }
    for m in &tag_matches {
        let Some(old) = m.old else { continue };
        if type_key(kind, old) == type_key(kind, m.new) {
            continue;
        }
        changed = true;
        if kind == "tdengine" && tdengine_is_super(original) {
            statements.push(format!(
                "ALTER STABLE {table} MODIFY TAG {} {};",
                q(kind, &m.new.name),
                full_type(m.new)
            ));
            warnings.push("TDengine 标签类型变更仅支持加长字符串类型，其他变更会被拒绝".to_string());
        } else {
            warnings.push(format!("标签列 {} 类型变更仅 TDengine 超级表支持，已忽略", m.new.name));
        }
    }

    // ---- 主键新增 ----
    if pk_changed && !new_pk.is_empty() && matches!(kind, "mysql" | "postgres" | "sql_server") {
        statements.push(format!(
            "ALTER TABLE {table} ADD PRIMARY KEY ({});",
            q_list(kind, &new_pk)
        ));
    }

    // ---- 索引改名 / 新增（变更的已在前面删除，这里重建） ----
    for (old, new) in &index_pairs {
        match old {
            None => {
                changed = true;
                if kind == "tdengine" {
                    warnings.push(format!(
                        "TDengine 不支持二级索引，新增索引 {} 已忽略",
                        index_display_name(design, new)
                    ));
                } else {
                    statements.push(add_index_sql(kind, design, &table, new, &mut warnings));
                }
            }
            Some(old) => {
                if index_changed(old, new, &renames)
                    || (!eq_ci(&old.name, &new.name) && !index_rename_supported)
                {
                    changed = true;
                    if kind != "tdengine" {
                        statements.push(add_index_sql(kind, design, &table, new, &mut warnings));
                    }
                } else if duckdb_recreate_indexes
                    .contains(&new.name.trim().to_ascii_lowercase())
                {
                    // DuckDB 为改名/改类型临时删除的索引，改完重建；
                    // 改名被跳过（有外键）时索引列映射回旧列名
                    let mut recreate = (*new).clone();
                    if !original.foreign_keys.is_empty() {
                        let reverse: Vec<(String, String)> = renames
                            .iter()
                            .map(|(old, new)| (new.clone(), old.clone()))
                            .collect();
                        recreate.columns = recreate
                            .columns
                            .iter()
                            .map(|c| map_name(c, &reverse))
                            .collect();
                    }
                    statements.push(add_index_sql(kind, design, &table, &recreate, &mut warnings));
                } else if !eq_ci(&old.name, &new.name) {
                    changed = true;
                    match kind {
                        "mysql" => statements.push(format!(
                            "ALTER TABLE {table} RENAME INDEX {} TO {};",
                            q(kind, &old.name),
                            q(kind, &new.name)
                        )),
                        "postgres" => statements.push(format!(
                            "ALTER INDEX {} RENAME TO {};",
                            qualified(kind, design.schema.as_deref(), &old.name),
                            q(kind, &new.name)
                        )),
                        "sql_server" => {
                            let schema = clean(original.schema.as_deref()).unwrap_or("dbo");
                            statements.push(format!(
                                "EXEC sp_rename N{}, N{}, N'INDEX';",
                                sql_literal(
                                    kind,
                                    &format!("{schema}.{}.{}", design.name.trim(), old.name.trim())
                                ),
                                sql_literal(kind, new.name.trim())
                            ));
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    // ---- 外键新增（变更的已删除，这里重建） ----
    for (old, new) in &fk_pairs {
        let needs_add = match old {
            None => true,
            Some(old) => fk_changed(kind, old, new, &renames),
        };
        if !needs_add {
            continue;
        }
        changed = true;
        match kind {
            "mysql" | "postgres" | "sql_server" => {
                statements.push(format!(
                    "ALTER TABLE {table} ADD {};",
                    fk_clause(kind, design, new, &mut warnings)
                ));
            }
            "duckdb" => warnings.push(format!(
                "DuckDB 不支持通过 ALTER 新增外键 {}，如需变更请重建表",
                fk_display_name(design, new)
            )),
            _ => warnings.push(format!(
                "{kind} 不支持外键，新增外键 {} 已忽略",
                fk_display_name(design, new)
            )),
        }
    }

    // ---- 表级选项 ----
    table_options_alter(kind, original, design, &table, &mut statements, &mut warnings, &mut changed);

    if !changed {
        warnings.push("无变更".to_string());
    }
    Ok(DesignPreview {
        statements,
        warnings,
    })
}
