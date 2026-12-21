//! 表设计器子模块：common（由 designer.rs 按功能拆分，行为不变）。

use super::*;

// ---------------------------------------------------------------------------
// 通用小工具
// ---------------------------------------------------------------------------

/// 设计器支持的 9 种方言；不支持返回中文错误。
pub(super) fn design_kind(kind: &str) -> Result<&'static str> {
    match canonical_kind(kind) {
        Some(
            canonical @ ("mysql" | "postgres" | "sqlite" | "duckdb" | "sql_server"
            | "clickhouse" | "doris" | "starrocks" | "tdengine"),
        ) => Ok(canonical),
        _ => Err(DbError::Unsupported(format!(
            "{} 不支持表设计器（仅支持 mysql / postgres / sqlite / duckdb / \
             sql_server / clickhouse / doris / starrocks / tdengine）",
            display_kind(kind)
        ))),
    }
}

pub(super) fn quote_style(kind: &str) -> IdentQuote {
    match kind {
        "mysql" | "doris" | "starrocks" | "clickhouse" | "tdengine" => IdentQuote::Backtick,
        "sql_server" => IdentQuote::Bracket,
        _ => IdentQuote::DoubleQuote,
    }
}

pub(super) fn q(kind: &str, ident: &str) -> String {
    quote_ident(ident.trim(), quote_style(kind))
}

pub(super) fn q_list(kind: &str, idents: &[String]) -> String {
    idents
        .iter()
        .map(|ident| q(kind, ident))
        .collect::<Vec<_>>()
        .join(", ")
}

/// 限定表名（schema 为空时只有表名）。
pub(super) fn qualified(kind: &str, schema: Option<&str>, table: &str) -> String {
    qualified_name(clean_filter(schema), table.trim(), quote_style(kind))
}

pub(super) fn design_table(kind: &str, design: &TableDesign) -> String {
    qualified(kind, design.schema.as_deref(), &design.name)
}

pub(super) fn clean(value: Option<&str>) -> Option<&str> {
    clean_filter(value)
}

pub(super) fn eq_ci(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Option 文本归一化比较：None 与空串等价，首尾空白忽略。
pub(super) fn opt_eq(a: Option<&str>, b: Option<&str>) -> bool {
    clean(a) == clean(b)
}

pub(super) fn opt_eq_ci(a: Option<&str>, b: Option<&str>) -> bool {
    match (clean(a), clean(b)) {
        (None, None) => true,
        (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
        _ => false,
    }
}

pub(super) fn pk_columns(design: &TableDesign) -> Vec<String> {
    design
        .columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.trim().to_string())
        .collect()
}

/// TDengine 是否超级表（前端枚举 `super`，兼容 `stable`）。
pub(super) fn tdengine_is_super(design: &TableDesign) -> bool {
    matches!(
        clean(design.tdengine_mode.as_deref())
            .map(|m| m.to_ascii_lowercase())
            .as_deref(),
        Some("super" | "stable")
    )
}

pub(super) fn tdengine_is_child(design: &TableDesign) -> bool {
    clean(design.tdengine_mode.as_deref())
        .map(|m| m.eq_ignore_ascii_case("child"))
        .unwrap_or(false)
}

pub(super) fn find_column<'a>(design: &'a TableDesign, name: &str) -> Option<&'a DesignColumn> {
    design
        .columns
        .iter()
        .find(|c| eq_ci(&c.name, name))
}

/// 是否整数类类型（自增/identity 的前提）。
pub(super) fn is_integer_type(data_type: &str) -> bool {
    let base = data_type
        .trim()
        .to_ascii_lowercase()
        .replace(" unsigned", "")
        .replace(" zerofill", "");
    matches!(
        base.trim(),
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" | "int2"
            | "int4" | "int8" | "serial" | "bigserial" | "smallserial" | "int16" | "int32"
            | "int64" | "uint16" | "uint32" | "uint64" | "hugeint" | "utinyint" | "usmallint"
            | "uinteger" | "ubigint"
    )
}

pub(super) fn is_serial_type(data_type: &str) -> bool {
    matches!(
        data_type.trim().to_ascii_lowercase().as_str(),
        "serial" | "bigserial" | "smallserial"
    )
}

/// 有效自增：显式勾选，或 Postgres serial 类类型自带。
pub(super) fn effective_auto(kind: &str, column: &DesignColumn) -> bool {
    column.auto_increment || (kind == "postgres" && is_serial_type(&column.data_type))
}

/// 类型+长度拼成完整类型文本（不含 Nullable 包装）。
pub(super) fn full_type(column: &DesignColumn) -> String {
    let base = column.data_type.trim();
    match clean(column.length.as_deref()) {
        // 基础类型已带括号（如 Array(String)）时不再拼长度
        Some(length) if !base.contains('(') => {
            format!("{base}({})", length.replace(' ', ""))
        }
        _ => base.to_string(),
    }
}

