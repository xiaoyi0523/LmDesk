//! 跨类型同步类型映射矩阵（审计数据源第 8 条）：
//! 源类型 -> 中间语义类 -> 目标类型。映射结果在预览中逐列展示，
//! 无精确对应时降级到最接近的宽类型并在说明中标注。

use super::*;

/// 类型语义类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeClass {
    Bool,
    TinyInt,
    SmallInt,
    Int,
    BigInt,
    Float,
    Double,
    Decimal,
    Varchar,
    Text,
    Date,
    Time,
    DateTime,
    Timestamp,
    Json,
    Blob,
    Uuid,
    Other,
}

pub fn classify_type(data_type: &str) -> (TypeClass, Option<String>) {
    let lower = data_type.trim().to_ascii_lowercase();
    let (base, params) = match lower.split_once('(') {
        Some((b, rest)) => (
            b.trim().to_string(),
            Some(rest.trim_end_matches(')').trim().to_string()),
        ),
        None => (lower.clone(), None),
    };
    // ClickHouse Nullable/LowCardinality 包装剥一层
    let inner = base
        .strip_prefix("nullable")
        .or_else(|| base.strip_prefix("lowcardinality"))
        .map(|_| {
            lower
                .split_once('(')
                .map(|(_, r)| r.trim_end_matches(')').to_string())
                .unwrap_or_default()
        });
    if let Some(inner) = inner {
        return classify_type(&inner);
    }
    let class = match base.as_str() {
        "bool" | "boolean" => TypeClass::Bool,
        "tinyint" | "int8" | "byte" => TypeClass::TinyInt,
        "smallint" | "int16" | "int2" => TypeClass::SmallInt,
        "int" | "integer" | "int32" | "int4" | "serial" | "mediumint" => TypeClass::Int,
        "bigint" | "int64" | "int8_" | "bigserial" | "long" => TypeClass::BigInt,
        "float" | "float32" | "real" | "float4" => TypeClass::Float,
        "double" | "float64" | "double precision" | "float8" => TypeClass::Double,
        "decimal" | "numeric" | "money" | "decimal32" | "decimal64" | "decimal128"
        | "decimal256" => TypeClass::Decimal,
        "varchar" | "character varying" | "nvarchar" | "char" | "character" | "nchar"
        | "string" => {
            if params
                .as_deref()
                .and_then(|p| p.parse::<u32>().ok())
                .is_some_and(|n| n > 4000)
            {
                TypeClass::Text
            } else {
                TypeClass::Varchar
            }
        }
        "text" | "longtext" | "mediumtext" | "tinytext" | "clob" | "ntext" => {
            TypeClass::Text
        }
        "date" | "date32" => TypeClass::Date,
        "time" => TypeClass::Time,
        "datetime" | "datetime64" | "smalldatetime" => TypeClass::DateTime,
        "timestamp" | "timestamp without time zone" | "timestamp with time zone"
        | "timestamptz" => TypeClass::Timestamp,
        "json" | "jsonb" | "object" | "array" | "map" | "tuple" | "nested" | "set"
        | "enum" => TypeClass::Json,
        "blob" | "bytea" | "binary" | "varbinary" | "image" | "fixedstring" => {
            TypeClass::Blob
        }
        "uuid" | "uniqueidentifier" => TypeClass::Uuid,
        _ => TypeClass::Other,
    };
    (class, params)
}

