//! 回归：DuckDB 表设计器迁移切换（加外键）不得因索引名冲突失败、
//! 不得留 __lmdesk_new 残表。根因曾是建新表时用原索引名建索引，
//! 而 DuckDB 索引名 schema 内唯一、旧表索引还在。

use std::path::PathBuf;

use lm_db::designer::{
    apply_design_statements, build_alter_sql, fetch_table_design, DesignColumn, DesignForeignKey,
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
        "lm-duckdb-migration-{tag}-{}-{n}.duckdb",
        std::process::id()
    ))
}

async fn table_names(d: &DuckdbDriver, p: &ConnectionParams) -> Vec<String> {
    let r = d
        .execute(
            p,
            "SELECT table_name FROM information_schema.tables \
             WHERE table_schema = 'main' ORDER BY table_name",
        )
        .await
        .unwrap();
    r[0].rows
        .iter()
        .filter_map(|row| row[0].as_str().map(str::to_string))
        .collect()
}

#[tokio::test]
async fn migration_with_existing_index_succeeds_and_cleans_residual() {
    let path = temp_db("idx");
    let p = ConnectionParams {
        database: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let d = DuckdbDriver;
    d.execute(
        &p,
        "CREATE TABLE parent (id BIGINT PRIMARY KEY, name VARCHAR); \
         CREATE TABLE child (id BIGINT PRIMARY KEY, \
           parent_id BIGINT REFERENCES parent(id), code VARCHAR); \
         CREATE UNIQUE INDEX idx_child_code ON child(code); \
         INSERT INTO parent VALUES (1, 'p1'); \
         INSERT INTO child VALUES (1, 1, 'C001'), (2, 1, 'C002'); \
         CREATE TABLE child__lmdesk_new (junk INTEGER)",
    )
    .await
    .unwrap();

    // 加外键列 + 外键触发迁移切换；预置的残表应被先清掉
    let original = fetch_table_design(&d, &p, "duckdb", Some("main"), "child")
        .await
        .unwrap();
    assert!(original.indexes.iter().any(|i| i.name == "idx_child_code"), "{original:?}");
    let mut design = original.clone();
    design.columns.push(DesignColumn {
        name: "parent2_id".to_string(),
        data_type: "bigint".to_string(),
        nullable: true,
        ..Default::default()
    });
    design.foreign_keys.push(DesignForeignKey {
        name: "fk_child_parent2".to_string(),
        columns: vec!["parent2_id".to_string()],
        ref_table: "parent".to_string(),
        ref_columns: vec!["id".to_string()],
        ..Default::default()
    });
    let preview = build_alter_sql("duckdb", &original, &design).unwrap();
    let report = apply_design_statements(&d, &p, "duckdb", &preview.statements, &[], |_, _| {}).await;
    assert_eq!(report.failed_index, None, "apply 失败: {:?}", report.outcomes);

    // 数据保留、索引按原名重建、外键齐全、无残表、备份表保留
    let r = d.execute(&p, "SELECT code FROM child ORDER BY id").await.unwrap();
    assert_eq!(json!(r[0].rows), json!([["C001"], ["C002"]]));
    let fetched = fetch_table_design(&d, &p, "duckdb", Some("main"), "child")
        .await
        .unwrap();
    assert!(fetched.indexes.iter().any(|i| i.name == "idx_child_code"), "{fetched:?}");
    assert_eq!(fetched.foreign_keys.len(), 2, "{fetched:?}");
    let tables = table_names(&d, &p).await;
    assert!(!tables.iter().any(|t| t == "child__lmdesk_new"), "{tables:?}");
    assert!(tables.iter().any(|t| t == "child__lmdesk_old"), "{tables:?}");

    // 失败不留残表：迁移脚本中途失败，apply 事务回滚后无 __lmdesk_new
    let original = fetched;
    let mut design = original.clone();
    design.columns.push(DesignColumn {
        name: "parent3_id".to_string(),
        data_type: "bigint".to_string(),
        nullable: true,
        ..Default::default()
    });
    design.foreign_keys.push(DesignForeignKey {
        name: "fk_child_parent3".to_string(),
        columns: vec!["parent3_id".to_string()],
        ref_table: "parent".to_string(),
        ref_columns: vec!["id".to_string()],
        ..Default::default()
    });
    let preview = build_alter_sql("duckdb", &original, &design).unwrap();
    let mut statements = preview.statements.clone();
    statements.insert(2, "SELECT * FROM lm_no_such_table_xyz".to_string());
    let report = apply_design_statements(&d, &p, "duckdb", &statements, &[], |_, _| {}).await;
    assert!(report.failed_index.is_some(), "{report:?}");
    assert!(report.rolled_back, "{report:?}");
    let tables = table_names(&d, &p).await;
    assert!(!tables.iter().any(|t| t == "child__lmdesk_new"), "{tables:?}");
    let r = d.execute(&p, "SELECT COUNT(*) FROM child").await.unwrap();
    assert_eq!(json!(r[0].rows), json!([[2]]));

    for suffix in ["", ".wal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}
