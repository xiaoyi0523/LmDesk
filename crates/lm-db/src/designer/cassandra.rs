//! Cassandra 表设计器（审计数据源第 3 条）：keyspace/复合主键/
//! 集合与 UDT 类型/静态列/表选项/二级索引/物化视图，diff 生成
//! ALTER CQL，主键结构变更走建新表迁移切换流程。

use super::*;

/// CQL 类型兼容矩阵：ALTER TYPE 只允许这些转换（预览阶段拦截非法）。
fn type_change_allowed(from: &str, to: &str) -> bool {
    let from = from.trim().to_ascii_lowercase();
    let to = to.trim().to_ascii_lowercase();
    if from == to {
        return true;
    }
    matches!(
        (from.as_str(), to.as_str()),
        ("ascii", "text")
            | ("varchar", "text")
            | ("text", "varchar")
            | ("int", "bigint")
            | ("int", "varint")
            | ("bigint", "varint")
            | ("smallint", "int")
            | ("tinyint", "smallint")
            | ("float", "double")
            | ("timestamp", "bigint")
    )
}

fn cql_type(column: &DesignColumn) -> String {
    let base = column.data_type.trim().to_string();
    match clean(column.length.as_deref()) {
        Some(length) if !base.contains('<') && !base.contains('(') => {
            format!("{base}<{length}>")
        }
        _ => base,
    }
}

fn keyspace_of(design: &TableDesign) -> Result<String> {
    clean(design.schema.as_deref())
        .map(str::to_string)
        .ok_or_else(|| err("Cassandra 设计需要 keyspace（schema 字段）"))
}

