//! 回归：SQLite 表设计器重建父表不得连带删子表数据。
//! 根因曾是 PRAGMA foreign_keys=OFF 写在 BEGIN 之后（事务内空操作），
//! 删父表时 ON DELETE CASCADE 把子行删掉；apply 执行器外包 BEGIN
//! 还会让脚本内层 BEGIN 直接报错。两条执行路径都覆盖。

use std::path::PathBuf;

use lm_db::designer::{apply_design_statements, build_alter_sql, fetch_table_design};
use lm_db::{ConnectionParams, DbDriver};
use lm_driver_sqlite::SqliteDriver;
use serde_json::json;

fn temp_db(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("lm-sqlite-rebuild-{tag}-{}-{n}.db", std::process::id()))
}

async fn child_rows(d: &SqliteDriver, p: &ConnectionParams) -> serde_json::Value {
    let r = d
        .execute(p, "SELECT code FROM child ORDER BY id")
        .await
        .unwrap();
    json!(r[0].rows)
}

#[tokio::test]
async fn rebuild_parent_keeps_child_rows_both_apply_paths() {
    let path = temp_db("fk");
    let p = ConnectionParams {
        database: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let d = SqliteDriver;
    d.execute(
        &p,
        "CREATE TABLE parent (id INTEGER PRIMARY KEY, amount DECIMAL(10,2)); \
         CREATE TABLE child (id INTEGER PRIMARY KEY, \
           parent_id INTEGER REFERENCES parent(id) ON DELETE CASCADE, code TEXT); \
         INSERT INTO parent VALUES (1, 9.5); \
         INSERT INTO child VALUES (1, 1, 'C001'), (2, 1, 'C002')",
    )
    .await
    .unwrap();

    // 路径一：apply 执行器（真实界面路径）
    let original = fetch_table_design(&d, &p, "sqlite", None, "parent")
        .await
        .unwrap();
    let mut design = original.clone();
    for column in &mut design.columns {
        if column.name == "amount" {
            column.length = Some("14,4".to_string());
        }
    }
    let preview = build_alter_sql("sqlite", &original, &design).unwrap();
    assert!(
        preview.statements.iter().any(|s| s.contains("DROP TABLE")),
        "应走重建脚本: {:?}",
        preview.statements
    );
    let report = apply_design_statements(&d, &p, "sqlite", &preview.statements, &[], |_, _| {}).await;
    assert_eq!(report.failed_index, None, "apply 失败: {:?}", report.outcomes);
    assert_eq!(child_rows(&d, &p).await, json!([["C001"], ["C002"]]));

    // 路径二：整段脚本一次 execute（联调程序路径，同一连接多语句）
    let original = fetch_table_design(&d, &p, "sqlite", None, "parent")
        .await
        .unwrap();
    let mut design = original.clone();
    for column in &mut design.columns {
        if column.name == "amount" {
            column.length = Some("18,6".to_string());
        }
    }
    let preview = build_alter_sql("sqlite", &original, &design).unwrap();
    d.execute(&p, &preview.statements.join(";\n")).await.unwrap();
    assert_eq!(child_rows(&d, &p).await, json!([["C001"], ["C002"]]));

    // foreign_keys 已恢复 ON：删父行应 CASCADE 删子行
    d.execute(&p, "DELETE FROM parent WHERE id = 1").await.unwrap();
    assert_eq!(child_rows(&d, &p).await, json!([]));

    lm_driver_sqlite::evict_cached_connection(&p);
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}
