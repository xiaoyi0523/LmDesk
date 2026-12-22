//! DDL 生成：类型/默认值归一化与建表/改列/索引/外键 SQL。

use super::*;

// ---------------------------------------------------------------------------
// DDL 生成（compare_schema 与 ER 编辑共用）
// ---------------------------------------------------------------------------

/// compare_schema 用的方言归一化：未知种类按 ANSI（双引号）尽力生成，
/// 调用方应先用 fetch_schema / ensure 类函数校验种类。
pub(crate) fn dialect(kind: &str) -> &'static str {
    canonical_kind(kind).unwrap_or("ansi")
}

pub(crate) fn q(kind: &str, ident: &str) -> String {
    quote_ident(ident, ident_quote_style(kind))
}

/// A04: 带 schema/database 的限定表名（MySQL `db`.`t` / PG `"schema"."t"`）
pub(crate) fn q_table(kind: &str, schema: Option<&str>, table: &str) -> String {
    match schema {
        Some(s) if !s.is_empty() => format!("{}.{}", q(kind, s), q(kind, table)),
        _ => q(kind, table),
    }
}

pub(crate) fn q_list(kind: &str, idents: &[String]) -> String {
    idents
        .iter()
        .map(|ident| q(kind, ident))
        .collect::<Vec<_>>()
        .join(", ")
}

/// 类型归一化（对比用）：小写、空白规整，并把同义写法对齐，
/// 避免 `varchar(255)` vs `character varying(255)` 这类假差异。
pub(crate) fn normalize_type(kind: &str, data_type: &str) -> String {
    let mut ty = data_type
        .trim()
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    ty = ty.replace(" (", "(").replace("( ", "(").replace(" )", ")").replace(", ", ",");
    match kind {
        "postgres" | "ansi" => {
            let synonyms: &[(&str, &str)] = &[
                ("character varying", "character varying"),
                ("varchar", "character varying"),
                ("char", "character"),
                ("int8", "bigint"),
                ("int4", "integer"),
                ("int2", "smallint"),
                ("int", "integer"),
                ("bigserial", "bigint"),
                ("smallserial", "smallint"),
                ("serial", "integer"),
                ("bool", "boolean"),
                ("float8", "double precision"),
                ("float4", "real"),
                ("timestamptz", "timestamp with time zone"),
                ("timestamp", "timestamp without time zone"),
                ("time", "time without time zone"),
            ];
            for (from, to) in synonyms {
                if ty == *from {
                    return to.to_string();
                }
                if let Some(rest) = ty.strip_prefix(from) {
                    if rest.starts_with('(') {
                        return format!("{to}{rest}");
                    }
                }
            }
            ty
        }
        "mysql" => {
            // 整数显示宽度（int(11) 等）新版 MySQL 已不返回，剥掉对齐
            for base in ["tinyint", "smallint", "mediumint", "int", "bigint", "integer"] {
                if let Some(rest) = ty.strip_prefix(base) {
                    let rest = rest.trim();
                    let unsigned = rest.ends_with("unsigned");
                    let core = rest.trim_end_matches("unsigned").trim();
                    if core.is_empty() || (core.starts_with('(') && core.ends_with(')')) {
                        let base = if base == "integer" { "int" } else { base };
                        return if unsigned {
                            format!("{base} unsigned")
                        } else {
                            base.to_string()
                        };
                    }
                }
            }
            match ty.as_str() {
                "bool" | "boolean" => "tinyint".to_string(),
                "numeric" => "decimal".to_string(),
                _ => ty,
            }
        }
        // sqlite 声明类型任意，只对齐 int/integer 与大小写空白
        _ => {
            if ty == "int" {
                "integer".to_string()
            } else {
                ty
            }
        }
    }
}

/// 默认值归一化（对比用）：去外层括号、去 Postgres 的 `::类型` 后缀、
/// 关键字小写、`now()` 与 `CURRENT_TIMESTAMP` 对齐。
pub(crate) fn normalize_default(default: Option<&str>) -> Option<String> {
    let value = default?.trim();
    if value.is_empty() {
        return None;
    }
    let mut value = value.to_string();
    // 剥一层包裹整个表达式的括号（MySQL 表达式默认值）
    if value.starts_with('(') && value.ends_with(')') {
        let mut depth = 0i32;
        let mut wraps = true;
        for (i, ch) in value.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 && i != value.len() - 1 {
                        wraps = false;
                        break;
                    }
                }
                _ => {}
            }
        }
        if wraps && depth == 0 {
            value = value[1..value.len() - 1].trim().to_string();
        }
    }
    // Postgres 字面量带类型后缀：'abc'::character varying / 0::integer
    if let Some(stripped) = strip_pg_cast(&value) {
        value = stripped;
    }
    let lower = value.to_ascii_lowercase();
    match lower.as_str() {
        "now()" | "current_timestamp" | "localtimestamp" => {
            Some("current_timestamp".to_string())
        }
        "current_date" | "current_time" | "true" | "false" | "null" => Some(lower),
        _ => Some(value),
    }
}

