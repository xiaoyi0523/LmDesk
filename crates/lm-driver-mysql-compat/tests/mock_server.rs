//! Doris/StarRocks 共享驱动的 MySQL 协议 mock 服务器测试：文本协议
//! raw_sql 全路径（连接、元数据、分页、类型解码、会话与错误路径）。
//! 无真 FE 时以此覆盖；真机语义仍以 live 测试为准。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver, DbError, DbSession};
use lm_driver_mysql_compat::{MysqlCompatConfig, MysqlCompatDriver};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// 列类型码（MYSQL_TYPE_*）
const T_DECIMAL: u8 = 0;
const T_TINY: u8 = 1;
const T_SHORT: u8 = 2;
const T_LONG: u8 = 3;
const T_FLOAT: u8 = 4;
const T_DOUBLE: u8 = 5;
const T_NULL: u8 = 6;
const T_TIMESTAMP: u8 = 7;
const T_LONGLONG: u8 = 8;
const T_INT24: u8 = 9;
const T_DATE: u8 = 10;
const T_TIME: u8 = 11;
const T_DATETIME: u8 = 12;
const T_YEAR: u8 = 13;
const T_VARCHAR: u8 = 15;
const T_BIT: u8 = 16;
const T_JSON: u8 = 245;
const T_NEWDECIMAL: u8 = 246;
const T_ENUM: u8 = 247;
const T_SET: u8 = 248;
const T_TINY_BLOB: u8 = 249;
const T_BLOB: u8 = 252;
const T_VAR_STRING: u8 = 253;
const T_STRING: u8 = 254;
const T_GEOMETRY: u8 = 255;

const F_UNSIGNED: u16 = 32;
const F_BINARY: u16 = 128;

#[derive(Clone)]
struct Col {
    name: String,
    ty: u8,
    flags: u16,
    max_size: u32,
}

fn col(name: &str, ty: u8) -> Col {
    Col { name: name.into(), ty, flags: 0, max_size: 255 }
}
fn colf(name: &str, ty: u8, flags: u16) -> Col {
    Col { name: name.into(), ty, flags, max_size: 255 }
}
fn colb(name: &str) -> Col {
    // TINYINT(1) -> BOOLEAN
    Col { name: name.into(), ty: T_TINY, flags: 0, max_size: 1 }
}

type Cell = Option<Vec<u8>>;
fn c(s: &str) -> Cell {
    Some(s.as_bytes().to_vec())
}
fn cb(b: &[u8]) -> Cell {
    Some(b.to_vec())
}

enum Resp {
    Rows { cols: Vec<Col>, rows: Vec<Vec<Cell>> },
    Ok(u64),
    Err(u16, String),
}

fn rows(cols: Vec<Col>, rows: Vec<Vec<Cell>>) -> Resp {
    Resp::Rows { cols, rows }
}

