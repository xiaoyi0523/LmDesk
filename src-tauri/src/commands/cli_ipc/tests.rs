//! cli_ipc 单测：同名消歧、send 类型校验、ts/大小/版本校验、原子消费、lease。

use super::poller::{consume_request, validate_request_json, MAX_REQUEST_BYTES};
use super::*;

fn asset(id: &str, name: &str, kind: AssetKind) -> Asset {
    Asset {
        id: id.into(),
        name: name.into(),
        kind,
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
    }
}

#[test]
fn resolve_asset_id_exact_and_name_disambiguation() {
    let assets = vec![
        asset("db-1", "生产库", AssetKind::Mysql),
        asset("db-2", "生产库", AssetKind::Mysql),
        asset("ssh-1", "跳板机", AssetKind::Ssh),
    ];
    // asset_id 精确命中同名中的第二个，不被名字带偏
    assert_eq!(resolve_asset(&assets, Some("db-2"), Some("生产库")).unwrap().id, "db-2");
    // asset_id 不存在不回退名字
    assert!(resolve_asset(&assets, Some("nope"), Some("跳板机")).is_err());
    // 名字唯一命中
    assert_eq!(resolve_asset(&assets, None, Some("跳板机")).unwrap().id, "ssh-1");
    // 同名多义报错并列候选 id
    let err = resolve_asset(&assets, None, Some("生产库")).unwrap_err();
    assert!(err.contains("db-1") && err.contains("db-2"), "err={err}");
    // 找不到/缺目标
    assert!(resolve_asset(&assets, None, Some("不存在")).is_err());
    assert!(resolve_asset(&assets, None, None).is_err());
    assert!(resolve_asset(&assets, Some("  "), Some("跳板机")).is_ok());
}

#[test]
fn send_kind_only_terminal_assets() {
    assert!(check_send_kind(&asset("s1", "a", AssetKind::Ssh)).is_ok());
    assert!(check_send_kind(&asset("s2", "b", AssetKind::LocalTerminal)).is_ok());
    for kind in [AssetKind::Mysql, AssetKind::Redis, AssetKind::Docker, AssetKind::Ftp] {
        let err = check_send_kind(&asset("x", "库", kind)).unwrap_err();
        assert!(err.contains("只支持 SSH/本地终端"), "err={err}");
    }
}

fn req_json(patch: serde_json::Value) -> serde_json::Value {
    let mut base = serde_json::json!({
        "cmd": "open",
        "arg": "跳板机",
        "request_id": uuid::Uuid::new_v4().to_string(),
        "ts": 1_700_000_000i64,
        "token": "t",
        "v": 1,
    });
    if let (Some(b), Some(p)) = (base.as_object_mut(), patch.as_object()) {
        for (k, v) in p {
            if v.is_null() {
                b.remove(k);
            } else {
                b.insert(k.clone(), v.clone());
            }
        }
    }
    base
}

#[test]
fn validate_request_ts_version_uuid() {
    let now = 1_700_000_000i64;
    assert!(validate_request_json(&req_json(serde_json::json!({})), now).is_ok());
    // ts 缺失/过期/未来超窗都拒绝
    assert!(validate_request_json(&req_json(serde_json::json!({"ts": null})), now).is_err());
    assert!(validate_request_json(&req_json(serde_json::json!({"ts": now - 61})), now).is_err());
    assert!(validate_request_json(&req_json(serde_json::json!({"ts": now + 61})), now).is_err());
    assert!(validate_request_json(&req_json(serde_json::json!({"ts": now - 60})), now).is_ok());
    // v 版本不对拒绝
    assert!(validate_request_json(&req_json(serde_json::json!({"v": 2})), now).is_err());
    assert!(validate_request_json(&req_json(serde_json::json!({"v": "1"})), now).is_err());
    // request_id 非 UUID / 缺失拒绝
    assert!(validate_request_json(&req_json(serde_json::json!({"request_id": "abc"})), now).is_err());
    assert!(validate_request_json(&req_json(serde_json::json!({"request_id": null})), now).is_err());
    // cmd 缺失拒绝；asset_id/lease_id 透传
    assert!(validate_request_json(&req_json(serde_json::json!({"cmd": null})), now).is_err());
    let r = validate_request_json(
        &req_json(serde_json::json!({"asset_id": "ssh-1", "lease_id": "L1"})),
        now,
    )
    .unwrap();
    assert_eq!(r.asset_id.as_deref(), Some("ssh-1"));
    assert_eq!(r.lease_id.as_deref(), Some("L1"));
    // 旧字段名 id/kind 兼容映射，但校验不放宽
    let legacy = serde_json::json!({
        "kind": "list",
        "id": uuid::Uuid::new_v4().to_string(),
        "ts": now,
        "token": "t",
    });
    assert_eq!(validate_request_json(&legacy, now).unwrap().cmd, "list");
}

