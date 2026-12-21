//! lm-core 全路径补充测试（公开 API）：CRUD 边界、搜索转义、回收站、
//! 加密篡改、导入导出异常、设置、备份。

use std::path::PathBuf;

use lm_core::{Asset, AssetKind, AssetStore, CoreError};

struct TempDb(PathBuf);
impl TempDb {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("lm-core-extra-{}.db", uuid_like())))
    }
    fn open(&self, pw: &str) -> AssetStore {
        AssetStore::open(&self.0, pw).unwrap()
    }
}
impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-journal", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
        }
    }
}

/// 不引入 uuid dev 依赖的唯一后缀。
fn uuid_like() -> String {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{}-{n}", std::process::id())
}

fn asset(name: &str, kind: AssetKind) -> Asset {
    let mut a = Asset::new(name, kind);
    a.host = Some("127.0.0.1".into());
    a.username = Some("user".into());
    a.password = Some("pw-secret".into());
    a
}

#[test]
fn all_kinds_roundtrip_with_default_ports() {
    let db = TempDb::new();
    let store = db.open("pw");
    for kind in AssetKind::ALL {
        let created = store.create(asset(&format!("连接-{kind}"), kind)).unwrap();
        assert_eq!(created.port, kind.default_port(), "{kind}");
        let got = store.get(&created.id).unwrap().unwrap();
        assert_eq!(got.kind, kind);
        assert_eq!(got.password.as_deref(), Some("pw-secret"));
    }
    assert_eq!(store.count().unwrap(), AssetKind::ALL.len() as i64);
    // 每种 kind 都能按 kind 字符串搜到
    for kind in AssetKind::ALL {
        let hits = store.list(Some(kind.as_str())).unwrap();
        assert!(hits.iter().any(|a| a.kind == kind), "{kind}");
    }
}

#[test]
fn create_preset_id_timestamps_and_duplicate_id() {
    let db = TempDb::new();
    let store = db.open("pw");
    let mut a = asset("预设", AssetKind::Redis);
    a.id = "my-fixed-id".into();
    a.created_at = 111;
    a.updated_at = 222;
    let created = store.create(a.clone()).unwrap();
    assert_eq!(created.id, "my-fixed-id");
    assert_eq!(created.created_at, 111);
    assert_eq!(created.updated_at, 222);
    // 重复 id 报错且不覆盖原连接
    let mut dup = asset("冒名", AssetKind::Redis);
    dup.id = "my-fixed-id".into();
    assert!(store.create(dup).is_err());
    assert_eq!(store.get("my-fixed-id").unwrap().unwrap().name, "预设");
    assert_eq!(store.count().unwrap(), 1);
}

#[test]
fn update_preserves_last_connected_and_ignores_deleted_flag() {
    let db = TempDb::new();
    let store = db.open("pw");
    let created = store.create(asset("a", AssetKind::Mysql)).unwrap();
    assert!(store.touch(&created.id).unwrap());
    let before = store.get(&created.id).unwrap().unwrap();
    assert!(before.last_connected_at.is_some());

    let mut edited = before.clone();
    edited.name = "a2".into();
    edited.last_connected_at = None; // 传 None 保留原值
    edited.deleted_at = Some(999); // 更新不改变删除状态
    let updated = store.update(edited).unwrap();
    assert_eq!(updated.last_connected_at, before.last_connected_at);
    assert_eq!(updated.deleted_at, None);
    assert_eq!(store.get(&created.id).unwrap().unwrap().name, "a2");
    assert_eq!(store.trash_list().unwrap().len(), 0);
}

#[test]
fn touch_does_not_change_updated_at() {
    let db = TempDb::new();
    let store = db.open("pw");
    let mut a = asset("a", AssetKind::Ssh);
    a.created_at = 1000;
    a.updated_at = 1000;
    let created = store.create(a).unwrap();
    assert!(store.touch(&created.id).unwrap());
    let got = store.get(&created.id).unwrap().unwrap();
    assert_eq!(got.updated_at, 1000);
    assert!(got.last_connected_at.unwrap() > 1000);
}

#[test]
fn search_escapes_like_wildcards_and_matches_group_username() {
    let db = TempDb::new();
    let store = db.open("pw");
    let mut a = asset("100%_done", AssetKind::Mysql);
    a.group = Some("生产组".into());
    a.username = Some("alice".into());
    store.create(a).unwrap();
    store.create(asset("100Xdone", AssetKind::Mysql)).unwrap();
    store.create(asset("other", AssetKind::Redis)).unwrap();

    // % 与 _ 按字面匹配，不当通配符
    let hits = store.list(Some("100%_")).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].name, "100%_done");
    // group / username 也可搜
    assert_eq!(store.list(Some("生产组")).unwrap().len(), 1);
    assert_eq!(store.list(Some("ALICE")).unwrap().len(), 1);
    // 反斜杠不报错
    assert_eq!(store.list(Some("\\")).unwrap().len(), 0);
}

