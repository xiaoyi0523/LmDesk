//! PostgreSQL 线协议 mock 服务器测试：真跑 sqlx 的启动/简单查询/
//! 扩展查询（Parse/Bind/Describe/Execute，binary 结果格式），覆盖
//! 连接、元数据、分页、类型解码、会话与错误路径。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver, DbError, DbSession};
use lm_driver_postgres::PostgresDriver;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// 类型 OID
const OID_BOOL: u32 = 16;
const OID_BYTEA: u32 = 17;
const OID_CHAR: u32 = 18;
const OID_NAME: u32 = 19;
const OID_INT8: u32 = 20;
const OID_INT2: u32 = 21;
const OID_INT4: u32 = 23;
const OID_TEXT: u32 = 25;
const OID_OID: u32 = 26;
const OID_JSON: u32 = 114;
const OID_FLOAT4: u32 = 700;
const OID_FLOAT8: u32 = 701;
const OID_MONEY: u32 = 790;
const OID_CIDR: u32 = 650;
const OID_INET: u32 = 869;
const OID_BPCHAR: u32 = 1042;
const OID_VARCHAR: u32 = 1043;
const OID_DATE: u32 = 1082;
const OID_TIME: u32 = 1083;
const OID_TIMESTAMP: u32 = 1114;
const OID_TIMESTAMPTZ: u32 = 1184;
const OID_INTERVAL: u32 = 1186;
const OID_TIMETZ: u32 = 1266;
const OID_NUMERIC: u32 = 1700;
const OID_UUID: u32 = 2950;
const OID_JSONB: u32 = 3802;
const OID_BOOL_ARRAY: u32 = 1000;
const OID_INT2_ARRAY: u32 = 1005;
const OID_INT4_ARRAY: u32 = 1007;
const OID_INT8_ARRAY: u32 = 1016;
const OID_TEXT_ARRAY: u32 = 1009;
const OID_FLOAT4_ARRAY: u32 = 1021;
const OID_FLOAT8_ARRAY: u32 = 1022;
const OID_VARCHAR_ARRAY: u32 = 1015;

#[derive(Clone, Debug)]
enum Val {
    Bool(bool),
    Int(i64),
    Oid(u32),
    Char(i8),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
    Decimal(String),
    Uuid(String),
    Json(String),
    Date(String),
    Time(String),
    Timestamp(String),
    Inet(String, bool),
    Money(String),
    Interval,
    Array(Vec<Option<Val>>, u32),
}

#[derive(Clone)]
struct Col {
    name: String,
    oid: u32,
}

fn col(name: &str, oid: u32) -> Col {
    Col { name: name.into(), oid }
}
fn t(s: &str) -> Option<Val> {
    Some(Val::Text(s.into()))
}
fn i(v: i64) -> Option<Val> {
    Some(Val::Int(v))
}

