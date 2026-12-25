//! 收藏与标签、隧道配置、查询历史的公开 API 测试。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lm_core::{
    Asset, AssetKind, AssetStore, CoreError, QueryHistory, Tag, TunnelConfig,
    QUERY_HISTORY_RESULT_MAX_BYTES, QUERY_HISTORY_TRUNCATION_MARKER,
};

struct TempDb(PathBuf);
impl TempDb {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Self(std::env::temp_dir().join(format!(
            "lm-core-fth-{}-{nanos}-{n}.db",
            std::process::id()
        )))
    }
    fn open(&self) -> AssetStore {
        AssetStore::open(&self.0, "pw").unwrap()
    }
}
impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-journal", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
        }
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

// ---------------------------------------------------------------------------
// 收藏与标签
// ---------------------------------------------------------------------------

#[test]
fn favorite_pinned_on_top_then_updated_desc() {
    let db = TempDb::new();
    let store = db.open();
    let mk = |name: &str, updated: i64, favorite: bool| {
        let mut a = Asset::new(name, AssetKind::Redis);
        a.created_at = updated;
        a.updated_at = updated;
        a.favorite = favorite;
        store.create(a).unwrap()
    };
    mk("普通-最新", 400, false);
    mk("普通-旧", 100, false);
    mk("收藏-旧", 200, true);
    mk("收藏-新", 300, true);

    let names: Vec<String> = store.list(None).unwrap().into_iter().map(|a| a.name).collect();
    assert_eq!(names, ["收藏-新", "收藏-旧", "普通-最新", "普通-旧"]);

    // 搜索结果同样收藏置顶
    let names: Vec<String> = store
        .list(Some("普通"))
        .unwrap()
        .into_iter()
        .map(|a| a.name)
        .collect();
    assert_eq!(names, ["普通-最新", "普通-旧"]);

    // 取消收藏后不再置顶（update 同时刷新 updated_at，故排在非收藏最前）
    let fav_old = store
        .list(None)
        .unwrap()
        .into_iter()
        .find(|a| a.name == "收藏-旧")
        .unwrap();
    let mut edited = fav_old.clone();
    edited.favorite = false;
    store.update(edited).unwrap();
    let names: Vec<String> = store.list(None).unwrap().into_iter().map(|a| a.name).collect();
    assert_eq!(names, ["收藏-新", "收藏-旧", "普通-最新", "普通-旧"]);
}

#[test]
fn trash_order_ignores_favorite() {
    let db = TempDb::new();
    let store = db.open();
    let mut fav = Asset::new("收藏的", AssetKind::Redis);
    fav.created_at = 100;
    fav.updated_at = 100;
    fav.favorite = true;
    let fav = store.create(fav).unwrap();
    let mut plain = Asset::new("普通的", AssetKind::Redis);
    plain.created_at = 200;
    plain.updated_at = 200;
    let plain = store.create(plain).unwrap();

    assert!(store.delete(&fav.id).unwrap());
    assert!(store.delete(&plain.id).unwrap());
    // 同一秒删除时按 updated_at 倒序，收藏不置顶（回收站排序不变）
    let trash = store.trash_list().unwrap();
    assert_eq!(trash.len(), 2);
    assert_eq!(trash[0].id, plain.id);
    assert_eq!(trash[1].id, fav.id);
    assert!(trash[1].favorite, "回收站里收藏标记保留");
}

