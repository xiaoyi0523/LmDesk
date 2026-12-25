//! 数据库抽象层：DbDriver trait、元数据树、表数据、查询结果统一模型。
//!
//! 各驱动 crate（lm-driver-*）实现 [`DbDriver`]，上层只依赖本 crate 的
//! 统一模型，不感知具体数据库的协议差异。

pub(crate) use serde::{Deserialize, Serialize};

/// 数据导入导出引擎（CSV/JSON/SQL 导出、DDL 导出、CSV/SQL 导入）。
pub mod transfer;

/// 结构/数据同步与 ER 图后端（结构拉取、差异对比、ER 编辑 SQL 生成）。
pub mod sync;

/// 表设计器后端（9 方言建表/改表 SQL 生成、结构回填、类型列表）。
pub mod designer;

/// 数据库工作台（路线图 DB01–DB15：任务中止/事务/筛选/草稿/
/// 备份恢复/参数化/XLSX/数据字典/迁移/执行计划/测试数据/批量编辑）。
pub mod workbench;

/// 连接高级配置解析（SSH 隧道/代理/SSL/参数表/超时统一口径）。
pub mod conn_config;

/// 代理本地转发（HTTP CONNECT / SOCKS5）。
pub mod transport;

/// 系统 Git 白名单封装（status/diff/add/commit/log/branch/checkout/
/// push/pull/init），供可版本化模型目录使用。
pub mod git_ops;

/// SQL 文件递归扫描与回写（保存前备份 `.bak-lmdesk`）。
pub mod sql_files;

pub use conn_config::{ProxyConfig, ProxyMode, SslConfig, SslVerify};

// 按功能拆分的子模块（单文件 ≤1000 行规范）；公开 API 经此处原样再导出，路径不变。
mod model;
mod paging;
mod cache;
mod tree;
mod driver;
mod sql_text;
mod inspect;
mod dialect;
mod format_sql;
mod encoding;

pub use model::*;
pub use paging::*;
pub use cache::*;
pub use tree::*;
pub use driver::*;
pub use sql_text::*;
pub use inspect::*;
pub use dialect::*;
pub use format_sql::format_sql;
pub use encoding::*;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_extra;
