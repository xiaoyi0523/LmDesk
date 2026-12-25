//! DB03 服务端筛选与排序：多条件组合、空值、日期范围、多列排序、
//! 保存条件。生成的 WHERE/ORDER BY/LIMIT 在服务端执行（全表查询），
//! 与前端「当前页查找」严格区分；翻页顺序靠主键/唯一列兜底排序稳定。

use super::*;

/// 筛选运算符。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    StartsWith,
    EndsWith,
    IsNull,
    IsNotNull,
    In,
    Between,
}

impl FilterOp {
    pub fn label(&self) -> &'static str {
        match self {
            FilterOp::Eq => "等于",
            FilterOp::Ne => "不等于",
            FilterOp::Lt => "小于",
            FilterOp::Le => "小于等于",
            FilterOp::Gt => "大于",
            FilterOp::Ge => "大于等于",
            FilterOp::Contains => "包含",
            FilterOp::StartsWith => "开头是",
            FilterOp::EndsWith => "结尾是",
            FilterOp::IsNull => "为空",
            FilterOp::IsNotNull => "不为空",
            FilterOp::In => "在列表中",
            FilterOp::Between => "在范围内",
        }
    }
}

/// 一条筛选条件。`value` 为单值，`values` 供 In（多值）/Between（起止）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterCondition {
    pub column: String,
    pub op: FilterOp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<Value>,
}

/// 排序键。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortKey {
    pub column: String,
    #[serde(default)]
    pub descending: bool,
    /// NULL 位置（true=排前面）；None 用方言默认。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nulls_first: Option<bool>,
}

/// 保存的筛选条件（按连接+表保存，命令层落盘）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterPreset {
    pub id: String,
    pub asset_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub table: String,
    pub name: String,
    #[serde(default)]
    pub conditions: Vec<FilterCondition>,
    #[serde(default)]
    pub sorts: Vec<SortKey>,
    pub updated_at: i64,
}

/// 筛选分页 SQL 组：计数 + 当前页，两条同 WHERE。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilteredPageSql {
    pub count_sql: String,
    pub page_sql: String,
    /// 实际生效的 WHERE 子句（无条件为空串），前端展示「全表查询」口径。
    pub where_sql: String,
    pub order_sql: String,
}

fn like_pattern(canonical: &str, op: FilterOp, raw: &str) -> String {
    let escaped = crate::escape_like(raw);
    let pattern = match op {
        FilterOp::Contains => format!("%{escaped}%"),
        FilterOp::StartsWith => format!("{escaped}%"),
        FilterOp::EndsWith => format!("%{escaped}"),
        _ => escaped,
    };
    str_literal(canonical, &pattern)
}

fn condition_sql(canonical: &str, cond: &FilterCondition) -> Result<String> {
    let column = cond.column.trim();
    if column.is_empty() {
        return Err(DbError::Query("筛选列名为空".into()));
    }
    let col = quote_ident(column, quote_style(canonical));
    fn need_value<'a>(cond: &'a FilterCondition) -> Result<&'a Value> {
        cond.value
            .as_ref()
            .ok_or_else(|| DbError::Query(format!("条件「{} {}」缺少值", cond.column, cond.op.label())))
    }
    Ok(match cond.op {
        FilterOp::IsNull => format!("{col} IS NULL"),
        FilterOp::IsNotNull => format!("{col} IS NOT NULL"),
        FilterOp::Eq | FilterOp::Ne | FilterOp::Lt | FilterOp::Le | FilterOp::Gt | FilterOp::Ge => {
            let value = need_value(cond)?;
            // 等于/不等于 NULL 必须走 IS NULL 语义，= NULL 永远查不到
            if value.is_null() {
                match cond.op {
                    FilterOp::Eq => format!("{col} IS NULL"),
                    FilterOp::Ne => format!("{col} IS NOT NULL"),
                    _ => return Err(DbError::Query("范围比较不能用空值，请用「为空/不为空」".into())),
                }
            } else {
                let op = match cond.op {
                    FilterOp::Eq => "=",
                    FilterOp::Ne => "<>",
                    FilterOp::Lt => "<",
                    FilterOp::Le => "<=",
                    FilterOp::Gt => ">",
                    _ => ">=",
                };
                format!("{col} {op} {}", value_literal(canonical, value)?)
            }
        }
        FilterOp::Contains | FilterOp::StartsWith | FilterOp::EndsWith => {
            let value = need_value(cond)?;
            let text = match value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            // CAST 成文本再 LIKE：数字/日期列也能包含匹配；通配符已转义
            let casted = match canonical {
                "mysql" | "doris" | "starrocks" => format!("CAST({col} AS CHAR)"),
                "sql_server" => format!("CAST({col} AS NVARCHAR(MAX))"),
                _ => format!("CAST({col} AS TEXT)"),
            };
            format!(
                "{casted} LIKE {} ESCAPE '\\'",
                like_pattern(canonical, cond.op, &text)
            )
        }
        FilterOp::In => {
            if cond.values.is_empty() {
                return Err(DbError::Query(format!("条件「{} 在列表中」缺少值列表", cond.column)));
            }
            if cond.values.iter().any(|v| v.is_null()) {
                return Err(DbError::Query(
                    "IN 列表不能含空值（查不到），请另加「为空」条件".into(),
                ));
            }
            let items: Vec<String> = cond
                .values
                .iter()
                .map(|v| value_literal(canonical, v))
                .collect::<Result<_>>()?;
            format!("{col} IN ({})", items.join(", "))
        }
        FilterOp::Between => {
            if cond.values.len() != 2 {
                return Err(DbError::Query(format!(
                    "条件「{} 在范围内」需要起止两个值（日期范围填起止日期）",
                    cond.column
                )));
            }
            format!(
                "{col} BETWEEN {} AND {}",
                value_literal(canonical, &cond.values[0])?,
                value_literal(canonical, &cond.values[1])?
            )
        }
    })
}

