//! 命令层分组：db（由 lib.rs 按功能拆分，行为不变）。

use crate::*;

pub(crate) fn driver_for(kind: AssetKind) -> Result<Box<dyn DbDriver>, String> {
    Ok(match kind {
        AssetKind::Mysql => Box::new(lm_driver_mysql::MysqlDriver),
        AssetKind::Postgres => Box::new(lm_driver_postgres::PostgresDriver),
        AssetKind::Sqlite => Box::new(lm_driver_sqlite::SqliteDriver),
        AssetKind::Duckdb => Box::new(lm_driver_duckdb::DuckdbDriver),
        AssetKind::SqlServer => Box::new(lm_driver_sqlserver::SqlServerDriver),
        AssetKind::Mongo => Box::new(lm_driver_mongo::MongoDriver),
        AssetKind::Redis => Box::new(lm_driver_redis::RedisDriver),
        AssetKind::Clickhouse => Box::new(lm_driver_clickhouse::ClickhouseDriver),
        AssetKind::Elasticsearch => Box::new(lm_driver_elasticsearch::ElasticsearchDriver),
        AssetKind::Cassandra => Box::new(lm_driver_cassandra::CassandraDriver),
        AssetKind::Doris => Box::new(lm_driver_doris::DorisDriver),
        AssetKind::Starrocks => Box::new(lm_driver_starrocks::StarrocksDriver),
        AssetKind::Tdengine => Box::new(lm_driver_tdengine::TdengineDriver),
        other => return Err(format!("{} 不是数据库连接", other.as_str())),
    })
}

/// 设置页「单次查询行数上限」持久化键（Setting.vue 行键规则）。
pub(crate) const QUERY_ROW_LIMIT_KEY: &str = "setting:database/查询/单次查询行数上限";
/// 设置页「执行前确认危险语句」持久化键（前端 dbExecute 消费，后端留档对照）。
#[allow(dead_code)]
pub(crate) const CONFIRM_DANGEROUS_KEY: &str = "setting:database/查询/执行前确认危险语句";

/// 读查询行数上限设置（连接库未解锁/未设置时用默认值）。
pub(crate) fn query_row_limit(state: &State<'_, AppState>) -> usize {
    let raw = state
        .store
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .as_ref()
                .and_then(|store| store.setting_get(QUERY_ROW_LIMIT_KEY).ok().flatten())
        });
    lm_db::parse_query_row_limit(raw.as_deref())
}

/// 设置页数据库三项的持久化键（Setting.vue 行键规则，与 app-settings 默认值一致）。
pub(crate) const QUERY_TIMEOUT_KEY: &str = "setting:database/查询/查询超时（秒）";
pub(crate) const POOL_SIZE_KEY: &str = "setting:database/连接/连接池大小";
pub(crate) const ISOLATION_KEY: &str = "setting:database/连接/默认事务隔离级别";
pub(crate) const QUERY_TIMEOUT_DEFAULT_SECS: u64 = 60;
pub(crate) const POOL_SIZE_DEFAULT: usize = 5;

/// 设置值解析为字符串：兼容 JSON 字符串（"可重复读"）与裸字符串。
pub(crate) fn parse_setting_string(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(serde_json::Value::String(t)) if !t.trim().is_empty() => Some(t.trim().to_string()),
        _ => Some(raw.to_string()),
    }
}

/// 默认事务隔离级别 -> 前置 SET 语句（与用户 SQL 同一次 execute、同连接顺序执行）。
/// MySQL/PostgreSQL/SQLServer 支持（审计四-24）；其余类型无此概念返回 None，
/// 界面在设置页明示适用范围，不静默假装生效。设置值接受稳定 id
/// （read-committed 等）、中文与英文级别名；缺失/无法识别用默认可重复读。
pub(crate) fn isolation_level_sql(kind: AssetKind, raw: Option<&str>) -> Option<String> {
    let level = match parse_setting_string(raw).as_deref() {
        Some("读未提交") | Some("READ UNCOMMITTED") | Some("read-uncommitted") => {
            "READ UNCOMMITTED"
        }
        Some("读已提交") | Some("READ COMMITTED") | Some("read-committed") => "READ COMMITTED",
        Some("串行化") | Some("SERIALIZABLE") | Some("serializable") => "SERIALIZABLE",
        // 可重复读，及缺失/无法识别时的默认值
        _ => "REPEATABLE READ",
    };
    match kind {
        AssetKind::Mysql | AssetKind::Doris | AssetKind::Starrocks => Some(format!(
            "SET SESSION TRANSACTION ISOLATION LEVEL {level}"
        )),
        AssetKind::Postgres => Some(format!(
            "SET SESSION CHARACTERISTICS AS TRANSACTION ISOLATION LEVEL {level}"
        )),
        AssetKind::SqlServer => Some(format!("SET TRANSACTION ISOLATION LEVEL {level}")),
        _ => None,
    }
}