#[test]
fn list_ordering_updated_desc_then_name() {
    let db = TempDb::new();
    let store = db.open("pw");
    for (name, updated) in [("b", 300), ("a", 300), ("c", 200), ("d", 400)] {
        let mut a = asset(name, AssetKind::Redis);
        a.created_at = updated;
        a.updated_at = updated;
        store.create(a).unwrap();
    }
    let names: Vec<String> = store.list(None).unwrap().into_iter().map(|a| a.name).collect();
    assert_eq!(names, ["d", "a", "b", "c"]);
}

#[test]
fn password_none_vs_empty_and_extra_shapes() {
    let db = TempDb::new();
    let store = db.open("pw");
    let mut none_pw = asset("无密码", AssetKind::Sqlite);
    none_pw.password = None;
    none_pw.extra = serde_json::Value::Null;
    let mut empty_pw = asset("空密码", AssetKind::Sqlite);
    empty_pw.password = Some(String::new());
    empty_pw.extra = serde_json::json!([1, "二", {"nested": [true, null]}]);
    let mut uni = asset("表情😀连接", AssetKind::Ssh);
    uni.password = Some("密码🔑".into());
    uni.extra = serde_json::json!("字符串 extra");

    for a in [none_pw, empty_pw, uni] {
        let created = store.create(a.clone()).unwrap();
        let got = store.get(&created.id).unwrap().unwrap();
        assert_eq!(got.password, a.password);
        assert_eq!(got.extra, a.extra);
        assert_eq!(got.name, a.name);
    }
}

#[test]
fn settings_edge_cases_and_persistence() {
    let db = TempDb::new();
    {
        let store = db.open("pw");
        assert!(!store.setting_delete("不存在").unwrap());
        store.setting_set("空值", "").unwrap();
        assert_eq!(store.setting_get("空值").unwrap().as_deref(), Some(""));
        store.setting_set("theme", "dark").unwrap();
        store.setting_set("json", "{\"a\":1}").unwrap();
    }
    // 重开后设置仍在
    let store = db.open("pw");
    assert_eq!(store.setting_get("theme").unwrap().as_deref(), Some("dark"));
    assert_eq!(store.setting_get("json").unwrap().as_deref(), Some("{\"a\":1}"));
    assert!(store.setting_delete("theme").unwrap());
    assert_eq!(store.setting_get("theme").unwrap(), None);
}

