//! 核心层：连接模型、加密存储（SQLite + AES-256-GCM）、设置、错误类型，不依赖 Tauri。
//!
//! 加密方案：
//! - 主密码经 Argon2id 派生 32 字节密钥，随机盐（16 字节）存 `meta` 表；
//! - `meta` 表另存一份已知明文的加密校验器，打开时先校验主密码，错密码直接报错；
//! - 连接的 `password` 与整个 `extra` JSON 都以 AES-256-GCM 加密后 base64 落盘
//!   （每条记录独立随机 nonce），`get` / `list` 返回时才解密；
//! - `name` / `host` 等非敏感字段明文存储，以便搜索。
//!
//! 删除是软删除：`delete` 只打 `deleted_at` 时间戳进回收站，
//! `list` / `get` / `count` 只看未删连接，回收站可恢复或彻底删除。
//! 导出可带独立的导出密码加密（Argon2id + AES-256-GCM 信封格式），
//! 无密码时与明文 JSON 数组格式兼容，导入自动识别两种格式。

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use rand::rngs::OsRng;
use rand::RngCore as _;
use rusqlite::{params, Connection, OptionalExtension as _};
use serde::{Deserialize, Serialize};

/// 错误双语基础（错误码 + 英文映射，中文文案不变）。
pub mod error_i18n;
pub use error_i18n::{translate_message, Bilingual, BilingualError};

