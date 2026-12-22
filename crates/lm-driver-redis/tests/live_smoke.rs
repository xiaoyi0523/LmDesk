//! 真实例冒烟（审计数据源第 6/22 条）：env 门控，未设
//! LM_REDIS_HOST 时跳过。真实例矩阵见 crates/lm-db/tests/integration/。
use lm_db::{ConnectionParams, DbDriver};
use lm_driver_redis::RedisDriver;

fn params() -> Option<ConnectionParams> {
    let host = std::env::var("LM_REDIS_HOST").ok()?;
    Some(ConnectionParams {
        host: Some(host),
        port: std::env::var("LM_REDIS_PORT").ok().and_then(|v| v.parse().ok()),
        username: std::env::var("LM_REDIS_USER").ok(),
        password: std::env::var("LM_REDIS_PASSWORD").ok(),
        database: std::env::var("LM_REDIS_DATABASE").ok(),
        ..Default::default()
    })
}

#[tokio::test]
async fn live_smoke() {
    let Some(p) = params() else {
        eprintln!("跳过真实例冒烟：未设 LM_REDIS_HOST");
        return;
    };
    RedisDriver.test_connection(&p).await.expect("test_connection");
    let results = RedisDriver.execute(&p, "PING").await.expect("execute 冒烟语句");
    assert!(!results.is_empty(), "冒烟语句应返回结果集");
    let limited = RedisDriver.execute_limited(&p, "PING", 1).await.expect("execute_limited");
    assert!(!limited.is_empty());
    let mut session = RedisDriver.open_session(&p).await.expect("open_session");
    let in_session = session.execute("PING").await.expect("会话内执行");
    assert!(!in_session.is_empty());
    session.close().await.expect("会话关闭");
}

#[tokio::test]
async fn live_big_keys_chunk() {
    let Some(p) = params() else {
        eprintln!("跳过真实例大 key：未设 LM_REDIS_HOST");
        return;
    };
    // 种三类大 key（独立前缀，测后清理）
    RedisDriver.execute(&p, &format!("SET lmtest:big:str {}", "x".repeat(60_000))).await.expect("seed string");
    let mut hset = String::from("HSET lmtest:big:hash");
    for i in 0..500 { hset += &format!(" f{i} v{i}"); }
    RedisDriver.execute(&p, &hset).await.expect("seed hash");
    RedisDriver.execute(&p, "SET lmtest:big:small hi").await.expect("seed small");
    RedisDriver.execute(&p, "EXPIRE lmtest:big:str 3600").await.expect("expire");

    let mut cursor = 0u64;
    let mut items = Vec::new();
    let mut scanned = 0usize;
    loop {
        let r = RedisDriver.big_keys_chunk(&p, "lmtest:big:*", cursor, 2).await.expect("chunk");
        cursor = r["cursor"].as_u64().unwrap();
        scanned += r["scanned"].as_u64().unwrap() as usize;
        items.extend(r["items"].as_array().unwrap().iter().cloned());
        if cursor == 0 { break; }
    }
    assert_eq!(scanned, 3, "分批应扫全 3 个键: {items:?}");
    items.sort_by_key(|it| std::cmp::Reverse(it["memory"].as_i64().unwrap_or(-1)));
    assert_eq!(items[0]["key"], "lmtest:big:str");
    assert_eq!(items[0]["type"], "string");
    assert!(items[0]["memory"].as_i64().unwrap() > 60_000);
    assert_eq!(items[0]["length"], 60_000);
    assert!(items[0]["ttl"].as_i64().unwrap() > 0);
    let hash = items.iter().find(|it| it["key"] == "lmtest:big:hash").unwrap();
    assert_eq!(hash["length"], 500);
    RedisDriver.execute(&p, "DEL lmtest:big:str lmtest:big:hash lmtest:big:small").await.expect("cleanup");
}