#[test]
fn tags_roundtrip_search_and_update() {
    let db = TempDb::new();
    let store = db.open();

    // Asset::new 默认未收藏、无标签
    let fresh = Asset::new("x", AssetKind::Mysql);
    assert!(!fresh.favorite);
    assert!(fresh.tags.is_empty());
    assert_eq!(Tag::new("生产").color, "#409eff");

    let mut a = Asset::new("主库", AssetKind::Mysql);
    a.favorite = true;
    a.tags = vec![
        Tag::new("生产环境"),
        Tag {
            name: "核心".into(),
            color: "#f56c6c".into(),
        },
    ];
    let created = store.create(a).unwrap();
    let got = store.get(&created.id).unwrap().unwrap();
    assert!(got.favorite);
    assert_eq!(got.tags, created.tags);

    store.create(Asset::new("测试库", AssetKind::Mysql)).unwrap();
    // 按标签名搜索
    let hits = store.list(Some("生产环境")).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, created.id);
    assert_eq!(store.list(Some("核心")).unwrap().len(), 1);
    assert_eq!(store.list(Some("不存在的标签")).unwrap().len(), 0);

    // update 改标签后旧标签搜不到、新标签搜得到
    let mut edited = got.clone();
    edited.tags = vec![Tag::new("已下线")];
    edited.favorite = false;
    let updated = store.update(edited).unwrap();
    assert!(!updated.favorite);
    assert_eq!(store.list(Some("生产环境")).unwrap().len(), 0);
    assert_eq!(store.list(Some("已下线")).unwrap().len(), 1);
    assert_eq!(
        store.get(&created.id).unwrap().unwrap().tags,
        vec![Tag::new("已下线")]
    );
}

#[test]
fn favorite_and_tags_export_import_roundtrip() {
    let db_a = TempDb::new();
    let exported = {
        let store = db_a.open();
        let mut a = Asset::new("主库", AssetKind::Mysql);
        a.favorite = true;
        a.tags = vec![Tag::new("生产"), Tag { name: "核心".into(), color: "#67c23a".into() }];
        store.create(a).unwrap();
        store.create(Asset::new("普通", AssetKind::Redis)).unwrap();
        store.export_json().unwrap()
    };
    assert!(exported.contains("\"favorite\": true"));
    assert!(exported.contains("生产"));

    let db_b = TempDb::new();
    let store_b = db_b.open();
    assert_eq!(store_b.import_json(&exported).unwrap(), 2);
    let assets = store_b.list(None).unwrap();
    assert_eq!(assets[0].name, "主库", "导入后收藏仍置顶");
    assert!(assets[0].favorite);
    assert_eq!(
        assets[0].tags,
        vec![Tag::new("生产"), Tag { name: "核心".into(), color: "#67c23a".into() }]
    );
    assert!(!assets[1].favorite);
    assert!(assets[1].tags.is_empty());

    // 导入 JSON 里标签缺 color 时取默认色；缺 favorite/tags 时取默认值
    let json = r#"[
        {"id":"t1","name":"无色标签","kind":"ssh","tags":[{"name":"跳板"}]},
        {"id":"t2","name":"无收藏字段","kind":"ssh"}
    ]"#;
    assert_eq!(store_b.import_json(json).unwrap(), 2);
    let t1 = store_b.get("t1").unwrap().unwrap();
    assert_eq!(t1.tags, vec![Tag::new("跳板")]);
    let t2 = store_b.get("t2").unwrap().unwrap();
    assert!(!t2.favorite);
    assert!(t2.tags.is_empty());
}

// ---------------------------------------------------------------------------
// 隧道配置
// ---------------------------------------------------------------------------

fn local_tunnel() -> TunnelConfig {
    TunnelConfig {
        name: "本地转发到 MySQL".into(),
        kind: "local".into(),
        ssh_asset_id: Some("ssh-1".into()),
        bind_port: 13306,
        target_host: Some("10.0.0.5".into()),
        target_port: Some(3306),
        ..TunnelConfig::default()
    }
}