/// 构建服务端筛选分页 SQL。
///
/// - `tiebreakers`：主键/唯一列，自动追加到排序末尾保证翻页顺序稳定
///   （已在 sorts 里的不重复）；无排序且无兜底列时不加 ORDER BY，
///   调用方应在界面提示顺序不保证。
/// - 条件之间 AND 组合；同列多条件可表达日期范围等。
pub fn build_filtered_page_sql(
    kind: &str,
    schema: Option<&str>,
    table: &str,
    conditions: &[FilterCondition],
    sorts: &[SortKey],
    tiebreakers: &[String],
    page: u32,
    page_size: u32,
) -> Result<FilteredPageSql> {
    let canonical = workbench_kind(kind)?;
    if table.trim().is_empty() {
        return Err(DbError::Query("表名为空".into()));
    }
    let qualified = qualified_name(schema, table.trim(), quote_style(canonical));
    let parts: Vec<String> = conditions
        .iter()
        .map(|c| condition_sql(canonical, c))
        .collect::<Result<_>>()?;
    let where_sql = if parts.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", parts.join(" AND "))
    };

    let mut order_parts: Vec<String> = Vec::new();
    let mut sorted_cols: Vec<String> = Vec::new();
    for sort in sorts {
        let column = sort.column.trim();
        if column.is_empty() {
            return Err(DbError::Query("排序列名为空".into()));
        }
        let col = quote_ident(column, quote_style(canonical));
        let dir = if sort.descending { "DESC" } else { "ASC" };
        let nulls = match sort.nulls_first {
            Some(true) if matches!(canonical, "postgres" | "duckdb" | "sqlite") => " NULLS FIRST",
            Some(false) if matches!(canonical, "postgres" | "duckdb" | "sqlite") => " NULLS LAST",
            // MySQL/SQLServer 无 NULLS FIRST 语法：用 IS NULL 表达式兜底
            Some(first) => {
                let expr = format!("({col} IS NULL) {}", if first { "DESC" } else { "ASC" });
                order_parts.push(expr);
                ""
            }
            None => "",
        };
        order_parts.push(format!("{col} {dir}{nulls}"));
        sorted_cols.push(column.to_ascii_lowercase());
    }
    for tb in tiebreakers {
        let column = tb.trim();
        if column.is_empty() || sorted_cols.contains(&column.to_ascii_lowercase()) {
            continue;
        }
        order_parts.push(format!(
            "{} ASC",
            quote_ident(column, quote_style(canonical))
        ));
    }
    let order_sql = if order_parts.is_empty() {
        String::new()
    } else {
        format!(" ORDER BY {}", order_parts.join(", "))
    };

    let (page, page_size) = crate::normalize_page(page, page_size);
    let offset = crate::page_offset(page, page_size);
    let limit_sql = match canonical {
        "sql_server" => {
            // OFFSET/FETCH 必须带 ORDER BY；无排序时用常量兜底
            let order = if order_sql.is_empty() {
                " ORDER BY (SELECT NULL)".to_string()
            } else {
                order_sql.clone()
            };
            return Ok(FilteredPageSql {
                count_sql: format!("SELECT COUNT(*) FROM {qualified}{where_sql}"),
                page_sql: format!(
                    "SELECT * FROM {qualified}{where_sql}{order} OFFSET {offset} ROWS FETCH NEXT {page_size} ROWS ONLY"
                ),
                where_sql,
                order_sql,
            });
        }
        _ => format!(" LIMIT {page_size} OFFSET {offset}"),
    };
    Ok(FilteredPageSql {
        count_sql: format!("SELECT COUNT(*) FROM {qualified}{where_sql}"),
        page_sql: format!("SELECT * FROM {qualified}{where_sql}{order_sql}{limit_sql}"),
        where_sql,
        order_sql,
    })
}

/// 筛选扫描 SQL（P01 keyset 版）：无 COUNT，`LIMIT page_size+1`
/// 探 has_more（调用方截断多出的一行），游标续读不深 OFFSET。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilteredScanSql {
    pub page_sql: String,
    pub where_sql: String,
    pub order_sql: String,
    /// 本次是否带了 keyset 谓词（首批为 false）。
    pub keyset_applied: bool,
}

