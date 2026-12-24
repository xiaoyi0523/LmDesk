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