#[test]
fn atomic_consume_only_one_winner() {
    let base = std::env::temp_dir().join(format!("lmdesk-cli-ipc-test-{}", uuid::Uuid::new_v4()));
    let req_dir = base.join("requests");
    let processing = base.join("processing");
    std::fs::create_dir_all(&req_dir).unwrap();
    std::fs::create_dir_all(&processing).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let path = req_dir.join(format!("{id}.json"));
    std::fs::write(&path, "{}").unwrap();

    let first = consume_request(&path, &processing).expect("首次消费应成功");
    assert!(first.exists() && !path.exists());
    // 第二个消费者 rename 同一源文件必然失败，不会重复执行
    assert!(consume_request(&path, &processing).is_none());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn request_size_limit_constant() {
    assert_eq!(MAX_REQUEST_BYTES, 256 * 1024);
}

#[test]
fn lease_lifecycle_and_gate() {
    let asset_id = format!("lease-test-{}", uuid::Uuid::new_v4());
    let lease = claim_lease(&asset_id, "测试 CLI").unwrap();
    assert!(!lease.lease_id.is_empty());
    assert!(lease.expires_at > now_secs());
    // 重复认领冲突
    assert!(claim_lease(&asset_id, "另一个").is_err());
    // validate 只认匹配 lease
    assert!(validate_lease(&asset_id, &lease.lease_id));
    assert!(!validate_lease(&asset_id, "wrong"));
    assert!(!validate_lease(&asset_id, ""));
    // 无 lease/错 lease 不能 release，force 可以
    assert!(!release_lease(&asset_id, None, false));
    assert!(!release_lease(&asset_id, Some("wrong"), false));
    assert!(current_lease(&asset_id).is_some());
    assert!(release_lease(&asset_id, Some(&lease.lease_id), false));
    assert!(current_lease(&asset_id).is_none());
    // force 释放（GUI 路径）
    let lease2 = claim_lease(&asset_id, "测试 CLI").unwrap();
    assert!(release_lease(&asset_id, None, true));
    assert!(!validate_lease(&asset_id, &lease2.lease_id));
}

#[test]
fn terminal_write_blocked_when_claimed_except_prefill() {
    let asset_id = format!("write-test-{}", uuid::Uuid::new_v4());
    let session = format!("sess-{}", uuid::Uuid::new_v4());
    register_terminal_session(&session, &asset_id);
    // 未认领：放行
    assert!(check_terminal_write(&session, "ls\r").is_ok());
    let lease = claim_lease(&asset_id, "CLI").unwrap();
    // 已认领：GUI 输入拒绝
    assert!(check_terminal_write(&session, "l").is_err());
    assert!(check_terminal_write(&session, "\r").is_err());
    // CLI prefill 精确文本放行一次，第二次同文本不再放行
    grant_prefill_allowance(&asset_id, "echo hi");
    assert!(check_terminal_write(&session, "echo hi").is_ok());
    assert!(check_terminal_write(&session, "echo hi").is_err());
    // 换行压缩形态也放行（前端 prefillCmd 行为）
    grant_prefill_allowance(&asset_id, "echo a\necho b");
    assert!(check_terminal_write(&session, "echo a echo b").is_ok());
    release_lease(&asset_id, Some(&lease.lease_id), false);
    assert!(check_terminal_write(&session, "ls\r").is_ok());
    unregister_terminal_session(&session);
    // 未登记 session 不拦
    assert!(check_terminal_write("unknown-session", "x").is_ok());
}

#[test]
fn diagnose_run_asset_attribution() {
    // C01：A/B 双资产与无归属记录的归属判定
    let mk = |asset_id: &str, payload: serde_json::Value| {
        let mut r: lm_core::TaskRecord =
            serde_json::from_value(serde_json::json!({
                "kind": "schedule", "payload": payload,
            })).unwrap();
        r.asset_id = asset_id.to_string();
        r
    };
    let a = mk("asset-a", serde_json::json!({}));
    assert_eq!(super::diagnose::run_asset_ids(&a), vec!["asset-a"]);
    // 跨资产：spec.targets 两目标都保留
    let ab = mk("", serde_json::json!({"spec": {"targets": [
        {"asset_id": "asset-a"}, {"asset_id": "asset-b"}]}}));
    assert_eq!(super::diagnose::run_asset_ids(&ab),
        vec!["asset-a", "asset-b"]);
    // 无归属：空集合（diagnose 单列 unattributed，不混入目标）
    let none = mk("", serde_json::json!({"spec": {"steps": []}}));
    assert!(super::diagnose::run_asset_ids(&none).is_empty());
    // local 目标不算资产归属
    let local = mk("local", serde_json::json!({}));
    assert!(super::diagnose::run_asset_ids(&local).is_empty());
}
