//! 本地性能基准：SQLite 10 万行大表分页 / 元数据树 / 查询耗时。
//!
//! 运行：`cargo run --release -p lm-driver-sqlite --example bench_sqlite`
//! 每项跑多轮取中位数。临时库文件用完即删。
//! 注意：每次操作都经驱动入口（含连接获取），测的是命令层真实路径。

use std::time::{Duration, Instant};

use lm_db::{ConnectionParams, DbDriver};
use lm_driver_sqlite::SqliteDriver;

fn median(mut ds: Vec<Duration>) -> Duration {
    ds.sort();
    ds[ds.len() / 2]
}

async fn bench<T, F, Fut>(label: &str, rounds: usize, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = T>,
{
    let mut last = f().await;
    let mut times = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let t = Instant::now();
        last = f().await;
        times.push(t.elapsed());
    }
    println!(
        "{label:<32} 中位数 {:>9.3} ms  最小 {:>9.3} ms  ({} 轮)",
        median(times.clone()).as_secs_f64() * 1000.0,
        times.iter().min().unwrap().as_secs_f64() * 1000.0,
        rounds
    );
    last
}

#[tokio::main]
async fn main() {
    let path = std::env::temp_dir().join(format!("lm-bench-sqlite-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let params = ConnectionParams {
        database: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let driver = SqliteDriver;

    const ROWS: i64 = 100_000;
    let t = Instant::now();
    driver
        .execute(
            &params,
            &format!(
                "CREATE TABLE big (id INTEGER PRIMARY KEY, name TEXT, score REAL, payload TEXT); \
                 CREATE INDEX idx_big_name ON big(name); \
                 WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < {ROWS}) \
                 INSERT INTO big SELECT n, 'name-' || n, n * 1.5, printf('payload-%08d', n) FROM seq"
            ),
        )
        .await
        .unwrap();
    // 再建 50 张小表，测元数据树 N+1
    let mut ddl = String::new();
    for i in 0..50 {
        ddl.push_str(&format!(
            "CREATE TABLE t{i} (a INTEGER, b TEXT, c REAL); INSERT INTO t{i} VALUES (1, 'x', 1.0);"
        ));
    }
    driver.execute(&params, &ddl).await.unwrap();
    println!("造数（{ROWS} 行 + 51 表）: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);

    let page = bench("table_page 第1页/50", 20, || {
        driver.table_page(&params, None, "big", 1, 50)
    })
    .await
    .unwrap();
    assert_eq!(page.total, ROWS);
    assert_eq!(page.rows.len(), 50);

    let deep = bench("table_page 第1000页/50(深翻页)", 20, || {
        driver.table_page(&params, None, "big", 1000, 50)
    })
    .await
    .unwrap();
    assert_eq!(deep.rows.len(), 50);

    let _ = bench("table_page 第2000页/50(末页)", 20, || {
        driver.table_page(&params, None, "big", 2000, 50)
    })
    .await
    .unwrap();

    let tree = bench("metadata_tree 51表", 20, || driver.metadata_tree(&params))
        .await
        .unwrap();
    assert_eq!(tree[0].children.len(), 51);

    let _ = bench("execute SELECT count(*)", 20, || {
        driver.execute(&params, "SELECT COUNT(*) FROM big")
    })
    .await
    .unwrap();

    let _ = bench("test_connection", 20, || driver.test_connection(&params))
        .await
        .unwrap();

    for suffix in ["", "-journal", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}
