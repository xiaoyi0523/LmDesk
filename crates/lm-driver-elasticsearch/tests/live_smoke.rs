//! 真实例冒烟（审计数据源第 6/22 条）：env 门控，未设
//! LM_ELASTICSEARCH_HOST 时跳过。真实例矩阵见 crates/lm-db/tests/integration/。
use lm_db::{ConnectionParams, DbDriver};
use lm_driver_elasticsearch::ElasticsearchDriver;

fn params() -> Option<ConnectionParams> {
    let host = std::env::var("LM_ELASTICSEARCH_HOST").ok()?;
    Some(ConnectionParams {
        host: Some(host),
        port: std::env::var("LM_ELASTICSEARCH_PORT").ok().and_then(|v| v.parse().ok()),
        username: std::env::var("LM_ELASTICSEARCH_USER").ok(),
        password: std::env::var("LM_ELASTICSEARCH_PASSWORD").ok(),
        database: std::env::var("LM_ELASTICSEARCH_DATABASE").ok(),
        ..Default::default()
    })
}

#[tokio::test]
async fn live_smoke() {
    let Some(p) = params() else {
        eprintln!("跳过真实例冒烟：未设 LM_ELASTICSEARCH_HOST");
        return;
    };
    ElasticsearchDriver.test_connection(&p).await.expect("test_connection");
    let results = ElasticsearchDriver.execute(&p, "GET /").await.expect("execute 冒烟语句");
    assert!(!results.is_empty(), "冒烟语句应返回结果集");
    let limited = ElasticsearchDriver.execute_limited(&p, "GET /", 1).await.expect("execute_limited");
    assert!(!limited.is_empty());
    let mut session = ElasticsearchDriver.open_session(&p).await.expect("open_session");
    let in_session = session.execute("GET /").await.expect("会话内执行");
    assert!(!in_session.is_empty());
    session.close().await.expect("会话关闭");
}
