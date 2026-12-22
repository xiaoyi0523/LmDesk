//! 五项功能真验：同步（MySQL/PG 两库）、ER ALTER、三类 SSH 隧道、健康在线/离线。
//! 用法：source ~/.lmdesk-test-env && cargo run -p lmdesk-app --example sync_tunnel_test
//! MySQL/PG 走既有 SSH 隧道本地端口 13306/15432；SSH 直连 Altare 25540。

use lm_db::sync::*;
use lm_db::{ConnectionParams, DbDriver};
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
fn params(port: u16, user: &str, pw: &str, db: &str) -> ConnectionParams {
    ConnectionParams {
        asset_id: None,
        host: Some("127.0.0.1".into()),
        port: Some(port),
        username: Some(user.into()),
        password: Some(pw.into()),
        database: Some(db.into()),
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

async fn sync_suite(
    driver: &dyn DbDriver,
    kind: &str,
    src: &ConnectionParams,
    tgt: &ConnectionParams,
    src_schema: &str,
    tgt_schema: &str,
    label: &str,
) {
    // 源：users(id,name,email) + orders(id,user_id,amount, FK)
    // 目标：users(id,name) 旧版 + 一行旧数据
    let setup_src = format!(
        "DROP TABLE IF EXISTS {s}.lm_orders; DROP TABLE IF EXISTS {s}.lm_users; \
         CREATE TABLE {s}.lm_users (id INT PRIMARY KEY, name VARCHAR(50) NOT NULL, email VARCHAR(100)); \
         CREATE TABLE {s}.lm_orders (id INT PRIMARY KEY, user_id INT NOT NULL, amount DECIMAL(10,2), \
           CONSTRAINT fk_lm_orders_user FOREIGN KEY (user_id) REFERENCES {s}.lm_users(id)); \
         INSERT INTO {s}.lm_users VALUES (1,'alice','a@x.com'),(2,'bob','b@x.com'),(3,'carol',NULL); \
         INSERT INTO {s}.lm_orders VALUES (10,1,99.50),(11,2,20.00)",
        s = src_schema
    );
    let setup_tgt = format!(
        "DROP TABLE IF EXISTS {t}.lm_orders; DROP TABLE IF EXISTS {t}.lm_users; \
         CREATE TABLE {t}.lm_users (id INT PRIMARY KEY, name VARCHAR(50) NOT NULL); \
         INSERT INTO {t}.lm_users VALUES (1,'alice-old'),(9,'ghost')",
        t = tgt_schema
    );
    report(&format!("{label} 源建表"), exec(driver, src, &setup_src).await);
    report(&format!("{label} 目标建旧表"), exec(driver, tgt, &setup_tgt).await);

    // 结构对比 + 执行（目标连接切到目标库/schema 执行，SQL 不带 schema 限定）
    let schema_res = async {
        let s = fetch_schema(driver, src, kind, Some(src_schema))
            .await
            .map_err(|e| e.to_string())?;
        let t = fetch_schema(driver, tgt, kind, Some(tgt_schema))
            .await
            .map_err(|e| e.to_string())?;
        let items = compare_schema(&s, &t, kind);
        let desc: Vec<String> = items
            .iter()
            .map(|i| format!("{}:{}", i.category, i.table))
            .collect();
        // 执行时需在目标 schema 上下文：PG 用 SET search_path 前缀，MySQL 目标连接 database 已是目标库
        for item in &items {
            let sql = if kind == "postgres" {
                format!("SET search_path TO {tgt_schema}; {}", item.sql)
            } else {
                item.sql.clone()
            };
            driver
                .execute(tgt, &sql)
                .await
                .map_err(|e| format!("执行 {} 失败: {e} sql={}", item.description, item.sql))?;
        }
        Ok::<String, String>(format!("{} 项差异已执行 {:?}", items.len(), desc))
    }
    .await;
    report(&format!("{label} 结构同步"), schema_res);

    // 数据对比 + 执行
    let data_res = async {
        let diffs = compare_data(
            driver,
            src,
            driver,
            tgt,
            kind,
            Some(src_schema),
            Some(tgt_schema),
            &["lm_users".to_string(), "lm_orders".to_string()],
            false,
        )
        .await
        .map_err(|e| e.to_string())?;
        let mut n = 0;
        for d in &diffs {
            for item in &d.items {
                let sql = if kind == "postgres" {
                    format!("SET search_path TO {tgt_schema}; {}", item.sql)
                } else {
                    item.sql.clone()
                };
                driver
                    .execute(tgt, &sql)
                    .await
                    .map_err(|e| format!("数据同步 {} 失败: {e} sql={}", item.description, item.sql))?;
                n += 1;
            }
        }
        Ok::<String, String>(format!(
            "{} 表 {} 行变更已执行 warnings={:?}",
            diffs.len(),
            n,
            diffs.iter().filter_map(|d| d.warning.clone()).collect::<Vec<_>>()
        ))
    }
    .await;
    report(&format!("{label} 数据同步"), data_res);

    // 校验目标数据
    let verify = async {
        let q = if kind == "postgres" {
            format!("SELECT id,name,email FROM {tgt_schema}.lm_users ORDER BY id")
        } else {
            "SELECT id,name,email FROM lm_users ORDER BY id".to_string()
        };
        let r = driver.execute(tgt, &q).await.map_err(|e| e.to_string())?;
        let rows = &r[0].rows;
        if rows.len() == 3 && rows[0][1] == serde_json::json!("alice") {
            Ok(format!("目标 users 3 行一致 {:?}", rows))
        } else {
            Err(format!("目标数据不一致: {:?}", rows))
        }
    }
    .await;
    report(&format!("{label} 同步结果校验"), verify);

    // ER ALTER：加字段 + 建外键（orders 已有 FK，再加一列并删）
    let alter_res = async {
        let col = ColumnSchema {
            name: "note".into(),
            data_type: "varchar(200)".into(),
            nullable: true,
            default: None,
            primary_key: false,
            auto_increment: false,
            comment: None,
        };
        let table = if kind == "postgres" {
            format!("{tgt_schema}.lm_users")
        } else {
            "lm_users".to_string()
        };
        // alter SQL 生成用裸表名，PG 执行时加 search_path
        let add = alter_add_column_sql(kind, "lm_users", &col).map_err(|e| e.to_string())?;
        let add = if kind == "postgres" {
            format!("SET search_path TO {tgt_schema}; {add}")
        } else {
            add
        };
        driver.execute(tgt, &add).await.map_err(|e| e.to_string())?;
        let drop = alter_drop_column_sql(kind, "lm_users", "note").map_err(|e| e.to_string())?;
        let drop = if kind == "postgres" {
            format!("SET search_path TO {tgt_schema}; {drop}")
        } else {
            drop
        };
        driver.execute(tgt, &drop).await.map_err(|e| e.to_string())?;
        let _ = table;
        Ok::<String, String>("加字段+删字段 ALTER 执行成功".into())
    }
    .await;
    report(&format!("{label} ER ALTER"), alter_res);

    // 清理
    let _ = exec(
        driver,
        src,
        &format!(
            "DROP TABLE IF EXISTS {src_schema}.lm_orders; DROP TABLE IF EXISTS {src_schema}.lm_users"
        ),
    )
    .await;
    let _ = exec(
        driver,
        tgt,
        &format!(
            "DROP TABLE IF EXISTS {tgt_schema}.lm_orders; DROP TABLE IF EXISTS {tgt_schema}.lm_users"
        ),
    )
    .await;
}

#[tokio::main]
async fn main() {
    // ---- MySQL：源库 lmtest，目标库 lmtest2（需建库权限，失败则报告）----
    let mysql = lm_driver_mysql::MysqlDriver;
    let my_src = params(13306, "lmtest", &env("LM_MYSQL_PW"), "lmtest");
    // 目标为服务器上第二 MySQL 实例（3307，隧道 13308）中的 lmtest2 库
    let my_tgt = params(13308, "lmtest", &env("LM_MYSQL_PW"), "lmtest2");
    sync_suite(&mysql, "mysql", &my_src, &my_tgt, "lmtest", "lmtest2", "MySQL").await;

    // ---- PostgreSQL：源 schema lm_src，目标 schema lm_tgt ----
    let pg = lm_driver_postgres::PostgresDriver;
    let pg_p = params(15432, "lmtest", &env("LM_PG_PW"), "lmtest");
    report(
        "PG 建源/目标 schema",
        exec(&pg, &pg_p, "CREATE SCHEMA IF NOT EXISTS lm_src; CREATE SCHEMA IF NOT EXISTS lm_tgt").await,
    );
    sync_suite(&pg, "postgres", &pg_p, &pg_p, "lm_src", "lm_tgt", "PG").await;

    // ---- 健康在线/离线（驱动探活口径）----
    report(
        "健康在线 MySQL 正确端口",
        mysql
            .test_connection(&my_src)
            .await
            .map(|_| "online".into())
            .map_err(|e| e.to_string()),
    );
    let bad = params(13399, "lmtest", &env("LM_MYSQL_PW"), "lmtest");
    report(
        "健康离线 MySQL 错端口应失败",
        match tokio::time::timeout(std::time::Duration::from_secs(8), mysql.test_connection(&bad)).await {
            Ok(Err(e)) => Ok(format!("offline 如期报错: {e}")),
            Ok(Ok(())) => Err("错端口居然连通".into()),
            Err(_) => Ok("offline 超时".into()),
        },
    );

    // ---- SSH 三类隧道 ----
    let mut sp = lm_ssh::SshParams::new("sg-sgp06.altare.global", "root");
    sp.port = 25540;
    sp.private_key_path = Some(format!("{}/.ssh/id_ed25519", env("HOME")));
    match lm_ssh::SshConnection::connect(&sp).await {
        Ok(conn) => {
            let conn = std::sync::Arc::new(conn);
            report("SSH connect", Ok("ok".into()));

            // 本地转发 -> 服务器 MySQL 3306，再用驱动连通查询
            let local_res = async {
                let handle = conn
                    .clone()
                    .start_local_tunnel("127.0.0.1:13307", "127.0.0.1", 3306)
                    .await
                    .map_err(|e| e.to_string())?;
                let p = params(13307, "lmtest", &env("LM_MYSQL_PW"), "lmtest");
                let r = mysql
                    .execute(&p, "SELECT 1")
                    .await
                    .map(|_| format!("经本地隧道查询成功 stats={:?}", handle.stats()))
                    .map_err(|e| e.to_string());
                handle.stop();
                r
            }
            .await;
            report("隧道-本地转发到 MySQL", local_res);

            // 动态 SOCKS5 -> curl 走代理访问 example.com
            let dyn_res = async {
                let handle = conn
                    .clone()
                    .start_dynamic_tunnel("127.0.0.1:11080")
                    .await
                    .map_err(|e| e.to_string())?;
                let out = tokio::process::Command::new("curl")
                    .args([
                        "-s",
                        "-o",
                        "/dev/null",
                        "-w",
                        "%{http_code}",
                        "--max-time",
                        "15",
                        "--socks5-hostname",
                        "127.0.0.1:11080",
                        "http://example.com",
                    ])
                    .output()
                    .await
                    .map_err(|e| e.to_string())?;
                let code = String::from_utf8_lossy(&out.stdout).to_string();
                let stats = handle.stats();
                handle.stop();
                if code == "200" {
                    Ok(format!("SOCKS5 curl http_code=200 stats={stats:?}"))
                } else {
                    Err(format!(
                        "curl http_code={code} stderr={}",
                        String::from_utf8_lossy(&out.stderr)
                    ))
                }
            }
            .await;
            report("隧道-动态 SOCKS5", dyn_res);

            // 远程转发：服务器 127.0.0.1:18099 -> 本地 18098 HTTP 服务
            let remote_res = async {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:18098")
                    .await
                    .map_err(|e| e.to_string())?;
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    if let Ok((mut sock, _)) = listener.accept().await {
                        let mut buf = [0u8; 1024];
                        let _ = sock.read(&mut buf).await;
                        let _ = sock
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\nlm-remote-ok")
                            .await;
                    }
                });
                // Altare 自带 sshd 拒绝远程转发，改连服务器上自起的 dropbear（2222，隧道 12222）
                let mut sp2 = lm_ssh::SshParams::new("127.0.0.1", "root");
                sp2.port = 12222;
                sp2.private_key_path = Some(format!("{}/.ssh/id_ed25519", env("HOME")));
                let conn2 = std::sync::Arc::new(
                    lm_ssh::SshConnection::connect(&sp2)
                        .await
                        .map_err(|e| e.to_string())?,
                );
                let handle = conn2
                    .clone()
                    .start_remote_tunnel("127.0.0.1", 18099, "127.0.0.1", 18098)
                    .await
                    .map_err(|e| e.to_string())?;
                let out = conn
                    .exec_command("curl -s --max-time 10 http://127.0.0.1:18099/")
                    .await
                    .map_err(|e| e.to_string())?;
                let stats = handle.stats();
                handle.stop();
                if out.stdout.contains("lm-remote-ok") {
                    Ok(format!("服务器侧 curl 回连本地成功 stats={stats:?}"))
                } else {
                    Err(format!("stdout={:?} stderr={:?}", out.stdout, out.stderr))
                }
            }
            .await;
            report("隧道-远程转发", remote_res);
            let _ = conn.disconnect().await;
        }
        Err(e) => report("SSH connect", Err(e.to_string())),
    }

    println!(
        "\n=== 汇总 PASS={} FAIL={} ===",
        PASS.load(Ordering::SeqCst),
        FAIL.load(Ordering::SeqCst)
    );
    if FAIL.load(Ordering::SeqCst) > 0 {
        std::process::exit(1);
    }
}
