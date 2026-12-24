use super::*;

/// ClickHouse 标识符引用：反引号包裹，内部 `\` 与反引号用反斜杠转义
/// （与 MySQL 的双写规则不同，不能用 lm_db::quote_ident 的 Backtick）。
pub(super) fn quote_ident(ident: &str) -> String {
    format!("`{}`", ident.replace('\\', "\\\\").replace('`', "\\`"))
}

pub(super) fn qualified(schema: &str, table: &str) -> String {
    format!("{}.{}", quote_ident(schema), quote_ident(table))
}

/// 校验标识符（schema/表名）：非空且不含分号/控制字符。
pub(super) fn validate_ident(name: &str) -> Result<()> {
    if name.trim().is_empty()
        || name
            .chars()
            .any(|c| c == ';' || c == '\0' || c == '\n' || c == '\r')
    {
        return Err(DbError::Query(format!("非法标识符: {name:?}")));
    }
    Ok(())
}

/// 是否查询类语句（在 lm_db::is_read_query 基础上补 ClickHouse 的
/// EXISTS / CHECK）。查询类走 `default_format=JSON` 解析结果集。
pub(super) fn is_query(sql: &str) -> bool {
    if is_read_query(sql) {
        return true;
    }
    let keyword: String = sql
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(keyword.as_str(), "exists" | "check")
}

// ---------------------------------------------------------------------------
// SQL 构建（纯函数，便于单测）
// ---------------------------------------------------------------------------

pub(super) fn databases_sql() -> String {
    format!(
        "SELECT name FROM system.databases WHERE name NOT IN {SYSTEM_DATABASES} ORDER BY name"
    )
}

/// 表目录列：database, name, engine, sorting_key, partition_key, primary_key,
/// storage_policy, is_temporary, total_rows, total_bytes, comment。
pub(super) const TABLE_COLUMNS: &str = "database, name, engine, sorting_key, partition_key, \
    primary_key, storage_policy, is_temporary, total_rows, total_bytes, comment";

pub(super) fn tables_sql() -> String {
    format!(
        "SELECT {TABLE_COLUMNS} FROM system.tables \
         WHERE database NOT IN {SYSTEM_DATABASES} ORDER BY database, name"
    )
}

/// system.tables 行 -> (database, 带统计的表节点)。
pub(super) fn table_nodes(result: &QueryResult) -> Vec<(String, TreeNode)> {
    let text = |r: &Vec<Json>, i: usize| {
        r.get(i).and_then(Json::as_str).map(str::trim)
            .filter(|v| !v.is_empty()).map(str::to_string)
    };
    let num = |r: &Vec<Json>, i: usize| {
        r.get(i).and_then(|v| v.as_u64()
            .or_else(|| v.as_str().and_then(|t| TableStats::parse_u64_text(Some(t)))))
    };
    result.rows.iter().filter_map(|r| {
        let db = text(r, 0)?;
        let name = text(r, 1)?;
        let engine = text(r, 2).unwrap_or_default();
        let kind = if engine.to_ascii_lowercase().contains("view") { "view" } else { "table" };
        let stats = TableStats {
            table_rows: num(r, 8),
            data_length: num(r, 9),
            engine: TableStats::clean_text(Some(engine)),
            primary_key: text(r, 5),
            sort_key: text(r, 3),
            partition_key: text(r, 4),
            storage_policy: text(r, 6),
            is_temporary: r.get(7).and_then(|v| v.as_bool()
                .or_else(|| v.as_u64().map(|n| n != 0))
                .or_else(|| v.as_str().map(|t| t == "1" || t.eq_ignore_ascii_case("true")))),
            ..Default::default()
        };
        let mut node = TreeNode::new(name, kind).lazy().with_stats(Some(stats));
        node.comment = text(r, 10);
        Some((db, node))
    }).collect()
}

pub(super) fn columns_sql() -> String {
    format!(
        "SELECT database, table, name FROM system.columns \
         WHERE database NOT IN {SYSTEM_DATABASES} ORDER BY database, table, position"
    )
}

