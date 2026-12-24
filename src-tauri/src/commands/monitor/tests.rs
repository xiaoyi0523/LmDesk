use super::*;

#[test]
fn sampler_config_normalizes() {
    let config = SamplerConfig {
        interval_ms: 10,
        history_interval_ms: 1,
        retention_days: 9999,
        ..Default::default()
    }
    .normalized();
    assert_eq!(config.interval_ms, 500);
    assert_eq!(config.history_interval_ms, 1000);
    assert_eq!(config.retention_days, 3650);
    // 前端只传部分字段也能反序列化
    let partial: SamplerConfig =
        serde_json::from_str(r#"{"interval_ms":2000}"#).unwrap();
    assert_eq!(partial.interval_ms, 2000);
    assert!(partial.include_processes);
    assert_eq!(partial.retention_days, 7);
}

#[test]
fn evict_source_clears_monitor_caches() {
    // MON-03：删源清差分基线/节流，Docker 过期差分一并清、新的留
    let state = MonitorState::new();
    state.remote_prev.lock().unwrap().insert(
        "a1".into(),
        (lm_ssh::ServerMetrics::default(), std::time::Instant::now()),
    );
    state.last_history_write_ms.lock().unwrap()
        .insert("a1".into(), 123);
    let now = lm_monitor::now_ms();
    state.docker_prev.lock().unwrap()
        .insert("old".into(), (0, 0, 0, 0, now - 601_000));
    state.docker_prev.lock().unwrap()
        .insert("new".into(), (0, 0, 0, 0, now));
    state.evict_source("a1");
    assert!(state.remote_prev.lock().unwrap().is_empty());
    assert!(state.last_history_write_ms.lock().unwrap().is_empty());
    let docker = state.docker_prev.lock().unwrap();
    assert!(!docker.contains_key("old"));
    assert!(docker.contains_key("new"));
}

#[test]
fn remote_source_prefers_asset_id() {
    let mut asset = Asset {
        id: "a1".into(),
        name: "srv".into(),
        kind: AssetKind::Ssh,
        group: None,
        host: Some("10.0.0.1".into()),
        port: None,
        username: None,
        password: None,
        database: None,
        extra: serde_json::json!({}),
        created_at: 0,
        updated_at: 0,
        last_connected_at: None,
        deleted_at: None,
        favorite: false,
        tags: Vec::new(),
    };
    assert_eq!(remote_source(&asset), "a1");
    asset.id = String::new();
    assert_eq!(remote_source(&asset), "ssh:10.0.0.1");
}