pub(crate) fn strip_pg_cast(value: &str) -> Option<String> {
    if let Some(rest) = value.strip_prefix('\'') {
        // 找字符串字面量结尾（'' 为转义）
        let chars: Vec<char> = rest.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '\'' {
                if chars.get(i + 1) == Some(&'\'') {
                    i += 2;
                    continue;
                }
                let tail: String = chars[i + 1..].iter().collect();
                if tail.trim_start().starts_with("::") {
                    return Some(value[..value.len() - tail.len()].to_string());
                }
                return None;
            }
            i += 1;
        }
        return None;
    }
    // 数字/布尔字面量带后缀：0::integer、true::boolean
    if let Some((head, _)) = value.split_once("::") {
        let head = head.trim();
        if head.parse::<f64>().is_ok() || matches!(head, "true" | "false") {
            return Some(head.to_string());
        }
    }
    None
}

/// 外键动作归一化（对比用）。MySQL/SQLite 的 RESTRICT 与 NO ACTION 等价；
/// Postgres 两者检查时机不同，保持区分。
pub(crate) fn normalize_action(kind: &str, action: Option<&str>) -> String {
    let action = action
        .map(|a| a.trim().to_ascii_uppercase())
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| "NO ACTION".to_string());
    if kind != "postgres" && action == "RESTRICT" {
        "NO ACTION".to_string()
    } else {
        action
    }
}

/// 外键动作渲染：白名单内才拼（防注入），NO ACTION 省略（各库默认）。
pub(crate) fn render_action(action: Option<&str>) -> Option<String> {
    let action = action?.trim().to_ascii_uppercase();
    match action.as_str() {
        "CASCADE" | "SET NULL" | "SET DEFAULT" | "RESTRICT" => Some(action),
        _ => None,
    }
}

/// 一列的完整定义（建表 / 加列 / MySQL 改列用）。
/// `for_modify` 时 MySQL 无注释也要写 `COMMENT ''` 才能清掉旧注释。
pub(crate) fn column_def(kind: &str, column: &ColumnSchema, for_modify: bool) -> String {
    let raw_type = column.data_type.trim();
    let lower_type = raw_type.to_ascii_lowercase();
    let default = column
        .default
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty());
    let mut skip_default = false;
    let mut identity = false;
    let type_sql = if raw_type.is_empty() {
        // SQLite 允许无类型列（BLOB 亲和性），其余方言兜底 text
        if kind == "sqlite" {
            String::new()
        } else {
            "text".to_string()
        }
    } else if kind == "postgres" && column.auto_increment {
        if matches!(lower_type.as_str(), "serial" | "bigserial" | "smallserial") {
            skip_default = true;
            lower_type.clone()
        } else if default
            .map(|d| d.to_ascii_lowercase().contains("nextval("))
            .unwrap_or(false)
        {
            // serial 列在库里是 integer + nextval 默认值，还原成 serial，
            // 否则 DEFAULT nextval('不存在的序列') 执行必失败
            skip_default = true;
            match lower_type.as_str() {
                "bigint" | "int8" => "bigserial".to_string(),
                "smallint" | "int2" => "smallserial".to_string(),
                _ => "serial".to_string(),
            }
        } else if matches!(
            lower_type.as_str(),
            "integer" | "int" | "int4" | "bigint" | "int8" | "smallint" | "int2"
        ) {
            identity = true;
            skip_default = true;
            raw_type.to_string()
        } else {
            raw_type.to_string()
        }
    } else {
        raw_type.to_string()
    };

    let mut parts = vec![q(kind, &column.name)];
    if !type_sql.is_empty() {
        parts.push(type_sql);
    }
    if identity {
        parts.push("GENERATED BY DEFAULT AS IDENTITY".to_string());
    }
    if !skip_default {
        if let Some(default) = default {
            parts.push(format!("DEFAULT {default}"));
        }
    }
    if !column.nullable || (kind == "mysql" && column.auto_increment) {
        parts.push("NOT NULL".to_string());
    }
    if kind == "mysql" && column.auto_increment {
        parts.push("AUTO_INCREMENT".to_string());
    }
    if kind == "mysql" {
        match column.comment.as_deref().filter(|c| !c.is_empty()) {
            Some(comment) => parts.push(format!(
                "COMMENT {}",
                sql_value_literal(kind, &Value::String(comment.to_string()))
            )),
            None if for_modify => parts.push("COMMENT ''".to_string()),
            None => {}
        }
    }
    parts.join(" ")
}