#[test]
fn tunnel_crud_roundtrip() {
    let db = TempDb::new();
    let store = db.open();
    assert_eq!(store.tunnel_list().unwrap().len(), 0);

    let created = store.tunnel_create(local_tunnel()).unwrap();
    assert!(!created.id.is_empty());
    assert!(created.created_at > 0);
    assert_eq!(created.updated_at, created.created_at);
    assert_eq!(created.bind_host, "127.0.0.1", "bind_host 缺省回环地址");

    let mut dynamic = TunnelConfig {
        name: "SOCKS".into(),
        kind: "dynamic".into(),
        bind_host: "0.0.0.0".into(),
        bind_port: 1080,
        ..TunnelConfig::default()
    };
    dynamic.created_at = created.created_at + 10;
    let dynamic = store.tunnel_create(dynamic).unwrap();
    assert_eq!(dynamic.target_host, None);
    assert_eq!(dynamic.target_port, None);

    // 列表按创建时间升序
    let list = store.tunnel_list().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].id, created.id);
    assert_eq!(list[1].id, dynamic.id);
    assert_eq!(list[0], created);

    // update：改字段、created_at 保留、updated_at 刷新
    let mut edited = created.clone();
    edited.name = "改名后的隧道".into();
    edited.kind = "remote".into();
    edited.bind_port = 23306;
    let updated = store.tunnel_update(edited).unwrap();
    assert_eq!(updated.name, "改名后的隧道");
    assert_eq!(updated.kind, "remote");
    assert_eq!(updated.created_at, created.created_at);
    assert!(updated.updated_at >= created.updated_at);
    assert_eq!(store.tunnel_list().unwrap()[0], updated);

    // kind 大小写/空白规范化
    let mut upper = local_tunnel();
    upper.kind = " LOCAL ".into();
    upper.name = "大写 kind".into();
    let upper = store.tunnel_create(upper).unwrap();
    assert_eq!(upper.kind, "local");

    // delete
    assert!(store.tunnel_delete(&dynamic.id).unwrap());
    assert!(!store.tunnel_delete(&dynamic.id).unwrap());
    assert_eq!(store.tunnel_list().unwrap().len(), 2);
}

#[test]
fn tunnel_validation_errors() {
    let db = TempDb::new();
    let store = db.open();

    let mut bad_kind = local_tunnel();
    bad_kind.kind = "socks".into();
    assert!(matches!(store.tunnel_create(bad_kind), Err(CoreError::Invalid(_))));

    let mut zero_bind = local_tunnel();
    zero_bind.bind_port = 0;
    assert!(matches!(store.tunnel_create(zero_bind), Err(CoreError::Invalid(_))));

    // local / remote 必须有 target_host + 非 0 target_port
    for kind in ["local", "remote"] {
        let mut no_host = local_tunnel();
        no_host.kind = kind.into();
        no_host.target_host = None;
        assert!(matches!(store.tunnel_create(no_host), Err(CoreError::Invalid(_))), "{kind} 缺 target_host");

        let mut blank_host = local_tunnel();
        blank_host.kind = kind.into();
        blank_host.target_host = Some("  ".into());
        assert!(matches!(store.tunnel_create(blank_host), Err(CoreError::Invalid(_))), "{kind} 空 target_host");

        let mut no_port = local_tunnel();
        no_port.kind = kind.into();
        no_port.target_port = None;
        assert!(matches!(store.tunnel_create(no_port), Err(CoreError::Invalid(_))), "{kind} 缺 target_port");

        let mut zero_port = local_tunnel();
        zero_port.kind = kind.into();
        zero_port.target_port = Some(0);
        assert!(matches!(store.tunnel_create(zero_port), Err(CoreError::Invalid(_))), "{kind} target_port=0");
    }

    // dynamic 不要求 target
    let dynamic = TunnelConfig {
        name: "动态".into(),
        kind: "dynamic".into(),
        bind_port: 1080,
        ..TunnelConfig::default()
    };
    assert!(store.tunnel_create(dynamic).is_ok());

    // 校验失败不落盘
    assert_eq!(store.tunnel_list().unwrap().len(), 1);

    // update 不存在 / id 为空 / 改成不合法
    let mut ghost = local_tunnel();
    ghost.id = "no-such-id".into();
    assert!(matches!(store.tunnel_update(ghost), Err(CoreError::NotFound(_))));
    assert!(matches!(
        store.tunnel_update(local_tunnel()),
        Err(CoreError::Invalid(_))
    ));
    let existing = store.tunnel_list().unwrap().remove(0);
    let mut broken = existing.clone();
    broken.bind_port = 0;
    assert!(matches!(store.tunnel_update(broken), Err(CoreError::Invalid(_))));
    assert_eq!(store.tunnel_list().unwrap()[0], existing, "校验失败不改原配置");
}

// ---------------------------------------------------------------------------
// 查询历史
// ---------------------------------------------------------------------------