/// 构建服务端筛选 keyset 扫描 SQL。
///
/// - 排序 = `sorts` + `key_columns` 兜底（同 [`build_filtered_page_sql`]）；
/// - `cursor_values` 为上一批最后一行的键列值。仅当实际排序列恰为
///   键列同序、方向一致（或无显式排序、按key升序）时 keyset 谓词
///   才与排序同构；否则返回错误，调用方回退 OFFSET 分页——绝不
///   生成与排序不一致的谓词漏行/重行。反向排序（键列全 DESC）
///   谓词自动取 `<`。
/// - 键列须为非空唯一键（主键/非空唯一索引）；游标值含 NULL/非标量
///   同样报错回退。无键列时只能首批（无游标），续读请走 OFFSET。
pub fn build_filtered_scan_sql(
    kind: &str,
    schema: Option<&str>,
    table: &str,
    conditions: &[FilterCondition],
    sorts: &[SortKey],
    key_columns: &[String],
    cursor_values: Option<&[Value]>,
    page_size: u32,
) -> Result<FilteredScanSql> {
    let canonical = workbench_kind(kind)?;
    if table.trim().is_empty() {
        return Err(DbError::Query("表名为空".into()));
    }
    let qualified = qualified_name(schema, table.trim(), quote_style(canonical));
    let mut parts: Vec<String> = conditions
        .iter()
        .map(|c| condition_sql(canonical, c))
        .collect::<Result<_>>()?;

    // 排序列序（显式 sorts + 未出现的键列兜底），与 page 版同规则
    let mut order_parts: Vec<String> = Vec::new();
    let mut order_cols: Vec<(String, bool)> = Vec::new(); // (列名小写, descending)
    for sort in sorts {
        let column = sort.column.trim();
        if column.is_empty() {
            return Err(DbError::Query("排序列名为空".into()));
        }
        let col = quote_ident(column, quote_style(canonical));
        let dir = if sort.descending { "DESC" } else { "ASC" };
        let nulls = match sort.nulls_first {
            Some(true) if matches!(canonical, "postgres" | "duckdb" | "sqlite") => " NULLS FIRST",
            Some(false) if matches!(canonical, "postgres" | "duckdb" | "sqlite") => " NULLS LAST",
            Some(first) => {
                let expr = format!("({col} IS NULL) {}", if first { "DESC" } else { "ASC" });
                order_parts.push(expr);
                ""
            }
            None => "",
        };
        order_parts.push(format!("{col} {dir}{nulls}"));
        order_cols.push((column.to_ascii_lowercase(), sort.descending));
    }
    for key in key_columns {
        let column = key.trim();
        if column.is_empty()
            || order_cols
                .iter()
                .any(|(c, _)| c == &column.to_ascii_lowercase())
        {
            continue;
        }
        order_parts.push(format!(
            "{} ASC",
            quote_ident(column, quote_style(canonical))
        ));
        order_cols.push((column.to_ascii_lowercase(), false));
    }
    let order_sql = if order_parts.is_empty() {
        String::new()
    } else {
        format!(" ORDER BY {}", order_parts.join(", "))
    };

    let mut keyset_applied = false;
    if let Some(values) = cursor_values {
        // 排序须恰为键列同序同向，谓词才与 ORDER BY 同构
        let key_lower: Vec<String> = key_columns
            .iter()
            .map(|c| c.trim().to_ascii_lowercase())
            .collect();
        let order_names: Vec<&str> = order_cols.iter().map(|(c, _)| c.as_str()).collect();
        let uniform_desc = order_cols.iter().all(|(_, d)| *d);
        let uniform_asc = order_cols.iter().all(|(_, d)| !*d);
        if key_lower.is_empty()
            || order_names != key_lower.iter().map(String::as_str).collect::<Vec<_>>()
            || !(uniform_asc || uniform_desc)
        {
            return Err(DbError::Query(
                "当前排序与键列不一致，keyset 续读不可用，请回退 OFFSET 分页".into(),
            ));
        }
        let predicate = crate::keyset_where_sql(
            canonical,
            key_columns,
            values,
            quote_style(canonical),
            uniform_desc,
        )
        .ok_or_else(|| {
            DbError::Query("游标键值含空值或非标量，keyset 续读不可用，请回退 OFFSET 分页".into())
        })?;
        parts.push(predicate);
        keyset_applied = true;
    }
    let where_sql = if parts.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", parts.join(" AND "))
    };

    let (_, page_size) = crate::normalize_page(1, page_size);
    let probe = page_size + 1; // +1 探 has_more，调用方截断
    let page_sql = match canonical {
        "sql_server" => {
            let order = if order_sql.is_empty() {
                " ORDER BY (SELECT NULL)".to_string()
            } else {
                order_sql.clone()
            };
            format!(
                "SELECT TOP ({probe}) * FROM {qualified}{where_sql}{order}"
            )
        }
        _ => format!("SELECT * FROM {qualified}{where_sql}{order_sql} LIMIT {probe}"),
    };
    Ok(FilteredScanSql {
        page_sql,
        where_sql,
        order_sql,
        keyset_applied,
    })
}