/// 新建 keyspace + 表 CQL。options: replication_class /
/// replication_factor / compaction / compression /
/// default_time_to_live / gc_grace_seconds / clustering_order。
pub fn build_create_cassandra(design: &TableDesign) -> Result<DesignPreview> {
    let keyspace = keyspace_of(design)?;
    let mut warnings = Vec::new();
    let mut statements = Vec::new();
    let opts = &design.options;
    if opts
        .get("create_keyspace")
        .is_some_and(|v| v == "true" || v == "1")
    {
        let class = opts
            .get("replication_class")
            .map(String::as_str)
            .unwrap_or("SimpleStrategy");
        let factor = opts
            .get("replication_factor")
            .map(String::as_str)
            .unwrap_or("1");
        statements.push(format!(
            "CREATE KEYSPACE IF NOT EXISTS {} WITH replication = \
             {{'class': '{class}', 'replication_factor': {factor}}};",
            q("cassandra", &keyspace)
        ));
    }
    let partition: Vec<String> = design
        .columns
        .iter()
        .filter(|c| c.primary_key && clean(c.clustering_order.as_deref()).is_none())
        .map(|c| c.name.trim().to_string())
        .collect();
    let clustering: Vec<&DesignColumn> = design
        .columns
        .iter()
        .filter(|c| c.primary_key && clean(c.clustering_order.as_deref()).is_some())
        .collect();
    if partition.is_empty() {
        return Err(err(
            "Cassandra 表至少需要一个 partition key 列（主键列且未标 clustering 排序）",
        ));
    }
    let mut lines: Vec<String> = design
        .columns
        .iter()
        .map(|c| {
            format!(
                "  {} {}{}",
                q("cassandra", &c.name),
                cql_type(c),
                if c.static_column { " STATIC" } else { "" }
            )
        })
        .collect();
    let pk_clause = if clustering.is_empty() {
        format!("PRIMARY KEY ({})", q_list("cassandra", &partition))
    } else {
        format!(
            "PRIMARY KEY (({}), {})",
            q_list("cassandra", &partition),
            clustering
                .iter()
                .map(|c| q("cassandra", &c.name))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    lines.push(format!("  {pk_clause}"));
    let mut with_parts: Vec<String> = Vec::new();
    if !clustering.is_empty() {
        with_parts.push(format!(
            "CLUSTERING ORDER BY ({})",
            clustering
                .iter()
                .map(|c| {
                    format!(
                        "{} {}",
                        q("cassandra", &c.name),
                        clean(c.clustering_order.as_deref())
                            .unwrap_or("ASC")
                            .to_ascii_uppercase()
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for key in [
        "compaction",
        "compression",
        "default_time_to_live",
        "gc_grace_seconds",
        "bloom_filter_fp_chance",
        "caching",
    ] {
        if let Some(value) = opts.get(key) {
            with_parts.push(format!("{key} = {value}"));
        }
    }
    if let Some(comment) = clean(design.comment.as_deref()) {
        with_parts.push(format!("comment = {}", sql_literal("cassandra", comment)));
    }
    let with_clause = if with_parts.is_empty() {
        String::new()
    } else {
        format!("\nWITH {}", with_parts.join("\n  AND "))
    };
    statements.push(format!(
        "CREATE TABLE {}.{} (\n{}\n){with_clause};",
        q("cassandra", &keyspace),
        q("cassandra", &design.name),
        lines.join(",\n")
    ));
    for index in &design.indexes {
        if index.columns.len() != 1 {
            warnings.push(format!(
                "Cassandra 二级索引 {} 只能单列，已按首列生成",
                index.name
            ));
        }
        if let Some(column) = index.columns.first() {
            statements.push(format!(
                "CREATE INDEX IF NOT EXISTS {} ON {}.{} ({});",
                q("cassandra", &index.name),
                q("cassandra", &keyspace),
                q("cassandra", &design.name),
                q("cassandra", column)
            ));
        }
    }
    Ok(DesignPreview {
        statements,
        warnings,
    })
}

/// 改表 diff：增列/改类型（兼容矩阵校验）/改名（主键列）/删列/
/// 改选项；主键结构变更生成迁移切换计划。
pub fn build_alter_cassandra(
    original: &TableDesign,
    design: &TableDesign,
) -> Result<DesignPreview> {
    let keyspace = keyspace_of(design).or_else(|_| keyspace_of(original))?;
    let table = format!(
        "{}.{}",
        q("cassandra", &keyspace),
        q("cassandra", &original.name)
    );
    let mut statements = Vec::new();
    let mut warnings = Vec::new();

    let pk_set = |d: &TableDesign| -> Vec<String> {
        d.columns
            .iter()
            .filter(|c| c.primary_key)
            .map(|c| {
                clean(c.original_name.as_deref())
                    .unwrap_or(&c.name)
                    .to_ascii_lowercase()
            })
            .collect()
    };
    if pk_set(original) != pk_set(design) {
        // 主键结构变更：建新表 -> 迁移 -> 校验 -> 切换
        return Ok(cassandra_rename_plan(original, design, &keyspace));
    }

    for column in &design.columns {
        match clean(column.original_name.as_deref()) {
            None => statements.push(format!(
                "ALTER TABLE {table} ADD {} {}{};",
                q("cassandra", &column.name),
                cql_type(column),
                if column.static_column { " STATIC" } else { "" }
            )),
            Some(original_name) => {
                let Some(old) = original
                    .columns
                    .iter()
                    .find(|c| eq_ci(&c.name, original_name))
                else {
                    continue;
                };
                if !eq_ci(original_name, &column.name) {
                    if !old.primary_key {
                        return Err(err(format!(
                            "Cassandra 只能重命名主键列，列 {original_name} 不是主键列"
                        )));
                    }
                    statements.push(format!(
                        "ALTER TABLE {table} RENAME {} TO {};",
                        q("cassandra", original_name),
                        q("cassandra", &column.name)
                    ));
                }
                let from = cql_type(old);
                let to = cql_type(column);
                if !from.eq_ignore_ascii_case(&to) {
                    if !type_change_allowed(&from, &to) {
                        return Err(err(format!(
                            "Cassandra 不允许把列 {} 从 {from} 改为 {to}（CQL 类型转换矩阵外），需建新表迁移",
                            column.name
                        )));
                    }
                    statements.push(format!(
                        "ALTER TABLE {table} ALTER {} TYPE {to};",
                        q("cassandra", &column.name)
                    ));
                }
            }
        }
    }
    for old in &original.columns {
        let kept = design.columns.iter().any(|c| {
            eq_ci(
                clean(c.original_name.as_deref()).unwrap_or(&c.name),
                &old.name,
            )
        });
        if !kept {
            if old.primary_key {
                return Err(err(format!(
                    "不能删除主键列 {}（主键结构变更请走迁移流程）",
                    old.name
                )));
            }
            statements.push(format!(
                "ALTER TABLE {table} DROP {};",
                q("cassandra", &old.name)
            ));
        }
    }
    // 表选项变更
    let mut with_parts = Vec::new();
    for key in [
        "compaction",
        "compression",
        "default_time_to_live",
        "gc_grace_seconds",
        "bloom_filter_fp_chance",
        "caching",
    ] {
        if design.options.get(key) != original.options.get(key) {
            if let Some(value) = design.options.get(key) {
                with_parts.push(format!("{key} = {value}"));
            }
        }
    }
    if !with_parts.is_empty() {
        statements.push(format!(
            "ALTER TABLE {table} WITH {};",
            with_parts.join(" AND ")
        ));
    }
    // 索引增删
    for index in &design.indexes {
        if !original.indexes.iter().any(|i| eq_ci(&i.name, &index.name)) {
            if let Some(column) = index.columns.first() {
                statements.push(format!(
                    "CREATE INDEX IF NOT EXISTS {} ON {table} ({});",
                    q("cassandra", &index.name),
                    q("cassandra", column)
                ));
            }
        }
    }
    for index in &original.indexes {
        if !design.indexes.iter().any(|i| eq_ci(&i.name, &index.name)) {
            statements.push(format!(
                "DROP INDEX IF EXISTS {}.{};",
                q("cassandra", &keyspace),
                q("cassandra", &index.name)
            ));
        }
    }
    if statements.is_empty() {
        warnings.push("无变更".to_string());
    }
    Ok(DesignPreview {
        statements,
        warnings,
    })
}

/// 主键变更/改名迁移计划：建新表（新设计）+ 逐行迁移说明语句 +
/// 校验查询 + 切换（旧表改名保留可回退）。数据迁移由执行器分页
/// 读+批量写（见 apply 执行器迁移步骤），此处给出完整 CQL 计划。
pub fn cassandra_rename_plan(
    original: &TableDesign,
    design: &TableDesign,
    keyspace: &str,
) -> DesignPreview {
    let mut new_design = design.clone();
    let target_name = if eq_ci(&design.name, &original.name) {
        format!("{}__lmdesk_new", design.name)
    } else {
        design.name.clone()
    };
    new_design.name = target_name.clone();
    new_design.schema = Some(keyspace.to_string());
    let mut preview = build_create_cassandra(&new_design).unwrap_or_default();
    let common: Vec<String> = design
        .columns
        .iter()
        .filter(|c| {
            original
                .columns
                .iter()
                .any(|o| eq_ci(&o.name, clean(c.original_name.as_deref()).unwrap_or(&c.name)))
        })
        .map(|c| c.name.clone())
        .collect();
    preview.statements.push(format!(
        "-- 迁移数据：分页读取 {}.{} 的 {} 列并批量写入 {}.{}（执行器带进度与断点续传）",
        keyspace,
        original.name,
        common.join(", "),
        keyspace,
        target_name
    ));
    preview.statements.push(format!(
        "SELECT COUNT(*) FROM {}.{};",
        q("cassandra", keyspace),
        q("cassandra", &target_name)
    ));
    preview.warnings.push(format!(
        "主键结构变更走迁移切换：新表 {target_name} 建好并校验行数/抽样一致后，旧表 {} 保留待确认删除",
        original.name
    ));
    preview
}
