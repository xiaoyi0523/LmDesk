//! 真服务补测：ClickHouse/ES/Cassandra/Doris/StarRocks/TDengine/SQLServer/RedisJSON
//! 用法: cargo run -p lmdesk-app --example live_extra -- <service>
//! env: LM_PORT LM_USER LM_PW LM_DB
use lm_db::{ConnectionParams, DbDriver};
use std::sync::atomic::{AtomicUsize, Ordering};
static PASS: AtomicUsize = AtomicUsize::new(0);
static FAIL: AtomicUsize = AtomicUsize::new(0);
fn report(name: &str, r: Result<String, String>) {
    match r {
        Ok(m) => { PASS.fetch_add(1, Ordering::SeqCst); println!("[PASS] {name}: {m}"); }
        Err(e) => { FAIL.fetch_add(1, Ordering::SeqCst); println!("[FAIL] {name}: {e}"); }
    }
}
fn params(extra: serde_json::Value) -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".into()),
        port: std::env::var("LM_PORT").ok().and_then(|v| v.parse().ok()),
        username: std::env::var("LM_USER").ok(),
        password: std::env::var("LM_PW").ok(),
        database: std::env::var("LM_DB").ok(),
        extra,
        ..Default::default()
    }
}
async fn suite(driver: &dyn DbDriver, p: &ConnectionParams, label: &str, schema: Option<&str>, table: &str, setup: &[&str], select: &str, cleanup: &[&str]) {
    report(&format!("{label} test_connection"), driver.test_connection(p).await.map(|_| "ok".into()).map_err(|e| e.to_string()));
    for (i, s) in setup.iter().enumerate() {
        report(&format!("{label} setup[{i}] {}", &s[..s.len().min(60)]), driver.execute(p, s).await.map(|r| format!("{} 结果集 affected={:?} rows={}", r.len(), r.iter().map(|x| x.affected).collect::<Vec<_>>(), r.iter().map(|x| x.rows.len()).sum::<usize>())).map_err(|e| e.to_string()));
    }
    report(&format!("{label} metadata_tree"), driver.metadata_tree(p).await.map(|t| {
        let s = serde_json::to_string(&t).unwrap_or_default();
        format!("{} 顶层, 含表={}", t.len(), s.contains(table))
    }).map_err(|e| e.to_string()));
    report(&format!("{label} list_databases"), driver.list_databases(p).await.map(|t| format!("{} 库", t.len())).map_err(|e| e.to_string()));
    report(&format!("{label} table_page"), driver.table_page(p, schema, table, 1, 10).await.map(|pg| format!("total={} rows={} cols={:?} first={:?}", pg.total, pg.rows.len(), pg.columns, pg.rows.first())).map_err(|e| e.to_string()));
    report(&format!("{label} execute SELECT"), driver.execute(p, select).await.map(|r| format!("rows={:?}", r.first().map(|x| &x.rows))).map_err(|e| e.to_string()));
    for (i, s) in cleanup.iter().enumerate() {
        report(&format!("{label} cleanup[{i}]"), driver.execute(p, s).await.map(|_| "ok".into()).map_err(|e| e.to_string()));
    }
}
#[tokio::main]
async fn main() {
    let svc = std::env::args().nth(1).unwrap_or_default();
    match svc.as_str() {
        "clickhouse" => {
            let extra = std::env::var("LM_EXTRA").ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_else(|| serde_json::json!({}));
            let p = params(extra);
            suite(&lm_driver_clickhouse::ClickhouseDriver, &p, "ClickHouse", Some("lmtest"), "lm_t",
                &["DROP TABLE IF EXISTS lmtest.lm_t",
                  "CREATE TABLE lmtest.lm_t (id Int32, name String, val Float64) ENGINE=MergeTree ORDER BY id",
                  "INSERT INTO lmtest.lm_t VALUES (1,'alice',1.5),(2,'bob',2.5),(3,'carol',3.5)"],
                "SELECT id,name,val FROM lmtest.lm_t ORDER BY id",
                &["DROP TABLE IF EXISTS lmtest.lm_t"]).await;
        }
        "elasticsearch" => {
            let p = params(serde_json::json!({}));
            let d = lm_driver_elasticsearch::ElasticsearchDriver;
            // 索引/文档由外部 curl 预置（驱动 execute 只支持 SQL/DSL 查询）
            suite(&d, &p, "ES", None, "lm_t", &[],
                "SELECT name, val FROM lm_t", &[]).await;
            let p2 = ConnectionParams { database: Some("lm_t".into()), ..p.clone() };
            report("ES execute DSL", d.execute(&p2, "{\"query\":{\"match_all\":{}}}").await
                .map(|r| format!("rows={:?}", r.first().map(|x| &x.rows))).map_err(|e| e.to_string()));
        }
        "cassandra" => {
            let p = params(serde_json::json!({}));
            suite(&lm_driver_cassandra::CassandraDriver, &p, "Cassandra", Some("lmtest"), "lm_t",
                &["DROP TABLE IF EXISTS lmtest.lm_t",
                  "CREATE TABLE lmtest.lm_t (id int PRIMARY KEY, name text, val double)",
                  "INSERT INTO lmtest.lm_t (id,name,val) VALUES (1,'alice',1.5)",
                  "INSERT INTO lmtest.lm_t (id,name,val) VALUES (2,'bob',2.5)"],
                "SELECT id,name,val FROM lmtest.lm_t",
                &["DROP TABLE IF EXISTS lmtest.lm_t"]).await;
        }
        "doris" | "starrocks" => {
            let p = params(serde_json::json!({}));
            let setup: &[&str] = if svc == "doris" {
                &["DROP TABLE IF EXISTS lm_t",
                  "CREATE TABLE lm_t (id INT, name VARCHAR(50), val DOUBLE) DUPLICATE KEY(id) DISTRIBUTED BY HASH(id) BUCKETS 1 PROPERTIES(\"replication_num\"=\"1\")",
                  "INSERT INTO lm_t VALUES (1,'alice',1.5),(2,'bob',2.5)"]
            } else {
                &["DROP TABLE IF EXISTS lm_t",
                  "CREATE TABLE lm_t (id INT, name VARCHAR(50), val DOUBLE) DUPLICATE KEY(id) DISTRIBUTED BY HASH(id) BUCKETS 1 PROPERTIES(\"replication_num\"=\"1\")",
                  "INSERT INTO lm_t VALUES (1,'alice',1.5),(2,'bob',2.5)"]
            };
            if svc == "doris" {
                suite(&lm_driver_doris::DorisDriver, &p, "Doris", Some("lmtest"), "lm_t", setup,
                    "SELECT id,name,val FROM lm_t ORDER BY id", &["DROP TABLE IF EXISTS lm_t"]).await;
            } else {
                suite(&lm_driver_starrocks::StarrocksDriver, &p, "StarRocks", Some("lmtest"), "lm_t", setup,
                    "SELECT id,name,val FROM lm_t ORDER BY id", &["DROP TABLE IF EXISTS lm_t"]).await;
            }
        }
        "tdengine" => {
            let p = params(serde_json::json!({}));
            suite(&lm_driver_tdengine::TdengineDriver, &p, "TDengine", Some("lmtest"), "lm_t",
                &["DROP TABLE IF EXISTS lmtest.lm_t",
                  "CREATE TABLE lmtest.lm_t (ts TIMESTAMP, val DOUBLE, name NCHAR(50))",
                  "INSERT INTO lmtest.lm_t VALUES (NOW, 1.5, 'alice')",
                  "INSERT INTO lmtest.lm_t VALUES (NOW+1s, 2.5, 'bob')"],
                "SELECT ts,val,name FROM lmtest.lm_t",
                &["DROP TABLE IF EXISTS lmtest.lm_t"]).await;
        }
        "sqlserver" => {
            let p = params(serde_json::json!({}));
            suite(&lm_driver_sqlserver::SqlServerDriver, &p, "SQLServer", Some("dbo"), "lm_t",
                &["DROP TABLE IF EXISTS dbo.lm_t",
                  "CREATE TABLE dbo.lm_t (id INT PRIMARY KEY, name NVARCHAR(50), val FLOAT)",
                  "INSERT INTO dbo.lm_t VALUES (1,'alice',1.5),(2,'bob',2.5)",
                  "UPDATE dbo.lm_t SET val=9.9 WHERE id=1"],
                "SELECT id,name,val FROM dbo.lm_t ORDER BY id",
                &["DROP TABLE IF EXISTS dbo.lm_t"]).await;
        }
        "redisjson" => {
            let p = params(serde_json::json!({}));
            let d = lm_driver_redis::RedisDriver;
            report("RedisJSON test_connection", d.test_connection(&p).await.map(|_| "ok".into()).map_err(|e| e.to_string()));
            for cmd in [
                "JSON.SET lm:doc $ {\"name\":\"alice\",\"val\":1.5,\"tags\":[\"a\",\"b\"]}",
                "JSON.GET lm:doc $.name",
                "JSON.TYPE lm:doc",
                "TYPE lm:doc",
            ] {
                report(&format!("RedisJSON execute {cmd}"), d.execute(&p, cmd).await.map(|x| format!("{:?}", x.first().map(|r| &r.rows))).map_err(|e| e.to_string()));
            }
            report("RedisJSON scan_keys", d.scan_keys(&p, "lm:*", 0, 100).await.map(|(c, k)| format!("cursor={c} {k:?}")).map_err(|e| e.to_string()));
            report("RedisJSON metadata_tree", d.metadata_tree(&p).await.map(|t| format!("{} 节点", t.len())).map_err(|e| e.to_string()));
            report("RedisJSON export_keys", d.export_keys(&p, "lm:*").await.map(|j| format!("{} 字节 {}", j.len(), &j[..j.len().min(200)])).map_err(|e| e.to_string()));
            report("RedisJSON delete", d.delete(&p, &["lm:doc"]).await.map(|n| format!("删 {n}")).map_err(|e| e.to_string()));
        }
        "serial" => {
            let port = std::env::var("LM_SERIAL_PORT").unwrap_or_else(|_| "/tmp/vttyA".into());
            let params: lm_remote::SerialParams = serde_json::from_value(serde_json::json!({
                "port_name": port, "baud_rate": 115200, "data_bits": 8, "stop_bits": 1,
                "parity": "none", "timeout_ms": 500
            })).unwrap();
            match lm_remote::SerialConnection::open(&params) {
                Ok(mut c) => {
                    report("Serial open", Ok(port.clone()));
                    report("Serial write", c.write(b"lmdesk-serial-ping\r\n").map(|n| format!("{n} 字节")).map_err(|e| e.to_string()));
                    let mut got = Vec::new();
                    for _ in 0..20 {
                        let mut buf = [0u8; 256];
                        match c.read(&mut buf) {
                            Ok(n) if n > 0 => { got.extend_from_slice(&buf[..n]); if got.windows(4).any(|w| w == b"pong") { break; } }
                            Ok(_) => {}
                            Err(e) => { report("Serial read", Err(e.to_string())); break; }
                        }
                    }
                    report("Serial read pong", if got.windows(4).any(|w| w == b"pong") {
                        Ok(String::from_utf8_lossy(&got).to_string())
                    } else { Err(format!("未收到 pong: {:?}", String::from_utf8_lossy(&got))) });
                    report("Serial signals", Ok(format!("{:?}", c.signals())));
                }
                Err(e) => report("Serial open", Err(e.to_string())),
            }
            report("Serial list_ports", lm_remote::list_serial_ports().map(|v| format!("{} 个", v.len())).map_err(|e| e.to_string()));
        }
        other => { eprintln!("未知服务 {other}"); std::process::exit(2); }
    }
    println!("=== PASS {} FAIL {} ===", PASS.load(Ordering::SeqCst), FAIL.load(Ordering::SeqCst));
    if FAIL.load(Ordering::SeqCst) > 0 { std::process::exit(1); }
}