/// lm-core 统一错误类型。
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("数据库错误: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON 错误: {0}")]
    Json(#[from] serde_json::Error),
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("主密码不正确")]
    WrongPassword,
    #[error("解密失败（主密码不正确或数据已损坏）")]
    DecryptionFailed,
    #[error("加密失败: {0}")]
    Encryption(String),
    #[error("连接不存在: {0}")]
    NotFound(String),
    #[error("该导出文件已加密，需要提供导出密码")]
    ExportPasswordRequired,
    #[error("导出密码不正确或加密导出文件已损坏")]
    WrongExportPassword,
    #[error("参数无效: {0}")]
    Invalid(String),
    /// 乐观锁/CAS 真冲突（R04）：调用方按类型重试，不靠错误文本判断。
    #[error("{0}")]
    Conflict(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;

/// 加密导出信封的 `format` 标识。
pub const EXPORT_ENCRYPTED_FORMAT: &str = "lmdesk-export-encrypted";
/// 加密导出信封的当前版本号。
pub const EXPORT_ENCRYPTED_VERSION: u64 = 1;

/// 连接的加密存储。内部持有一个 SQLite 连接，方法均取 `&self`
/// （上层如需跨线程共享，包一层 `Mutex` 即可）。
pub struct AssetStore {
    conn: Connection,
    /// 由主密钥构造一次的 cipher，逐条加解密复用（免重复密钥扩展）。
    cipher: Aes256Gcm,
    /// P12 旧密钥迁移是否已在本实例检查/完成：首次任务/计划调用
    /// 时迁移一次并置位，之后热路径（task_get/list 等）直接跳过
    /// ensure_safety_tables DDL 与 meta 查询，不再每次检查。
    secrets_migration_done: std::sync::atomic::AtomicBool,
}

mod models;
pub use models::*;
mod crypto;
pub(crate) use crypto::*;
mod schema;
pub(crate) use schema::*;
mod store_assets;
mod store_records;
mod store_ai;
mod store_export;
mod rows;
pub(crate) use rows::*;
/// SAFE01/02/03/05/06 生产保护纯逻辑。
pub mod safety;
/// SAFE04 操作审计。
pub mod audit;
pub use audit::{AuditEntry, AuditFilter, AuditResult};
/// TASK01-04 统一任务中心与定时计划。
pub mod task_center;
/// 定时任务大模块纯逻辑（cron/变量/健康分/聚类/环检测/密钥剥离等）。
pub mod schedule_logic;
/// 安全守卫：脱敏/加密状态/加密快照/changeset 恢复。
pub mod guard;
/// AI Agent 权限策略纯逻辑（always 规则绑定/文本判定/工具证据，A12/A14/A16）。
pub mod ai_policy;
/// R11 调度队列原子领取 + 防重入租约/心跳（SQLite 事务）。
pub mod schedule_queue;
/// R03 任务密钥分离存储：payload 只留 SecretRef，原值加密存 task_secrets。
pub mod secret_refs;
pub use schedule_queue::{OccurrenceRecovery, OccurrenceRegister,
    QueuedScheduleRun, ScheduleClaim};
pub use task_center::{
    system_tz_offset_minutes, Schedule, ScheduleRunLight, TaskRecord, TaskStatus,
};
/// 自动化（原定时任务）后端核心：动作注册表。
pub mod automation_registry;
/// 自动化 DAG 规格/校验/运行图状态推进。
pub mod automation_dag;
/// 自动化运行中心模型（队列/错过/进度/取消核对/安全重试）。
pub mod automation_run;
/// 自动化备份清单/校验/保留策略/恢复演练。
pub mod automation_backup;
/// 自动化告警（持续阈值/静默/恢复/证据链）。
pub mod automation_alert;
/// 自动化 Agent 草稿（自然语言解析/影响预览/人工确认/预算）。
pub mod automation_agent;
/// 自动化团队协作（模板版本/SecretRef/重映射/权限/审计导出）。
pub mod automation_team;
/// 自动化系统调度单元生成（LaunchAgent/Task Scheduler/systemd）。
pub mod automation_worker;
/// 自动化动态学习（成功率/耗时/失败模式/习惯、预测与校准、优化建议）。
pub mod automation_learn;
/// 无人值守 Worker 纯逻辑（授权包/C 档/版本/recap/check 声明/diff/远程计划/学习租约）。
pub mod worker_unattended;
/// Worker 到期判定（daily/weekly 墙钟对齐、once、cron、interval 锚点）。
pub mod worker_due;

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 临时库文件，Drop 时清理（含 journal/wal 副文件）。
    struct TempDb(PathBuf);

    impl TempDb {
        fn new() -> Self {
            let path = std::env::temp_dir()
                .join(format!("lm-core-test-{}.db", uuid::Uuid::new_v4()));
            TempDb(path)
        }
        fn open(&self, password: &str) -> Result<AssetStore> {
            AssetStore::open(&self.0, password)
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            for suffix in ["", "-journal", "-wal", "-shm"] {
                let mut p = self.0.clone().into_os_string();
                p.push(suffix);
                let _ = std::fs::remove_file(PathBuf::from(p));
            }
        }
    }

    fn sample_mysql() -> Asset {
        let mut asset = Asset::new("生产 MySQL", AssetKind::Mysql);
        asset.group = Some("生产环境".to_string());
        asset.host = Some("db.example.com".to_string());
        asset.username = Some("root".to_string());
        asset.password = Some("super-secret-pw-123".to_string());
        asset.database = Some("app".to_string());
        asset.extra = serde_json::json!({"ssl": true, "api_key": "extra-secret-xyz"});
        asset
    }

    #[test]
    fn kind_str_and_serde_roundtrip() {
        for kind in AssetKind::ALL {
            assert_eq!(AssetKind::from_str(kind.as_str()), Some(kind), "{kind}");
            let json = serde_json::to_string(&kind).unwrap();
            assert_eq!(json, format!("\"{}\"", kind.as_str()));
            let back: AssetKind = serde_json::from_str(&json).unwrap();
            assert_eq!(back, kind);
        }
        assert_eq!(AssetKind::SqlServer.as_str(), "sql_server");
        assert_eq!(AssetKind::from_str("PostgreSQL"), Some(AssetKind::Postgres));
        assert_eq!(AssetKind::from_str("sqlserver"), Some(AssetKind::SqlServer));
        assert_eq!(AssetKind::from_str("mongodb"), Some(AssetKind::Mongo));
        assert_eq!(AssetKind::from_str("不存在的类型"), None);
    }

    #[test]
    fn recent_opens_dedup_order_limit() {
        let db = TempDb::new();
        let store = db.open("master-pw").unwrap();
        let a = store.create(sample_mysql()).unwrap();
        let mut b_asset = Asset::new("缓存 Redis", AssetKind::Redis);
        b_asset.host = Some("127.0.0.1".into());
        let b = store.create(b_asset).unwrap();
        assert!(!store.recent_record("no-such").unwrap());
        assert!(store.recent_record(&a.id).unwrap());
        assert!(store.recent_record(&b.id).unwrap());
        assert!(store.recent_record(&a.id).unwrap()); // 去重 + 计数
        let list = store.recent_list(0).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].asset.id, a.id, "最近打开在前（同秒按插入后刷新）");
        assert_eq!(list[0].open_count, 2);
        assert_eq!(list[1].open_count, 1);
        // 删除连接后不再出现在最近列表
        store.delete(&b.id).unwrap();
        let list = store.recent_list(0).unwrap();
        assert_eq!(list.len(), 1);
        assert!(store.recent_remove(&a.id).unwrap());
        assert!(store.recent_list(0).unwrap().is_empty());
        store.recent_record(&a.id).unwrap();
        assert_eq!(store.recent_clear().unwrap(), 1);
        // 上限淘汰
        for i in 0..(RECENT_OPENS_MAX + 5) {
            let asset = store.create(Asset::new(format!("连接{i}"), AssetKind::Mysql)).unwrap();
            store.recent_record(&asset.id).unwrap();
        }
        assert_eq!(store.recent_list(0).unwrap().len(), RECENT_OPENS_MAX);
    }

    #[test]
    fn crud_and_search() {
        let db = TempDb::new();
        let store = db.open("master-pw").unwrap();

        let created = store.create(sample_mysql()).unwrap();
        assert!(!created.id.is_empty());
        assert!(created.created_at > 0);
        assert_eq!(created.port, Some(3306));

        let mut ssh = Asset::new("跳板机", AssetKind::Ssh);
        ssh.host = Some("10.0.0.8".to_string());
        ssh.username = Some("deploy".to_string());
        let ssh = store.create(ssh).unwrap();

        // get / list
        let fetched = store.get(&created.id).unwrap().unwrap();
        assert_eq!(fetched, created);
        assert!(store.get("no-such-id").unwrap().is_none());
        assert_eq!(store.list(None).unwrap().len(), 2);
        assert_eq!(store.count().unwrap(), 2);

        // 搜索：名称、host、kind、大小写不敏感
        assert_eq!(store.list(Some("生产")).unwrap().len(), 1);
        assert_eq!(store.list(Some("DB.EXAMPLE")).unwrap()[0].id, created.id);
        assert_eq!(store.list(Some("ssh")).unwrap()[0].id, ssh.id);
        assert_eq!(store.list(Some("不存在的关键词")).unwrap().len(), 0);
        assert_eq!(store.list(Some("  ")).unwrap().len(), 2);

        // update
        let mut edited = fetched.clone();
        edited.name = "生产 MySQL（主）".to_string();
        edited.password = Some("new-password-456".to_string());
        let updated = store.update(edited).unwrap();
        assert_eq!(updated.created_at, created.created_at);
        let refetched = store.get(&created.id).unwrap().unwrap();
        assert_eq!(refetched.name, "生产 MySQL（主）");
        assert_eq!(refetched.password.as_deref(), Some("new-password-456"));

        // update 不存在的连接报错
        let ghost = Asset::new("幽灵", AssetKind::Redis);
        assert!(matches!(
            store.update(ghost),
            Err(CoreError::NotFound(_))
        ));

        // touch
        assert!(store.get(&ssh.id).unwrap().unwrap().last_connected_at.is_none());
        assert!(store.touch(&ssh.id).unwrap());
        assert!(store
            .get(&ssh.id)
            .unwrap()
            .unwrap()
            .last_connected_at
            .is_some());
        assert!(!store.touch("no-such-id").unwrap());

        // delete
        assert!(store.delete(&ssh.id).unwrap());
        assert!(!store.delete(&ssh.id).unwrap());
        assert_eq!(store.list(None).unwrap().len(), 1);
    }

    #[test]
    fn encryption_roundtrip_and_no_plaintext_on_disk() {
        let db = TempDb::new();
        let created_id;
        {
            let store = db.open("master-pw").unwrap();
            created_id = store.create(sample_mysql()).unwrap().id;
        }
        // 落盘文件里不能出现明文密码与 extra 里的敏感值
        let bytes = std::fs::read(&db.0).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("super-secret-pw-123"), "密码明文落盘了");
        assert!(!text.contains("extra-secret-xyz"), "extra 敏感值明文落盘了");
        // 非敏感字段明文存储（可搜索），这是预期行为
        assert!(text.contains("db.example.com"));

        // 重新打开后能解密回来
        let store = db.open("master-pw").unwrap();
        let asset = store.get(&created_id).unwrap().unwrap();
        assert_eq!(asset.password.as_deref(), Some("super-secret-pw-123"));
        assert_eq!(asset.extra["api_key"], "extra-secret-xyz");
        assert_eq!(asset.extra["ssl"], true);
    }

    #[test]
    fn wrong_master_password_fails() {
        let db = TempDb::new();
        {
            let store = db.open("correct-pw").unwrap();
            store.create(sample_mysql()).unwrap();
        }
        match db.open("wrong-pw") {
            Err(CoreError::WrongPassword) => {}
            Err(other) => panic!("期望 WrongPassword，实际: {other:?}"),
            Ok(_) => panic!("错误主密码居然打开了连接库"),
        }
        // 错密码尝试不破坏库，正确密码仍可打开并解密
        let store = db.open("correct-pw").unwrap();
        let assets = store.list(None).unwrap();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].password.as_deref(), Some("super-secret-pw-123"));
    }

    #[test]
    fn export_import_roundtrip() {
        let db_a = TempDb::new();
        let exported;
        {
            let store = db_a.open("pw-a").unwrap();
            store.create(sample_mysql()).unwrap();
            let mut redis = Asset::new("缓存 Redis", AssetKind::Redis);
            redis.host = Some("127.0.0.1".to_string());
            redis.password = Some("redis-pw".to_string());
            store.create(redis).unwrap();
            exported = store.export_json().unwrap();
        }

        // 导入到另一个主密码不同的库
        let db_b = TempDb::new();
        let store_b = db_b.open("pw-b").unwrap();
        assert_eq!(store_b.import_json(&exported).unwrap(), 2);
        let assets = store_b.list(None).unwrap();
        assert_eq!(assets.len(), 2);
        let mysql = assets
            .iter()
            .find(|a| a.kind == AssetKind::Mysql)
            .expect("应有 MySQL 连接");
        assert_eq!(mysql.password.as_deref(), Some("super-secret-pw-123"));
        assert_eq!(mysql.extra["api_key"], "extra-secret-xyz");

        // 再次导入同一份（按 id 覆盖，不翻倍），再导出应与原导出等价
        assert_eq!(store_b.import_json(&exported).unwrap(), 2);
        assert_eq!(store_b.count().unwrap(), 2);
        let re_exported: Vec<Asset> =
            serde_json::from_str(&store_b.export_json().unwrap()).unwrap();
        let original: Vec<Asset> = serde_json::from_str(&exported).unwrap();
        let mut a = original;
        let mut b = re_exported;
        a.sort_by(|x, y| x.id.cmp(&y.id));
        b.sort_by(|x, y| x.id.cmp(&y.id));
        assert_eq!(a, b);

        // 非法 JSON 报错且不落数据
        assert!(store_b.import_json("不是 JSON").is_err());
        assert_eq!(store_b.count().unwrap(), 2);
    }

    #[test]
    fn trash_soft_delete_restore_purge() {
        let db = TempDb::new();
        let store = db.open("pw").unwrap();
        let mysql = store.create(sample_mysql()).unwrap();
        let mut ssh = Asset::new("跳板机", AssetKind::Ssh);
        ssh.host = Some("10.0.0.8".to_string());
        let ssh = store.create(ssh).unwrap();
        assert_eq!(mysql.deleted_at, None);

        // 未删连接不能绕过回收站直接彻底删除
        assert!(!store.purge(&mysql.id).unwrap());
        assert!(store.get(&mysql.id).unwrap().is_some());

        // 软删：列表/get/count/搜索都看不到，回收站可见
        assert!(store.delete(&mysql.id).unwrap());
        assert!(!store.delete(&mysql.id).unwrap(), "重复软删应返回 false");
        assert!(store.get(&mysql.id).unwrap().is_none());
        assert_eq!(store.list(None).unwrap().len(), 1);
        assert_eq!(store.list(Some("生产")).unwrap().len(), 0);
        assert_eq!(store.count().unwrap(), 1);
        let trash = store.trash_list().unwrap();
        assert_eq!(trash.len(), 1);
        assert_eq!(trash[0].id, mysql.id);
        assert!(trash[0].deleted_at.is_some());
        assert_eq!(trash[0].password.as_deref(), Some("super-secret-pw-123"));

        // 已删连接 update 报错、touch 返回不存在
        let mut edited = mysql.clone();
        edited.name = "改名".to_string();
        assert!(matches!(store.update(edited), Err(CoreError::NotFound(_))));
        assert!(!store.touch(&mysql.id).unwrap());

        // 恢复：回到列表，deleted_at 清空
        assert!(store.restore(&mysql.id).unwrap());
        assert!(!store.restore(&mysql.id).unwrap(), "重复恢复应返回 false");
        assert_eq!(store.trash_list().unwrap().len(), 0);
        assert_eq!(store.list(None).unwrap().len(), 2);
        assert_eq!(store.get(&mysql.id).unwrap().unwrap().deleted_at, None);
        assert_eq!(store.count().unwrap(), 2);

        // 再删 -> 彻底删除：回收站与列表都查不到
        assert!(store.delete(&mysql.id).unwrap());
        assert!(store.purge(&mysql.id).unwrap());
        assert!(!store.purge(&mysql.id).unwrap());
        assert!(!store.restore(&mysql.id).unwrap());
        assert_eq!(store.trash_list().unwrap().len(), 0);
        assert_eq!(store.list(None).unwrap()[0].id, ssh.id);
    }

    #[test]
    fn empty_trash_clears_only_deleted() {
        let db = TempDb::new();
        let store = db.open("pw").unwrap();
        let a = store.create(Asset::new("A", AssetKind::Redis)).unwrap();
        let b = store.create(Asset::new("B", AssetKind::Redis)).unwrap();
        store.create(Asset::new("C", AssetKind::Redis)).unwrap();
        assert_eq!(store.empty_trash().unwrap(), 0);
        assert!(store.delete(&a.id).unwrap());
        assert!(store.delete(&b.id).unwrap());
        assert_eq!(store.empty_trash().unwrap(), 2);
        assert_eq!(store.trash_list().unwrap().len(), 0);
        assert_eq!(store.count().unwrap(), 1);
        assert_eq!(store.empty_trash().unwrap(), 0);
    }

    #[test]
    fn import_ignores_deleted_at_and_trash_order() {
        let db = TempDb::new();
        let store = db.open("pw").unwrap();
        // 文件里带 deleted_at 的连接导入后一律是未删除状态
        let json = serde_json::json!([
            {"id":"old-1","name":"先删的","kind":"redis","deleted_at":1000,
             "created_at":100,"updated_at":100},
            {"id":"old-2","name":"后删的","kind":"redis","deleted_at":2000,
             "created_at":100,"updated_at":100},
            {"id":"live-1","name":"活着的","kind":"redis",
             "created_at":100,"updated_at":100},
        ])
        .to_string();
        assert_eq!(store.import_json(&json).unwrap(), 3);
        assert_eq!(store.count().unwrap(), 3);
        assert_eq!(store.trash_list().unwrap().len(), 0);
        assert_eq!(store.get("old-1").unwrap().unwrap().deleted_at, None);
        // 软删后回收站按 deleted_at 倒序（直接改库里时间模拟先后删除）
        assert!(store.delete("old-1").unwrap());
        assert!(store.delete("old-2").unwrap());
        {
            let conn = Connection::open(&db.0).unwrap();
            conn.execute("UPDATE assets SET deleted_at=1000 WHERE id='old-1'", [])
                .unwrap();
            conn.execute("UPDATE assets SET deleted_at=2000 WHERE id='old-2'", [])
                .unwrap();
        }
        let trash = store.trash_list().unwrap();
        assert_eq!(trash.len(), 2);
        assert_eq!(trash[0].id, "old-2");
        assert_eq!(trash[0].deleted_at, Some(2000));
        assert_eq!(trash[1].id, "old-1");
        assert_eq!(trash[1].deleted_at, Some(1000));
        // 导出只含未删连接
        let exported: Vec<Asset> =
            serde_json::from_str(&store.export_json().unwrap()).unwrap();
        assert_eq!(exported.len(), 1);
        assert_eq!(exported[0].id, "live-1");
    }

    #[test]
    fn fresh_schema_has_favorite_tags_tunnels_and_history() {
        // 开发阶段不做旧库兼容：新库建表即带全部新列/新表/索引
        let db = TempDb::new();
        let store = db.open("pw").unwrap();
        drop(store);
        let conn = Connection::open(&db.0).unwrap();
        let mut stmt = conn.prepare("PRAGMA table_info(assets)").unwrap();
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert!(columns.iter().any(|c| c == "favorite"), "{columns:?}");
        assert!(columns.iter().any(|c| c == "tags"), "{columns:?}");
        drop(stmt);
        for table in [
            "assets",
            "tunnels",
            "query_history",
            "asset_health",
            "settings",
            "meta",
        ] {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    params![table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "缺表 {table}");
        }
        for index in [
            "idx_assets_list",
            "idx_query_history_created",
            "idx_query_history_asset",
        ] {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name=?1",
                    params![index],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "缺索引 {index}");
        }
    }

    #[test]
    fn encrypted_export_import_roundtrip() {
        let db_a = TempDb::new();
        let encrypted;
        {
            let store = db_a.open("master-a").unwrap();
            store.create(sample_mysql()).unwrap();
            encrypted = store
                .export_json_encrypted(Some("export-pw-xyz"))
                .unwrap();
        }
        // 信封结构正确
        let envelope: serde_json::Value = serde_json::from_str(&encrypted).unwrap();
        assert_eq!(envelope["format"], EXPORT_ENCRYPTED_FORMAT);
        assert_eq!(envelope["version"], EXPORT_ENCRYPTED_VERSION);
        assert!(envelope["salt"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(envelope["data"].as_str().is_some_and(|s| !s.is_empty()));
        // 加密文件不含明文：连接密码、extra 敏感值、导出密码、连接名都不出现
        assert!(!encrypted.contains("super-secret-pw-123"));
        assert!(!encrypted.contains("extra-secret-xyz"));
        assert!(!encrypted.contains("export-pw-xyz"));
        assert!(!encrypted.contains("生产 MySQL"));

        // 正确导出密码导入到另一个库（主密码不同）
        let db_b = TempDb::new();
        let store_b = db_b.open("master-b").unwrap();
        assert_eq!(
            store_b
                .import_json_encrypted(&encrypted, Some("export-pw-xyz"))
                .unwrap(),
            1
        );
        let assets = store_b.list(None).unwrap();
        assert_eq!(assets[0].password.as_deref(), Some("super-secret-pw-123"));
        assert_eq!(assets[0].extra["api_key"], "extra-secret-xyz");

        // 同一明文两次加密导出，盐/nonce 随机，密文不同
        let store_a = db_a.open("master-a").unwrap();
        let again = store_a.export_json_encrypted(Some("export-pw-xyz")).unwrap();
        assert_ne!(again, encrypted);
    }

    #[test]
    fn encrypted_import_wrong_or_missing_password() {
        let db_a = TempDb::new();
        let encrypted = {
            let store = db_a.open("master-a").unwrap();
            store.create(sample_mysql()).unwrap();
            store.export_json_encrypted(Some("right-pw")).unwrap()
        };
        let db_b = TempDb::new();
        let store_b = db_b.open("master-b").unwrap();

        // 没给密码 / 空密码 -> 明确要求密码
        assert!(matches!(
            store_b.import_json_encrypted(&encrypted, None),
            Err(CoreError::ExportPasswordRequired)
        ));
        assert!(matches!(
            store_b.import_json_encrypted(&encrypted, Some("")),
            Err(CoreError::ExportPasswordRequired)
        ));
        // 旧 import_json 收到加密信封也明确报错，不落数据
        assert!(matches!(
            store_b.import_json(&encrypted),
            Err(CoreError::ExportPasswordRequired)
        ));
        // 密码错 -> 明确报错，不落数据
        assert!(matches!(
            store_b.import_json_encrypted(&encrypted, Some("wrong-pw")),
            Err(CoreError::WrongExportPassword)
        ));
        assert_eq!(store_b.count().unwrap(), 0);

        // 不支持的版本 / 损坏信封 -> Invalid
        let mut envelope: serde_json::Value = serde_json::from_str(&encrypted).unwrap();
        envelope["version"] = serde_json::json!(99);
        assert!(matches!(
            store_b.import_json_encrypted(&envelope.to_string(), Some("right-pw")),
            Err(CoreError::Invalid(_))
        ));
        envelope["version"] = serde_json::json!(1);
        envelope.as_object_mut().unwrap().remove("salt");
        assert!(matches!(
            store_b.import_json_encrypted(&envelope.to_string(), Some("right-pw")),
            Err(CoreError::Invalid(_))
        ));
        assert_eq!(store_b.count().unwrap(), 0);
    }

    #[test]
    fn plaintext_export_import_compat() {
        let db_a = TempDb::new();
        let store_a = db_a.open("pw-a").unwrap();
        store_a.create(sample_mysql()).unwrap();

        // 无密码加密导出 == 明文导出
        let plain = store_a.export_json().unwrap();
        assert_eq!(store_a.export_json_encrypted(None).unwrap(), plain);
        // 空导出密码明确报错，避免误导出明文
        assert!(matches!(
            store_a.export_json_encrypted(Some("")),
            Err(CoreError::Invalid(_))
        ));

        // 明文经新接口导入（无密码、或误传密码都可）
        let db_b = TempDb::new();
        let store_b = db_b.open("pw-b").unwrap();
        assert_eq!(store_b.import_json_encrypted(&plain, None).unwrap(), 1);
        assert_eq!(
            store_b
                .import_json_encrypted(&plain, Some("用不上的密码"))
                .unwrap(),
            1
        );
        assert_eq!(store_b.count().unwrap(), 1);
        assert_eq!(
            store_b.list(None).unwrap()[0].password.as_deref(),
            Some("super-secret-pw-123")
        );

        // 无法识别的格式明确报错
        assert!(matches!(
            store_b.import_json_encrypted(r#"{"hello":"world"}"#, None),
            Err(CoreError::Invalid(_))
        ));
    }

    #[test]
    fn settings_roundtrip() {
        let db = TempDb::new();
        let store = db.open("pw").unwrap();
        assert_eq!(store.setting_get("theme").unwrap(), None);
        store.setting_set("theme", "dark").unwrap();
        assert_eq!(store.setting_get("theme").unwrap().as_deref(), Some("dark"));
        store.setting_set("theme", "light").unwrap();
        assert_eq!(store.setting_get("theme").unwrap().as_deref(), Some("light"));
        assert!(store.setting_delete("theme").unwrap());
        assert_eq!(store.setting_get("theme").unwrap(), None);
    }

    #[test]
    fn secret_setting_encrypted_at_rest() {
        let db = TempDb::new();
        let store = db.open("pw").unwrap();
        assert_eq!(store.secret_setting_get("ai_models").unwrap(), None);
        let plaintext = r#"[{"id":"m1","api_key":"sk-plain-secret-999"}]"#;
        store.secret_setting_set("ai_models", plaintext).unwrap();
        // 落盘的是 enc: 前缀密文，不含明文密钥
        let raw = store.setting_get("ai_models").unwrap().unwrap();
        assert!(raw.starts_with("enc:"), "{raw}");
        assert!(!raw.contains("sk-plain-secret-999"), "密钥明文不能落盘");
        assert!(!raw.contains("api_key"), "配置明文不能落盘");
        // 解密往返一致；覆盖写也正常
        assert_eq!(
            store.secret_setting_get("ai_models").unwrap().as_deref(),
            Some(plaintext)
        );
        store.secret_setting_set("ai_models", "[]").unwrap();
        assert_eq!(
            store.secret_setting_get("ai_models").unwrap().as_deref(),
            Some("[]")
        );
        // 非 enc: 前缀（误写明文）明确报错，不当密钥返回
        store.setting_set("ai_models", plaintext).unwrap();
        assert!(matches!(
            store.secret_setting_get("ai_models"),
            Err(CoreError::Invalid(_))
        ));
    }

    #[test]
    fn ai_session_and_message_crud() {
        let db = TempDb::new();
        let store = db.open("pw").unwrap();
        assert!(store.ai_sessions_list().unwrap().is_empty());

        let s1 = store.ai_session_create("查订单", Some("m1")).unwrap();
        assert_eq!(s1.title, "查订单");
        assert_eq!(s1.model_id.as_deref(), Some("m1"));
        let s2 = store.ai_session_create("", None).unwrap();
        assert_eq!(s2.title, "新对话");

        let m1 = store.ai_message_append(&s1.id, "user", "帮我查订单").unwrap();
        let m2 = store
            .ai_message_append(&s1.id, "assistant", "好的")
            .unwrap();
        let messages = store.ai_messages_list(&s1.id).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].id, m1.id);
        assert_eq!(messages[1].id, m2.id);
        assert_eq!(messages[0].role, "user");
        assert!(store.ai_messages_list(&s2.id).unwrap().is_empty());

        // 会话列表含两条；非法 role / 不存在会话报错
        assert_eq!(store.ai_sessions_list().unwrap().len(), 2);
        assert!(matches!(
            store.ai_message_append(&s1.id, "tool", "x"),
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            store.ai_message_append("no-such", "user", "x"),
            Err(CoreError::NotFound(_))
        ));

        // usage / reasoning / 图片落库，列表聚合与标题/model 更新
        let s3 = store.ai_session_create("未命名会话", None).unwrap();
        store
            .ai_message_append_full(
                &s3.id,
                "user",
                "看这张图",
                &AiMessageMeta {
                    images: vec!["data:image/png;base64,AAAA".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .ai_message_append_full(
                &s3.id,
                "assistant",
                "图里是订单表",
                &AiMessageMeta {
                    reasoning_content: "先看表头".into(),
                    usage: Some((120, 30, 150)),
                    ..Default::default()
                },
            )
            .unwrap();
        let msgs3 = store.ai_messages_list(&s3.id).unwrap();
        assert_eq!(msgs3[0].images.len(), 1);
        assert_eq!(msgs3[1].reasoning_content, "先看表头");
        assert_eq!(msgs3[1].total_tokens, Some(150));

        // A16：工具证据往返 + 落库前脱敏
        store
            .ai_message_append_full(
                &s3.id,
                "assistant",
                "已写入",
                &AiMessageMeta {
                    tool_calls: vec![AiToolEvidence {
                        tool: "write".into(),
                        status: "done".into(),
                        ledger_id: Some("ledger-9".into()),
                        asset_id: None,
                        error_kind: None,
                        summary: "写入 /tmp/a password=hunter2secret".into(),
                    }],
                    ..Default::default()
                },
            )
            .unwrap();
        let msgs3 = store.ai_messages_list(&s3.id).unwrap();
        let evidence = &msgs3.last().unwrap().tool_calls;
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].ledger_id.as_deref(), Some("ledger-9"));
        assert!(
            !evidence[0].summary.contains("hunter2secret"),
            "证据摘要须脱敏：{}",
            evidence[0].summary
        );
        let listed = store.ai_sessions_list().unwrap();
        let s3_listed = listed.iter().find(|x| x.id == s3.id).unwrap();
        assert_eq!(s3_listed.title, "看这张图", "首条 user 消息应定标题");
        assert_eq!(s3_listed.total_tokens, 150);
        assert_eq!(s3_listed.prompt_tokens, 120);
        assert!(store.ai_session_update(&s3.id, None, Some("m9")).unwrap());
        let listed = store.ai_sessions_list().unwrap();
        assert_eq!(
            listed.iter().find(|x| x.id == s3.id).unwrap().model_id.as_deref(),
            Some("m9")
        );
        assert!(!store.ai_session_update("no-such", Some("x"), None).unwrap());

        // 删会话级联删消息；重复删返回 false
        assert!(store.ai_session_delete(&s1.id).unwrap());
        assert!(store.ai_messages_list(&s1.id).unwrap().is_empty());
        assert_eq!(store.ai_sessions_list().unwrap().len(), 2);
        assert!(!store.ai_session_delete(&s1.id).unwrap());
    }

    #[test]
    fn backup_to_creates_openable_copy() {
        let db = TempDb::new();
        let store = db.open("pw").unwrap();
        store.create(sample_mysql()).unwrap();
        let dest = std::env::temp_dir()
            .join(format!("lm-core-backup-test-{}.db", uuid::Uuid::new_v4()));
        store.backup_to(&dest).unwrap();
        // 已存在时不覆盖
        assert!(matches!(store.backup_to(&dest), Err(CoreError::Invalid(_))));
        let restored = AssetStore::open(&dest, "pw").unwrap();
        assert_eq!(restored.count().unwrap(), 1);
        drop(restored);
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn tag_group_and_history_page() {
        let db = TempDb::new();
        let store = db.open("pw").unwrap();
        let mut a = Asset::new("A", AssetKind::Mysql);
        a.group = Some("旧组".into());
        a.tags = vec![Tag { name: "生产".into(), color: "#f00".into() }];
        let a = store.create(a).unwrap();
        let mut b = Asset::new("B", AssetKind::Redis);
        b.group = Some("旧组".into());
        b.tags = vec![
            Tag { name: "生产".into(), color: "#f00".into() },
            Tag { name: "核心".into(), color: "#00f".into() },
        ];
        store.create(b).unwrap();
        // 标签计数/改名合并/删除（审计四-32）
        let tags = store.tag_list().unwrap();
        assert_eq!(tags[0], ("生产".to_string(), "#f00".to_string(), 2));
        assert_eq!(store.tag_rename("生产", "核心").unwrap(), 2);
        let after = store.get(&a.id).unwrap().unwrap();
        assert_eq!(after.tags.len(), 1);
        assert_eq!(after.tags[0].name, "核心");
        assert_eq!(store.tag_delete("核心").unwrap(), 2);
        assert!(store.tag_list().unwrap().is_empty());
        // 空分组入连接库 + 分组改名/删除
        store.empty_groups_set(&["空组".into(), "旧组".into()]).unwrap();
        assert_eq!(store.empty_groups().unwrap(), vec!["空组", "旧组"]);
        assert_eq!(store.group_rename("旧组", "新组").unwrap(), 2);
        assert_eq!(store.empty_groups().unwrap(), vec!["空组", "新组"]);
        assert_eq!(store.group_delete("新组").unwrap(), 2);
        assert_eq!(store.get(&a.id).unwrap().unwrap().group, None);
        // 历史分页/总数/时间筛选（审计四-16）
        for i in 0..5 {
            store.history_add(QueryHistory {
                id: String::new(),
                asset_id: a.id.clone(),
                asset_name: "A".into(),
                kind: "query".into(),
                sql: format!("SELECT {i}"),
                result_json: String::new(),
                duration_ms: 1,
                success: true,
                error: None,
                favorite: i == 0,
                created_at: 1_700_000_000 + i,
            }).unwrap();
        }
        let (page, total) = store.history_page(None, None, false, None, None, 0, 2).unwrap();
        assert_eq!((page.len(), total), (2, 5));
        let (page2, _) = store.history_page(None, None, false, None, None, 4, 2).unwrap();
        assert_eq!(page2.len(), 1);
        let (_, fav_total) = store.history_page(None, None, true, None, None, 0, 10).unwrap();
        assert_eq!(fav_total, 1);
        let (_, range_total) = store
            .history_page(None, None, false, Some(1_700_000_002), Some(1_700_000_003), 0, 10)
            .unwrap();
        assert_eq!(range_total, 2);
    }
}