/// 把源类型映射到目标方言类型。返回 (目标类型, 是否降级说明)。
pub fn map_type(src_kind: &str, tgt_kind: &str, data_type: &str) -> (String, Option<String>) {
    let tgt = canonical_kind(tgt_kind).unwrap_or("ansi");
    if canonical_kind(src_kind) == Some(tgt) {
        return (data_type.to_string(), None);
    }
    let (class, params) = classify_type(data_type);
    let len = params
        .as_deref()
        .and_then(|p| p.split(',').next())
        .and_then(|p| p.trim().parse::<u32>().ok());
    let mapped: &str = match (tgt, class) {
        // Mongo/ES/Redis 目标：文档/映射类型名
        ("mongo", TypeClass::Bool) => "bool",
        ("mongo", TypeClass::TinyInt | TypeClass::SmallInt | TypeClass::Int) => "int32",
        ("mongo", TypeClass::BigInt) => "int64",
        ("mongo", TypeClass::Float | TypeClass::Double | TypeClass::Decimal) => "double",
        ("mongo", TypeClass::Date | TypeClass::DateTime | TypeClass::Timestamp) => "date",
        ("mongo", TypeClass::Json) => "object",
        ("mongo", TypeClass::Blob) => "binData",
        ("mongo", _) => "string",
        ("elasticsearch", TypeClass::Bool) => "boolean",
        ("elasticsearch", TypeClass::TinyInt) => "byte",
        ("elasticsearch", TypeClass::SmallInt) => "short",
        ("elasticsearch", TypeClass::Int) => "integer",
        ("elasticsearch", TypeClass::BigInt) => "long",
        ("elasticsearch", TypeClass::Float) => "float",
        ("elasticsearch", TypeClass::Double | TypeClass::Decimal) => "double",
        ("elasticsearch", TypeClass::Date | TypeClass::DateTime | TypeClass::Timestamp) => {
            "date"
        }
        ("elasticsearch", TypeClass::Json) => "object",
        ("elasticsearch", TypeClass::Text) => "text",
        ("elasticsearch", _) => "keyword",
        ("redis", _) => "string",
        // ClickHouse
        ("clickhouse", TypeClass::Bool) => "Bool",
        ("clickhouse", TypeClass::TinyInt) => "Int8",
        ("clickhouse", TypeClass::SmallInt) => "Int16",
        ("clickhouse", TypeClass::Int) => "Int32",
        ("clickhouse", TypeClass::BigInt) => "Int64",
        ("clickhouse", TypeClass::Float) => "Float32",
        ("clickhouse", TypeClass::Double) => "Float64",
        ("clickhouse", TypeClass::Decimal) => "Decimal(18, 4)",
        ("clickhouse", TypeClass::Date) => "Date",
        ("clickhouse", TypeClass::DateTime | TypeClass::Timestamp) => "DateTime",
        ("clickhouse", TypeClass::Uuid) => "UUID",
        ("clickhouse", _) => "String",
        // Cassandra CQL
        ("cassandra", TypeClass::Bool) => "boolean",
        ("cassandra", TypeClass::TinyInt) => "tinyint",
        ("cassandra", TypeClass::SmallInt) => "smallint",
        ("cassandra", TypeClass::Int) => "int",
        ("cassandra", TypeClass::BigInt) => "bigint",
        ("cassandra", TypeClass::Float) => "float",
        ("cassandra", TypeClass::Double) => "double",
        ("cassandra", TypeClass::Decimal) => "decimal",
        ("cassandra", TypeClass::Date) => "date",
        ("cassandra", TypeClass::Time) => "time",
        ("cassandra", TypeClass::DateTime | TypeClass::Timestamp) => "timestamp",
        ("cassandra", TypeClass::Uuid) => "uuid",
        ("cassandra", TypeClass::Blob) => "blob",
        ("cassandra", _) => "text",
        // TDengine
        ("tdengine", TypeClass::Bool) => "BOOL",
        ("tdengine", TypeClass::TinyInt) => "TINYINT",
        ("tdengine", TypeClass::SmallInt) => "SMALLINT",
        ("tdengine", TypeClass::Int) => "INT",
        ("tdengine", TypeClass::BigInt) => "BIGINT",
        ("tdengine", TypeClass::Float) => "FLOAT",
        ("tdengine", TypeClass::Double | TypeClass::Decimal) => "DOUBLE",
        ("tdengine", TypeClass::Date | TypeClass::DateTime | TypeClass::Timestamp) => {
            "TIMESTAMP"
        }
        ("tdengine", TypeClass::Varchar) => "NCHAR(255)",
        ("tdengine", _) => "NCHAR(1024)",
        // SQLServer
        ("sql_server", TypeClass::Bool) => "bit",
        ("sql_server", TypeClass::TinyInt) => "tinyint",
        ("sql_server", TypeClass::SmallInt) => "smallint",
        ("sql_server", TypeClass::Int) => "int",
        ("sql_server", TypeClass::BigInt) => "bigint",
        ("sql_server", TypeClass::Float) => "real",
        ("sql_server", TypeClass::Double) => "float",
        ("sql_server", TypeClass::Decimal) => "decimal(18,4)",
        ("sql_server", TypeClass::Text | TypeClass::Json) => "nvarchar(max)",
        ("sql_server", TypeClass::Date) => "date",
        ("sql_server", TypeClass::Time) => "time",
        ("sql_server", TypeClass::DateTime | TypeClass::Timestamp) => "datetime2",
        ("sql_server", TypeClass::Blob) => "varbinary(max)",
        ("sql_server", TypeClass::Uuid) => "uniqueidentifier",
        ("sql_server", TypeClass::Varchar) => {
            return (
                format!("nvarchar({})", len.unwrap_or(255).min(4000)),
                None,
            )
        }
        ("sql_server", _) => "nvarchar(255)",
        // Postgres
        ("postgres", TypeClass::Bool) => "boolean",
        ("postgres", TypeClass::TinyInt | TypeClass::SmallInt) => "smallint",
        ("postgres", TypeClass::Int) => "integer",
        ("postgres", TypeClass::BigInt) => "bigint",
        ("postgres", TypeClass::Float) => "real",
        ("postgres", TypeClass::Double) => "double precision",
        ("postgres", TypeClass::Decimal) => "numeric(18,4)",
        ("postgres", TypeClass::Text) => "text",
        ("postgres", TypeClass::Date) => "date",
        ("postgres", TypeClass::Time) => "time",
        ("postgres", TypeClass::DateTime | TypeClass::Timestamp) => "timestamp",
        ("postgres", TypeClass::Json) => "jsonb",
        ("postgres", TypeClass::Blob) => "bytea",
        ("postgres", TypeClass::Uuid) => "uuid",
        ("postgres", TypeClass::Varchar) => {
            return (format!("varchar({})", len.unwrap_or(255)), None)
        }
        ("postgres", _) => "text",
        // SQLite 亲和性
        ("sqlite", TypeClass::Bool | TypeClass::TinyInt | TypeClass::SmallInt
        | TypeClass::Int | TypeClass::BigInt) => "INTEGER",
        ("sqlite", TypeClass::Float | TypeClass::Double | TypeClass::Decimal) => "REAL",
        ("sqlite", TypeClass::Blob) => "BLOB",
        ("sqlite", _) => "TEXT",
        // DuckDB
        ("duckdb", TypeClass::Bool) => "BOOLEAN",
        ("duckdb", TypeClass::TinyInt) => "TINYINT",
        ("duckdb", TypeClass::SmallInt) => "SMALLINT",
        ("duckdb", TypeClass::Int) => "INTEGER",
        ("duckdb", TypeClass::BigInt) => "BIGINT",
        ("duckdb", TypeClass::Float) => "FLOAT",
        ("duckdb", TypeClass::Double) => "DOUBLE",
        ("duckdb", TypeClass::Decimal) => "DECIMAL(18,4)",
        ("duckdb", TypeClass::Date) => "DATE",
        ("duckdb", TypeClass::Time) => "TIME",
        ("duckdb", TypeClass::DateTime | TypeClass::Timestamp) => "TIMESTAMP",
        ("duckdb", TypeClass::Json) => "JSON",
        ("duckdb", TypeClass::Blob) => "BLOB",
        ("duckdb", TypeClass::Uuid) => "UUID",
        ("duckdb", _) => "VARCHAR",
        // MySQL 系（mysql/doris/starrocks）
        (_, TypeClass::Bool) => "tinyint(1)",
        (_, TypeClass::TinyInt) => "tinyint",
        (_, TypeClass::SmallInt) => "smallint",
        (_, TypeClass::Int) => "int",
        (_, TypeClass::BigInt) => "bigint",
        (_, TypeClass::Float) => "float",
        (_, TypeClass::Double) => "double",
        (_, TypeClass::Decimal) => "decimal(18,4)",
        (_, TypeClass::Text) => "text",
        (_, TypeClass::Date) => "date",
        (_, TypeClass::Time) => "time",
        (_, TypeClass::DateTime | TypeClass::Timestamp) => "datetime",
        (_, TypeClass::Json) => "json",
        (_, TypeClass::Blob) => "blob",
        (_, TypeClass::Uuid) => "char(36)",
        (_, TypeClass::Varchar) => {
            return (format!("varchar({})", len.unwrap_or(255).min(16383)), None)
        }
        (_, _) => "varchar(255)",
    };
    let note = if class == TypeClass::Other {
        Some(format!(
            "类型 {data_type} 无精确对应，降级为 {mapped}"
        ))
    } else {
        None
    };
    (mapped.to_string(), note)
}

