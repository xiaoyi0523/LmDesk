//! 真实例冒烟（审计数据源第 6/22 条）：env 门控，未设
//! LM_TDENGINE_HOST 时跳过。真实例矩阵见 crates/lm-db/tests/integration/。
use lm_db::{ConnectionParams, DbDriver};
use lm_driver_tdengine::TdengineDriver;

fn params() -> Option<ConnectionParams> {
    let host = std::env::var("LM_TDENGINE_HOST").ok()?;
    Some(ConnectionParams {
        host: Some(host),
        port: std::env::var("LM_TDENGINE_PORT").ok().and_then(|v| v.parse().ok()),
        username: std::env::var("LM_TDENGINE_USER").ok(),
        password: std::env::var("LM_TDENGINE_PASSWORD").ok(),
        database: std::env::var("LM_TDENGINE_DATABASE").ok(),
        ..Default::default()
    })
}

#[tokio::test]
async fn live_smoke() {
    let Some(p) = params() else {
        eprintln!("跳过真实例冒烟：未设 LM_TDENGINE_HOST");
        return;
    };
    TdengineDriver.test_connection(&p).await.expect("test_connection");
    let results = TdengineDriver.execute(&p, "SHOW DATABASES").await.expect("execute 冒烟语句");
    assert!(!results.is_empty(), "冒烟语句应返回结果集");
    let limited = TdengineDriver.execute_limited(&p, "SHOW DATABASES", 1).await.expect("execute_limited");
    assert!(!limited.is_empty());
    let mut session = TdengineDriver.open_session(&p).await.expect("open_session");
    let in_session = session.execute("SHOW DATABASES").await.expect("会话内执行");
    assert!(!in_session.is_empty());
    session.close().await.expect("会话关闭");
}