/// 连接池状态（审计四-24）：MySQL/PostgreSQL 报真实池读数，其余种类明示
/// 无连接池概念/单连接模型；并发信号量读数一并给出并与池区分标注。
#[tauri::command]
pub(crate) async fn db_pool_status(
    state: State<'_, AppState>,
    asset: Asset,
) -> Result<serde_json::Value, String> {
    let params = resolve_db_params(state.inner(), &asset).await?;
    let pool_size = params.pool_size_or_default();
    let stats = match asset.kind {
        AssetKind::Mysql => lm_driver_mysql::pool_stats(&params),
        AssetKind::Postgres => lm_driver_postgres::pool_stats(&params),
        _ => None,
    };
    let sem = db_semaphore(&state, &asset, pool_size as usize);
    let available = sem.available_permits();
    Ok(serde_json::json!({
        "kind": asset.kind.as_str(),
        "pool_supported": matches!(asset.kind, AssetKind::Mysql | AssetKind::Postgres | AssetKind::Doris | AssetKind::Starrocks),
        "pool_max": pool_size,
        "pool_total": stats.map(|s| s.0),
        "pool_idle": stats.map(|s| s.1),
        "pool_active": stats.map(|s| s.0.saturating_sub(s.1 as u32)),
        "concurrency_limit": pool_size,
        "concurrency_in_use": (pool_size as usize).saturating_sub(available),
        "note": if stats.is_some() { "驱动连接池真实读数" }
            else if matches!(asset.kind, AssetKind::Mysql | AssetKind::Postgres) { "该连接尚未建池（首次查询后生成）" }
            else { "该种类无连接池概念，连接池大小仅作并发上限" },
    }))
}

/// 取（或按当前池大小重建）某连接的 db_execute 并发信号量。
pub(crate) fn db_semaphore(state: &State<'_, AppState>, asset: &Asset, pool_size: usize) -> Arc<tokio::sync::Semaphore> {
    let key = if asset.id.trim().is_empty() {
        format!("name:{}:{}", asset.kind.as_str(), asset.name)
    } else {
        format!("asset:{}", asset.id)
    };
    if let Ok(mut guard) = state.db_semaphores.lock() {
        if let Some((size, sem)) = guard.get(&key) {
            if *size == pool_size {
                return sem.clone();
            }
        }
        let sem = Arc::new(tokio::sync::Semaphore::new(pool_size));
        guard.insert(key, (pool_size, sem.clone()));
        return sem;
    }
    // 锁中毒时退化为不共享的新信号量，本次查询仍受池大小约束
    Arc::new(tokio::sync::Semaphore::new(pool_size))
}

/// 目标数据库锁定（审计 R07）：调用方显式传 database 时，把连接参数的
/// 默认库改到该库，扫描与写回不再靠连接原配置猜当前库。
/// SQLite/DuckDB 的 database 是文件路径，不能用库名覆盖（DuckDB 用
/// catalog.schema.table 三段限定名锁定），显式传参直接报错不静默忽略。
pub(crate) fn lock_params_database(
    params: &mut ConnectionParams,
    kind: AssetKind,
    database: Option<&str>,
) -> Result<(), String> {
    let Some(db) = database.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(());
    };
    if db.chars().count() > 255 || db.chars().any(|c| c.is_control()) {
        return Err("目标数据库名不合法".to_string());
    }
    match kind {
        AssetKind::Mysql
        | AssetKind::Postgres
        | AssetKind::SqlServer
        | AssetKind::Clickhouse
        | AssetKind::Doris
        | AssetKind::Starrocks
        | AssetKind::Cassandra
        | AssetKind::Mongo
        | AssetKind::Tdengine => {
            params.database = Some(db.to_string());
            Ok(())
        }
        AssetKind::Sqlite | AssetKind::Duckdb => Err(format!(
            "{} 的 database 是文件路径，不能用库名「{db}」覆盖连接；请用限定名锁定目标",
            kind.as_str()
        )),
        other => Err(format!("{} 不支持按 database 锁定连接", other.as_str())),
    }
}

/// 只读连接的写操作拦截（非 SQL 路径：Redis/Mongo/导入/同步/表设计等）。
pub(crate) fn ensure_asset_writable(asset: &Asset, what: &str) -> Result<(), String> {
    let params = ConnectionParams::from(asset);
    lm_db::ensure_writable(&params, what).map_err(friendly)
}

mod query;
pub(crate) use query::*;
mod transfer;
pub(crate) use transfer::*;
mod specialized;
pub(crate) use specialized::*;
mod sync;
pub(crate) use sync::*;
mod designer;
pub(crate) use designer::*;
pub(crate) mod workbench;
pub(crate) use workbench::*;
mod workbench_data;
pub(crate) use workbench_data::*;
mod workbench_backup;
pub(crate) use workbench_backup::*;

#[cfg(test)]
mod lock_database_tests {
    use super::*;

    #[test]
    fn lock_database_overrides_connection_database() {
        let mut params = ConnectionParams {
            database: Some("old_db".into()),
            ..Default::default()
        };
        lock_params_database(&mut params, AssetKind::Postgres, Some("appdb")).unwrap();
        assert_eq!(params.database.as_deref(), Some("appdb"));
        // 不传保持旧行为
        lock_params_database(&mut params, AssetKind::Mysql, None).unwrap();
        assert_eq!(params.database.as_deref(), Some("appdb"));
        lock_params_database(&mut params, AssetKind::Mysql, Some("  ")).unwrap();
        assert_eq!(params.database.as_deref(), Some("appdb"));
    }

    #[test]
    fn lock_database_rejects_file_databases_and_bad_names() {
        let mut params = ConnectionParams {
            database: Some("/tmp/app.duckdb".into()),
            ..Default::default()
        };
        assert!(lock_params_database(&mut params, AssetKind::Duckdb, Some("analytics")).is_err());
        assert!(lock_params_database(&mut params, AssetKind::Sqlite, Some("main")).is_err());
        assert_eq!(params.database.as_deref(), Some("/tmp/app.duckdb"));
        assert!(lock_params_database(&mut params, AssetKind::Mysql, Some("a\u{0}b")).is_err());
    }
}