/// 按 SQL（+ 绑定参数文本）决定响应。prepare 与 execute 共用：
/// prepare 时 params 为空，只取列定义；execute 时按 params 选行。
fn respond(sql: &str, params: &[Option<String>]) -> Resp {
    let upper = sql.trim_start().to_ascii_uppercase();
    let param = |i: usize| params.get(i).cloned().flatten().unwrap_or_default();
    if upper.starts_with("KILL") && sql.contains("9999") {
        return Resp::Err(1094, "Unknown thread id: 9999".into());
    }
    if upper.starts_with("SET ") || upper.starts_with("KILL") {
        return Resp::Ok(0);
    }
    if sql.contains("@@autocommit") {
        return rows(vec![col("@@autocommit", T_LONGLONG)], vec![vec![c("1")]]);
    }
    if sql.contains("DATABASE()") {
        return rows(vec![col("DATABASE()", T_VAR_STRING)], vec![vec![c("app")]]);
    }
    if sql.contains("bad_table") {
        return Resp::Err(1146, "Table 'app.bad_table' doesn't exist".into());
    }
    if upper.starts_with("SELEC ") || upper == "SELEC" {
        return Resp::Err(1064, "You have an error in your SQL syntax".into());
    }
    if sql.contains("CONNECTION_ID()") {
        return rows(vec![colf("CONNECTION_ID()", T_LONGLONG, F_UNSIGNED)], vec![vec![c("4242")]]);
    }
    if sql.contains("information_schema.SCHEMATA") {
        return rows(
            vec![col("SCHEMA_NAME", T_VAR_STRING)],
            vec![vec![c("app")], vec![c("empty_db")]],
        );
    }
    if sql.contains("COUNT(c.COLUMN_NAME)") {
        // list_tables
        return rows(
            vec![
                col("TABLE_NAME", T_VAR_STRING),
                col("TABLE_TYPE", T_VAR_STRING),
                col("COUNT(c.COLUMN_NAME)", T_LONGLONG),
                col("TABLE_COMMENT", T_VAR_STRING),
            ],
            vec![
                vec![c("users"), c("BASE TABLE"), c("3"), c("用户表")],
                vec![c("v_users"), c("VIEW"), c("2"), None],
                vec![c("empty_t"), c("BASE TABLE"), c("2"), c("")],
            ],
        );
    }
    if sql.contains("CAST(t.TABLE_NAME") {
        // compat list_tables：带统计列优先；nostats_db 模拟缺列版本报错走回退
        if sql.contains("TABLE_ROWS") && sql.contains("nostats_db") {
            return Resp::Err(1054, "Unknown column 'TABLE_ROWS'".into());
        }
        if sql.contains("TABLE_ROWS") {
            return rows(
                vec![
                    col("TABLE_NAME", T_VAR_STRING),
                    col("TABLE_TYPE", T_VAR_STRING),
                    col("COUNT(*)", T_LONGLONG),
                    col("TABLE_COMMENT", T_VAR_STRING),
                    col("TABLE_ROWS", T_VAR_STRING),
                    col("DATA_LENGTH", T_VAR_STRING),
                    col("INDEX_LENGTH", T_VAR_STRING),
                    col("AUTO_INCREMENT", T_VAR_STRING),
                    col("ENGINE", T_VAR_STRING),
                    col("TABLE_COLLATION", T_VAR_STRING),
                    col("UPDATE_TIME", T_VAR_STRING),
                    col("CREATE_TIME", T_VAR_STRING),
                ],
                vec![
                    vec![c("users"), c("BASE TABLE"), c("3"), c("用户表"), c("128450"), c("50528256"), c("132120576"), None, c("OLAP"), None, c("2026-12-20 09:12:00"), c("2025-08-14 10:20:00")],
                    vec![c("v_users"), c("VIEW"), c("2"), None, None, None, None, None, None, None, None, None],
                    vec![c("empty_t"), c("BASE TABLE"), c("2"), c(""), c("0"), c("0"), c("0"), None, c("OLAP"), None, None, c("2025-08-14 10:18:00")],
                ],
            );
        }
        return rows(
            vec![
                col("TABLE_NAME", T_VAR_STRING),
                col("TABLE_TYPE", T_VAR_STRING),
                col("COUNT(*)", T_LONGLONG),
            ],
            vec![
                vec![c("users"), c("BASE TABLE"), c("3")],
                vec![c("v_users"), c("VIEW"), c("2")],
                vec![c("empty_t"), c("BASE TABLE"), c("2")],
            ],
        );
    }
    if sql.contains("information_schema.TABLES") {
        // metadata_tree（含统计列；视图全 NULL）
        let row = |schema: &str, name: &str, ty: &str, r: Option<&str>| {
            let mut v = vec![c(schema), c(name), c(ty)];
            match r {
                Some(x) => v.extend([c(x), c("50528256"), c("132120576"), None, c("OLAP"), None, c("2026-12-20 09:12:00"), c("2025-08-14 10:20:00")]),
                None => v.extend([None, None, None, None, None, None, None, None]),
            }
            v
        };
        return rows(
            vec![
                col("TABLE_SCHEMA", T_VAR_STRING),
                col("TABLE_NAME", T_VAR_STRING),
                col("TABLE_TYPE", T_VAR_STRING),
                col("TABLE_ROWS", T_VAR_STRING),
                col("DATA_LENGTH", T_VAR_STRING),
                col("INDEX_LENGTH", T_VAR_STRING),
                col("AUTO_INCREMENT", T_VAR_STRING),
                col("ENGINE", T_VAR_STRING),
                col("TABLE_COLLATION", T_VAR_STRING),
                col("UPDATE_TIME", T_VAR_STRING),
                col("CREATE_TIME", T_VAR_STRING),
            ],
            vec![
                row("app", "users", "BASE TABLE", Some("128450")),
                row("app", "v_users", "VIEW", None),
                row("app", "empty_t", "BASE TABLE", Some("0")),
                row("ghost_db", "orphan", "BASE TABLE", Some("1")),
            ],
        );
    }
    if sql.contains("information_schema.COLUMNS") {
        if sql.contains("CAST(TABLE_SCHEMA") {
            // metadata_tree 三列
            return rows(
                vec![
                    col("TABLE_SCHEMA", T_VAR_STRING),
                    col("TABLE_NAME", T_VAR_STRING),
                    col("COLUMN_NAME", T_VAR_STRING),
                ],
                vec![
                    vec![c("app"), c("users"), c("id")],
                    vec![c("app"), c("users"), c("txt")],
                    vec![c("app"), c("v_users"), c("id")],
                    vec![c("app"), c("empty_t"), c("a")],
                    vec![c("app"), c("empty_t"), c("b")],
                    vec![c("app"), c("no_such"), c("x")],
                ],
            );
        }
        // list_columns / table_page 列名（compat 内联字面量，mysql 绑定参数）
        let table = if param(1).is_empty() {
            sql.split("TABLE_NAME = '")
                .nth(1)
                .and_then(|rest| rest.split('\'').next())
                .unwrap_or_default()
                .to_string()
        } else {
            param(1)
        };
        let cols: Vec<&str> = match table.as_str() {
            "users" => vec!["id", "txt", "big"],
            "empty_t" => vec!["a", "b"],
            "ghost" => vec![],
            _ => vec!["id", "txt"],
        };
        if sql.contains("COLUMN_TYPE") {
            // compat list_columns：列名 + 类型（comment）
            return rows(
                vec![col("COLUMN_NAME", T_VAR_STRING), col("COLUMN_TYPE", T_VAR_STRING)],
                cols.into_iter()
                    .map(|n| vec![c(n), c("bigint")])
                    .collect(),
            );
        }
        return rows(
            vec![col("COLUMN_NAME", T_VAR_STRING)],
            cols.into_iter().map(|n| vec![c(n)]).collect(),
        );
    }
    if upper.starts_with("SELECT COUNT(*) FROM") {
        let total = if sql.contains("empty_t") {
            "0"
        } else if sql.contains("ghost") {
            "1"
        } else {
            "2"
        };
        return rows(vec![col("COUNT(*)", T_LONGLONG)], vec![vec![c(total)]]);
    }
    if sql.contains("all_types") {
        return all_types_rows();
    }
    if upper.starts_with("SELECT * FROM") {
        if sql.contains("ghost") {
            return rows(vec![col("x", T_LONG)], vec![vec![c("9")]]);
        }
        if sql.contains("empty_t") {
            return rows(
                vec![col("a", T_LONG), col("b", T_VAR_STRING)],
                vec![],
            );
        }
        // users 分页：绑定参数或内联 LIMIT/OFFSET 决定切片
        let inline = |marker: &str| -> Option<usize> {
            let start = sql.find(marker)? + marker.len();
            sql[start..]
                .chars()
                .take_while(|ch| ch.is_ascii_digit())
                .collect::<String>()
                .parse()
                .ok()
        };
        let limit: usize = param(0).parse().ok().or_else(|| inline("LIMIT ")).unwrap_or(50);
        let offset: usize = param(1).parse().ok().or_else(|| inline("OFFSET ")).unwrap_or(0);
        let all = vec![
            vec![c("1"), c("hello"), c("-9000000000")],
            vec![c("2"), c("world"), c("3")],
        ];
        let page: Vec<_> = all.into_iter().skip(offset).take(limit).collect();
        return rows(
            vec![col("id", T_LONG), col("txt", T_VAR_STRING), col("big", T_LONGLONG)],
            page,
        );
    }
    if sql.contains("FROM nums") || sql.contains("nums") && upper.starts_with("SELECT") {
        return rows(
            vec![col("n", T_LONG)],
            (1..=5).map(|n| vec![c(&n.to_string())]).collect(),
        );
    }
    if upper.starts_with("SELECT 1") {
        return rows(vec![col("1", T_LONG)], vec![vec![c("1")]]);
    }
    if upper.starts_with("SELECT") {
        return rows(
            vec![col("id", T_LONG), col("txt", T_VAR_STRING)],
            vec![vec![c("1"), c("hello")], vec![c("2"), c("world")]],
        );
    }
    if upper.starts_with("INSERT") {
        return Resp::Ok(2);
    }
    if upper.starts_with("UPDATE") || upper.starts_with("DELETE") {
        return Resp::Ok(1);
    }
    // CREATE/DROP/BEGIN/COMMIT/ROLLBACK/USE 等
    Resp::Ok(0)
}