/// 类型比较键：小写基础类型 + 归一化长度；Postgres serial 与 integer 等价。
pub(super) fn type_key(kind: &str, column: &DesignColumn) -> (String, Option<String>) {
    let mut base = column
        .data_type
        .trim()
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if kind == "postgres" {
        base = match base.as_str() {
            "serial" => "integer".to_string(),
            "bigserial" => "bigint".to_string(),
            "smallserial" => "smallint".to_string(),
            "int" | "int4" => "integer".to_string(),
            "int8" => "bigint".to_string(),
            "int2" => "smallint".to_string(),
            "varchar" => "character varying".to_string(),
            "char" => "character".to_string(),
            "bool" => "boolean".to_string(),
            "float8" => "double precision".to_string(),
            "float4" => "real".to_string(),
            "timestamptz" => "timestamp with time zone".to_string(),
            "timestamp" => "timestamp without time zone".to_string(),
            _ => base,
        };
    }
    if kind == "sqlite" {
        // SQLite 按亲和性比较：INT/INTEGER 等价，避免回填后假变更
        base = match base.as_str() {
            "int" | "bigint" | "smallint" | "tinyint" => "integer".to_string(),
            "double" | "float" => "real".to_string(),
            "varchar" | "char" | "character varying" => "text".to_string(),
            _ => base,
        };
        // 文本/整数亲和类型的长度在 SQLite 无实际约束，忽略
        if matches!(base.as_str(), "integer" | "text" | "real" | "blob") {
            return (base, None);
        }
    }
    let length = clean(column.length.as_deref()).map(|l| l.replace(' ', "").to_ascii_lowercase());
    (base, length)
}

/// 默认值比较归一化：去空白/大小写、剥 Postgres 类型转换后缀与外层括号。
pub(super) fn normalize_default(value: Option<&str>) -> Option<String> {
    let raw = clean(value)?;
    let mut text = raw.trim().to_ascii_lowercase();
    // 'abc'::character varying -> 'abc'；nextval('s'::regclass) 保留函数体
    if let Some(idx) = text.rfind("::") {
        let (head, tail) = text.split_at(idx);
        if !tail.contains('(') && !head.ends_with(')') {
            text = head.trim().to_string();
        }
    }
    while text.starts_with('(') && text.ends_with(')') && text.len() > 2 {
        text = text[1..text.len() - 1].trim().to_string();
    }
    // current_timestamp() 与 CURRENT_TIMESTAMP 等价
    for keyword in ["current_timestamp", "current_date", "current_time", "now"] {
        if text == format!("{keyword}()") {
            text = keyword.to_string();
        }
    }
    Some(text)
}

/// 两列定义是否等价（改表对比用；主键/自增单独比）。
pub(super) fn column_def_changed(kind: &str, old: &DesignColumn, new: &DesignColumn) -> bool {
    if type_key(kind, old) != type_key(kind, new) {
        return true;
    }
    // 主键列恒不可空，比较时按不可空归一
    let old_nullable = old.nullable && !old.primary_key;
    let new_nullable = new.nullable && !new.primary_key;
    if old_nullable != new_nullable {
        return true;
    }
    // 自增列的序列默认值（nextval）不算用户默认值差异
    let old_default = if effective_auto(kind, old) {
        None
    } else {
        normalize_default(old.default.as_deref())
    };
    let new_default = if effective_auto(kind, new) {
        None
    } else {
        normalize_default(new.default.as_deref())
    };
    if old_default != new_default {
        return true;
    }
    if !opt_eq(old.comment.as_deref(), new.comment.as_deref()) {
        return true;
    }
    effective_auto(kind, old) != effective_auto(kind, new)
}

// ---------------------------------------------------------------------------
// 设计校验
// ---------------------------------------------------------------------------

pub(super) fn err(message: impl Into<String>) -> DbError {
    DbError::Other(message.into())
}

/// 长度字段格式：`255` / `10,2` / `max`（SQLServer）/ 枚举值列表 `'a','b'`。
pub(super) fn valid_length(length: &str) -> bool {
    let text = length.trim();
    if text.eq_ignore_ascii_case("max") {
        return true;
    }
    if text.starts_with('\'') {
        // 枚举/集合值列表：'a','b'（值内不允许单引号，避免拼 SQL 注入）
        return text
            .split(',')
            .all(|part| {
                let part = part.trim();
                part.len() >= 2
                    && part.starts_with('\'')
                    && part.ends_with('\'')
                    && !part[1..part.len() - 1].contains('\'')
            });
    }
    let parts: Vec<&str> = text.split(',').collect();
    (parts.len() == 1 || parts.len() == 2)
        && parts
            .iter()
            .all(|p| !p.trim().is_empty() && p.trim().chars().all(|c| c.is_ascii_digit()))
}

/// 基础类型字符白名单（防把任意 SQL 塞进类型字段）。
pub(super) fn valid_data_type(data_type: &str) -> bool {
    !data_type.trim().is_empty()
        && data_type
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '(' | ')' | ',' | '[' | ']'))
}

/// 引擎名白名单（可带参数，如 ReplacingMergeTree(version)）。
pub(super) fn valid_engine(engine: &str) -> bool {
    !engine.trim().is_empty()
        && engine
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '(' | ')' | ',' | '.'))
}

pub(super) fn valid_charset(value: &str) -> bool {
    !value.trim().is_empty()
        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(super) const FK_ACTIONS: [&str; 5] = ["CASCADE", "SET NULL", "SET DEFAULT", "RESTRICT", "NO ACTION"];

pub(super) fn normalize_action(action: Option<&str>) -> Option<String> {
    clean(action).map(|a| {
        a.trim()
            .to_ascii_uppercase()
            .replace('_', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    })
}
