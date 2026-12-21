//! Redis 哨兵/集群真环境测试（默认忽略，需本地起真实例）：
//! LM_SENTINEL_PORT / LM_CLUSTER_PORT 环境变量指定种子端口，
//! cargo test -p lm-driver-redis --test sentinel_cluster_live -- --ignored --nocapture

use lm_db::{ConnectionParams, DbDriver};
use lm_driver_redis::RedisDriver;
use serde_json::json;

fn env_port(key: &str) -> u16 {
    std::env::var(key)
        .unwrap_or_else(|_| panic!("缺少环境变量 {key}"))
        .parse()
        .unwrap()
}

#[tokio::test]
#[ignore]
async fn sentinel_live() {
    let p = ConnectionParams {
        host: Some("127.0.0.1".into()),
        port: Some(env_port("LM_SENTINEL_PORT")),
        // 常规账号 = 哨兵认证；主节点用户/密码 = 数据节点认证
        password: Some("sentinelpw".into()),
        extra: json!({"config": {
            "redisMode": "哨兵",
            "sentinelName": "mymaster",
            "sentinelPassword": "masterpw",
            "timeout": 10
        }}),
        ..Default::default()
    };
    RedisDriver.test_connection(&p).await.unwrap();
    RedisDriver
        .set_string(&p, "lm:sentinel:probe", "ok")
        .await
        .unwrap();
    assert_eq!(
        RedisDriver.get_string(&p, "lm:sentinel:probe").await.unwrap(),
        Some("ok".to_string())
    );
    let tree = RedisDriver.metadata_tree(&p).await.unwrap();
    assert!(!tree.is_empty(), "{tree:?}");
    RedisDriver.delete(&p, &["lm:sentinel:probe"]).await.unwrap();
    println!("[PASS] Redis 哨兵真连接读写");
}

#[tokio::test]
#[ignore]
async fn cluster_live() {
    let p = ConnectionParams {
        host: Some("127.0.0.1".into()),
        port: Some(env_port("LM_CLUSTER_PORT")),
        extra: json!({"config": {"redisMode": "集群", "timeout": 10}}),
        ..Default::default()
    };
    RedisDriver.test_connection(&p).await.unwrap();
    RedisDriver
        .set_string(&p, "lm:cluster:probe", "ok")
        .await
        .unwrap();
    assert_eq!(
        RedisDriver.get_string(&p, "lm:cluster:probe").await.unwrap(),
        Some("ok".to_string())
    );
    let (cursor, keys) = RedisDriver.scan_keys(&p, "lm:cluster:*", 0, 100).await.unwrap();
    let _ = cursor;
    assert!(keys.iter().any(|k| k == "lm:cluster:probe"), "{keys:?}");
    let tree = RedisDriver.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 1, "集群元数据只回 db0: {tree:?}");
    RedisDriver.delete(&p, &["lm:cluster:probe"]).await.unwrap();
    println!("[PASS] Redis 集群真连接读写");
}
