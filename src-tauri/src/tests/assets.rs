use super::*;

#[test]
fn unlocked_asset_crud_settings_export_import() {
use tauri::Manager as _;
let (app, dir) = unlocked_app("crud");
let state = app.state::<AppState>();

let mut asset = Asset::new("生产 MySQL", AssetKind::Mysql);
asset.host = Some("db.example.com".into());
asset.username = Some("app".into());
let created = asset_create(state.clone(), asset).unwrap();
assert!(!created.id.is_empty());
let mut second = Asset::new("缓存 Redis", AssetKind::Redis);
second.host = Some("127.0.0.1".into());
let second = asset_create(state.clone(), second).unwrap();

assert_eq!(asset_list(state.clone(), None).unwrap().len(), 2);
let found = asset_list(state.clone(), Some("MySQL".into())).unwrap();
assert_eq!(found.len(), 1);
assert_eq!(found[0].id, created.id);

let mut updated = created.clone();
updated.name = "生产 MySQL 主库".into();
let updated = asset_update(state.clone(), updated).unwrap();
assert_eq!(updated.name, "生产 MySQL 主库");

// 设置读写
assert_eq!(setting_get(state.clone(), "theme".into()).unwrap(), None);
setting_set(state.clone(), "theme".into(), "dark".into()).unwrap();
assert_eq!(
    setting_get(state.clone(), "theme".into()).unwrap().as_deref(),
    Some("dark")
);

// 导出（明文 + 加密）与导入往返
let plain = asset_export(state.clone(), None).unwrap();
assert!(plain.contains("生产 MySQL 主库"));
let encrypted = asset_export(state.clone(), Some("export-pw".into())).unwrap();
assert!(!encrypted.contains("生产 MySQL"), "加密导出不应含明文连接名");
assert!(asset_import(state.clone(), encrypted.clone(), Some("wrong-pw".into())).is_err());
let count = asset_import(state.clone(), encrypted, Some("export-pw".into())).unwrap();
assert_eq!(count, 2);
assert!(asset_import(state.clone(), "not json".into(), None).is_err());

// 删除进回收站 -> 恢复 -> 再删 -> 彻底删除；空回收站
assert!(asset_delete(state.clone(), second.id.clone()).unwrap());
assert_eq!(asset_list(state.clone(), None).unwrap().len(), 1);
let trash = asset_trash_list(state.clone()).unwrap();
assert_eq!(trash.len(), 1);
assert_eq!(trash[0].id, second.id);
assert!(asset_restore(state.clone(), second.id.clone()).unwrap());
assert_eq!(asset_list(state.clone(), None).unwrap().len(), 2);
assert!(asset_delete(state.clone(), second.id.clone()).unwrap());
assert!(asset_purge(state.clone(), second.id.clone()).unwrap());
assert!(asset_trash_list(state.clone()).unwrap().is_empty());
assert!(asset_delete(state.clone(), created.id.clone()).unwrap());
assert_eq!(asset_empty_trash(state.clone()).unwrap(), 1);
assert!(asset_list(state.clone(), None).unwrap().is_empty());
// 删不存在的连接返回 false 不报错
assert!(!asset_delete(state.clone(), "no-such-id".into()).unwrap());
let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn unlocked_tunnel_crud_and_history_commands() {
use tauri::Manager as _;
let (app, dir) = unlocked_app("tunnel-history");
let state = app.state::<AppState>();

let cfg = lm_core::TunnelConfig {
    name: "MySQL 转发".into(),
    kind: "local".into(),
    bind_host: "127.0.0.1".into(),
    bind_port: 13306,
    target_host: Some("127.0.0.1".into()),
    target_port: Some(3306),
    ..Default::default()
};
let created = tunnel_create(state.clone(), cfg).unwrap();
assert!(!created.id.is_empty());
assert_eq!(tunnel_list(state.clone()).unwrap().len(), 1);
let mut updated = created.clone();
updated.name = "MySQL 转发改名".into();
updated.bind_port = 13307;
let updated = tunnel_update(app.handle().clone(), state.clone(), updated).await.unwrap();
assert_eq!(updated.bind_port, 13307);
// 状态列表：未启动
let statuses = tunnel_status(state.clone()).unwrap();
assert_eq!(statuses.len(), 1);
assert!(!statuses[0].running);
assert_eq!(statuses[0].id, created.id);
assert!(tunnel_delete(state.clone(), created.id.clone()).unwrap());
assert!(tunnel_list(state.clone()).unwrap().is_empty());

// 查询历史命令：先经 store 播种两条
{
    let guard = state.store.lock().unwrap();
    let store = guard.as_ref().unwrap();
    for (sql, ok) in [("SELECT 1", true), ("SELEC oops", false)] {
        store
            .history_add(lm_core::QueryHistory {
                asset_id: "a1".into(),
                asset_name: "测试库".into(),
                kind: "sqlite".into(),
                sql: sql.into(),
                success: ok,
                ..Default::default()
            })
            .unwrap();
    }
}
let all = history_list(state.clone(), None, None, false, 10).unwrap();
assert_eq!(all.len(), 2);
let searched = history_list(state.clone(), Some("SELECT".into()), None, false, 10).unwrap();
assert_eq!(searched.len(), 1);
let by_asset = history_list(state.clone(), None, Some("a1".into()), false, 10).unwrap();
assert_eq!(by_asset.len(), 2);
let fav_id = all[0].id.clone();
assert!(history_set_favorite(state.clone(), fav_id.clone(), true).unwrap());
let favs = history_list(state.clone(), None, None, true, 10).unwrap();
assert_eq!(favs.len(), 1);
// 清理保留收藏；保留天数设置参与 cleanup
setting_set(state.clone(), "query_history_retention_days".into(), "30".into()).unwrap();
assert_eq!(history_cleanup(state.clone()).unwrap(), 0, "30 天内不清理");
assert_eq!(history_clear(state.clone(), true).unwrap(), 1);
assert_eq!(history_list(state.clone(), None, None, false, 10).unwrap().len(), 1);
assert!(history_delete(state.clone(), fav_id).unwrap());
assert!(history_list(state.clone(), None, None, false, 10).unwrap().is_empty());
let _ = std::fs::remove_dir_all(&dir);
}

