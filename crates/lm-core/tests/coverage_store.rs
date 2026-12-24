//! lm-core 存储层补充测试：篡改/损坏、导入信封、备份、设置、标签分组、
//! 最近打开、隧道、健康、AI、审计链、guard 状态与快照、任务持久化。

use std::path::{Path, PathBuf};

use lm_core::audit::*;
use lm_core::guard::*;
use lm_core::task_center::*;
use lm_core::*;
use serde_json::json;

fn mem() -> AssetStore {
    AssetStore::open(Path::new(":memory:"), "pw").unwrap()
}

struct TempDb(PathBuf);
impl TempDb {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lm-core-cov-{tag}-{}-{}.db",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        TempDb(path)
    }
    fn open(&self) -> AssetStore {
        AssetStore::open(&self.0, "pw").unwrap()
    }
    fn raw(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(&self.0).unwrap()
    }
}
impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-journal", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
        }
    }
}

fn asset(name: &str) -> Asset {
    let mut a = Asset::new(name, AssetKind::Mysql);
    a.host = Some("db1".into());
    a
}

#[test]
fn store_tamper_and_corruption() {
    // salt 损坏
    let db = TempDb::new("salt");
    drop(db.open());
    db.raw().execute("UPDATE meta SET value='!!!not-base64' WHERE key='kdf_salt'", []).unwrap();
    assert!(matches!(AssetStore::open(&db.0, "pw"), Err(CoreError::Invalid(_))));
    // verifier 缺失
    let db = TempDb::new("noverifier");
    drop(db.open());
    db.raw().execute("DELETE FROM meta WHERE key='verifier'", []).unwrap();
    assert!(matches!(AssetStore::open(&db.0, "pw"), Err(CoreError::Invalid(_))));
    // verifier 明文不符（用另一库的 verifier 替换也解不开 -> WrongPassword）
    let db = TempDb::new("badverifier");
    drop(db.open());
    db.raw().execute("UPDATE meta SET value='AAAA' WHERE key='verifier'", []).unwrap();
    assert!(matches!(AssetStore::open(&db.0, "pw"), Err(CoreError::WrongPassword)));
    // 旧 ai_messages 缺列迁移
    let db = TempDb::new("aimigrate");
    {
        let conn = db.raw();
        conn.execute_batch(
            "CREATE TABLE ai_messages(id TEXT PRIMARY KEY, session_id TEXT, role TEXT,
             content TEXT, created_at INTEGER);",
        )
        .unwrap();
    }
    let store = db.open();
    let session = store.ai_session_create("旧库", None).unwrap();
    store.ai_message_append(&session.id, "user", "你好").unwrap();
    assert_eq!(store.ai_messages_list(&session.id).unwrap().len(), 1);
    drop(store);
    // secret_setting 明文无 enc: 前缀
    let db = TempDb::new("secret");
    let store = db.open();
    store.setting_set("k", "plaintext").unwrap();
    assert!(store.secret_setting_get("k").is_err());
    store.secret_setting_set("k2", "v2").unwrap();
    assert_eq!(store.secret_setting_get("k2").unwrap().as_deref(), Some("v2"));
    assert_eq!(store.secret_setting_get("missing").unwrap(), None);
    drop(store);
    db.raw().execute("UPDATE settings SET value='enc:garbage!!' WHERE key='k2'", []).unwrap();
    let store = db.open();
    assert!(store.secret_setting_get("k2").is_err());
    // empty_groups 损坏 JSON 回退空
    store.setting_set("empty_groups", "not json").unwrap();
    assert!(store.empty_groups().unwrap().is_empty());
    // schedule payload 损坏
    let sched = Schedule {
        kind: "interval".into(),
        interval_minutes: 5,
        payload: json!({"action": "remind"}),
        enabled: true,
        ..Default::default()
    };
    store.schedule_upsert(sched).unwrap();
    drop(store);
    db.raw().execute("UPDATE schedules SET payload='{broken'", []).unwrap();
    let store = db.open();
    assert!(store.schedule_list().is_err());
}

