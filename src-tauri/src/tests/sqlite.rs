use super::*;

#[tokio::test]
async fn sqlite_command_layer_full() {
use tauri::Manager as _;
let (app, dir) = unlocked_app("sqlite-cmd");
let state = app.state::<AppState>();
let db_path = dir.join("app.db");
let mut asset = Asset::new("本地 SQLite", AssetKind::Sqlite);
asset.database = Some(db_path.to_string_lossy().into_owned());
let asset = asset_create(state.clone(), asset).unwrap();

db_test_connection(state.clone(), asset.clone()).await.unwrap();
let results = db_execute(
    state.clone(),
    asset.clone(),
    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT); \
     INSERT INTO users VALUES (1, 'alpha'), (2, 'beta'); \
     SELECT id, name FROM users ORDER BY id"
        .into(),
    None,
)
.await
.unwrap();
assert_eq!(results.len(), 3);
assert_eq!(results[2].rows.len(), 2);
// 执行历史已记录（成功）
let history = history_list(state.clone(), None, Some(asset.id.clone()), false, 10).unwrap();
assert_eq!(history.len(), 1);
assert!(history[0].success);
// 失败执行也记录
assert!(db_execute(state.clone(), asset.clone(), "SELECT * FROM no_such".into(), None).await.is_err());
let history = history_list(state.clone(), None, Some(asset.id.clone()), false, 10).unwrap();
assert_eq!(history.len(), 2);
assert!(history.iter().any(|h| !h.success && h.error.is_some()));

let tree = db_metadata(state.clone(), asset.clone()).await.unwrap();
assert!(format!("{tree:?}").contains("users"), "{tree:?}");
let page = db_table_page(state.clone(), asset.clone(), None, "users".into(), 1, 1, None).await.unwrap();
assert_eq!(page.total, 2);
assert_eq!(page.rows.len(), 1);

// 实时信息 / 账号 / 索引（SQLite 口径）
assert!(!db_realtime_info(state.clone(), asset.clone()).await.unwrap().is_empty());
// SQLite 应用层账号档案：未配置时默认管理员一行（审计数据源第 13 条）
let users = db_users(state.clone(), asset.clone()).await.unwrap();
assert!(format!("{users:?}").contains("admin"), "{users:?}");
let _ = db_indexes(state.clone(), asset.clone(), None, Some("users".into())).await.unwrap();

// 导出表/查询/DDL + CSV 导入
let csv_path = dir.join("users.csv");
let report = db_export_table(
    state.clone(),
    asset.clone(),
    None,
    "users".into(),
    "csv".into(),
    csv_path.to_string_lossy().into_owned(),
)
.await
.unwrap();
assert_eq!(report.rows, 2);
assert!(report.bytes > 0);
let json_path = dir.join("q.json");
let report = db_export_query(
    state.clone(),
    asset.clone(),
    "SELECT id, name FROM users ORDER BY id".into(),
    "json".into(),
    json_path.to_string_lossy().into_owned(),
)
.await
.unwrap();
assert_eq!(report.rows, 2);
let ddl_path = dir.join("ddl.sql");
let report = db_export_ddl(
    state.clone(),
    asset.clone(),
    None,
    None,
    ddl_path.to_string_lossy().into_owned(),
)
.await
.unwrap();
assert!(report.tables >= 1);
assert!(std::fs::read_to_string(&ddl_path).unwrap().contains("users"));
// 导出失败不留残文件
let bad_path = dir.join("bad.csv");
assert!(db_export_table(
    state.clone(),
    asset.clone(),
    None,
    "no_such_table".into(),
    "csv".into(),
    bad_path.to_string_lossy().into_owned(),
)
.await
.is_err());
assert!(!bad_path.exists());
assert!(db_export_table(
    state.clone(),
    asset.clone(),
    None,
    "users".into(),
    "bogus-format".into(),
    bad_path.to_string_lossy().into_owned(),
)
.await
.is_err());