fn history(asset_id: &str, asset_name: &str, sql: &str, created_at: i64) -> QueryHistory {
    QueryHistory {
        asset_id: asset_id.into(),
        asset_name: asset_name.into(),
        kind: "mysql".into(),
        sql: sql.into(),
        result_json: "{\"rows\":1}".into(),
        duration_ms: 12,
        success: true,
        created_at,
        ..QueryHistory::default()
    }
}

#[test]
fn history_add_list_search_filter_favorite() {
    let db = TempDb::new();
    let store = db.open();
    let now = now_secs();
    let a = store.history_add(history("db-1", "生产 MySQL", "SELECT * FROM users", now - 30)).unwrap();
    assert!(!a.id.is_empty());
    let b = store.history_add(history("db-1", "生产 MySQL", "UPDATE orders SET x=1", now - 20)).unwrap();
    let mut failed = history("db-2", "缓存 Redis", "GET session:1", now - 10);
    failed.kind = "redis".into();
    failed.success = false;
    failed.error = Some("timeout".into());
    let c = store.history_add(failed).unwrap();

    // 按 created_at 倒序
    let all = store.history_list(None, None, false, 0).unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].id, c.id);
    assert_eq!(all[1].id, b.id);
    assert_eq!(all[2].id, a.id);
    assert_eq!(all[0].error.as_deref(), Some("timeout"));
    assert!(!all[0].success);

    // search 匹配 sql 与 asset_name，大小写不敏感
    assert_eq!(store.history_list(Some("select"), None, false, 0).unwrap().len(), 1);
    assert_eq!(store.history_list(Some("生产"), None, false, 0).unwrap().len(), 2);
    assert_eq!(store.history_list(Some("不存在"), None, false, 0).unwrap().len(), 0);
    assert_eq!(store.history_list(Some("  "), None, false, 0).unwrap().len(), 3);

    // asset_id 过滤 + 与 search 组合
    assert_eq!(store.history_list(None, Some("db-1"), false, 0).unwrap().len(), 2);
    assert_eq!(store.history_list(Some("orders"), Some("db-2"), false, 0).unwrap().len(), 0);
    assert_eq!(store.history_list(None, Some(""), false, 0).unwrap().len(), 3);

    // limit：截断条数，超上限不报错
    assert_eq!(store.history_list(None, None, false, 2).unwrap().len(), 2);
    assert_eq!(store.history_list(None, None, false, 5000).unwrap().len(), 3);

    // 收藏
    assert!(store.history_set_favorite(&a.id, true).unwrap());
    assert!(!store.history_set_favorite("no-such-id", true).unwrap());
    let favs = store.history_list(None, None, true, 0).unwrap();
    assert_eq!(favs.len(), 1);
    assert_eq!(favs[0].id, a.id);
    assert!(favs[0].favorite);
    assert!(store.history_set_favorite(&a.id, false).unwrap());
    assert_eq!(store.history_list(None, None, true, 0).unwrap().len(), 0);

    // 删除
    assert!(store.history_delete(&b.id).unwrap());
    assert!(!store.history_delete(&b.id).unwrap());
    assert_eq!(store.history_list(None, None, false, 0).unwrap().len(), 2);
}

#[test]
fn history_clear_with_and_without_favorites() {
    let db = TempDb::new();
    let store = db.open();
    let now = now_secs();
    store.history_add(history("db-1", "A", "SELECT 1", now - 3)).unwrap();
    let mut fav = history("db-1", "A", "SELECT 2", now - 2);
    fav.favorite = true;
    let fav = store.history_add(fav).unwrap();
    store.history_add(history("db-1", "A", "SELECT 3", now - 1)).unwrap();

    // 保留收藏
    assert_eq!(store.history_clear(true).unwrap(), 2);
    let left = store.history_list(None, None, false, 0).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, fav.id);
    assert_eq!(store.history_clear(true).unwrap(), 0);

    // 全部清空
    assert_eq!(store.history_clear(false).unwrap(), 1);
    assert_eq!(store.history_list(None, None, false, 0).unwrap().len(), 0);
    assert_eq!(store.history_clear(false).unwrap(), 0);
}