/// 把源 schema 的类型整体映射到目标方言（跨类型结构同步预览）。
pub fn map_schema_types(src: &SchemaInfo, src_kind: &str, tgt_kind: &str) -> SchemaInfo {
    let mut mapped = src.clone();
    for table in &mut mapped.tables {
        for column in &mut table.columns {
            let (ty, _) = map_type(src_kind, tgt_kind, &column.data_type);
            column.data_type = ty;
            // 跨方言默认值表达式不可移植：只保留字面量类默认值
            if let Some(default) = &column.default {
                let d = default.trim();
                let literal = d.starts_with('\'')
                    || d.parse::<f64>().is_ok()
                    || matches!(
                        d.to_ascii_uppercase().as_str(),
                        "NULL" | "TRUE" | "FALSE" | "CURRENT_TIMESTAMP" | "CURRENT_DATE"
                    );
                if !literal {
                    column.default = None;
                }
            }
        }
        // 无外键目标降级：外键转逻辑关系保留信息
        if matches!(
            canonical_kind(tgt_kind),
            Some("clickhouse" | "cassandra" | "tdengine" | "mongo" | "elasticsearch" | "redis")
        ) {
            for fk in table.foreign_keys.drain(..) {
                for (from, to) in fk.columns.iter().zip(fk.ref_columns.iter()) {
                    mapped.logical_relations.push(LogicalRelation {
                        from_table: table.name.clone(),
                        from_column: from.clone(),
                        to_table: fk.ref_table.clone(),
                        to_column: to.clone(),
                        origin: "inferred".into(),
                    });
                }
            }
        }
    }
    mapped
}