pub(crate) fn fk_name(table: &str, fk: &ForeignKeySchema) -> String {
    if fk.name.trim().is_empty() {
        let first = fk.columns.first().cloned().unwrap_or_default();
        format!("fk_{table}_{first}")
    } else {
        fk.name.clone()
    }
}

/// `CONSTRAINT <name> FOREIGN KEY (...) REFERENCES ...` 子句。
pub(crate) fn fk_clause(kind: &str, table: &str, fk: &ForeignKeySchema) -> String {
    let mut clause = format!(
        "CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {}",
        q(kind, &fk_name(table, fk)),
        q_list(kind, &fk.columns),
        q(kind, &fk.ref_table)
    );
    if !fk.ref_columns.is_empty() {
        clause.push_str(&format!(" ({})", q_list(kind, &fk.ref_columns)));
    }
    if let Some(action) = render_action(fk.on_delete.as_deref()) {
        clause.push_str(&format!(" ON DELETE {action}"));
    }
    if let Some(action) = render_action(fk.on_update.as_deref()) {
        clause.push_str(&format!(" ON UPDATE {action}"));
    }
    clause
}

pub(crate) fn index_name(table: &str, index: &IndexSchema) -> String {
    if index.name.trim().is_empty() {
        format!("idx_{table}_{}", index.columns.join("_"))
    } else {
        index.name.clone()
    }
}

pub(crate) fn create_index_sql(kind: &str, table: &str, index: &IndexSchema) -> String {
    format!(
        "CREATE {}INDEX {} ON {} ({});",
        if index.unique { "UNIQUE " } else { "" },
        q(kind, &index_name(table, index)),
        q(kind, table),
        q_list(kind, &index.columns)
    )
}

pub(crate) fn drop_index_sql(kind: &str, table: &str, name: &str) -> String {
    if kind == "mysql" {
        format!("ALTER TABLE {} DROP INDEX {};", q(kind, table), q(kind, name))
    } else {
        format!("DROP INDEX {};", q(kind, name))
    }
}

pub(crate) fn add_fk_sql(kind: &str, table: &str, fk: &ForeignKeySchema) -> String {
    format!(
        "ALTER TABLE {} ADD {};",
        q(kind, table),
        fk_clause(kind, table, fk)
    )
}

pub(crate) fn drop_fk_sql(kind: &str, table: &str, name: &str) -> String {
    if kind == "mysql" {
        format!(
            "ALTER TABLE {} DROP FOREIGN KEY {};",
            q(kind, table),
            q(kind, name)
        )
    } else {
        format!(
            "ALTER TABLE {} DROP CONSTRAINT {};",
            q(kind, table),
            q(kind, name)
        )
    }
}

