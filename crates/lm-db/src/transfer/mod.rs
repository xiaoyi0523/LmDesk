//! 数据导入导出引擎：表/查询结果导出（CSV/JSON/SQL）、DDL 导出、
//! CSV/SQL 导入、Mongo 文档导入（JSON/NDJSON/CSV 解析，落库在
//! mongo 驱动）、导入文件编码解码（UTF-8/GBK/GB18030/Big5/
//! Shift_JIS/UTF-16 等，encoding_rs）。纯函数（CSV 编解码、字面量
//! 推断、INSERT/DDL 拼装）与异步引擎（经 [`DbDriver`] 分页拉取、
//! 流式写 writer）分离，便于单测。
//!
//! PG/SQLServer DDL 自拼含索引、唯一/检查约束、外键、触发器
//! （含触发器函数）、identity/serial 序列与命名默认约束；外键与
//! 触发器作为 deferred 段在整库导出时统一放到所有建表之后，
//! 保证按文件顺序执行可恢复。
//!
//! CSV 类型保真约定：NULL 写字面量 `NULL`（不加引号），布尔写
//! `true`/`false`，数字原样；字符串若会被导入推断成非字符串
//! （空串、`NULL`/`true`/`false`、数字外观）则强制加引号，导入时
//! 带引号的字段一律按字符串处理——这样本工具导出的 CSV 再导入
//! 类型不丢（`007`、空串与 NULL 互不混淆）。外部 CSV 的无引号
//! 空字段 / `NULL` 按 NULL 导入。

pub(crate) use std::io::Write;

pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use serde_json::Value;

pub(crate) use crate::{
    canonical_kind, display_kind, qualified_name, quote_ident, quote_sql_literal,
    split_sql_statements, ConnectionParams, DbDriver, DbError, IdentQuote, QueryResult, Result,
    TreeNode,
};

/// 表导出分页批量（与驱动 `MAX_PAGE_SIZE` 一致）。
pub(crate) const EXPORT_PAGE_SIZE: u32 = 1000;
/// SQL 导出每条 INSERT 的行数上限。
pub(crate) const SQL_INSERT_BATCH: usize = 100;
/// CSV 导入每批 INSERT 行数。
pub(crate) const CSV_IMPORT_BATCH: usize = 200;
/// 导入报告里保留的错误条数上限（失败计数不受限）。
pub(crate) const MAX_REPORT_ERRORS: usize = 50;

// 按功能拆分的子模块（单文件 ≤1000 行规范）；公开 API 经此处原样再导出，路径不变。
mod format;
mod csv;
mod export;
mod ddl_build;
mod ddl_fetch;
mod ddl_export;
mod import;
mod nosql;

pub use format::*;
pub use csv::*;
pub use export::*;
pub use ddl_build::*;
pub(crate) use ddl_fetch::*;
pub use ddl_export::*;
pub use import::*;
pub use nosql::import_json_documents;
pub(crate) use nosql::*;

#[cfg(test)]
mod tests_common;

#[cfg(test)]
mod tests_codec;

#[cfg(test)]
mod tests_engine;

#[cfg(test)]
mod tests_extra;
