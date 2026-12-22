//! 真实例冒烟（审计数据源第 6/22 条）：env 门控，未设
//! LM_DORIS_HOST 时跳过。真实例矩阵见 crates/lm-db/tests/integration/。
use lm_db::{ConnectionParams, DbDriver};
use lm_driver_doris::DorisDriver;

fn params() -> Option<ConnectionParams> {
    let host = std::env::var("LM_DORIS_HOST").ok()?;
    Some(ConnectionParams {
        host: Some(host),
        port: std::env::var("LM_DORIS_PORT").ok().and_then(|v| v.parse().ok()),
        username: std::env::var("LM_DORIS_USER").ok(),
        password: std::env::var("LM_DORIS_PASSWORD").ok(),
        database: std::env::var("LM_DORIS_DATABASE").ok(),
        ..Default::default()
    })
}

#[tokio::test]
async fn live_smoke() {
    let Some(p) = params() else {
        eprintln!("跳过真实例冒烟：未设 LM_DORIS_HOST");
        return;
    };
    DorisDriver.test_connection(&p).await.expect("test_connection");
    let results = DorisDriver.execute(&p, "SELECT 1 AS one").await.expect("execute 冒烟语句");
    assert!(!results.is_empty(), "冒烟语句应返回结果集");
    let limited = DorisDriver.execute_limited(&p, "SELECT 1 AS one", 1).await.expect("execute_limited");
    assert!(!limited.is_empty());
    let mut session = DorisDriver.open_session(&p).await.expect("open_session");
    let in_session = session.execute("SELECT 1 AS one").await.expect("会话内执行");
    assert!(!in_session.is_empty());
    session.close().await.expect("会话关闭");
}