/// 完整建表 SQL：列 + 主键 + 外键内联，索引以独立 CREATE INDEX
/// 语句跟在后面（Postgres/SQLite 索引不能内联），整体多语句以 `;` 分隔。
pub(crate) fn create_table_sql(kind: &str, table: &TableSchema) -> String {
    let pk = table.primary_key_columns();
    // SQLite 的 AUTOINCREMENT 只能写在单列 INTEGER PRIMARY KEY 上
    let sqlite_auto_pk = kind == "sqlite"
        && pk.len() == 1
        && table
            .column(&pk[0])
            .map(|c| c.auto_increment)
            .unwrap_or(false);
    let mut lines: Vec<String> = table
        .columns
        .iter()
        .map(|column| {
            if sqlite_auto_pk && column.name == pk[0] {
                let ty = if column.data_type.trim().is_empty() {
                    "INTEGER"
                } else {
                    column.data_type.trim()
                };
                format!(
                    "  {} {} PRIMARY KEY AUTOINCREMENT",
                    q(kind, &column.name),
                    ty
                )
            } else {
                format!("  {}", column_def(kind, column, false))
            }
        })
        .collect();
    if !pk.is_empty()
        && !sqlite_auto_pk
        && !matches!(kind, "doris" | "starrocks" | "clickhouse")
    {
        lines.push(format!("  PRIMARY KEY ({})", q_list(kind, &pk)));
    }
    for fk in &table.foreign_keys {
        if fk.columns.is_empty() || fk.ref_table.trim().is_empty() {
            continue;
        }
        lines.push(format!("  {}", fk_clause(kind, &table.name, fk)));
    }
    let suffix = match kind {
        "clickhouse" => {
            let order = if pk.is_empty() {
                "tuple()".to_string()
            } else {
                q_list(kind, &pk)
            };
            format!(" ENGINE = MergeTree ORDER BY {order}")
        }
        "doris" | "starrocks" => {
            if pk.is_empty() {
                let first = table
                    .columns
                    .first()
                    .map(|c| q(kind, &c.name))
                    .unwrap_or_default();
                format!(
                    " ENGINE = OLAP DUPLICATE KEY({first}) DISTRIBUTED BY HASH({first}) \
                     BUCKETS 1 PROPERTIES (\"replication_num\" = \"1\")"
                )
            } else {
                format!(
                    " ENGINE = OLAP UNIQUE KEY({}) DISTRIBUTED BY HASH({}) BUCKETS 1 \
                     PROPERTIES (\"replication_num\" = \"1\")",
                    q_list(kind, &pk),
                    q_list(kind, &pk)
                )
            }
        }
        _ => String::new(),
    };
    let mut statements = vec![format!(
        "CREATE TABLE {} (\n{}\n){suffix};",
        q(kind, &table.name),
        lines.join(",\n")
    )];
    for index in &table.indexes {
        if index.columns.is_empty() {
            continue;
        }
        statements.push(create_index_sql(kind, &table.name, index));
    }
    statements.join("\n")
}

/// Postgres 改列子句拼装。`target` 为旧列时只拼变化项（compare 用），
/// 为 None 时拼全部目标状态（ER 编辑用，此时自增列不动默认值，
/// 避免破坏已有的 serial/identity 机制）。
pub(crate) fn pg_modify_sql(
    table: &str,
    column: &ColumnSchema,
    target: Option<&ColumnSchema>,
    comment_changed: bool,
) -> String {
    let kind = "postgres";
    let mut clauses: Vec<String> = Vec::new();
    let type_changed = target
        .map(|t| normalize_type(kind, &column.data_type) != normalize_type(kind, &t.data_type))
        .unwrap_or(true);
    if type_changed {
        // ALTER COLUMN TYPE 不接受 serial，映射回基础整数类型
        let ty = match column.data_type.trim().to_ascii_lowercase().as_str() {
            "serial" => "integer".to_string(),
            "bigserial" => "bigint".to_string(),
            "smallserial" => "smallint".to_string(),
            _ if column.data_type.trim().is_empty() => "text".to_string(),
            _ => column.data_type.trim().to_string(),
        };
        clauses.push(format!(
            "ALTER COLUMN {} TYPE {ty}",
            q(kind, &column.name)
        ));
    }
    let nullable_changed = target.map(|t| t.nullable != column.nullable).unwrap_or(true);
    if nullable_changed {
        clauses.push(format!(
            "ALTER COLUMN {} {} NOT NULL",
            q(kind, &column.name),
            if column.nullable { "DROP" } else { "SET" }
        ));
    }
    let auto_changed = target
        .map(|t| t.auto_increment != column.auto_increment)
        .unwrap_or(false);
    if auto_changed && column.auto_increment {
        clauses.push(format!(
            "ALTER COLUMN {} DROP DEFAULT",
            q(kind, &column.name)
        ));
        clauses.push(format!(
            "ALTER COLUMN {} ADD GENERATED BY DEFAULT AS IDENTITY",
            q(kind, &column.name)
        ));
    } else {
        if auto_changed && !column.auto_increment {
            clauses.push(format!(
                "ALTER COLUMN {} DROP IDENTITY IF EXISTS",
                q(kind, &column.name)
            ));
        }
        let default_changed = target
            .map(|t| {
                normalize_default(column.default.as_deref())
                    != normalize_default(t.default.as_deref())
            })
            .unwrap_or(true);
        // ER 编辑（无旧列）且目标是自增列：保留现有 serial/identity 默认机制
        let skip_default = target.is_none() && column.auto_increment;
        if default_changed && !skip_default {
            match column
                .default
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
            {
                Some(default) => clauses.push(format!(
                    "ALTER COLUMN {} SET DEFAULT {default}",
                    q(kind, &column.name)
                )),
                None => clauses.push(format!(
                    "ALTER COLUMN {} DROP DEFAULT",
                    q(kind, &column.name)
                )),
            }
        }
    }

    let mut statements: Vec<String> = Vec::new();
    if !clauses.is_empty() {
        statements.push(format!(
            "ALTER TABLE {} {};",
            q(kind, table),
            clauses.join(", ")
        ));
    }
    if comment_changed {
        let literal = match column.comment.as_deref().filter(|c| !c.is_empty()) {
            Some(comment) => sql_value_literal(kind, &Value::String(comment.to_string())),
            None => "NULL".to_string(),
        };
        statements.push(format!(
            "COMMENT ON COLUMN {}.{} IS {literal};",
            q(kind, table),
            q(kind, &column.name)
        ));
    }
    if statements.is_empty() {
        // 理论上不会走到（无变化不生成 modify 项），兜底给注释说明
        format!(
            "-- 列 {}.{} 无需修改",
            q(kind, table),
            q(kind, &column.name)
        )
    } else {
        statements.join("\n")
    }
}

