//! 数据库工作台（路线图 DB01–DB15）：查询任务与中止、事务、服务端
//! 筛选排序、多查询标签与多结果集、草稿、业务库备份恢复、参数化
//! 模板、XLSX 导入导出、数据字典、跨库迁移、执行计划、测试数据、
//! 表格批量编辑。
//!
//! 本模块以纯逻辑 + 经 [`DbDriver`]/[`DbSession`] 执行的引擎为主，
//! 命令层（src-tauri `commands/db/workbench*.rs`）负责状态持有与
//! 文件落盘，前端 `DbWorkbench.vue` 负责交互。连接库恢复向导
//! （DB08）在命令层实现（涉及连接库文件替换与状态重开）。

pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use serde_json::Value;

pub(crate) use crate::sync::{ColumnSchema, TableSchema};
pub(crate) use crate::{
    canonical_kind, display_kind, qualified_name, quote_ident, split_sql_statements,
    DbError, IdentQuote, QueryResult, Result,
};

mod backup;
mod batchedit;
mod dictionary;
mod draft;
mod explain;
mod filter;
mod inflate;
mod migrate;
mod params;
mod session;
mod task;
mod testdata;
mod xlsx;

pub use backup::*;
pub use batchedit::*;
pub use dictionary::*;
pub use draft::*;
pub use explain::*;
pub use filter::*;
pub use migrate::*;
pub use params::*;
pub use session::*;
pub use task::*;
pub use testdata::*;
pub use xlsx::*;

/// 工作台支持的 SQL 方言（路线图第一批：MySQL/PostgreSQL/SQLite，
/// 其余 SQL 驱动按同族语法尽力支持并在各功能处标注）。
pub fn workbench_kind(kind: &str) -> Result<&'static str> {
    canonical_kind(kind).ok_or_else(|| {
        DbError::Unsupported(format!("{} 不是 SQL 数据库连接", display_kind(kind)))
    })
}

/// 方言标识符引用风格。
pub(crate) fn quote_style(canonical: &str) -> IdentQuote {
    // 完整方言表（审计第 11 条）：CH/TD 反引号、Cassandra 双引号保大小写
    crate::quote_style_for(canonical)
}

/// 按方言引用字符串字面量（MySQL 反斜杠双写，其余单引号双写）。
pub(crate) fn str_literal(canonical: &str, value: &str) -> String {
    crate::sql_literal(canonical, value)
}

/// JSON 值 -> SQL 字面量（拼语句用；标识符另走 quote_ident）。
/// 字符串按方言转义，数字原样（非有限浮点拒绝），布尔按方言
/// （MySQL/SQLite 用 1/0，PostgreSQL 用 TRUE/FALSE），
/// 对象/数组序列化为 JSON 文本字面量。
pub fn value_literal(canonical: &str, value: &Value) -> Result<String> {
    // DB-05：大整数标签写回裸十进制
    if let Some(text) = crate::bigint_text(value) {
        return Ok(text.to_string());
    }
    Ok(match value {
        Value::Null => "NULL".to_string(),
        Value::Bool(b) => match canonical {
            "postgres" | "duckdb" => {
                if *b {
                    "TRUE".into()
                } else {
                    "FALSE".into()
                }
            }
            _ => {
                if *b {
                    "1".into()
                } else {
                    "0".into()
                }
            }
        },
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                if !f.is_finite() {
                    return Err(DbError::Query("数值不是有限数，无法生成 SQL 字面量".into()));
                }
                // 整数外观浮点补 .0，避免目标列为浮点时被当整数截断语义
                let s = format!("{f}");
                s
            } else {
                n.to_string()
            }
        }
        Value::String(s) => str_literal(canonical, s),
        Value::Array(_) | Value::Object(_) => {
            str_literal(canonical, &serde_json::to_string(value)?)
        }
    })
}

/// FNV-1a 64 位校验和（备份清单/迁移核对用，标注算法不冒充加密哈希）。
pub fn fnv1a_hex(data: &[u8]) -> String {
    let mut h = Fnv1a::new();
    h.update(data);
    h.hex()
}

/// 增量 FNV-1a（P05）：备份边写边算，不聚合整文件。
#[derive(Debug, Clone)]
pub struct Fnv1a { hash: u64 }
impl Default for Fnv1a { fn default() -> Self { Self::new() } }
impl Fnv1a {
    pub fn new() -> Self { Self { hash: 0xcbf2_9ce4_8422_2325 } }
    pub fn update(&mut self, data: &[u8]) {
        for byte in data {
            self.hash ^= u64::from(*byte);
            self.hash = self.hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    pub fn hex(&self) -> String { format!("fnv1a64:{:016x}", self.hash) }
}

/// 当前 Unix 秒（草稿/备份时间戳）。
pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests_common;
#[cfg(test)]
mod tests_data;
#[cfg(test)]
mod tests_extra;
