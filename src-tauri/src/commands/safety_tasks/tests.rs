use super::*;
#[test]
fn hmac_signature_stable() {
    assert_eq!(hmac_sha256_hex("secret", "hello"),
        hmac_sha256_hex("secret", "hello"));
    assert_eq!(hmac_sha256_hex("secret", "hello").len(), 64);
    assert_ne!(hmac_sha256_hex("secret", "hello"),
        hmac_sha256_hex("secret", "hellp"));
}
#[test]
fn s11_missed_policy_spec_overrides_enum() {
    let mut sch: lm_core::Schedule = serde_json::from_value(
        serde_json::json!({ "id": "s1", "name": "t", "kind": "daily",
            "hour": 9, "minute": 0, "enabled": true,
            "missed": "skip",
            "payload": { "action": "remind" } })).unwrap();
    assert_eq!(missed_policy_of(&sch), "skip");
    sch.payload = serde_json::json!({ "action": "pipeline",
        "spec": { "policies": { "miss": "latest" },
            "steps": [], "targets": [], "triggers": [] } });
    assert_eq!(missed_policy_of(&sch), "latest");
    sch.payload = serde_json::json!({ "action": "pipeline",
        "spec": { "policies": { "miss": "all" },
            "steps": [], "targets": [], "triggers": [] } });
    assert_eq!(missed_policy_of(&sch), "all");
}
#[test]
fn quote_and_literal_escape() {
    assert_eq!(quote_ident(AssetKind::Mysql, "a`b"), "`a``b`");
    assert_eq!(sql_literal(&Some("o'clock".into())), "'o''clock'");
    assert_eq!(sql_literal(&None), "NULL");
}

#[test]
fn guard_generic_write_cannot_bypass_always_binding() {
    // always 规则禁止通用直写（只能走专用命令绑定已批准审批）
    assert!(validate_guard_state_write("ai_always_allow",
        &serde_json::json!([{"tool": "bash", "scope": {}}])).is_err());
    assert!(validate_guard_state_write("ai_always_allow",
        &serde_json::json!([])).is_err());
    // 静默权限严格校验：已知布尔开关可写，未知键/非布尔/非对象拒绝
    assert!(validate_guard_state_write("ai_silent_perms",
        &serde_json::json!({"fullTrust": true, "silentRead": false})).is_ok());
    assert!(validate_guard_state_write("ai_silent_perms",
        &serde_json::json!({"allowEverything": true})).is_err());
    assert!(validate_guard_state_write("ai_silent_perms",
        &serde_json::json!({"fullTrust": "yes"})).is_err());
    assert!(validate_guard_state_write("ai_silent_perms",
        &serde_json::json!(true)).is_err());
    // 其他 guard 键不受影响
    assert!(validate_guard_state_write("ai_raw_exempt_assets",
        &serde_json::json!(["a1"])).is_ok());
}
