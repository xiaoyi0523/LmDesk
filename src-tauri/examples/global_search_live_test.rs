//! 全局搜索真验：Altare 真 MySQL/PG（隧道 13306/15432）+ 本地 SQLite 临时库。
//! 建 lmgs_ 前缀表/视图 -> search_objects 搜表/视图/库名/大小写/上限 -> 清理。
//! 用法：source ~/.lmdesk-test-env && cargo run -p lmdesk-app --example global_search_live_test
//! 隧道未开时先开：ssh -i ~/.ssh/id_ed25519 -p 25540 -N \
//!   -L 13306:127.0.0.1:3306 -L 15432:127.0.0.1:5432 root@sg-sgp06.altare.global

use lm_db::{ConnectionParams, DbDriver, SearchObject};

fn env(key: &str) -> String {
    std::env::var(key).unwrap_or_default()
}

fn params(port: u16, database: &str, password: &str) -> ConnectionParams {
    ConnectionParams {
        asset_id: None,
        host: Some("127.0.0.1".into()),
        port: Some(port),
        username: Some("lmtest".into()),
        password: Some(password.into()),
        database: Some(database.into()),
        extra: serde_json::Value::Null,
        pool_size: None,
    }
}

fn check(label: &str, hits: &[SearchObject], want: &[(&str, &str)]) -> bool {
    let got: Vec<(&str, &str)> = hits.iter().map(|h| (h.name.as_str(), h.kind.as_str())).collect();
    let ok = want.iter().all(|w| got.contains(w));
    println!(
        "[{}] {label}: {got:?}",
        if ok { "PASS" } else { "FAIL" }
    );
    ok
}

async fn suite(driver: &dyn DbDriver, label: &str, p: &ConnectionParams, db_name: &str) -> bool {
    let mut ok = true;
    let setup = "CREATE TABLE lmgs_orders (id INT); \
                 CREATE TABLE lmgs_order_items (id INT); \
                 CREATE VIEW lmgs_v_orders AS SELECT * FROM lmgs_orders";
    if let Err(e) = driver.execute(p, setup).await {
        println!("[FAIL] {label} 建表: {e}");
        return false;
    }
    // 表+视图子串、大小写不敏感
    match driver.search_objects(p, "LMGS", 20).await {
        Ok(hits) => {
            ok &= check(
                &format!("{label} 搜 LMGS（大小写不敏感）"),
                &hits,
                &[
                    ("lmgs_orders", "table"),
                    ("lmgs_order_items", "table"),
                    ("lmgs_v_orders", "view"),
                ],
            );
            // 命中带库/schema 上下文
            let ctx = hits
                .iter()
                .find(|h| h.name == "lmgs_orders")
                .map(|h| (h.database.clone(), h.schema.clone()));
            println!("       {label} lmgs_orders 上下文: {ctx:?}");
        }
        Err(e) => {
            println!("[FAIL] {label} 搜表: {e}");
            ok = false;
        }
    }
    // 库名命中
    match driver.search_objects(p, db_name, 20).await {
        Ok(hits) => {
            ok &= check(
                &format!("{label} 搜库名 {db_name}"),
                &hits,
                &[(db_name, "database")],
            )
        }
        Err(e) => {
            println!("[FAIL] {label} 搜库名: {e}");
            ok = false;
        }
    }
    // 上限
    match driver.search_objects(p, "lmgs", 2).await {
        Ok(hits) => {
            let pass = hits.len() == 2;
            println!("[{}] {label} limit=2 实际 {} 条", if pass { "PASS" } else { "FAIL" }, hits.len());
            ok &= pass;
        }
        Err(e) => {
            println!("[FAIL] {label} limit: {e}");
            ok = false;
        }
    }
    let _ = driver
        .execute(
            p,
            "DROP VIEW lmgs_v_orders; DROP TABLE lmgs_order_items; DROP TABLE lmgs_orders",
        )
        .await;
    ok
}

#[tokio::main]
async fn main() {
    let mut ok = true;

    // 本地 SQLite 临时库
    let path = std::env::temp_dir().join(format!("lmgs-search-{}.db", std::process::id()));
    let sqlite_params = ConnectionParams {
        database: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    };
    ok &= suite(
        &lm_driver_sqlite::SqliteDriver,
        "SQLite",
        &sqlite_params,
        "main",
    )
    .await;
    let _ = std::fs::remove_file(&path);

    // Altare MySQL / PG（无密码 env 时跳过并如实标注）
    if env("LM_MYSQL_PW").is_empty() {
        println!("[SKIP] MySQL：未设置 LM_MYSQL_PW");
    } else {
        ok &= suite(
            &lm_driver_mysql::MysqlDriver,
            "MySQL",
            &params(13306, "lmtest", &env("LM_MYSQL_PW")),
            "lmtest",
        )
        .await;
    }
    if env("LM_PG_PW").is_empty() {
        println!("[SKIP] PG：未设置 LM_PG_PW");
    } else {
        ok &= suite(
            &lm_driver_postgres::PostgresDriver,
            "PG",
            &params(15432, "lmtest", &env("LM_PG_PW")),
            "lmtest",
        )
        .await;
    }

    println!("{}", if ok { "ALL PASS" } else { "SOME FAILED" });
    std::process::exit(if ok { 0 } else { 1 });
}
