//! 导入导出真服务器联调：MySQL 与 PostgreSQL 各建测试表（含中文/引号/
//! NULL/浮点/前导零编码），导出 csv/json/sql/ddl，删表后 SQL 导入恢复、
//! CSV 导入新表，校验行数与内容一致，最后清理测试表。
//! 连接参数走 env：LM_MYSQL_PW / LM_PG_PW，端口默认走 SSH 隧道本地端口
//! （13306/15432），可用 LM_MYSQL_PORT / LM_PG_PORT 覆盖。
//! 用法：cp tools/transfer_test.rs src-tauri/examples/ &&
//!       cargo run -p lmdesk-app --example transfer_test

use lm_db::transfer::{export_ddl, export_query, export_table, import_csv, import_sql, ExportFormat};
use lm_db::{ConnectionParams, DbDriver};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};

static PASS: AtomicUsize = AtomicUsize::new(0);
static FAIL: AtomicUsize = AtomicUsize::new(0);

fn report(name: &str, r: Result<String, String>) {
    match r {
        Ok(msg) => {
            PASS.fetch_add(1, Ordering::SeqCst);
            println!("[PASS] {name}: {msg}");
        }
        Err(e) => {
            FAIL.fetch_add(1, Ordering::SeqCst);
            println!("[FAIL] {name}: {e}");
        }
    }
}

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}
fn port(k: &str, d: u16) -> u16 {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}
fn params(port: u16, user: &str, pw: &str, db: &str) -> ConnectionParams {
    ConnectionParams {
        asset_id: None,
        host: Some("127.0.0.1".into()),
        port: Some(port),
        username: Some(user.into()),
        password: Some(pw.into()),
        database: Some(db.into()),
        extra: Value::Null,
        pool_size: None,
    }
}

fn check(cond: bool, msg: String) -> Result<String, String> {
    if cond {
        Ok(msg)
    } else {
        Err(msg)
    }
}

async fn select_all(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    table: &str,
) -> Result<Vec<Vec<Value>>, String> {
    let mut results = driver
        .execute(
            p,
            &format!("SELECT id, name, note, val, flag, code FROM {table} ORDER BY id"),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(results.remove(0).rows)
}

/// 内容比对：flag 在 MySQL 是 tinyint 1/0、PG 是布尔，统一归一化后比。
fn normalize(rows: &[Vec<Value>]) -> Vec<Vec<Value>> {
    rows.iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .map(|(i, v)| {
                    if i == 4 {
                        match v {
                            Value::Bool(b) => json!(*b),
                            Value::Number(n) => json!(n.as_i64().unwrap_or(0) != 0),
                            other => other.clone(),
                        }
                    } else {
                        v.clone()
                    }
                })
                .collect()
        })
        .collect()
}

