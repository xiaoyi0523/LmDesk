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