#[test]
fn store_import_envelope_branches() {
    let store = mem();
    store.create(asset("a")).unwrap();
    assert!(store.export_json_encrypted(Some("")).is_err());
    let encrypted = store.export_json_encrypted(Some("exp-pw")).unwrap();
    // 无密码 / 空密码导入加密文件
    assert!(matches!(store.import_json(&encrypted), Err(CoreError::ExportPasswordRequired)));
    assert!(matches!(
        store.import_json_encrypted(&encrypted, Some("")),
        Err(CoreError::ExportPasswordRequired)
    ));
    assert!(matches!(
        store.import_json_encrypted(&encrypted, Some("wrong")),
        Err(CoreError::WrongExportPassword)
    ));
    assert_eq!(store.import_json_encrypted(&encrypted, Some("exp-pw")).unwrap(), 1);
    // 信封字段损坏
    let mut env: serde_json::Value = serde_json::from_str(&encrypted).unwrap();
    env["version"] = json!(99);
    assert!(store.import_json_encrypted(&env.to_string(), Some("exp-pw")).is_err());
    env["version"] = json!(null);
    assert!(store.import_json_encrypted(&env.to_string(), Some("exp-pw")).is_err());
    let mut env2: serde_json::Value = serde_json::from_str(&encrypted).unwrap();
    env2.as_object_mut().unwrap().remove("salt");
    assert!(store.import_json_encrypted(&env2.to_string(), Some("exp-pw")).is_err());
    env2["salt"] = json!("!!!bad");
    assert!(store.import_json_encrypted(&env2.to_string(), Some("exp-pw")).is_err());
    let mut env3: serde_json::Value = serde_json::from_str(&encrypted).unwrap();
    env3.as_object_mut().unwrap().remove("data");
    assert!(store.import_json_encrypted(&env3.to_string(), Some("exp-pw")).is_err());
    // 其他形态
    assert!(store.import_json(r#"{"format":"other"}"#).is_err());
    assert!(store.import_json("42").is_err());
    assert!(store.import_json("{bad json").is_err());
    assert!(store.import_json(r#"[{"name":"x","kind":"oracle"}]"#).is_err());
    // 明文导入忽略密码、deleted_at 清空、空 id 生成
    let n = store
        .import_json_encrypted(
            r#"[{"name":"b","kind":"redis","deleted_at":123}]"#,
            Some("ignored"),
        )
        .unwrap();
    assert_eq!(n, 1);
    assert!(store.list(None).unwrap().iter().any(|a| a.name == "b" && a.deleted_at.is_none()));
}

#[test]
fn store_backup_and_prune() {
    let dir = std::env::temp_dir().join(format!("lm-core-backup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = TempDb::new("backup");
    let store = db.open();
    store.create(asset("a")).unwrap();
    // backup_to 父目录自动建
    let dest = dir.join("sub/backup.db");
    store.backup_to(&dest).unwrap();
    assert!(dest.exists());
    assert!(store.backup_to(&dest).is_err()); // 已存在不覆盖
    // backup_file_to 源不存在 / dest 已存在 / 正常
    assert!(AssetStore::backup_file_to(&dir.join("nope.db"), &dir.join("x.db")).is_err());
    assert!(AssetStore::backup_file_to(&db.0, &dest).is_err());
    let dest2 = dir.join("backup2.db");
    AssetStore::backup_file_to(&db.0, &dest2).unwrap();
    assert!(dest2.exists());
    // 非 UTF-8 路径
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bad = dir.join(std::ffi::OsStr::from_bytes(b"bad-\xff.db"));
        assert!(store.backup_to(&bad).is_err());
        assert!(AssetStore::backup_file_to(&db.0, &bad).is_err());
    }
    drop(store);
    // prune_backups：不存在目录、匹配/不匹配、keep=0 按 1
    assert_eq!(AssetStore::prune_backups(&dir.join("nope"), 2).unwrap(), 0);
    for i in 0..4 {
        std::fs::write(dir.join(format!("assets-backup-{i}.db")), b"x").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::fs::write(dir.join("other.db"), b"x").unwrap();
    std::fs::write(dir.join("assets-backup-note.txt"), b"x").unwrap();
    assert_eq!(AssetStore::prune_backups(&dir, 2).unwrap(), 2);
    assert_eq!(AssetStore::prune_backups(&dir, 0).unwrap(), 1);
    assert!(dir.join("other.db").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_settings_tags_groups_recent() {
    let store = mem();
    store.setting_set("a%b", "1").unwrap();
    store.setting_set("a_b", "2").unwrap();
    store.setting_set("axb", "3").unwrap();
    store.setting_set("a%b/c", "4").unwrap();
    // delete_prefix 转义 %：只删字面 a%b 前缀
    assert_eq!(store.setting_delete_prefix("a%b").unwrap(), 2);
    assert!(store.setting_get("axb").unwrap().is_some());
    assert!(store.setting_delete("axb").unwrap());
    assert!(!store.setting_delete("axb").unwrap());

    let mut a1 = asset("一");
    a1.group = Some("生产组".into());
    a1.tags = vec![Tag::new("重要"), Tag::new("旧")];
    let a1 = store.create(a1).unwrap();
    let mut a2 = asset("二");
    a2.group = Some("生产组".into());
    a2.tags = vec![Tag { name: "重要".into(), color: "#f00".into() }];
    let a2 = store.create(a2).unwrap();
    assert_eq!(store.tag_rename("", "x").unwrap(), 0);
    assert_eq!(store.tag_rename("旧", "旧").unwrap(), 0);
    assert_eq!(store.tag_rename("旧", "重要").unwrap(), 1); // 合并去重
    let list = store.tag_list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].2, 2);
    assert_eq!(store.tag_delete("").unwrap(), 0);
    assert_eq!(store.tag_delete("不存在").unwrap(), 0);
    assert_eq!(store.tag_delete("重要").unwrap(), 2);

    store.empty_groups_set(&[" 空组 ".into(), "空组".into(), "".into(), "生产组".into()]).unwrap();
    assert_eq!(store.empty_groups().unwrap(), vec!["空组", "生产组"]);
    assert_eq!(store.group_rename("", "x").unwrap(), 0);
    assert_eq!(store.group_rename("生产组", "生产组").unwrap(), 0);
    assert_eq!(store.group_rename("生产组", "核心组").unwrap(), 2);
    assert!(store.empty_groups().unwrap().contains(&"核心组".to_string()));
    assert_eq!(store.group_delete("").unwrap(), 0);
    assert_eq!(store.group_delete("核心组").unwrap(), 2);
    assert!(store.get(&a1.id).unwrap().unwrap().group.is_none());
    assert!(!store.empty_groups().unwrap().contains(&"核心组".to_string()));

    // recent
    assert!(!store.recent_record("missing").unwrap());
    assert!(store.recent_record(&a1.id).unwrap());
    assert!(store.recent_record(&a2.id).unwrap());
    assert!(store.recent_record(&a1.id).unwrap());
    assert_eq!(store.recent_list(0).unwrap().len(), 2);
    assert_eq!(store.recent_list(-5).unwrap().len(), 2);
    assert_eq!(store.recent_list(1).unwrap().len(), 1);
    assert_eq!(store.recent_list(99999).unwrap().len(), 2);
    assert_eq!(store.recent_list(2).unwrap()[0].open_count, 2);
    assert!(store.recent_remove(&a2.id).unwrap());
    assert!(!store.recent_remove(&a2.id).unwrap());
    store.delete(&a1.id).unwrap();
    assert!(!store.recent_record(&a1.id).unwrap()); // 已删
    assert_eq!(store.recent_clear().unwrap(), 1);
    // 超上限淘汰：建 55 个资产逐个记录
    let store2 = mem();
    for i in 0..55 {
        let a = store2.create(asset(&format!("资产{i}"))).unwrap();
        store2.recent_record(&a.id).unwrap();
    }
    assert_eq!(store2.recent_list(0).unwrap().len(), RECENT_OPENS_MAX);
}

#[test]
fn store_tunnels_health() {
    let store = mem();
    let base = TunnelConfig {
        name: "隧道".into(),
        kind: "local".into(),
        bind_port: 13306,
        target_host: Some("db1".into()),
        target_port: Some(3306),
        ..Default::default()
    };
    let created = store.tunnel_create(base.clone()).unwrap();
    assert!(!created.id.is_empty());
    // 重复 id
    assert!(store.tunnel_create(created.clone()).is_err());
    // update 空 id / 不存在
    assert!(store.tunnel_update(base.clone()).is_err());
    let mut ghost = base.clone();
    ghost.id = "ghost".into();
    assert!(matches!(store.tunnel_update(ghost), Err(CoreError::NotFound(_))));
    // dynamic 不需要目标
    let dyn_cfg = TunnelConfig {
        name: "动态".into(),
        kind: "dynamic".into(),
        bind_port: 11080,
        ..Default::default()
    };
    assert!(store.tunnel_create(dyn_cfg).is_ok());
    assert_eq!(store.tunnel_list().unwrap().len(), 2);
    assert!(store.tunnel_delete(&created.id).unwrap());
    assert!(!store.tunnel_delete(&created.id).unwrap());

    assert!(store.health_record(" ", true, None, None).is_err());
    let h = store.health_record("a1", false, None, Some("超时")).unwrap();
    assert_eq!(h.status, "offline");
    assert_eq!(h.last_success_at, None);
    let h = store.health_record("a1", true, Some(12), None).unwrap();
    assert_eq!(h.status, "online");
    assert!(h.last_success_at.is_some());
    let h = store.health_record("a1", false, None, Some("断开")).unwrap();
    assert!(h.last_success_at.is_some()); // 保留
    assert_eq!(store.health_list().unwrap().len(), 1);
    assert!(store.health_get("missing").unwrap().is_none());
}

#[test]
fn store_ai_branches() {
    let store = mem();
    let s = store.ai_session_create("  ", None).unwrap();
    assert_eq!(s.title, "新对话");
    // 首条 user 定标题（截 24 字）
    store.ai_message_append(&s.id, "user", "这是一个很长很长的问题标题内容超过二十四个字符了吧").unwrap();
    let list = store.ai_sessions_list().unwrap();
    assert_eq!(list[0].title.chars().count(), 24);
    // assistant 带 usage/reasoning
    let meta = AiMessageMeta {
        reasoning_content: "思考".into(),
        images: vec![],
        usage: Some((10, 20, 30)),
        ..Default::default()
    };
    store.ai_message_append_full(&s.id, "assistant", "回答", &meta).unwrap();
    let msgs = store.ai_messages_list(&s.id).unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[1].total_tokens, Some(30));
    assert_eq!(store.ai_sessions_list().unwrap()[0].total_tokens, 30);
    // 非法 role / 会话不存在
    assert!(store.ai_message_append(&s.id, "tool", "x").is_err());
    assert!(matches!(store.ai_message_append("ghost", "user", "x"), Err(CoreError::NotFound(_))));
    // 纯图片标题
    let s2 = store.ai_session_create("", Some("model-1")).unwrap();
    let meta = AiMessageMeta { images: vec!["data:image/png;base64,x".into()], ..Default::default() };
    store.ai_message_append_full(&s2.id, "user", "  ", &meta).unwrap();
    let list = store.ai_sessions_list().unwrap();
    assert_eq!(list.iter().find(|x| x.id == s2.id).unwrap().title, "图片消息");
    // 空内容无图不改标题
    let s3 = store.ai_session_create("", None).unwrap();
    store.ai_message_append(&s3.id, "user", "   ").unwrap();
    assert_eq!(store.ai_sessions_list().unwrap().iter().find(|x| x.id == s3.id).unwrap().title, "新对话");
    // update 四组合
    assert!(store.ai_session_update(&s3.id, Some("新标题"), Some("m2")).unwrap());
    assert!(store.ai_session_update(&s3.id, Some("更新"), None).unwrap());
    assert!(store.ai_session_update(&s3.id, None, Some("")).unwrap()); // 清空 model
    assert!(store.ai_session_update(&s3.id, Some("  "), None).unwrap()); // 空标题不改但存在
    assert!(!store.ai_session_update("ghost", None, None).unwrap());
    assert!(!store.ai_session_update("ghost", Some("x"), None).unwrap());
    let s3_now = store.ai_sessions_list().unwrap().into_iter().find(|x| x.id == s3.id).unwrap();
    assert_eq!(s3_now.title, "更新");
    assert_eq!(s3_now.model_id, None);
    assert!(store.ai_session_delete(&s3.id).unwrap());
    assert!(!store.ai_session_delete(&s3.id).unwrap());
    assert!(store.ai_messages_list("ghost").unwrap().is_empty());
}

#[test]
fn store_history_truncate_variants() {
    let store = mem();
    // 大数组 JSON
    let big_array = format!("[{}]", vec!["12345678"; 60_000].join(","));
    let entry = QueryHistory { sql: "select".into(), result_json: big_array, ..Default::default() };
    let saved = store.history_add(entry).unwrap();
    assert!(saved.result_json.len() <= QUERY_HISTORY_RESULT_MAX_BYTES + QUERY_HISTORY_TRUNCATION_MARKER.len());
    assert!(saved.result_json.ends_with(QUERY_HISTORY_TRUNCATION_MARKER));
    // 大字符串含转义
    let big_string = format!("\"{}\"", "\\n".repeat(200_000));
    let entry = QueryHistory { result_json: big_string, ..Default::default() };
    let saved = store.history_add(entry).unwrap();
    assert!(saved.result_json.ends_with(QUERY_HISTORY_TRUNCATION_MARKER));
    // 无逗号长串
    let entry = QueryHistory { result_json: "x".repeat(300_000), ..Default::default() };
    let saved = store.history_add(entry).unwrap();
    assert!(saved.result_json.ends_with(QUERY_HISTORY_TRUNCATION_MARKER));
    // Unicode 边界
    let entry = QueryHistory { result_json: "界".repeat(100_000), ..Default::default() };
    let saved = store.history_add(entry).unwrap();
    assert!(saved.result_json.ends_with(QUERY_HISTORY_TRUNCATION_MARKER));
    // 小结果不截断
    let entry = QueryHistory { result_json: "[1]".into(), ..Default::default() };
    assert_eq!(store.history_add(entry).unwrap().result_json, "[1]");
}

#[test]
fn store_audit_chain_and_filters() {
    let db = TempDb::new("audit");
    let store = db.open();
    for (i, result) in [AuditResult::Completed, AuditResult::Partial, AuditResult::Failed,
                        AuditResult::Cancelled, AuditResult::Unknown].iter().enumerate() {
        assert_eq!(AuditResult::parse(result.as_str()), *result);
        assert!(!result.label().is_empty());
        store.audit_append(AuditEntry {
            created_at: 1000 + i as i64,
            project: "p1".into(),
            asset_id: "a1".into(),
            asset_name: "订单库".into(),
            entrypoint: "sql".into(),
            action: "update password=abc123".into(),
            result: *result,
            task_id: "t1".into(),
            detail: "token=xyz".into(),
            ..Default::default()
        })
        .unwrap();
    }
    assert_eq!(AuditResult::parse("bogus"), AuditResult::Completed);
    let all = store.audit_list(&AuditFilter::default()).unwrap();
    assert_eq!(all.len(), 5);
    assert!(!all[0].action.contains("abc123"));
    assert_eq!(store.audit_verify_chain().unwrap(), None);
    // 过滤
    let f = AuditFilter { project: "p1".into(), entrypoint: "sql".into(), result: "failed".into(), ..Default::default() };
    assert_eq!(store.audit_count(&f).unwrap(), 1);
    let f = AuditFilter { from: Some(1002), to: Some(1003), ..Default::default() };
    assert_eq!(store.audit_list(&f).unwrap().len(), 2);
    let f = AuditFilter { target: "订单".into(), ..Default::default() };
    assert_eq!(store.audit_count(&f).unwrap(), 5);
    let f = AuditFilter { task_id: "t1".into(), asset_id: "a1".into(), limit: 2, offset: 1, ..Default::default() };
    assert_eq!(store.audit_list(&f).unwrap().len(), 2);
    assert_eq!(store.audit_prune(1002).unwrap(), 2);
    assert_eq!(store.audit_count(&AuditFilter::default()).unwrap(), 3);
    drop(store);
    // 篡改 detail -> 链校验报出
    db.raw().execute("UPDATE audit_log SET detail='tampered' WHERE created_at=1003", []).unwrap();
    let store = db.open();
    assert!(store.audit_verify_chain().unwrap().is_some());
    drop(store);
    // 篡改 prev_hash
    db.raw().execute("UPDATE audit_log SET detail='x', prev_hash='bogus' WHERE created_at=1004", []).unwrap();
    let store = db.open();
    assert!(store.audit_verify_chain().unwrap().is_some());
}

#[test]
fn store_guard_state_and_snapshot() {
    let db = TempDb::new("guard");
    let store = db.open();
    assert!(store.guard_state_get("unknown_key").is_err());
    assert!(store.guard_state_set("unknown_key", json!(1), None).is_err());
    assert!(store.guard_state_get("safety_policy").unwrap().is_none());
    let s1 = store.guard_state_set("safety_policy", json!({"a": 1}), None).unwrap();
    assert_eq!(s1.version, 1);
    assert!(store.guard_state_set("safety_policy", json!({"a": 2}), Some(99)).is_err());
    let s2 = store.guard_state_set("safety_policy", json!({"a": 2}), Some(1)).unwrap();
    assert_eq!(s2.version, 2);
    // redact_custom_rules 非法类型 / 非法规则
    assert!(store.guard_state_set("redact_custom_rules", json!("nope"), None).is_err());
    assert!(store.guard_state_set("redact_custom_rules", json!([{"pattern": "("}]), None).is_err());
    store
        .guard_state_set("redact_custom_rules", json!([{"name": "工号", "pattern": "EMP-\\d+"}]), None)
        .unwrap();
    assert_eq!(store.custom_redact_rules().len(), 1);
    drop(store);
    // guard_state 损坏 JSON（R04：独立 guard_state 表 + 版本列）
    db.raw()
        .execute("UPDATE guard_state SET value_enc='enc:garbage' WHERE key='safety_policy'", [])
        .unwrap();
    let store = db.open();
    assert!(store.guard_state_get("safety_policy").is_err());
    assert!(store.custom_redact_rules().len() == 1); // 另一键不受影响

    // 快照
    assert_eq!(store.snapshot_usage().unwrap(), (0, 0));
    let meta = store.snapshot_save("", "标题", "a1", &json!({"rows": [1, 2]})).unwrap();
    assert!(!meta.id.is_empty());
    assert_eq!(store.snapshot_get(&meta.id).unwrap(), Some(json!({"rows": [1, 2]})));
    assert_eq!(store.snapshot_list().unwrap().len(), 1);
    assert!(store.snapshot_update_status(&meta.id, "restored").unwrap());
    assert!(!store.snapshot_update_status("ghost", "x").unwrap());
    assert!(store.snapshot_get("ghost").unwrap().is_none());
    // 超单条上限
    let big = json!({"data": "x".repeat(SNAPSHOT_MAX_BYTES)});
    assert!(store.snapshot_save("big", "", "", &big).is_err());
    // 同 id 覆盖
    store.snapshot_save(&meta.id, "新标题", "a1", &json!({"rows": []})).unwrap();
    assert_eq!(store.snapshot_list().unwrap().len(), 1);
    assert!(store.snapshot_delete(&meta.id).unwrap());
    assert!(!store.snapshot_delete(&meta.id).unwrap());
    // 篡改 hash / payload
    let meta = store.snapshot_save("snap1", "", "", &json!({"a": 1})).unwrap();
    drop(store);
    db.raw().execute("UPDATE change_snapshots SET hash='bogus' WHERE id='snap1'", []).unwrap();
    let store = db.open();
    assert!(store.snapshot_get(&meta.id).is_err());
    drop(store);
    db.raw().execute("UPDATE change_snapshots SET payload_enc='garbage' WHERE id='snap1'", []).unwrap();
    let store = db.open();
    assert!(store.snapshot_get(&meta.id).is_err());
}

#[test]
fn store_task_persistence() {
    let store = mem();
    let mut task = TaskRecord::new("backup", "备份");
    task.project = "p1".into();
    task.status = TaskStatus::Failed;
    task.attempt = 0;
    task.log = format!("{}END", "x".repeat(300 * 1024));
    task.error = "password=abc123".into();
    let saved = store.task_upsert(task).unwrap();
    assert_eq!(saved.log.len(), 256 * 1024);
    assert!(saved.log.ends_with("END"));
    assert!(!saved.error.contains("abc123"));
    let got = store.task_get(&saved.id).unwrap().unwrap();
    assert_eq!(got.attempt, 1); // attempt=0 落库按 1
    let mut t2 = TaskRecord::new("query", "查询");
    t2.project = "p2".into();
    t2.status = TaskStatus::Running;
    t2.is_write = true;
    store.task_upsert(t2).unwrap();
    assert_eq!(store.task_list(Some("p1"), None, 0).unwrap().len(), 1);
    assert_eq!(store.task_list(None, Some("running"), 10).unwrap().len(), 1);
    assert_eq!(store.task_list(None, None, 1).unwrap().len(), 1);
    assert_eq!(store.task_list(Some(" "), Some(""), 0).unwrap().len(), 2);
    assert!(store.task_get("ghost").unwrap().is_none());
    // 重启核对：running 写任务 -> unknown
    let changed = store.task_reconcile_on_startup().unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].status, TaskStatus::Unknown);
    assert_eq!(store.task_clear_finished().unwrap(), 1); // failed 一条
    // schedule upsert/list/delete
    let sched = Schedule {
        kind: "daily".into(),
        hour: 3,
        tz_name: "Asia/Shanghai".into(),
        payload: json!({"action": "remind"}),
        enabled: true,
        ..Default::default()
    };
    let saved = store.schedule_upsert(sched).unwrap();
    assert!(!saved.id.is_empty() && saved.anchor_at > 0 && saved.next_run_at > 0);
    assert_eq!(saved.tz_offset_minutes, 480);
    assert_eq!(store.schedule_list().unwrap().len(), 1);
    assert!(store.schedule_delete(&saved.id).unwrap());
    assert!(!store.schedule_delete(&saved.id).unwrap());
    let bad = Schedule { kind: "bogus".into(), ..Default::default() };
    assert!(store.schedule_upsert(bad).is_err());
}