pub(super) fn count_sql(schema: &str, table: &str) -> String {
    format!("SELECT count() AS c FROM {}", qualified(schema, table))
}

pub(super) fn page_sql(schema: &str, table: &str, page: u32, page_size: u32) -> String {
    let (page, page_size) = normalize_page(page, page_size);
    format!(
        "SELECT * FROM {} LIMIT {} OFFSET {}",
        qualified(schema, table),
        page_size,
        page_offset(page, page_size)
    )
}

// ---------------------------------------------------------------------------
// 响应解析（纯函数，便于单测）
// ---------------------------------------------------------------------------

/// 解析 `FORMAT JSON` 响应：`meta[].name` 为列，`data[]` 为行对象。
/// 注意 ClickHouse 把 UInt64/Int64 等以字符串形式输出，原样保留不丢精度。
pub(super) fn parse_json_response(body: &str) -> Result<QueryResult> {
    let v: Json = serde_json::from_str(body)
        .map_err(|e| DbError::Query(format!("解析 ClickHouse JSON 响应失败: {e}")))?;
    let columns: Vec<String> = v
        .get("meta")
        .and_then(Json::as_array)
        .map(|meta| {
            meta.iter()
                .filter_map(|m| m.get("name").and_then(Json::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let rows: Vec<Vec<Json>> = v
        .get("data")
        .and_then(Json::as_array)
        .map(|data| {
            data.iter()
                .map(|row| {
                    columns
                        .iter()
                        .map(|c| row.get(c).cloned().unwrap_or(Json::Null))
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(QueryResult::new(columns, rows))
}

/// 从 `X-ClickHouse-Summary` 头（JSON）取 `written_rows` 作为影响行数。
pub(super) fn parse_summary_affected(summary: Option<&str>) -> u64 {
    summary
        .and_then(|s| serde_json::from_str::<Json>(s).ok())
        .and_then(|v| {
            v.get("written_rows").and_then(|n| {
                n.as_u64()
                    .or_else(|| n.as_str().and_then(|s| s.parse::<u64>().ok()))
            })
        })
        .unwrap_or(0)
}

/// 元数据三组查询结果（库名 / (库,表,引擎) / (库,表,列)）组树。
pub(super) fn build_tree(
    databases: Vec<String>,
    tables: Vec<(String, TreeNode)>,
    columns: Vec<(String, String, String)>,
) -> Vec<TreeNode> {
    // database -> table -> (node, columns)
    let mut tree: BTreeMap<String, BTreeMap<String, (TreeNode, Vec<String>)>> = BTreeMap::new();
    for db in databases {
        tree.entry(db).or_default();
    }
    for (db, node) in tables {
        tree.entry(db)
            .or_default()
            .entry(node.name.clone())
            .or_insert_with(|| (node, Vec::new()));
    }
    for (db, table, column) in columns {
        if let Some(entry) = tree.get_mut(&db).and_then(|t| t.get_mut(&table)) {
            entry.1.push(column);
        }
    }
    tree.into_iter()
        .map(|(db, tables)| {
            TreeNode::new(db, "database").with_children(
                tables
                    .into_iter()
                    .map(|(_table, (mut node, cols))| {
                        node.has_children = !cols.is_empty();
                        node.column_count = Some(cols.len() as u64);
                        node.children = cols.into_iter()
                            .map(|c| TreeNode::new(c, "column"))
                            .collect();
                        node
                    })
                    .collect(),
            )
        })
        .collect()
}

/// 从 QueryResult 里按列下标抽字符串列（元数据查询用）。
pub(super) fn string_column(result: &QueryResult, idx: usize) -> Vec<String> {
    result
        .rows
        .iter()
        .filter_map(|r| r.get(idx).and_then(Json::as_str).map(str::to_string))
        .collect()
}

pub(super) fn string_triples(result: &QueryResult) -> Vec<(String, String, String)> {
    result
        .rows
        .iter()
        .filter_map(|r| {
            Some((
                r.first()?.as_str()?.to_string(),
                r.get(1)?.as_str()?.to_string(),
                r.get(2)?.as_str().unwrap_or_default().to_string(),
            ))
        })
        .collect()
}