/// 改列 SQL（compare 用，含 SQLite 注释说明）。
pub(crate) fn modify_column_sql(
    kind: &str,
    table: &str,
    column: &ColumnSchema,
    target: &ColumnSchema,
    comment_changed: bool,
) -> String {
    match kind {
        "mysql" => format!(
            "ALTER TABLE {} MODIFY COLUMN {};",
            q(kind, table),
            column_def(kind, column, true)
        ),
        "sqlite" => format!(
            "-- SQLite 不支持 ALTER 修改列定义：表 {} 列 {} 需重建表\
             （新建表 → 拷贝数据 → 删旧表 → 改名）后手动执行",
            q(kind, table),
            q(kind, &column.name)
        ),
        _ => pg_modify_sql(table, column, Some(target), comment_changed),
    }
}

/// SQLite 表重建脚本（审计第 8 条）：建新表（源定义）-> 拷贝共有列
/// 数据 -> 删旧表 -> 改名 -> 重建索引，全程事务内、关外键检查。
/// 改列类型/可空/默认值/主键/外键都走这条真路径，不再生成注释占位。
pub(crate) fn sqlite_rebuild_sql(src_table: &TableSchema, tgt_table: &TableSchema) -> String {
    let kind = "sqlite";
    let tmp_name = format!("__lmdesk_new_{}", src_table.name);
    let mut new_table = src_table.clone();
    new_table.name = tmp_name.clone();
    let create = create_table_sql(kind, &new_table);
    // create_table_sql 附带索引语句（索引名与原表冲突），重建时
    // 索引在改名后单独建，这里只取建表语句本体
    let create_body = create
        .split(";\nCREATE")
        .next()
        .unwrap_or(&create)
        .trim()
        .trim_end_matches(';')
        .to_string();
    let common: Vec<String> = src_table
        .columns
        .iter()
        .filter(|c| tgt_table.column(&c.name).is_some())
        .map(|c| c.name.clone())
        .collect();
    let mut statements = vec![
        "PRAGMA foreign_keys = OFF".to_string(),
        "BEGIN".to_string(),
        create_body,
        format!(
            "INSERT INTO {} ({}) SELECT {} FROM {}",
            q(kind, &tmp_name),
            q_list(kind, &common),
            q_list(kind, &common),
            q(kind, &tgt_table.name)
        ),
        format!("DROP TABLE {}", q(kind, &tgt_table.name)),
        format!(
            "ALTER TABLE {} RENAME TO {}",
            q(kind, &tmp_name),
            q(kind, &src_table.name)
        ),
    ];
    for index in &src_table.indexes {
        if !index.columns.is_empty() {
            statements.push(
                create_index_sql(kind, &src_table.name, index)
                    .trim_end_matches(';')
                    .to_string(),
            );
        }
    }
    statements.push("COMMIT".to_string());
    statements.push("PRAGMA foreign_keys = ON".to_string());
    statements.join(";\n") + ";"
}
