//! 结构/数据同步与 ER 图后端：拉取表结构（列/索引/外键）、结构差异
//! 对比生成同步 SQL、按主键对齐的数据差异对比、ER 编辑的 ALTER SQL 生成。
//!
//! 支持全部 13 种数据源（审计第 2/8 条）：SQL 方言查系统目录，
//! Mongo 采样推断，ES 读 mapping，Redis 按 key 前缀分组；无原生
//! 外键的库附逻辑关系推断。
//!
//! 约定：
//! - 生成的同步 SQL 尽量带目标 schema/database 限定名（见 `q_table`），
//!   避免写入连接默认库；整表覆盖项包在同一事务内；
//! - [`ColumnSchema::default`] 是 SQL 表达式文本，如 `'abc'`、`0`、
//!   `CURRENT_TIMESTAMP`、`nextval('seq'::regclass)`，生成 DDL 时原样拼
//!   `DEFAULT <表达式>`。MySQL 的 `COLUMN_DEFAULT` 返回的是字面值原文，
//!   [`fetch_schema`] 会按列类型把它归一化成表达式文本（如 varchar 的
//!   `abc` 归一化为 `'abc'`）；
//! - 同步只做「源 → 目标」单向对齐，不生成删表语句（见 [`compare_schema`]）。

pub(crate) use std::collections::{HashMap, HashSet};

pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use serde_json::Value;

pub(crate) use crate::transfer::{build_insert, ident_quote_style, sql_value_literal};
pub(crate) use crate::{
    canonical_kind, clean_filter, display_kind, quote_ident, split_sql_statements, sql_literal,
    ConnectionParams,
    DbDriver, DbError, IdentQuote, QueryResult, Result,
};

// 按功能拆分的子模块（单文件 ≤1000 行规范）；公开 API 经此处原样再导出，路径不变。
mod model;
mod fetch;
mod fetch_dialects;
mod ddl_gen;
mod compare;
mod alter;
mod data;
mod type_map;
mod cross;

pub use model::*;
pub use fetch::*;
pub use fetch_dialects::infer_logical_relations;
pub(crate) use fetch_dialects::*;
pub(crate) use ddl_gen::*;
pub use compare::*;
pub use alter::*;
pub use data::*;
pub use type_map::*;
pub use cross::*;

#[cfg(test)]
mod tests_common;

#[cfg(test)]
mod tests_compare;

#[cfg(test)]
mod tests_fetch_data;

#[cfg(test)]
mod tests_extra;
#[cfg(test)]
mod tests_fetch_extra;