enum Resp {
    Rows { cols: Vec<Col>, rows: Vec<Vec<Option<Val>>> },
    Ok(u64, &'static str),
    Err(String, String), // sqlstate, message
}

fn rows(cols: Vec<Col>, rows: Vec<Vec<Option<Val>>>) -> Resp {
    Resp::Rows { cols, rows }
}

fn respond(sql: &str, params: &[Option<String>]) -> Resp {
    let upper = sql.trim_start().to_ascii_uppercase();
    let param = |idx: usize| params.get(idx).cloned().flatten().unwrap_or_default();
    if sql.contains("bad_table") {
        return Resp::Err("42P01".into(), "relation \"bad_table\" does not exist".into());
    }
    if upper.starts_with("SELEC ") {
        return Resp::Err("42601".into(), "syntax error at or near \"SELEC\"".into());
    }
    if sql.contains("pg_backend_pid()") {
        return rows(vec![col("pg_backend_pid", OID_INT4)], vec![vec![i(4242)]]);
    }
    if sql.contains("pg_cancel_backend") {
        let accepted = param(0) != "9999";
        return rows(
            vec![col("pg_cancel_backend", OID_BOOL)],
            vec![vec![Some(Val::Bool(accepted))]],
        );
    }
    if sql.contains("information_schema.schemata") {
        return rows(
            vec![col("schema_name", OID_NAME)],
            vec![vec![t("public")], vec![t("analytics")], vec![t("empty_schema")]],
        );
    }
    if sql.contains("COUNT(c.column_name)") {
        return rows(
            vec![
                col("table_name", OID_NAME),
                col("table_type", OID_VARCHAR),
                col("count", OID_INT8),
            ],
            vec![
                vec![t("users"), t("BASE TABLE"), i(3)],
                vec![t("v_users"), t("VIEW"), i(2)],
                vec![t("empty_t"), t("BASE TABLE"), i(2)],
            ],
        );
    }
    if sql.contains("information_schema.tables") {
        return rows(
            vec![
                col("table_schema", OID_NAME),
                col("table_name", OID_NAME),
                col("table_type", OID_VARCHAR),
            ],
            vec![
                vec![t("public"), t("users"), t("BASE TABLE")],
                vec![t("public"), t("v_users"), t("VIEW")],
                vec![t("public"), t("empty_t"), t("BASE TABLE")],
                vec![t("ghost_schema"), t("orphan"), t("BASE TABLE")],
            ],
        );
    }
    if sql.contains("information_schema.columns") {
        if sql.contains("table_schema, table_name, column_name") {
            return rows(
                vec![
                    col("table_schema", OID_NAME),
                    col("table_name", OID_NAME),
                    col("column_name", OID_NAME),
                ],
                vec![
                    vec![t("public"), t("users"), t("id")],
                    vec![t("public"), t("users"), t("txt")],
                    vec![t("public"), t("v_users"), t("id")],
                    vec![t("public"), t("empty_t"), t("a")],
                    vec![t("public"), t("empty_t"), t("b")],
                    vec![t("public"), t("no_such"), t("x")],
                ],
            );
        }
        let table = param(1);
        let cols: Vec<&str> = match table.as_str() {
            "users" => vec!["id", "txt", "big"],
            "empty_t" => vec!["a", "b"],
            "ghost" => vec![],
            _ => vec!["id", "txt"],
        };
        return rows(
            vec![col("column_name", OID_NAME)],
            cols.into_iter().map(|n| vec![t(n)]).collect(),
        );
    }
    if upper.starts_with("SELECT COUNT(*) FROM") {
        let total = if sql.contains("empty_t") {
            0
        } else if sql.contains("ghost") {
            1
        } else {
            2
        };
        return rows(vec![col("count", OID_INT8)], vec![vec![i(total)]]);
    }
    if sql.contains("all_types") {
        return all_types_rows();
    }
    if upper.starts_with("SELECT * FROM") {
        if sql.contains("ghost") {
            return rows(vec![col("x", OID_INT4)], vec![vec![i(9)]]);
        }
        if sql.contains("empty_t") {
            return rows(vec![col("a", OID_INT4), col("b", OID_TEXT)], vec![]);
        }
        let limit: usize = param(0).parse().unwrap_or(50);
        let offset: usize = param(1).parse().unwrap_or(0);
        let all = vec![
            vec![i(1), t("hello"), i(-9000000000)],
            vec![i(2), t("world"), i(3)],
        ];
        return rows(
            vec![col("id", OID_INT4), col("txt", OID_TEXT), col("big", OID_INT8)],
            all.into_iter().skip(offset).take(limit).collect(),
        );
    }
    if sql.contains("nums") && upper.starts_with("SELECT") {
        return rows(
            vec![col("n", OID_INT4)],
            (1..=5).map(|n| vec![i(n)]).collect(),
        );
    }
    if upper.starts_with("SELECT 1") {
        return rows(vec![col("?column?", OID_INT4)], vec![vec![i(1)]]);
    }
    if upper.starts_with("SELECT") {
        return rows(
            vec![col("id", OID_INT4), col("txt", OID_TEXT)],
            vec![vec![i(1), t("hello")], vec![i(2), t("world")]],
        );
    }
    if upper.starts_with("INSERT") {
        return Resp::Ok(2, "INSERT");
    }
    if upper.starts_with("UPDATE") {
        return Resp::Ok(1, "UPDATE");
    }
    if upper.starts_with("DELETE") {
        return Resp::Ok(1, "DELETE");
    }
    Resp::Ok(0, "OK")
}

fn all_types_rows() -> Resp {
    let cols = vec![
        col("b", OID_BOOL),
        col("i2", OID_INT2),
        col("i4", OID_INT4),
        col("i8", OID_INT8),
        col("o", OID_OID),
        col("ch", OID_CHAR),
        col("f4", OID_FLOAT4),
        col("f8", OID_FLOAT8),
        col("num", OID_NUMERIC),
        col("money", OID_MONEY),
        col("txt", OID_TEXT),
        col("vc", OID_VARCHAR),
        col("bp", OID_BPCHAR),
        col("nm", OID_NAME),
        col("uid", OID_UUID),
        col("js", OID_JSON),
        col("jsb", OID_JSONB),
        col("dt", OID_DATE),
        col("tm", OID_TIME),
        col("tmtz", OID_TIMETZ),
        col("ts", OID_TIMESTAMP),
        col("tstz", OID_TIMESTAMPTZ),
        col("raw", OID_BYTEA),
        col("iarr", OID_INT4_ARRAY),
        col("i2arr", OID_INT2_ARRAY),
        col("i8arr", OID_INT8_ARRAY),
        col("tarr", OID_TEXT_ARRAY),
        col("vcarr", OID_VARCHAR_ARRAY),
        col("barr", OID_BOOL_ARRAY),
        col("f4arr", OID_FLOAT4_ARRAY),
        col("f8arr", OID_FLOAT8_ARRAY),
        col("ip", OID_INET),
        col("ip6", OID_INET),
        col("cidr", OID_CIDR),
        col("iv", OID_INTERVAL),
        col("nul", OID_INT4),
    ];
    let row = vec![
        Some(Val::Bool(true)),
        i(7),
        i(-70000),
        i(-9000000000),
        Some(Val::Oid(123)),
        Some(Val::Char(97)),
        Some(Val::Float(1.5)),
        Some(Val::Float(-2.25)),
        Some(Val::Decimal("123.45".into())),
        Some(Val::Money("12.34".into())),
        t("hello"),
        t("vc-text"),
        t("bp"),
        t("nm-text"),
        Some(Val::Uuid("123e4567-e89b-12d3-a456-426614174000".into())),
        Some(Val::Json("{\"k\": 1}".into())),
        Some(Val::Json("[1, 2]".into())),
        Some(Val::Date("2026-12-20".into())),
        Some(Val::Time("10:11:12.123456".into())),
        Some(Val::Time("10:11:12".into())),
        Some(Val::Timestamp("2026-12-20 10:11:12.123456".into())),
        Some(Val::Timestamp("2026-12-20 10:11:12".into())),
        Some(Val::Bytes(vec![0x00, 0xff, 0x10])),
        Some(Val::Array(vec![i(1), i(2), None], OID_INT4)),
        Some(Val::Array(vec![i(3), i(-4)], OID_INT2)),
        Some(Val::Array(vec![i(-9000000000)], OID_INT8)),
        Some(Val::Array(vec![t("a"), None, t("b")], OID_TEXT)),
        Some(Val::Array(vec![t("x")], OID_VARCHAR)),
        Some(Val::Array(
            vec![Some(Val::Bool(true)), Some(Val::Bool(false))],
            OID_BOOL,
        )),
        Some(Val::Array(vec![Some(Val::Float(1.5))], OID_FLOAT4)),
        Some(Val::Array(vec![Some(Val::Float(2.5)), None], OID_FLOAT8)),
        Some(Val::Inet("127.0.0.1".into(), false)),
        Some(Val::Inet("::1".into(), false)),
        Some(Val::Inet("10.0.0.0/8".into(), true)),
        Some(Val::Interval),
        None,
    ];
    rows(cols, vec![row])
}


// —— 以下为按主题拆分出的子模块 ——
#[path = "mock_server/codec.rs"]
mod codec;
#[allow(unused_imports)] use codec::*;
#[path = "mock_server/protocol.rs"]
mod protocol;
#[allow(unused_imports)] use protocol::*;
#[path = "mock_server/cases.rs"]
mod cases;
#[allow(unused_imports)] use cases::*;
