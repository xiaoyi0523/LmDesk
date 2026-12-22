//! 全局搜索命令：对连接库里全部已保存的数据库连接搜库名/表/视图/集合/索引。
//!
//! 防慢查询：并发上限 4、单连接超时 10 秒（含隧道建立）、整体超时 15 秒、
//! 单连接命中上限 20、总命中上限默认 50（硬顶 100）；单个连接失败/超时只记入
//! `errors` 不拖垮整次搜索。Redis 按键名 SCAN 检索，Cassandra/TDengine 走
//! 目录查询（lm-db search_objects）；仍不支持的种类记入 `skipped` 并带原因，
//! 不静默（审计四-30）。连接库未解锁直接报错（拿不到连接清单）。

use std::sync::Arc;
use std::time::Duration;

use lm_core::AssetKind;
use lm_db::DbError;
use serde::Serialize;
use tauri::State;

use crate::{driver_for, friendly, resolve_db_params, with_store, AppState};

const PER_ASSET_LIMIT: usize = 20;
const TOTAL_LIMIT_DEFAULT: usize = 50;
const TOTAL_LIMIT_MAX: usize = 100;
const CONCURRENCY: usize = 4;
/// C08: 覆盖 SSH 隧道建立，与常规查询同一连接解析路径
const PER_ASSET_TIMEOUT: Duration = Duration::from_secs(10);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(15);
const KEYWORD_MAX_CHARS: usize = 128;

