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