#[test]
fn history_cleanup_retention_and_favorite_exemption() {
    let db = TempDb::new();
    let store = db.open();
    let now = now_secs();
    let day = 86_400;
    let old = store.history_add(history("db-1", "A", "SELECT old", now - 40 * day)).unwrap();
    let mut old_fav = history("db-1", "A", "SELECT old fav", now - 40 * day);
    old_fav.favorite = true;
    let old_fav = store.history_add(old_fav).unwrap();
    let recent = store.history_add(history("db-1", "A", "SELECT recent", now - day)).unwrap();
    // 边界：保留 30 天时，29 天前的保留、31 天前的删除
    let inside = store.history_add(history("db-1", "A", "SELECT inside", now - 29 * day)).unwrap();
    let outside = store.history_add(history("db-1", "A", "SELECT outside", now - 31 * day)).unwrap();

    // None / 0 / 负数：永久保留，不清
    for retention in [None, Some(0), Some(-7)] {
        assert_eq!(store.history_cleanup(retention).unwrap(), 0, "{retention:?}");
        assert_eq!(store.history_list(None, None, false, 0).unwrap().len(), 5);
    }

    // 保留 30 天：删过期非收藏，收藏豁免
    assert_eq!(store.history_cleanup(Some(30)).unwrap(), 2);
    let left: Vec<String> = store
        .history_list(None, None, false, 0)
        .unwrap()
        .into_iter()
        .map(|h| h.id)
        .collect();
    assert!(left.contains(&old_fav.id), "收藏豁免清理");
    assert!(left.contains(&recent.id));
    assert!(left.contains(&inside.id));
    assert!(!left.contains(&old.id));
    assert!(!left.contains(&outside.id));

    // 再清一次无可删；收藏即使保留 1 天也不删
    assert_eq!(store.history_cleanup(Some(30)).unwrap(), 0);
    assert_eq!(store.history_cleanup(Some(1)).unwrap(), 1, "只删 29 天前那条非收藏");
    let left = store.history_list(None, None, false, 0).unwrap();
    assert!(left.iter().any(|h| h.id == old_fav.id));
}

#[test]
fn history_cleanup_maybe_is_throttled() {
    let db = TempDb::new();
    let store = db.open();
    let now = now_secs();
    store.history_add(history("db-1", "A", "SELECT old", now - 40 * 86_400)).unwrap();
    // 首次低频清理真删，6 小时内第二次跳过（新过期行也不删）
    assert_eq!(store.history_cleanup_maybe(Some(30)).unwrap(), 1);
    store.history_add(history("db-1", "A", "SELECT old2", now - 40 * 86_400)).unwrap();
    assert_eq!(store.history_cleanup_maybe(Some(30)).unwrap(), 0);
    assert_eq!(store.history_list(None, None, false, 0).unwrap().len(), 1);
    // 强制清理不受节流
    assert_eq!(store.history_cleanup(Some(30)).unwrap(), 1);
}