#[derive(Debug, Clone, Serialize)]
pub struct GlobalSearchHit {
    pub asset_id: String,
    pub asset_name: String,
    /// 连接种类（snake_case，与 AssetKind::as_str 一致）。
    pub asset_kind: String,
    pub database: Option<String>,
    pub schema: Option<String>,
    pub name: String,
    /// database / table / view / collection / index。
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GlobalSearchError {
    pub asset_id: String,
    pub asset_name: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GlobalSearchResult {
    pub hits: Vec<GlobalSearchHit>,
    pub errors: Vec<GlobalSearchError>,
    /// 实际参与搜索的数据库连接数（不含不支持/非数据库连接）。
    pub searched: usize,
    /// 命中是否因总上限/整体超时被截断。
    pub truncated: bool,
    /// 跳过的连接及原因（不支持搜索等），界面明示不静默。
    pub skipped: Vec<GlobalSearchError>,
}

/// 可搜索的数据库种类（与 lm-db search_objects 覆盖一致）。
fn searchable(kind: AssetKind) -> bool {
    matches!(
        kind,
        AssetKind::Mysql
            | AssetKind::Postgres
            | AssetKind::Sqlite
            | AssetKind::Duckdb
            | AssetKind::SqlServer
            | AssetKind::Mongo
            | AssetKind::Clickhouse
            | AssetKind::Elasticsearch
            | AssetKind::Doris
            | AssetKind::Starrocks
            | AssetKind::Redis
            | AssetKind::Cassandra
            | AssetKind::Tdengine
    )
}

/// Redis 键名检索：SCAN pattern 转义 glob 元字符后走驱动 table_page。
async fn search_redis_keys(
    driver: &dyn lm_db::DbDriver,
    params: &lm_db::ConnectionParams,
    keyword: &str,
    limit: usize,
) -> Result<Vec<lm_db::SearchObject>, String> {
    let escaped: String = keyword
        .chars()
        .flat_map(|c| {
            if matches!(c, '*' | '?' | '[' | ']' | '\\') {
                vec!['\\', c]
            } else {
                vec![c]
            }
        })
        .collect();
    let page = driver
        .table_page(params, None, &format!("*{escaped}*"), 1, limit as u32)
        .await
        .map_err(friendly)?;
    Ok(page
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(|v| v.as_str()).map(str::to_string))
        .map(|name| lm_db::SearchObject {
            database: params.database.clone(),
            schema: None,
            name,
            kind: "key".to_string(),
        })
        .collect())
}

#[tauri::command]
pub async fn global_search(
    state: State<'_, AppState>,
    keyword: String,
    limit: Option<usize>,
) -> Result<GlobalSearchResult, String> {
    let keyword: String = keyword.trim().chars().take(KEYWORD_MAX_CHARS).collect();
    if keyword.is_empty() {
        return Err("搜索关键词为空".to_string());
    }
    let total_limit = limit
        .unwrap_or(TOTAL_LIMIT_DEFAULT)
        .clamp(1, TOTAL_LIMIT_MAX);
    let assets = with_store(&state, |s| s.list(None).map_err(friendly))?;
    let targets: Vec<_> = assets
        .into_iter()
        .filter(|a| a.deleted_at.is_none() && searchable(a.kind))
        .collect();
    let searched = targets.len();

    let semaphore = Arc::new(tokio::sync::Semaphore::new(CONCURRENCY));
    let mut join = tokio::task::JoinSet::new();
    let app_state = state.inner().clone();
    for asset in targets {
        let semaphore = semaphore.clone();
        let keyword = keyword.clone();
        let app_state = app_state.clone();
        join.spawn(async move {
            let _permit = semaphore.acquire_owned().await.ok();
            let driver = match driver_for(asset.kind) {
                Ok(d) => d,
                Err(e) => return (asset, Err((true, e))),
            };
            // C08: 与 db_execute 相同，先 resolve_db_params（含隧道）
            let params = match resolve_db_params(&app_state, &asset).await {
                Ok(p) => p,
                Err(e) => return (asset, Err((true, e))),
            };
            let search_fut = async {
                if asset.kind == AssetKind::Redis {
                    search_redis_keys(driver.as_ref(), &params, &keyword, PER_ASSET_LIMIT)
                        .await
                        .map_err(|e| (false, e))
                } else {
                    driver
                        .search_objects(&params, &keyword, PER_ASSET_LIMIT)
                        .await
                        .map_err(|e| match e {
                            DbError::Unsupported(m) => (true, m),
                            e => (false, friendly(e)),
                        })
                }
            };
            let result = tokio::time::timeout(PER_ASSET_TIMEOUT, search_fut).await;
            let result = match result {
                Ok(Ok(hits)) => Ok(hits),
                Ok(Err((skipped, msg))) => Err((skipped, msg)),
                Err(_) => Err((false, format!(
                    "搜索超时（超过 {} 秒，该连接可能不可达或目录过大）",
                    PER_ASSET_TIMEOUT.as_secs()
                ))),
            };
            (asset, result)
        });
    }

    let mut hits: Vec<GlobalSearchHit> = Vec::new();
    let mut errors: Vec<GlobalSearchError> = Vec::new();
    let mut skipped: Vec<GlobalSearchError> = Vec::new();
    let mut truncated = false;
    let deadline = tokio::time::Instant::now() + TOTAL_TIMEOUT;
    while !join.is_empty() {
        let joined = tokio::time::timeout_at(deadline, join.join_next()).await;
        match joined {
            Ok(Some(Ok((asset, Ok(objects))))) => {
                for obj in objects {
                    hits.push(GlobalSearchHit {
                        asset_id: asset.id.clone(),
                        asset_name: asset.name.clone(),
                        asset_kind: asset.kind.as_str().to_string(),
                        database: obj.database,
                        schema: obj.schema,
                        name: obj.name,
                        kind: obj.kind,
                    });
                }
            }
            Ok(Some(Ok((asset, Err((is_skipped, error)))))) => {
                let entry = GlobalSearchError {
                    asset_id: asset.id.clone(),
                    asset_name: asset.name.clone(),
                    error,
                };
                if is_skipped { skipped.push(entry) } else { errors.push(entry) }
            }
            Ok(Some(Err(_))) => { /* 单个搜索任务 panic：跳过，不拖垮整次搜索 */ }
            Ok(None) => break,
            Err(_) => {
                // 整体超时：放弃未完成的连接，已有结果照常返回
                truncated = true;
                join.abort_all();
                break;
            }
        }
    }

    // 相关性：精确 > 前缀 > 子串；同档库名优先于表，再按连接名/对象名稳定排序
    let kw = keyword.to_lowercase();
    let rank = |name: &str| {
        let n = name.to_lowercase();
        if n == kw {
            0
        } else if n.starts_with(&kw) {
            1
        } else {
            2
        }
    };
    hits.sort_by(|a, b| {
        rank(&a.name)
            .cmp(&rank(&b.name))
            .then_with(|| (a.kind != "database").cmp(&(b.kind != "database")))
            .then_with(|| a.asset_name.cmp(&b.asset_name))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    if hits.len() > total_limit {
        truncated = true;
        hits.truncate(total_limit);
    }
    errors.sort_by(|a, b| a.asset_name.cmp(&b.asset_name));

    skipped.sort_by(|a, b| a.asset_name.cmp(&b.asset_name));
    Ok(GlobalSearchResult {
        hits,
        errors,
        searched,
        truncated,
        skipped,
    })
}
