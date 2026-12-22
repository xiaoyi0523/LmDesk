//! 表设计器真验：真 MySQL + PostgreSQL（Altare 隧道 13306/15432）+ 本地 SQLite。
//! 流程：建父/子表（含索引/外键/注释）-> 插数据 -> 回填结构 -> 改表
//! （加列/改名列/加索引 -> 改类型/加外键列）-> 查结构与数据确认 -> 清理。
//! 用法：source ~/.lmdesk-test-env && LD_LIBRARY_PATH=$PWD/vendor/duckdb/linux-x64 cargo run -p lmdesk-app --example designer_live_test
//! 隧道未开时先开：ssh -i ~/.ssh/id_ed25519 -p 25540 -N \
//!   -L 13306:127.0.0.1:3306 -L 15432:127.0.0.1:5432 root@sg-sgp06.altare.global

use std::sync::atomic::{AtomicUsize, Ordering};

use lm_db::designer::*;
use lm_db::{ConnectionParams, DbDriver};

static PASS: AtomicUsize = AtomicUsize::new(0);
static FAIL: AtomicUsize = AtomicUsize::new(0);

fn report(name: &str, result: Result<String, String>) {
    match result {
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

fn env(key: &str) -> String {
    std::env::var(key).unwrap_or_default()
}

fn params(port: u16, user: &str, password: &str, database: &str) -> ConnectionParams {
    ConnectionParams {
        asset_id: None,
        host: Some("127.0.0.1".into()),
        port: Some(port),
        username: Some(user.into()),
        password: Some(password.into()),
        database: Some(database.into()),
        extra: serde_json::Value::Null,
        pool_size: None,
    }
}

async fn exec(driver: &dyn DbDriver, p: &ConnectionParams, sql: &str) -> Result<String, String> {
    driver
        .execute(p, sql)
        .await
        .map(|r| format!("{} 条结果", r.len()))
        .map_err(|e| e.to_string())
}

async fn apply(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    preview: &DesignPreview,
) -> Result<String, String> {
    if preview.statements.is_empty() {
        return Err(format!("预览无语句，warnings={:?}", preview.warnings));
    }
    for warning in &preview.warnings {
        println!("    [警告] {warning}");
    }
    for stmt in &preview.statements {
        println!("    SQL: {}", stmt.replace('\n', " "));
    }
    driver
        .execute(p, &preview.statements.join(";\n"))
        .await
        .map(|_| format!("执行 {} 条", preview.statements.len()))
        .map_err(|e| e.to_string())
}

fn col(name: &str, data_type: &str) -> DesignColumn {
    DesignColumn {
        name: name.into(),
        data_type: data_type.into(),
        nullable: true,
        ..Default::default()
    }
}

fn parent_design(schema: &str, id_type: &str, amount_type: &str) -> TableDesign {
    TableDesign {
        name: "lm_design_parent".into(),
        schema: Some(schema.into()),
        comment: Some("设计器父表".into()),
        columns: vec![
            DesignColumn {
                nullable: false,
                primary_key: true,
                auto_increment: true,
                comment: Some("主键".into()),
                ..col("id", id_type)
            },
            DesignColumn {
                length: Some("100".into()),
                nullable: false,
                comment: Some("名称".into()),
                ..col("name", "varchar")
            },
            DesignColumn {
                length: Some("10,2".into()),
                default: Some("0".into()),
                ..col("amount", amount_type)
            },
        ],
        ..Default::default()
    }
}

fn child_design(schema: &str, id_type: &str) -> TableDesign {
    TableDesign {
        name: "lm_design_child".into(),
        schema: Some(schema.into()),
        comment: Some("设计器子表".into()),
        columns: vec![
            DesignColumn {
                nullable: false,
                primary_key: true,
                auto_increment: true,
                ..col("id", id_type)
            },
            DesignColumn {
                nullable: false,
                ..col("parent_id", id_type)
            },
            DesignColumn {
                length: Some("50".into()),
                ..col("code", "varchar")
            },
        ],
        indexes: vec![
            DesignIndex {
                name: "idx_child_parent".into(),
                columns: vec!["parent_id".into()],
                unique: false,
                ..Default::default()
            },
            DesignIndex {
                name: "idx_child_code".into(),
                columns: vec!["code".into()],
                unique: true,
                ..Default::default()
            },
        ],
        foreign_keys: vec![DesignForeignKey {
            name: "fk_child_parent".into(),
            columns: vec!["parent_id".into()],
            ref_table: "lm_design_parent".into(),
            ref_columns: vec!["id".into()],
            on_delete: Some("CASCADE".into()),
            on_update: Some("RESTRICT".into()),
            ..Default::default()
        }],
        ..Default::default()
    }
}

async fn suite(
    driver: &dyn DbDriver,
    kind: &str,
    p: &ConnectionParams,
    schema: &str,
    id_type: &str,
    amount_type: &str,
    label: &str,
) {
    let q = |table: &str| match kind {
        "mysql" => format!("`{schema}`.`{table}`"),
        _ => format!("\"{schema}\".\"{table}\""),
    };
    let cleanup = format!(
        "DROP TABLE IF EXISTS {}; DROP TABLE IF EXISTS {}",
        q("lm_design_child"),
        q("lm_design_parent")
    );
    report(&format!("{label} 清理旧表"), exec(driver, p, &cleanup).await);

    // 建父表
    let mut parent = parent_design(schema, id_type, amount_type);
    if kind == "mysql" {
        parent.engine = Some("InnoDB".into());
        parent.charset = Some("utf8mb4".into());
        parent.collation = Some("utf8mb4_general_ci".into());
    }
    if kind == "sqlite" {
        parent.schema = None;
    }
    let preview = build_create_sql(kind, &parent).map_err(|e| e.to_string());
    report(
        &format!("{label} 建父表"),
        match preview {
            Ok(preview) => apply(driver, p, &preview).await,
            Err(e) => Err(e),
        },
    );

    // 建子表（索引+外键+注释）
    let mut child = child_design(schema, id_type);
    if kind == "mysql" {
        child.engine = Some("InnoDB".into());
        child.charset = Some("utf8mb4".into());
    }
    if kind == "sqlite" {
        child.schema = None;
    }
    let preview = build_create_sql(kind, &child).map_err(|e| e.to_string());
    report(
        &format!("{label} 建子表"),
        match preview {
            Ok(preview) => apply(driver, p, &preview).await,
            Err(e) => Err(e),
        },
    );

    report(
        &format!("{label} 插数据"),
        exec(
            driver,
            p,
            &format!(
                "INSERT INTO {} (name, amount) VALUES ('甲', 12.5); \
                 INSERT INTO {} (parent_id, code) VALUES (1, 'C001')",
                q("lm_design_parent"),
                q("lm_design_child")
            ),
        )
        .await,
    );

    // 回填子表结构 + 无变更预览
    let fetched = fetch_table_design(driver, p, kind, Some(schema), "lm_design_child").await;
    let fetched = match fetched {
        Ok(design) => {
            let ok = design.columns.len() == 3
                && design.indexes.len() == 2
                && design.foreign_keys.len() == 1
                && design
                    .columns
                    .iter()
                    .all(|c| c.original_name.as_deref() == Some(c.name.as_str()));
            report(
                &format!("{label} 回填子表结构"),
                if ok {
                    Ok(format!(
                        "列 {} 索引 {} 外键 {} schema {:?}",
                        design.columns.len(),
                        design.indexes.len(),
                        design.foreign_keys.len(),
                        design.schema
                    ))
                } else {
                    Err(format!("回填不完整: {design:?}"))
                },
            );
            let no_change = build_alter_sql(kind, &design, &design.clone());
            report(
                &format!("{label} 回填后无变更预览"),
                match no_change {
                    Ok(preview) if preview.statements.is_empty() => {
                        Ok(format!("warnings={:?}", preview.warnings))
                    }
                    Ok(preview) => Err(format!("应无语句，实际 {:?}", preview.statements)),
                    Err(e) => Err(e.to_string()),
                },
            );
            Some(design)
        }
        Err(e) => {
            report(&format!("{label} 回填子表结构"), Err(e.to_string()));
            None
        }
    };

    // 改表一：加列 + 改名列（索引引用留旧名验证映射）+ 加索引
    if let Some(original) = fetched {
        let mut design = original.clone();
        for column in &mut design.columns {
            if column.name == "code" {
                column.name = "code_new".into();
            }
        }
        design.columns.push(DesignColumn {
            length: Some("50".into()),
            comment: Some("备注".into()),
            ..col("remark", "varchar")
        });
        design.indexes.push(DesignIndex {
            name: "idx_child_remark".into(),
            columns: vec!["remark".into()],
            unique: false,
            ..Default::default()
        });
        let preview = build_alter_sql(kind, &original, &design).map_err(|e| e.to_string());
        report(
            &format!("{label} 改表一（加列/改名列/加索引）"),
            match preview {
                Ok(preview) => apply(driver, p, &preview).await,
                Err(e) => Err(e),
            },
        );
    }

    report(
        &format!("{label} 备注填值"),
        exec(
            driver,
            p,
            &format!("UPDATE {} SET remark = 'r1'", q("lm_design_child")),
        )
        .await,
    );

    // 改表二：改类型/可空/默认 + 加外键列与外键
    let fetched2 = fetch_table_design(driver, p, kind, Some(schema), "lm_design_child").await;
    match fetched2 {
        Ok(original) => {
            // DuckDB 有外键的表不能改名列，code 保持原名
            let has_code_new = original.columns.iter().any(|c| c.name == "code_new")
                || (kind == "duckdb" && original.columns.iter().any(|c| c.name == "code"));
            let has_remark = original.columns.iter().any(|c| c.name == "remark");
            report(
                &format!("{label} 改表一后结构确认"),
                if has_code_new && has_remark && original.indexes.len() == 3 {
                    Ok(format!("索引 {}", original.indexes.len()))
                } else {
                    Err(format!("结构不对: {original:?}"))
                },
            );
            let mut design = original.clone();
            for column in &mut design.columns {
                if column.name == "remark" {
                    column.length = Some("200".into());
                    column.nullable = false;
                    column.default = Some("'x'".into());
                }
            }
            design.columns.push(DesignColumn {
                nullable: true,
                ..col("parent2_id", id_type)
            });
            design.foreign_keys.push(DesignForeignKey {
                name: "fk_child_parent2".into(),
                columns: vec!["parent2_id".into()],
                ref_table: "lm_design_parent".into(),
                ref_columns: vec!["id".into()],
                on_delete: Some("SET NULL".into()),
                on_update: Some("CASCADE".into()),
                ..Default::default()
            });
            let preview = build_alter_sql(kind, &original, &design).map_err(|e| e.to_string());
            report(
                &format!("{label} 改表二（改类型/加外键）"),
                match preview {
                    Ok(preview) => apply(driver, p, &preview).await,
                    Err(e) => Err(e),
                },
            );
        }
        Err(e) => report(&format!("{label} 改表一后结构确认"), Err(e.to_string())),
    }

    // 父表改类型（DuckDB 被子表外键依赖挡住，属已知限制，跳过）
    if kind == "duckdb" {
        report(
            &format!("{label} 父表改类型"),
            Ok("跳过：DuckDB 不允许改被外键依赖的表".into()),
        );
    }
    let fetched_parent = fetch_table_design(driver, p, kind, Some(schema), "lm_design_parent").await;
    match fetched_parent {
        Ok(original) if kind != "duckdb" => {
            let mut design = original.clone();
            for column in &mut design.columns {
                if column.name == "amount" {
                    column.length = Some("14,4".into());
                }
            }
            let preview = build_alter_sql(kind, &original, &design).map_err(|e| e.to_string());
            report(
                &format!("{label} 父表改类型"),
                match preview {
                    Ok(preview) => apply(driver, p, &preview).await,
                    Err(e) => Err(e),
                },
            );
        }
        Ok(_) => {}
        Err(e) => report(&format!("{label} 父表改类型"), Err(e.to_string())),
    }

    // 最终结构与数据确认
    let final_child = fetch_table_design(driver, p, kind, Some(schema), "lm_design_child").await;
    report(
        &format!("{label} 最终结构确认"),
        match final_child {
            Ok(design) => {
                let remark = design.columns.iter().find(|c| c.name == "remark");
                // DuckDB：ALTER 加外键不支持（外键仍 1 个）、varchar 长度不保存
                let expected_fks = if kind == "duckdb" { 1 } else { 2 };
                let ok = design.foreign_keys.len() == expected_fks
                    && (kind == "duckdb"
                        || remark.map(|c| c.length.as_deref()) == Some(Some("200")))
                    && design.columns.iter().any(|c| c.name == "parent2_id");
                if ok {
                    Ok(format!(
                        "列 {} 外键 {} remark 长度 {:?}",
                        design.columns.len(),
                        design.foreign_keys.len(),
                        remark.and_then(|c| c.length.clone())
                    ))
                } else {
                    Err(format!("最终结构不对: {design:?}"))
                }
            }
            Err(e) => Err(e.to_string()),
        },
    );
    let count = driver
        .execute(
            p,
            &format!(
                "SELECT COUNT(*) FROM {} WHERE {} = 'C001' AND remark = 'r1'",
                q("lm_design_child"),
                if kind == "duckdb" { "code" } else { "code_new" }
            ),
        )
        .await;
    report(
        &format!("{label} 数据保留确认"),
        match count {
            Ok(results) => {
                let value = results
                    .first()
                    .and_then(|r| r.rows.first())
                    .and_then(|row| row.first())
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                if value.as_i64() == Some(1) || value.as_str() == Some("1") {
                    Ok("1 行完好".into())
                } else {
                    Err(format!("计数异常: {value}"))
                }
            }
            Err(e) => Err(e.to_string()),
        },
    );

    report(&format!("{label} 清理"), exec(driver, p, &cleanup).await);
}

#[tokio::main]
async fn main() {
    // MySQL
    let mysql = lm_driver_mysql::MysqlDriver;
    let mysql_params = params(13306, "lmtest", &env("LM_MYSQL_PW"), "lmtest");
    suite(&mysql, "mysql", &mysql_params, "lmtest", "bigint", "decimal", "MySQL").await;

    // PostgreSQL
    let postgres = lm_driver_postgres::PostgresDriver;
    let pg_params = params(15432, "lmtest", &env("LM_PG_PW"), "lmtest");
    report(
        "PG 建 schema",
        exec(&postgres, &pg_params, "CREATE SCHEMA IF NOT EXISTS lm_designer").await,
    );
    suite(
        &postgres,
        "postgres",
        &pg_params,
        "lm_designer",
        "bigint",
        "numeric",
        "PG",
    )
    .await;
    report(
        "PG 清理 schema",
        exec(&postgres, &pg_params, "DROP SCHEMA IF EXISTS lm_designer CASCADE").await,
    );

    // SQLite 本地临时库（schema 参数传 main，设计里 schema 为空）
    let sqlite_path = "/tmp/lmdesk-designer-test.db";
    let _ = std::fs::remove_file(sqlite_path);
    let sqlite = lm_driver_sqlite::SqliteDriver;
    let sqlite_params = ConnectionParams {
        database: Some(sqlite_path.into()),
        ..Default::default()
    };
    suite(&sqlite, "sqlite", &sqlite_params, "main", "INTEGER", "decimal", "SQLite").await;
    let _ = std::fs::remove_file(sqlite_path);

    // DuckDB 本地临时库
    let duckdb_path = "/tmp/lmdesk-designer-duck.db";
    let _ = std::fs::remove_file(duckdb_path);
    let _ = std::fs::remove_file(format!("{duckdb_path}.wal"));
    let duckdb = lm_driver_duckdb::DuckdbDriver;
    let duckdb_params = ConnectionParams {
        database: Some(duckdb_path.into()),
        ..Default::default()
    };
    suite(&duckdb, "duckdb", &duckdb_params, "main", "BIGINT", "DECIMAL", "DuckDB").await;
    let _ = std::fs::remove_file(duckdb_path);
    let _ = std::fs::remove_file(format!("{duckdb_path}.wal"));

    let pass = PASS.load(Ordering::SeqCst);
    let fail = FAIL.load(Ordering::SeqCst);
    println!("\n表设计器真验：PASS {pass} / FAIL {fail}");
    if fail > 0 {
        std::process::exit(1);
    }
}