#[test]
fn history_result_json_truncation() {
    let db = TempDb::new();
    let store = db.open();

    // 小结果原样保留
    let small = store.history_add(history("db-1", "A", "SELECT 1", 0)).unwrap();
    assert_eq!(small.result_json, "{\"rows\":1}");
    assert!(small.created_at > 0, "created_at 自动填充");

    // 恰好 256KB 不截断
    let mut exact = history("db-1", "A", "SELECT exact", 0);
    exact.result_json = "x".repeat(QUERY_HISTORY_RESULT_MAX_BYTES);
    let exact = store.history_add(exact).unwrap();
    assert_eq!(exact.result_json.len(), QUERY_HISTORY_RESULT_MAX_BYTES);
    assert!(!exact.result_json.ends_with(QUERY_HISTORY_TRUNCATION_MARKER));

    // 超过上限：截断 + 标记，总长不超过上限，落盘内容一致
    let mut big = history("db-1", "A", "SELECT big", 0);
    big.result_json = "y".repeat(QUERY_HISTORY_RESULT_MAX_BYTES + 50_000);
    let big = store.history_add(big).unwrap();
    assert!(big.result_json.len() <= QUERY_HISTORY_RESULT_MAX_BYTES);
    assert!(big.result_json.ends_with(QUERY_HISTORY_TRUNCATION_MARKER));
    // P04：列表只回摘要（result_bytes/has_result），详情按 ID 懒加载
    let summary = store
        .history_list(Some("SELECT big"), None, false, 0)
        .unwrap()
        .remove(0);
    assert_eq!(summary.result_bytes as usize, big.result_json.len());
    assert!(summary.has_result);
    let stored = store.history_get(&summary.id).unwrap().unwrap();
    assert_eq!(stored.result_json, big.result_json);
    assert!(store.history_get("不存在").unwrap().is_none());

    // 多字节字符在截断边界不 panic、不断字
    let mut unicode = history("db-1", "A", "SELECT unicode", 0);
    unicode.result_json = "查".repeat(100_000); // 300KB
    let unicode = store.history_add(unicode).unwrap();
    assert!(unicode.result_json.len() <= QUERY_HISTORY_RESULT_MAX_BYTES);
    assert!(unicode.result_json.ends_with(QUERY_HISTORY_TRUNCATION_MARKER));
    let body = unicode
        .result_json
        .strip_suffix(QUERY_HISTORY_TRUNCATION_MARKER)
        .unwrap();
    assert!(body.chars().all(|c| c == '查'));
}

// ---------------------------------------------------------------------------
// 连接健康检查
// ---------------------------------------------------------------------------

#[test]
fn health_record_success_failure_and_last_success_preserved() {
    let db = TempDb::new();
    let store = db.open();

    // 从未检查过
    assert!(store.health_get("db-1").unwrap().is_none());
    assert_eq!(store.health_list().unwrap().len(), 0);
    assert!(matches!(
        store.health_record("", true, None, None),
        Err(CoreError::Invalid(_))
    ));

    // 首次成功：online，last_success_at = checked_at
    let ok = store.health_record("db-1", true, Some(42), None).unwrap();
    assert_eq!(ok.asset_id, "db-1");
    assert_eq!(ok.status, "online");
    assert_eq!(ok.latency_ms, Some(42));
    assert_eq!(ok.error, None);
    assert!(ok.checked_at > 0);
    assert_eq!(ok.last_success_at, Some(ok.checked_at));
    assert_eq!(store.health_get("db-1").unwrap().unwrap(), ok);

    // 随后失败：offline + error，last_success_at 保留上次成功时间
    let failed = store
        .health_record("db-1", false, None, Some("连接超时"))
        .unwrap();
    assert_eq!(failed.status, "offline");
    assert_eq!(failed.latency_ms, None);
    assert_eq!(failed.error.as_deref(), Some("连接超时"));
    assert!(failed.checked_at >= ok.checked_at);
    assert_eq!(failed.last_success_at, ok.last_success_at, "失败保留旧 last_success_at");
    assert_eq!(store.health_get("db-1").unwrap().unwrap(), failed);

    // 再次失败仍保留
    let failed2 = store
        .health_record("db-1", false, Some(5000), Some("拒绝连接"))
        .unwrap();
    assert_eq!(failed2.last_success_at, ok.last_success_at);
    assert_eq!(failed2.latency_ms, Some(5000));

    // 恢复成功：last_success_at 更新为本次检查时间，error 清空
    let recovered = store.health_record("db-1", true, Some(10), None).unwrap();
    assert_eq!(recovered.status, "online");
    assert_eq!(recovered.error, None);
    assert_eq!(recovered.last_success_at, Some(recovered.checked_at));
    assert!(recovered.last_success_at.unwrap() >= ok.last_success_at.unwrap());

    // 从未成功过的连接：失败后 last_success_at 为 None
    let never = store
        .health_record("db-2", false, None, Some("DNS 解析失败"))
        .unwrap();
    assert_eq!(never.status, "offline");
    assert_eq!(never.last_success_at, None);

    // 每连接一行，覆盖更新不新增行；list 含全部
    let list = store.health_list().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().any(|h| h.asset_id == "db-1" && h.status == "online"));
    assert!(list.iter().any(|h| h.asset_id == "db-2" && h.status == "offline"));
}