#[test]
fn backup_includes_settings_and_trash_and_rejects_wrong_password() {
    let db = TempDb::new();
    let store = db.open("pw");
    let keep = store.create(asset("保留", AssetKind::Mysql)).unwrap();
    let gone = store.create(asset("回收站里", AssetKind::Redis)).unwrap();
    assert!(store.delete(&gone.id).unwrap());
    store.setting_set("k", "v").unwrap();

    // 备份到不存在的嵌套目录（自动创建父目录）
    let dir = std::env::temp_dir().join(format!("lm-core-backup-{}", uuid_like()));
    let dest = dir.join("nested").join("backup.db");
    store.backup_to(&dest).unwrap();

    assert!(matches!(
        AssetStore::open(&dest, "wrong"),
        Err(CoreError::WrongPassword)
    ));
    let restored = AssetStore::open(&dest, "pw").unwrap();
    assert_eq!(restored.count().unwrap(), 1);
    assert_eq!(restored.get(&keep.id).unwrap().unwrap().name, "保留");
    assert_eq!(restored.trash_list().unwrap().len(), 1);
    assert_eq!(restored.setting_get("k").unwrap().as_deref(), Some("v"));
    // 恢复回收站连接在备份库里也可用
    assert!(restored.restore(&gone.id).unwrap());
    assert_eq!(restored.count().unwrap(), 2);
    drop(restored);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_empty_and_import_empty_and_bom() {
    let db = TempDb::new();
    let store = db.open("pw");
    assert_eq!(store.export_json().unwrap().trim(), "[]");
    assert_eq!(store.import_json("[]").unwrap(), 0);
    assert_eq!(store.import_json("\u{feff}[]").unwrap(), 0);
    // 加密导出空库也能导入
    let enc = store.export_json_encrypted(Some("epw")).unwrap();
    assert_eq!(store.import_json_encrypted(&enc, Some("epw")).unwrap(), 0);
}

#[test]
fn import_duplicate_ids_last_wins_and_invalid_rolls_back() {
    let db = TempDb::new();
    let store = db.open("pw");
    let json = serde_json::json!([
        {"id":"dup","name":"第一版","kind":"redis"},
        {"id":"dup","name":"第二版","kind":"redis"},
        {"name":"无 id 自动生成","kind":"ssh"},
    ])
    .to_string();
    assert_eq!(store.import_json(&json).unwrap(), 3);
    assert_eq!(store.count().unwrap(), 2);
    assert_eq!(store.get("dup").unwrap().unwrap().name, "第二版");

    // 含未知 kind 的导入整体失败，已有数据不受影响（事务回滚）
    let bad = serde_json::json!([
        {"id":"new-1","name":"新连接","kind":"redis"},
        {"id":"new-2","name":"坏连接","kind":"不存在的种类"},
    ])
    .to_string();
    assert!(store.import_json(&bad).is_err());
    assert_eq!(store.count().unwrap(), 2);
    assert!(store.get("new-1").unwrap().is_none());
}

#[test]
fn tampered_ciphertext_fails_decryption() {
    let db = TempDb::new();
    let id;
    {
        let store = db.open("pw");
        id = store.create(asset("a", AssetKind::Mysql)).unwrap().id;
    }
    // 直接改库里密文（模拟数据损坏/篡改）
    {
        let conn = rusqlite::Connection::open(&db.0).unwrap();
        conn.execute(
            "UPDATE assets SET password_enc = 'AAAAinvalidciphertext' WHERE id = ?1",
            rusqlite::params![id],
        )
        .unwrap();
    }
    let store = db.open("pw");
    assert!(matches!(
        store.get(&id),
        Err(CoreError::DecryptionFailed)
    ));
}

#[test]
fn unknown_kind_row_errors_in_list_and_get() {
    let db = TempDb::new();
    let store = db.open("pw");
    let good = store.create(asset("好连接", AssetKind::Redis)).unwrap();
    // 复制一行改成未知 kind（数据损坏场景，不做容错跳过）
    {
        let conn = rusqlite::Connection::open(&db.0).unwrap();
        conn.execute(
            "INSERT INTO assets SELECT 'legacy-1', name, 'removed_kind', grp, host, port, \
             username, password_enc, database_name, extra_enc, created_at, updated_at, \
             last_connected_at, deleted_at, favorite, tags FROM assets WHERE id = ?1",
            rusqlite::params![good.id],
        )
        .unwrap();
    }
    assert!(
        matches!(store.list(None), Err(CoreError::Invalid(_))),
        "未知种类行应让列表明确报错，不静默跳过"
    );
    assert!(matches!(
        store.get("legacy-1"),
        Err(CoreError::Invalid(_))
    ));
}

#[test]
fn open_creates_parent_dirs_and_memory_store() {
    let dir = std::env::temp_dir().join(format!("lm-core-open-{}", uuid_like()));
    let path = dir.join("a").join("b").join("assets.db");
    let store = AssetStore::open(&path, "pw").unwrap();
    store.create(asset("x", AssetKind::Redis)).unwrap();
    assert!(path.exists());
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);

    let mem = AssetStore::open(std::path::Path::new(":memory:"), "pw").unwrap();
    mem.create(asset("内存连接", AssetKind::Duckdb)).unwrap();
    assert_eq!(mem.count().unwrap(), 1);
}

#[test]
fn encrypted_export_tampered_data_rejected() {
    let db = TempDb::new();
    let store = db.open("pw");
    store.create(asset("a", AssetKind::Mysql)).unwrap();
    let enc = store.export_json_encrypted(Some("epw")).unwrap();
    let mut envelope: serde_json::Value = serde_json::from_str(&enc).unwrap();
    // 篡改密文一个字符
    let data = envelope["data"].as_str().unwrap().to_string();
    let mut chars: Vec<char> = data.chars().collect();
    let mid = chars.len() / 2;
    chars[mid] = if chars[mid] == 'A' { 'B' } else { 'A' };
    envelope["data"] = serde_json::Value::String(chars.into_iter().collect());
    assert!(matches!(
        store.import_json_encrypted(&envelope.to_string(), Some("epw")),
        Err(CoreError::WrongExportPassword)
    ));
    assert_eq!(store.count().unwrap(), 1);
}