async fn transfer_suite(driver: &dyn DbDriver, p: &ConnectionParams, schema: &str, label: &str) {
    let double_type = if driver.kind() == "postgres" {
        "DOUBLE PRECISION"
    } else {
        "DOUBLE"
    };
    let create = |table: &str| {
        format!(
            "CREATE TABLE {table} (id INT PRIMARY KEY, name VARCHAR(100), note TEXT, \
             val {double_type}, flag BOOLEAN, code VARCHAR(20))"
        )
    };

    let setup = format!(
        "DROP TABLE IF EXISTS lm_transfer_t; DROP TABLE IF EXISTS lm_transfer_t2; \
         {}; \
         INSERT INTO lm_transfer_t VALUES \
         (1, '中文,名字', 'it''s \"quoted\"', 1.5, true, '007'), \
         (2, '第二行', NULL, -0.25, false, '008'), \
         (3, '', 'line1\nline2', 0.0, true, '123')",
        create("lm_transfer_t")
    );
    report(
        &format!("{label} 建表插入"),
        driver
            .execute(p, &setup)
            .await
            .map(|r| format!("{} 条结果", r.len()))
            .map_err(|e| e.to_string()),
    );

    let original = match select_all(driver, p, "lm_transfer_t").await {
        Ok(rows) => rows,
        Err(e) => {
            report(&format!("{label} 原始数据读取"), Err(e));
            return;
        }
    };
    report(
        &format!("{label} 原始数据"),
        check(
            original.len() == 3 && original[0][5] == json!("007"),
            format!("{} 行 code={:?}", original.len(), original[0][5]),
        ),
    );

    // 导出 csv / json / sql / ddl
    let mut csv_buf: Vec<u8> = Vec::new();
    let csv_rows = export_table(
        driver,
        p,
        Some(schema),
        "lm_transfer_t",
        ExportFormat::Csv,
        &mut csv_buf,
    )
    .await;
    let csv = String::from_utf8_lossy(&csv_buf).into_owned();
    report(
        &format!("{label} 导出 CSV"),
        csv_rows
            .map_err(|e| e.to_string())
            .and_then(|n| {
                check(
                    n == 3 && csv.starts_with("id,name,note,val,flag,code"),
                    format!("{n} 行 {} 字节", csv.len()),
                )
            }),
    );

    let mut json_buf: Vec<u8> = Vec::new();
    let json_res = export_table(
        driver,
        p,
        Some(schema),
        "lm_transfer_t",
        ExportFormat::Json,
        &mut json_buf,
    )
    .await;
    report(
        &format!("{label} 导出 JSON"),
        json_res.map_err(|e| e.to_string()).and_then(|n| {
            let parsed: Value = serde_json::from_slice(&json_buf)
                .map_err(|e| format!("JSON 解析失败: {e}"))?;
            check(
                n == 3
                    && parsed[0]["name"] == json!("中文,名字")
                    && parsed[1]["note"].is_null(),
                format!("{n} 行 {} 字节", json_buf.len()),
            )
        }),
    );

    let mut sql_buf: Vec<u8> = Vec::new();
    let sql_res = export_table(
        driver,
        p,
        Some(schema),
        "lm_transfer_t",
        ExportFormat::Sql,
        &mut sql_buf,
    )
    .await;
    let sql = String::from_utf8_lossy(&sql_buf).into_owned();
    report(
        &format!("{label} 导出 SQL"),
        sql_res.map_err(|e| e.to_string()).and_then(|n| {
            check(
                n == 3 && sql.contains("INSERT INTO") && sql.contains("'007'"),
                format!("{n} 行: {}", sql.lines().next().unwrap_or_default()),
            )
        }),
    );

    let mut ddl_buf: Vec<u8> = Vec::new();
    let ddl_res = export_ddl(driver, p, Some(schema), Some("lm_transfer_t"), &mut ddl_buf).await;
    let ddl = String::from_utf8_lossy(&ddl_buf).into_owned();
    report(
        &format!("{label} 导出 DDL 单表"),
        ddl_res.map_err(|e| e.to_string()).and_then(|n| {
            check(
                n == 1 && ddl.to_uppercase().contains("CREATE TABLE"),
                format!("{n} 表 {} 字节", ddl.len()),
            )
        }),
    );

    // 查询导出
    let mut query_buf: Vec<u8> = Vec::new();
    let query_res = export_query(
        driver,
        p,
        "SELECT id, name FROM lm_transfer_t ORDER BY id",
        ExportFormat::Csv,
        &mut query_buf,
    )
    .await;
    report(
        &format!("{label} 导出查询 CSV"),
        query_res.map_err(|e| e.to_string()).and_then(|n| {
            check(n == 3, format!("{n} 行"))
        }),
    );

    // CSV 导入到新表
    let _ = driver.execute(p, &create("lm_transfer_t2")).await;
    let csv_import = import_csv(driver, p, Some(schema), "lm_transfer_t2", &csv, true).await;
    report(
        &format!("{label} CSV 导入新表"),
        csv_import.map_err(|e| e.to_string()).and_then(|r| {
            check(
                r.inserted == 3 && r.failed == 0,
                format!("inserted={} failed={} errors={:?}", r.inserted, r.failed, r.errors),
            )
        }),
    );
    match select_all(driver, p, "lm_transfer_t2").await {
        Ok(rows) => report(
            &format!("{label} CSV 导入内容一致"),
            check(
                normalize(&rows) == normalize(&original),
                format!("{} 行与原表比对", rows.len()),
            ),
        ),
        Err(e) => report(&format!("{label} CSV 导入内容一致"), Err(e)),
    }

    // 删表后 SQL 导入（DDL + INSERT）恢复
    let _ = driver.execute(p, "DROP TABLE lm_transfer_t").await;
    let restore = format!("{ddl}\n{sql}");
    let mut progress_last = (0usize, 0usize);
    let sql_import = import_sql(driver, p, &restore, &mut |done, total| {
        progress_last = (done, total);
    })
    .await;
    report(
        &format!("{label} SQL 导入恢复"),
        sql_import.map_err(|e| e.to_string()).and_then(|r| {
            check(
                r.failed == 0 && r.succeeded >= 2,
                format!(
                    "total={} succeeded={} failed={} progress={progress_last:?} errors={:?}",
                    r.total, r.succeeded, r.failed, r.errors
                ),
            )
        }),
    );
    match select_all(driver, p, "lm_transfer_t").await {
        Ok(rows) => report(
            &format!("{label} SQL 恢复内容一致"),
            check(
                normalize(&rows) == normalize(&original),
                format!("{} 行与原表比对", rows.len()),
            ),
        ),
        Err(e) => report(&format!("{label} SQL 恢复内容一致"), Err(e)),
    }

    // 整库 DDL 枚举（schema 过滤）
    let mut all_buf: Vec<u8> = Vec::new();
    let all_res = export_ddl(driver, p, Some(schema), None, &mut all_buf).await;
    report(
        &format!("{label} 导出 DDL 整库"),
        all_res.map_err(|e| e.to_string()).and_then(|n| {
            let text = String::from_utf8_lossy(&all_buf);
            check(
                n >= 2 && text.contains("lm_transfer_t2"),
                format!("{n} 表 {} 字节", all_buf.len()),
            )
        }),
    );

    // 清理
    report(
        &format!("{label} 清理 DROP"),
        driver
            .execute(
                p,
                "DROP TABLE IF EXISTS lm_transfer_t; DROP TABLE IF EXISTS lm_transfer_t2",
            )
            .await
            .map(|_| "ok".into())
            .map_err(|e| e.to_string()),
    );
}

#[tokio::main]
async fn main() {
    let p = params(port("LM_MYSQL_PORT", 13306), "lmtest", &env("LM_MYSQL_PW"), "lmtest");
    transfer_suite(&lm_driver_mysql::MysqlDriver, &p, "lmtest", "MySQL").await;

    let p = params(port("LM_PG_PORT", 15432), "lmtest", &env("LM_PG_PW"), "lmtest");
    transfer_suite(&lm_driver_postgres::PostgresDriver, &p, "public", "PostgreSQL").await;

    println!(
        "\n=== 汇总 PASS={} FAIL={} ===",
        PASS.load(Ordering::SeqCst),
        FAIL.load(Ordering::SeqCst)
    );
    if FAIL.load(Ordering::SeqCst) > 0 {
        std::process::exit(1);
    }
}