let import_csv = dir.join("import.csv");
std::fs::write(&import_csv, "id,name\n3,gamma\n4,delta\n").unwrap();
db_execute(state.clone(), asset.clone(), "CREATE TABLE imported (id INTEGER, name TEXT)".into(), None)
    .await
    .unwrap();
let report = db_import_csv(
    state.clone(),
    asset.clone(),
    None,
    "imported".into(),
    import_csv.to_string_lossy().into_owned(),
    true,
    None,
)
.await
.unwrap();
assert_eq!(report.inserted, 2);
assert!(db_import_csv(
    state.clone(),
    asset.clone(),
    None,
    "imported".into(),
    dir.join("missing.csv").to_string_lossy().into_owned(),
    true,
    None,
)
.await
.is_err());
// GBK 编码 CSV 自动检测导入（中文 = D6D0 CEC4）
let import_gbk = dir.join("import-gbk.csv");
let mut gbk_bytes = b"id,name\n5,".to_vec();
gbk_bytes.extend_from_slice(&[0xD6, 0xD0, 0xCE, 0xC4]);
gbk_bytes.push(b'\n');
std::fs::write(&import_gbk, &gbk_bytes).unwrap();
let report = db_import_csv(
    state.clone(),
    asset.clone(),
    None,
    "imported".into(),
    import_gbk.to_string_lossy().into_owned(),
    true,
    None,
)
.await
.unwrap();
assert_eq!(report.inserted, 1);
let rows = db_execute(state.clone(), asset.clone(), "SELECT name FROM imported WHERE id = 5".into(), None)
    .await
    .unwrap();
assert_eq!(rows[0].rows[0][0], serde_json::json!("中文"));

// ER 结构 + 同步对比（两个 SQLite 文件）
let schema = db_schema(state.clone(), asset.clone(), None, None).await.unwrap();
assert!(schema.tables.iter().any(|t| t.name == "users"), "{schema:?}");
let db2_path = dir.join("app2.db");
let mut asset2 = Asset::new("目标 SQLite", AssetKind::Sqlite);
asset2.database = Some(db2_path.to_string_lossy().into_owned());
let asset2 = asset_create(state.clone(), asset2).unwrap();
db_execute(
    state.clone(),
    asset2.clone(),
    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT); INSERT INTO users VALUES (1, 'alpha')".into(),
    None,
)
.await
.unwrap();
let items = db_sync_compare_schema(state.clone(), asset.clone(), asset2.clone(), None).await.unwrap();
assert!(items.iter().any(|i| i.description.contains("imported")), "{items:?}");
let diffs = db_sync_compare_data(
    state.clone(),
    asset.clone(),
    asset2.clone(),
    None,
    vec!["users".into()],
    false,
)
.await
.unwrap();
assert_eq!(diffs.len(), 1);
// 跨类型同步在命令层被拦
let redis = Asset::new("r", AssetKind::Redis);
assert!(db_sync_compare_schema(state.clone(), asset.clone(), redis, None).await.is_err());

// 健康检查：SQLite 在线、串口不存在离线；一键检测 + 列表
let health = asset_health_check(state.clone(), asset.clone()).await.unwrap();
assert_eq!(health.status, "online", "{health:?}");
let mut serial = Asset::new("串口", AssetKind::Serial);
serial.host = Some("/dev/lm-cov-no-such-port".into());
let serial = asset_create(state.clone(), serial).unwrap();
let health = asset_health_check(state.clone(), serial).await.unwrap();
assert_eq!(health.status, "offline");
assert!(health.error.is_some());
let all = asset_health_check_all(state.clone()).await.unwrap();
assert_eq!(all.len(), 3);
assert!(all.iter().any(|h| h.status == "online"));
assert!(!asset_health_list(state.clone()).unwrap().is_empty());
let _ = std::fs::remove_dir_all(&dir);
}

