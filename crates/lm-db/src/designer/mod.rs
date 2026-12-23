//! 表设计器后端：表结构设计模型、9 方言建表/改表 SQL 生成、
//! 现有表结构回填、方言类型列表。
//!
//! 支持种类（与 `lm_core::AssetKind::as_str` 对应）：`mysql` / `postgres` /
//! `sqlite` / `duckdb` / `sql_server` / `clickhouse` / `doris` /
//! `starrocks` / `tdengine`（含 mariadb、postgresql、mssql 等别名）。
//!
//! 约定：
//! - [`DesignColumn::data_type`] 是基础类型（如 `varchar`、`decimal`、
//!   `character varying`），长度单独放 [`DesignColumn::length`]
//!   （如 `"255"`、`"10,2"`，枚举类型为 `"'a','b'"`）；
//! - [`DesignColumn::default`] 是 SQL 表达式文本（如 `'abc'`、`0`、
//!   `CURRENT_TIMESTAMP`），生成 DDL 时原样拼 `DEFAULT <表达式>`；
//! - 改表时靠 `original_name` 把设计里的列/索引/外键与原表对应起来
//!   （为空表示新增）；原表结构由 [`fetch_table_design`] 回填时
//!   `original_name` 与 `name` 相同；
//! - 某方言不支持的项（ClickHouse 外键、Doris 改模型等）不生成假 SQL，
//!   而是进 [`DesignPreview::warnings`] 明确标注；设计本身不合法
//!   （重名、引用不存在的列等）直接返回中文错误。

pub(crate) use std::collections::HashSet;

pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use serde_json::Value;

pub(crate) use crate::sync::{fetch_schema, ColumnSchema, TableSchema};
pub(crate) use crate::{
    canonical_kind, clean_filter, display_kind, qualified_name, quote_ident, sql_literal,
    ConnectionParams, DbDriver, DbError, IdentQuote, QueryResult, Result,
};

// ---------------------------------------------------------------------------

pub(crate) mod model;
pub(crate) mod common;
pub(crate) mod validate;
pub(crate) mod types;
pub(crate) mod render;
pub(crate) mod create;
pub(crate) mod alter;
pub(crate) mod alter_ops;
pub(crate) mod fetch;
pub(crate) mod fetch_dialects;
pub(crate) mod cassandra;
pub(crate) mod apply;

pub use model::*;
pub use types::dialect_types;
pub use create::build_create_sql;
pub use alter::build_alter_sql;
pub use fetch::fetch_table_design;
pub use apply::*;
use common::*;
use validate::*;
use render::*;
use alter::*;
use alter_ops::*;
use fetch::*;
use fetch_dialects::*;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_extra;
#[cfg(test)]
mod tests_fetch_extra;
