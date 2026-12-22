//! 结构差异对比，生成同步 SQL 条目。

use super::*;

// ---------------------------------------------------------------------------
// 结构对比
// ---------------------------------------------------------------------------

pub(crate) fn sync_item(
    category: &str,
    table: &str,
    object: &str,
    description: String,
    sql: String,
) -> SyncItem {
    SyncItem {
        id: format!("{category}:{table}:{object}"),
        category: category.to_string(),
        table: table.to_string(),
        description,
        sql,
        manual: false,
    }
}

/// 列差异说明（空表示无差异）。主键标志本身不在此列（主键集合差异
/// 单独生成提示项，见 [`compare_schema`]）。
pub(crate) fn column_changes(kind: &str, src: &ColumnSchema, tgt: &ColumnSchema) -> Vec<String> {
    let mut changes = Vec::new();
    if normalize_type(kind, &src.data_type) != normalize_type(kind, &tgt.data_type) {
        changes.push(format!(
            "类型 {} → {}",
            display_type(&tgt.data_type),
            display_type(&src.data_type)
        ));
    }
    if src.nullable != tgt.nullable {
        changes.push(format!(
            "可空 {} → {}",
            if tgt.nullable { "是" } else { "否" },
            if src.nullable { "是" } else { "否" }
        ));
    }
    if normalize_default(src.default.as_deref()) != normalize_default(tgt.default.as_deref()) {
        changes.push(format!(
            "默认值 {} → {}",
            tgt.default.as_deref().unwrap_or("无"),
            src.default.as_deref().unwrap_or("无")
        ));
    }
    if src.auto_increment != tgt.auto_increment {
        changes.push(format!(
            "自增 {} → {}",
            if tgt.auto_increment { "是" } else { "否" },
            if src.auto_increment { "是" } else { "否" }
        ));
    }
    if kind != "sqlite"
        && src.comment.as_deref().filter(|c| !c.is_empty())
            != tgt.comment.as_deref().filter(|c| !c.is_empty())
    {
        changes.push("注释变化".to_string());
    }
    changes
}

pub(crate) fn display_type(data_type: &str) -> &str {
    let ty = data_type.trim();
    if ty.is_empty() {
        "（无类型）"
    } else {
        ty
    }
}

pub(crate) fn index_same(a: &IndexSchema, b: &IndexSchema) -> bool {
    a.unique == b.unique
        && a.columns.len() == b.columns.len()
        && a.columns
            .iter()
            .zip(&b.columns)
            .all(|(x, y)| x.eq_ignore_ascii_case(y))
}

pub(crate) fn fk_same(kind: &str, a: &ForeignKeySchema, b: &ForeignKeySchema) -> bool {
    let cols_same = |x: &[String], y: &[String]| {
        x.len() == y.len()
            && x.iter()
                .zip(y)
                .all(|(p, q)| p.eq_ignore_ascii_case(q))
    };
    cols_same(&a.columns, &b.columns)
        && a.ref_table.eq_ignore_ascii_case(&b.ref_table)
        && cols_same(&a.ref_columns, &b.ref_columns)
        && normalize_action(kind, a.on_delete.as_deref())
            == normalize_action(kind, b.on_delete.as_deref())
        && normalize_action(kind, a.on_update.as_deref())
            == normalize_action(kind, b.on_update.as_deref())
}

