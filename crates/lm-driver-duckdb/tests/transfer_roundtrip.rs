//! DuckDB 导入导出往返集成测试：建表插数据 -> 导出 csv/json/sql/ddl
//! -> 新表导入 csv/sql -> 校验一致（lm_db::transfer 引擎真实现）。

use std::path::PathBuf;

use lm_db::transfer::{
    export_ddl, export_query, export_table, import_csv, import_sql, ExportFormat,
};
use lm_db::{ConnectionParams, DbDriver};
use lm_driver_duckdb::DuckdbDriver;
use serde_json::json;

fn temp_db(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "lm-duckdb-transfer-{tag}-{}-{n}.duckdb",
        std::process::id()
    ))
}

fn cleanup(path: &PathBuf) {
    for suffix in ["", ".wal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

fn params(path: &PathBuf) -> ConnectionParams {
    ConnectionParams {
        database: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    }
}

const CREATE_USERS: &str = "CREATE TABLE users (id INTEGER PRIMARY KEY, name VARCHAR, \
    note VARCHAR, score DOUBLE, active BOOLEAN, code VARCHAR)";

async fn select_users(driver: &DuckdbDriver, p: &ConnectionParams, table: &str) -> Vec<Vec<serde_json::Value>> {
    driver
        .execute(
            p,
            &format!("SELECT id, name, note, score, active, code FROM {table} ORDER BY id"),
        )
        .await
        .unwrap()
        .remove(0)
        .rows
}

#[tokio::test]
async fn export_import_roundtrip() {
    let path = temp_db("roundtrip");
    let p = params(&path);
    let driver = DuckdbDriver;
    let schema = Some("main");

    driver
        .execute(
            &p,
            &format!(
                "{CREATE_USERS}; \
                 INSERT INTO users VALUES \
                 (1, '中文,名字', 'it''s \"quoted\"', 1.5, true, '007'), \
                 (2, '第二行', NULL, -0.25, false, '008'), \
                 (3, '', 'line1\nline2', 0.0, true, '123')"
            ),
        )
        .await
        .unwrap();
    let original = select_users(&driver, &p, "users").await;
    assert_eq!(original.len(), 3);
    assert_eq!(original[0][1], json!("中文,名字"));
    assert_eq!(original[1][2], serde_json::Value::Null);
    assert_eq!(original[0][5], json!("007"));

    // 导出 CSV / JSON / SQL / DDL
    let mut csv_buf: Vec<u8> = Vec::new();
    let rows = export_table(&driver, &p, schema, "users", ExportFormat::Csv, &mut csv_buf)
        .await
        .unwrap();
    assert_eq!(rows, 3);
    let csv = String::from_utf8(csv_buf).unwrap();
    assert!(csv.starts_with("id,name,note,score,active,code\r\n"), "{csv}");
    assert!(csv.contains("007"), "{csv}");

    let mut json_buf: Vec<u8> = Vec::new();
    export_table(&driver, &p, schema, "users", ExportFormat::Json, &mut json_buf)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&json_buf).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 3);
    assert_eq!(parsed[0]["name"], json!("中文,名字"));
    assert_eq!(parsed[1]["note"], serde_json::Value::Null);
    assert_eq!(parsed[0]["code"], json!("007"));

    let mut sql_buf: Vec<u8> = Vec::new();
    export_table(&driver, &p, schema, "users", ExportFormat::Sql, &mut sql_buf)
        .await
        .unwrap();
    let sql = String::from_utf8(sql_buf).unwrap();
    assert!(sql.contains("INSERT INTO"), "{sql}");
    assert!(sql.contains("'007'"), "{sql}");

    let mut ddl_buf: Vec<u8> = Vec::new();
    let tables = export_ddl(&driver, &p, schema, Some("users"), &mut ddl_buf)
        .await
        .unwrap();
    assert_eq!(tables, 1);
    let ddl = String::from_utf8(ddl_buf).unwrap();
    assert!(ddl.to_uppercase().contains("CREATE TABLE"), "{ddl}");
    assert!(ddl.contains("users"), "{ddl}");

    // 整库 DDL 枚举
    let mut all_buf: Vec<u8> = Vec::new();
    let tables = export_ddl(&driver, &p, schema, None, &mut all_buf)
        .await
        .unwrap();
    assert!(tables >= 1);

    // 查询导出
    let mut query_buf: Vec<u8> = Vec::new();
    let rows = export_query(
        &driver,
        &p,
        "SELECT id, name FROM users ORDER BY id",
        ExportFormat::Csv,
        &mut query_buf,
    )
    .await
    .unwrap();
    assert_eq!(rows, 3);
    assert!(String::from_utf8(query_buf).unwrap().starts_with("id,name\r\n"));

    // CSV 导入到新表（带表头）
    driver
        .execute(&p, &CREATE_USERS.replace("users", "users2"))
        .await
        .unwrap();
    let report = import_csv(&driver, &p, schema, "users2", &csv, true)
        .await
        .unwrap();
    assert_eq!(report.inserted, 3, "{report:?}");
    assert_eq!(report.failed, 0, "{report:?}");
    assert_eq!(select_users(&driver, &p, "users2").await, original);

    // CSV 导入无表头（列名取自表结构）
    driver
        .execute(&p, &CREATE_USERS.replace("users", "users3"))
        .await
        .unwrap();
    let body = csv.splitn(2, "\r\n").nth(1).unwrap();
    let report = import_csv(&driver, &p, schema, "users3", body, false)
        .await
        .unwrap();
    assert_eq!(report.inserted, 3, "{report:?}");
    assert_eq!(select_users(&driver, &p, "users3").await, original);

    // 删表后用 DDL + INSERT 的 SQL 导入恢复
    driver.execute(&p, "DROP TABLE users").await.unwrap();
    let restore = format!("{ddl}\n{sql}");
    let mut progress = Vec::new();
    let report = import_sql(&driver, &p, &restore, &mut |done, total| {
        progress.push((done, total))
    })
    .await
    .unwrap();
    assert_eq!(report.failed, 0, "{report:?}");
    assert!(report.succeeded >= 2, "{report:?}");
    assert_eq!(progress.last().map(|(d, _)| *d), Some(report.total as usize));
    assert_eq!(select_users(&driver, &p, "users").await, original);

    // SQL 导入错误收集不中断
    let report = import_sql(
        &driver,
        &p,
        "INSERT INTO users2 (id) VALUES (100); BAD SQL HERE; INSERT INTO users2 (id) VALUES (101);",
        &mut |_, _| {},
    )
    .await
    .unwrap();
    assert_eq!(report.total, 3);
    assert_eq!(report.succeeded, 2);
    assert_eq!(report.failed, 1);
    assert_eq!(report.errors[0].index, 2);

    cleanup(&path);
}
