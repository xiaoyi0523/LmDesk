//! 全局搜索命令：对连接库里全部已保存的数据库连接搜库名/表/视图/集合/索引。
//!
//! 防慢查询：跨请求共享并发上限 4、单连接超时 10 秒（含隧道建立）、整体超时 15 秒、
//! 单连接命中上限 20、总命中上限默认 50（硬顶 100）；单个连接失败/超时只记入
//! `errors` 不拖垮整次搜索。Redis 按键名 SCAN 检索，Cassandra/TDengine 走
//! 目录查询（lm-db search_objects）；仍不支持的种类记入 `skipped` 并带原因，
//! 不静默（审计四-30）。连接库未解锁直接报错（拿不到连接清单）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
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

/// P10 取消令牌：request_id 注册表。前端每次新输入生成新
/// request_id 并显式 cancel 旧的；后端注册新请求时也自动取消
/// 全部旧请求（双保险，保证只有最后一次继续 fanout）。
/// 取消后：排队中的资产不再建连/解析参数，进行中的搜索 future
/// 被 select 丢弃（停止等待驱动），已完成结果照常返回并标
/// cancelled=true，前端按序号丢弃。
#[derive(Default)]
struct CancelToken {
    cancelled: AtomicBool,
    notify: tokio::sync::Notify,
}

impl CancelToken {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
    async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        // 先注册 waiter 再复查，防 cancel 发生在检查与等待之间丢通知
        let notified = self.notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

static ACTIVE_SEARCHES: LazyLock<Mutex<HashMap<String, Arc<CancelToken>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// P10 跨请求共享有界并发：连续输入的多个请求共用同一 semaphore，
/// 总 fanout 恒 ≤4，不再每请求各带一份 4 并发叠加。
static SEARCH_SEMAPHORE: LazyLock<tokio::sync::Semaphore> =
    LazyLock::new(|| tokio::sync::Semaphore::new(CONCURRENCY));

fn register_search(request_id: &str) -> Arc<CancelToken> {
    let token = Arc::new(CancelToken::default());
    if let Ok(mut guard) = ACTIVE_SEARCHES.lock() {
        for (id, old) in guard.drain() {
            if id != request_id {
                old.cancel();
            }
        }
        guard.insert(request_id.to_string(), token.clone());
    }
    token
}

fn unregister_search(request_id: &str, token: &Arc<CancelToken>) {
    if let Ok(mut guard) = ACTIVE_SEARCHES.lock() {
        if guard
            .get(request_id)
            .is_some_and(|current| Arc::ptr_eq(current, token))
        {
            guard.remove(request_id);
        }
    }
}

/// 前端新输入/关闭搜索时取消旧请求（不存在/已结束也返回 false，不报错）。
#[tauri::command]
pub fn global_search_cancel(request_id: String) -> bool {
    let token = ACTIVE_SEARCHES
        .lock()
        .ok()
        .and_then(|guard| guard.get(&request_id).cloned());
    match token {
        Some(token) => {
            token.cancel();
            true
        }
        None => false,
    }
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
    /// 本请求是否被更新的输入取消（结果可能不完整，前端应丢弃）。
    pub cancelled: bool,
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
    request_id: Option<String>,
) -> Result<GlobalSearchResult, String> {
    // 无 request_id 的旧调用方也生成内部 id，同样享受自动取消旧请求
    let request_id = request_id
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| format!("search-{}", uuid::Uuid::new_v4()));
    let token = register_search(&request_id);
    let result = global_search_inner(&state, keyword, limit, token.clone()).await;
    unregister_search(&request_id, &token);
    result
}

async fn global_search_inner(
    state: &State<'_, AppState>,
    keyword: String,
    limit: Option<usize>,
    token: Arc<CancelToken>,
) -> Result<GlobalSearchResult, String> {
    let keyword: String = keyword.trim().chars().take(KEYWORD_MAX_CHARS).collect();
    if keyword.is_empty() {
        return Err("搜索关键词为空".to_string());
    }
    let total_limit = limit
        .unwrap_or(TOTAL_LIMIT_DEFAULT)
        .clamp(1, TOTAL_LIMIT_MAX);
    let assets = with_store(state, |s| s.list(None).map_err(friendly))?;
    let targets: Vec<_> = assets
        .into_iter()
        .filter(|a| a.deleted_at.is_none() && searchable(a.kind))
        .collect();
    let searched = targets.len();

    let mut join = tokio::task::JoinSet::new();
    let app_state = state.inner().clone();
    for asset in targets {
        let keyword = keyword.clone();
        let app_state = app_state.clone();
        let token = token.clone();
        join.spawn(async move {
            // P10 取消后不再 fanout：排队等共享并发时被取消直接放弃，
            // 不建新连接、不解析参数（含隧道）
            let _permit = tokio::select! {
                biased;
                _ = token.cancelled() => return (asset, Err((true, "搜索已取消".to_string()))),
                permit = SEARCH_SEMAPHORE.acquire() => permit.ok(),
            };
            if token.is_cancelled() {
                return (asset, Err((true, "搜索已取消".to_string())));
            }
            let driver = match driver_for(asset.kind) {
                Ok(d) => d,
                Err(e) => return (asset, Err((true, e))),
            };
            // C08: 与 db_execute 相同，先 resolve_db_params（含隧道）；
            // 解析期间被取消同样放弃，不再继续建连
            let params = tokio::select! {
                biased;
                _ = token.cancelled() => return (asset, Err((true, "搜索已取消".to_string()))),
                params = resolve_db_params(&app_state, &asset) => match params {
                    Ok(p) => p,
                    Err(e) => return (asset, Err((true, e))),
                },
            };
            if token.is_cancelled() {
                return (asset, Err((true, "搜索已取消".to_string())));
            }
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
            // 进行中被取消：丢弃搜索 future 停止等待驱动，不再占用
            // 共享并发名额（已发出的单条目录查询由驱动超时兜底）
            let result = tokio::select! {
                biased;
                _ = token.cancelled() => Err((true, "搜索已取消".to_string())),
                timed = tokio::time::timeout(PER_ASSET_TIMEOUT, search_fut) => match timed {
                    Ok(Ok(hits)) => Ok(hits),
                    Ok(Err((skipped, msg))) => Err((skipped, msg)),
                    Err(_) => Err((false, format!(
                        "搜索超时（超过 {} 秒，该连接可能不可达或目录过大）",
                        PER_ASSET_TIMEOUT.as_secs()
                    ))),
                },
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
        if token.is_cancelled() {
            truncated = true;
            join.abort_all();
            break;
        }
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
                if error == "搜索已取消" {
                    continue;
                }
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
        cancelled: token.is_cancelled(),
    })
}

#[cfg(test)]
mod cancel_tests {
    use super::*;

    #[tokio::test]
    async fn new_request_cancels_previous_and_explicit_cancel_works() {
        let first = register_search("test-req-1");
        assert!(!first.is_cancelled());
        // 注册新请求自动取消旧请求（只有最后一次继续 fanout）
        let second = register_search("test-req-2");
        assert!(first.is_cancelled());
        assert!(!second.is_cancelled());
        first.cancelled().await; // 已取消立即返回不挂起
        // 显式 cancel 命中在册请求，未知 id 返回 false
        assert!(global_search_cancel("test-req-2".to_string()));
        assert!(second.is_cancelled());
        assert!(!global_search_cancel("test-req-unknown".to_string()));
        unregister_search("test-req-2", &second);
        assert!(!global_search_cancel("test-req-2".to_string()));
    }
}