/// 对比源/目标结构，生成把目标对齐到源的同步项（按可执行顺序排列：
/// 建表 → 删外键 → 删索引 → 加列 → 改列 → 加索引 → 加外键 → 删列）。
///
/// - 表只在源有 → `create_table`（完整 CREATE TABLE 含列/主键/外键，
///   索引以 CREATE INDEX 语句附在同一 `sql` 里；新建表之间按外键
///   依赖拓扑排序，被引用表先建）；
/// - **目标多出的表不生成任何项**（不生成 drop_table，避免误删；
///   需要删表请手动处理）；
/// - 列增删改：类型/可空/默认值/自增/注释变化 → `modify_column`；
///   SQLite 不支持改列，`sql` 为注释说明、`description` 标明需重建表；
///   SQLite 加/删外键同样生成注释说明（需重建表）；
/// - 索引/外键按名字对齐，定义变化生成删+加两项；
/// - 主键集合不一致生成一条 `modify_column` 提示项（注释 SQL），
///   同步工具不自动调整主键；
/// - 表/列改名无法识别，会呈现为删+加；列顺序差异不处理；
/// - `kind` 为 mysql 时标识符用反引号，postgres/sqlite 用双引号；
///   未知种类按 ANSI 双引号尽力生成（调用方应先校验种类）。
pub fn compare_schema(src: &SchemaInfo, tgt: &SchemaInfo, kind: &str) -> Vec<SyncItem> {
    let kind = dialect(kind);
    // (阶段, 生成序号, 项)，最后按阶段排序保证可执行顺序
    let mut pending: Vec<(u8, usize, SyncItem)> = Vec::new();
    let mut seq = 0usize;
    let mut push = |pending: &mut Vec<(u8, usize, SyncItem)>, phase: u8, item: SyncItem| {
        pending.push((phase, seq, item));
        seq += 1;
    };

    // 新建表：外键依赖拓扑排序（被引用表先建，环依赖按源顺序兜底）
    let new_tables: Vec<&TableSchema> = src
        .tables
        .iter()
        .filter(|t| tgt.table(&t.name).is_none())
        .collect();
    let mut ordered_new: Vec<&TableSchema> = Vec::new();
    let mut state: HashMap<String, u8> = HashMap::new(); // 1=访问中 2=完成
    fn visit<'a>(
        table: &'a TableSchema,
        new_tables: &[&'a TableSchema],
        state: &mut HashMap<String, u8>,
        ordered: &mut Vec<&'a TableSchema>,
    ) {
        let key = table.name.to_ascii_lowercase();
        if state.get(&key).copied().unwrap_or(0) != 0 {
            return;
        }
        state.insert(key.clone(), 1);
        for fk in &table.foreign_keys {
            if let Some(dep) = find_ci(new_tables, &fk.ref_table, |t| &t.name) {
                if !dep.name.eq_ignore_ascii_case(&table.name) {
                    visit(dep, new_tables, state, ordered);
                }
            }
        }
        state.insert(key, 2);
        ordered.push(table);
    }
    for table in &new_tables {
        visit(table, &new_tables, &mut state, &mut ordered_new);
    }
    for table in ordered_new {
        push(
            &mut pending,
            0,
            sync_item(
                "create_table",
                &table.name,
                &table.name,
                format!(
                    "新建表 {}（{} 列{}）",
                    table.name,
                    table.columns.len(),
                    if table.foreign_keys.is_empty() {
                        String::new()
                    } else {
                        format!("，{} 个外键", table.foreign_keys.len())
                    }
                ),
                create_table_sql(kind, table),
            ),
        );
    }

    // 已有表逐表对比
    for src_table in &src.tables {
        let Some(tgt_table) = tgt.table(&src_table.name) else {
            continue;
        };
        let table = &src_table.name;

        // 列：新增 / 修改
        for src_col in &src_table.columns {
            match tgt_table.column(&src_col.name) {
                None => {
                    let mut description = format!(
                        "表 {table} 新增列 {} ({})",
                        src_col.name,
                        display_type(&src_col.data_type)
                    );
                    if src_col.primary_key {
                        description.push_str("；该列在源中是主键，目标表主键需手动调整");
                    }
                    if kind == "sqlite" && !src_col.nullable && src_col.default.is_none() {
                        description
                            .push_str("；SQLite 不允许新增无默认值的 NOT NULL 列，执行会失败");
                    }
                    push(
                        &mut pending,
                        3,
                        sync_item(
                            "add_column",
                            table,
                            &src_col.name,
                            description,
                            format!(
                                "ALTER TABLE {} ADD COLUMN {};",
                                q(kind, table),
                                column_def(kind, src_col, false)
                            ),
                        ),
                    );
                }
                Some(tgt_col) => {
                    let changes = column_changes(kind, src_col, tgt_col);
                    if !changes.is_empty() {
                        let comment_changed = changes.iter().any(|c| c == "注释变化");
                        let mut description = format!(
                            "修改列 {table}.{}（{}）",
                            src_col.name,
                            changes.join("，")
                        );
                        if kind == "sqlite" {
                            description.push_str("；SQLite 需重建表才能修改列定义");
                        }
                        let sql = if kind == "sqlite" {
                            sqlite_rebuild_sql(src_table, tgt_table)
                        } else {
                            modify_column_sql(
                                kind,
                                table,
                                src_col,
                                tgt_col,
                                comment_changed,
                            )
                        };
                        push(
                            &mut pending,
                            4,
                            sync_item(
                                "modify_column",
                                table,
                                &src_col.name,
                                description,
                                sql,
                            ),
                        );
                    }
                }
            }
        }
        // 列：目标多出 → 删除（最后阶段，等外键/索引先删）
        for tgt_col in &tgt_table.columns {
            if src_table.column(&tgt_col.name).is_none() {
                push(
                    &mut pending,
                    7,
                    sync_item(
                        "drop_column",
                        table,
                        &tgt_col.name,
                        format!(
                            "删除列 {table}.{}（目标多出，执行将丢失该列数据）",
                            tgt_col.name
                        ),
                        format!(
                            "ALTER TABLE {} DROP COLUMN {};",
                            q(kind, table),
                            q(kind, &tgt_col.name)
                        ),
                    ),
                );
            }
        }

        // 主键集合不一致：只提示，不自动调整
        let src_pk = src_table.primary_key_columns();
        let tgt_pk = tgt_table.primary_key_columns();
        let pk_same = src_pk.len() == tgt_pk.len()
            && src_pk
                .iter()
                .all(|c| tgt_pk.iter().any(|t| t.eq_ignore_ascii_case(c)));
        if !pk_same {
            let (sql, manual) = match kind {
                "sqlite" => (sqlite_rebuild_sql(src_table, tgt_table), false),
                "mysql" | "doris" | "starrocks" => {
                    let mut parts = Vec::new();
                    if !tgt_pk.is_empty() {
                        parts.push(format!("ALTER TABLE {} DROP PRIMARY KEY;", q(kind, table)));
                    }
                    if !src_pk.is_empty() {
                        parts.push(format!(
                            "ALTER TABLE {} ADD PRIMARY KEY ({});",
                            q(kind, table),
                            q_list(kind, &src_pk)
                        ));
                    }
                    (parts.join("\n"), false)
                }
                _ => (
                    format!(
                        "-- 表 {} 主键不一致（源：{}；目标：{}），需人工调整",
                        q(kind, table),
                        if src_pk.is_empty() { "无".into() } else { src_pk.join(", ") },
                        if tgt_pk.is_empty() { "无".into() } else { tgt_pk.join(", ") }
                    ),
                    true,
                ),
            };
            let mut item = sync_item(
                "modify_column",
                table,
                "__primary_key__",
                format!(
                    "表 {table} 主键不一致（源：{}；目标：{}）{}",
                    if src_pk.is_empty() { "无".into() } else { src_pk.join(", ") },
                    if tgt_pk.is_empty() { "无".into() } else { tgt_pk.join(", ") },
                    if manual { "，需人工处理" } else { "，将自动调整" }
                ),
                sql,
            );
            item.manual = manual;
            push(&mut pending, 4, item);
        }

        // 索引：新增 / 定义变化（删+加） / 目标多出删除
        for src_index in &src_table.indexes {
            if src_index.columns.is_empty() {
                continue;
            }
            let name = index_name(table, src_index);
            match find_ci(&tgt_table.indexes, &name, |i| &i.name) {
                None => push(
                    &mut pending,
                    5,
                    sync_item(
                        "add_index",
                        table,
                        &name,
                        format!(
                            "表 {table} 新增{}索引 {name} ({})",
                            if src_index.unique { "唯一" } else { "" },
                            src_index.columns.join(", ")
                        ),
                        create_index_sql(kind, table, src_index),
                    ),
                ),
                Some(tgt_index) if !index_same(src_index, tgt_index) => {
                    push(
                        &mut pending,
                        2,
                        sync_item(
                            "drop_index",
                            table,
                            &tgt_index.name,
                            format!("删除索引 {table}.{}（定义变化，重建）", tgt_index.name),
                            drop_index_sql(kind, table, &tgt_index.name),
                        ),
                    );
                    push(
                        &mut pending,
                        5,
                        sync_item(
                            "add_index",
                            table,
                            &name,
                            format!(
                                "表 {table} 重建{}索引 {name} ({})（定义变化）",
                                if src_index.unique { "唯一" } else { "" },
                                src_index.columns.join(", ")
                            ),
                            create_index_sql(kind, table, src_index),
                        ),
                    );
                }
                _ => {}
            }
        }
        for tgt_index in &tgt_table.indexes {
            let name = index_name(table, tgt_index);
            if find_ci(&src_table.indexes, &name, |i| &i.name).is_none() {
                push(
                    &mut pending,
                    2,
                    sync_item(
                        "drop_index",
                        table,
                        &tgt_index.name,
                        format!("删除索引 {table}.{}（目标多出）", tgt_index.name),
                        drop_index_sql(kind, table, &tgt_index.name),
                    ),
                );
            }
        }

        // 外键：新增 / 定义变化（删+加） / 目标多出删除
        for src_fk in &src_table.foreign_keys {
            if src_fk.columns.is_empty() || src_fk.ref_table.trim().is_empty() {
                continue;
            }
            let name = fk_name(table, src_fk);
            let add_item = |description: String| {
                let sql = if kind == "sqlite" {
                    sqlite_rebuild_sql(src_table, tgt_table)
                } else {
                    add_fk_sql(kind, table, src_fk)
                };
                sync_item("add_fk", table, &name, description, sql)
            };
            match find_ci(&tgt_table.foreign_keys, &name, |fk| &fk.name) {
                None => {
                    let mut description = format!(
                        "表 {table} 新增外键 {name} ({} → {}.{})",
                        src_fk.columns.join(", "),
                        src_fk.ref_table,
                        src_fk.ref_columns.join(", ")
                    );
                    if kind == "sqlite" {
                        description.push_str("；SQLite 需重建表才能添加外键");
                    }
                    push(&mut pending, 6, add_item(description));
                }
                Some(tgt_fk) if !fk_same(kind, src_fk, tgt_fk) => {
                    push(
                        &mut pending,
                        1,
                        drop_fk_item(kind, table, &tgt_fk.name, "定义变化，重建", Some((src_table, tgt_table))),
                    );
                    let mut description =
                        format!("表 {table} 重建外键 {name}（定义变化）");
                    if kind == "sqlite" {
                        description.push_str("；SQLite 需重建表才能修改外键");
                    }
                    push(&mut pending, 6, add_item(description));
                }
                _ => {}
            }
        }
        for tgt_fk in &tgt_table.foreign_keys {
            let name = fk_name(table, tgt_fk);
            if find_ci(&src_table.foreign_keys, &name, |fk| &fk.name).is_none() {
                push(
                    &mut pending,
                    1,
                    drop_fk_item(kind, table, &tgt_fk.name, "目标多出", Some((src_table, tgt_table))),
                );
            }
        }
    }

    pending.sort_by_key(|(phase, seq, _)| (*phase, *seq));
    pending.into_iter().map(|(_, _, item)| item).collect()
}

pub(crate) fn drop_fk_item(
    kind: &str,
    table: &str,
    name: &str,
    reason: &str,
    tables: Option<(&TableSchema, &TableSchema)>,
) -> SyncItem {
    let sql = if kind == "sqlite" {
        match tables {
            Some((src_table, tgt_table)) => sqlite_rebuild_sql(src_table, tgt_table),
            None => format!(
                "-- SQLite 删除外键需重建表：表 {} 外键 {}",
                q(kind, table),
                q(kind, name)
            ),
        }
    } else {
        drop_fk_sql(kind, table, name)
    };
    let mut description = format!("删除外键 {table}.{name}（{reason}）");
    if kind == "sqlite" {
        description.push_str("；SQLite 需重建表才能删除外键");
    }
    sync_item("drop_fk", table, name, description, sql)
}