fn all_types_rows() -> Resp {
    let cols = vec![
        colb("b"),
        col("tiny", T_TINY),
        colf("utiny", T_TINY, F_UNSIGNED),
        col("small", T_SHORT),
        colf("usmall", T_SHORT, F_UNSIGNED),
        col("i", T_LONG),
        colf("ui", T_LONG, F_UNSIGNED),
        col("med", T_INT24),
        col("big", T_LONGLONG),
        colf("ubig", T_LONGLONG, F_UNSIGNED),
        col("huge", T_LONGLONG),
        colf("uhuge", T_LONGLONG, F_UNSIGNED),
        col("f", T_FLOAT),
        col("d", T_DOUBLE),
        col("nan_d", T_DOUBLE),
        col("decv", T_NEWDECIMAL),
        col("dec_old", T_DECIMAL),
        col("txt", T_VAR_STRING),
        col("ch", T_STRING),
        colf("bin", T_VAR_STRING, F_BINARY),
        col("vc", T_VARCHAR),
        col("js", T_JSON),
        col("dt", T_DATETIME),
        col("ts", T_TIMESTAMP),
        col("dte", T_DATE),
        col("tm", T_TIME),
        col("tm2", T_TIME),
        colf("bl", T_BLOB, F_BINARY),
        colf("bl2", T_BLOB, F_BINARY),
        col("longtxt", T_BLOB),
        colf("tinybl", T_TINY_BLOB, F_BINARY),
        col("yr", T_YEAR),
        col("en", T_ENUM),
        col("st", T_SET),
        col("bitv", T_BIT),
        col("geo", T_GEOMETRY),
        col("nul", T_LONG),
        col("nullty", T_NULL),
    ];
    let row = vec![
        c("1"),
        c("-7"),
        c("250"),
        c("-300"),
        c("60000"),
        c("-70000"),
        c("4000000000"),
        c("8388607"),
        c("-9000000000"),
        c("18000000000000000000"),
        c("9007199254740993"),
        c("9007199254740993"),
        c("1.5"),
        c("-2.25"),
        c("NaN"),
        c("123.45"),
        c("-0.50"),
        c("hello"),
        c("abc"),
        cb(&[0x00, 0xff, 0x10]),
        c("vc-text"),
        c("{\"k\": 1}"),
        c("2026-12-20 10:11:12.123456"),
        c("2026-12-20 10:11:12"),
        c("2026-12-20"),
        c("25:00:00"),
        c("-01:02:03.500000"),
        c("blob-text"),
        cb(&[0x00, 0xff]),
        c("long text"),
        cb(&[0x61, 0x62]),
        c("2026"),
        c("b"),
        c("x,y"),
        cb(&[0x05]),
        cb(&[0xff, 0x00]),
        None,
        None,
    ];
    rows(cols, vec![row])
}


// —— 以下为按主题拆分出的子模块 ——
#[path = "mock_server/protocol.rs"]
mod protocol;
#[allow(unused_imports)] use protocol::*;
#[path = "mock_server/cases.rs"]
mod cases;
#[allow(unused_imports)] use cases::*;
