//! 数据库工作台命令（路线图 DB01–DB06、DB09、DB13）：
//! 多查询标签固定会话、查询任务中止、事务、服务端筛选、草稿、
//! 参数化模板、执行计划。状态持有在本模块静态注册表，不改 AppState。

use crate::*;
use lm_db::workbench as wb;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) fn workbench_dir() -> PathBuf {
    store_path()
        .parent()
        .map(|p| p.join("db-workbench"))
        .unwrap_or_else(|| crate::settings_backend::lmdesk_home().join("db-workbench"))
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn new_id(prefix: &str) -> String {
    let n = ID_COUNTER.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{nanos:x}-{n}")
}

// ---------------------------------------------------------------------------
// 会话与任务注册表
// ---------------------------------------------------------------------------

pub(crate) struct SessionEntry {
    pub(crate) asset_id: String,
    pub(crate) kind: AssetKind,
    /// 建会话时的连接配置指纹（DB-07），配置变更后不再复用。
    pub(crate) fingerprint: String,
    pub(crate) params: ConnectionParams,
    pub(crate) session: Arc<tokio::sync::Mutex<Box<dyn lm_db::DbSession>>>,
    pub(crate) tx: Arc<Mutex<wb::TxState>>,
    pub(crate) database: Arc<Mutex<Option<String>>>,
}

static SESSIONS: std::sync::LazyLock<Mutex<HashMap<String, Arc<SessionEntry>>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
static TASKS: std::sync::LazyLock<wb::QueryTaskRegistry> =
    std::sync::LazyLock::new(wb::QueryTaskRegistry::new);
/// task_id -> (asset, params)，停止时按原连接发服务端中止。
static TASK_META: std::sync::LazyLock<Mutex<HashMap<String, (Asset, ConnectionParams)>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// 任务终局后释放元数据（QUERY-01）：含连接参数（含凭据），
/// 此前只删 cancel-accepted 标记，主条目无限驻留。
/// 执行前取消哨兵（等会话锁时被停止，语句未发出）。
const CANCELLED_BEFORE_EXECUTE: &str = "__lm_cancelled_before_execute__";

/// task_id -> 排队取消唤醒（DB-06）：排队等许可时被取消立即
/// 退出等待，不占队列位置等到许可轮到自己。
static TASK_WAITS: std::sync::LazyLock<
    Mutex<HashMap<String, Arc<tokio::sync::Notify>>>,
> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

fn wake_task_wait(task_id: &str) {
    if let Ok(guard) = TASK_WAITS.lock() {
        if let Some(notify) = guard.get(task_id) {
            notify.notify_one(); // 存许可：执行方尚未进入等待也不丢唤醒
        }
    }
}

fn forget_task_meta(task_id: &str) {
    if let Ok(mut guard) = TASK_META.lock() {
        guard.remove(task_id);
        guard.remove(&format!("{task_id}:cancel-accepted"));
    }
}

/// 连接被删除/彻底清除时失效其全部工作台会话（DB-07）；
/// 配置变更走 session_for_tab 指纹校验（有未提交事务时先拦截，
/// 不在此静默丢弃）。返回失效会话数。
pub(crate) fn wb_evict_sessions_for_asset(asset_id: &str) -> usize {
    if asset_id.trim().is_empty() {
        return 0;
    }
    if let Ok(mut guard) = SESSIONS.lock() {
        let before = guard.len();
        guard.retain(|_, entry| entry.asset_id != asset_id);
        return before - guard.len();
    }
    0
}

async fn session_for_tab(
    state: &AppState,
    asset: &Asset,
    tab_id: &str,
) -> Result<Arc<SessionEntry>, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state, asset).await?;
    let fingerprint = params.session_fingerprint(asset.kind.as_str());
    if let Ok(guard) = SESSIONS.lock() {
        if let Some(entry) = guard.get(tab_id) {
            // DB-07：同连接且配置指纹未变才复用；改了主机/账号/
            // 密码/默认库/SSL/隧道等配置，旧会话失效重建，
            // 不拿旧连接继续执行新配置的查询
            if entry.asset_id == asset.id
                && entry.kind == asset.kind
                && entry.fingerprint == fingerprint
            {
                return Ok(entry.clone());
            }
            // 换连接或配置变更：有未提交事务时拒绝静默丢弃
            let warning = entry
                .tx
                .lock()
                .ok()
                .and_then(|tx| tx.uncommitted_warning());
            if let Some(warning) = warning {
                return Err(format!(
                    "该标签在原连接上{warning}，请先提交/回滚再切换连接或应用新配置"
                ));
            }
        }
    }
    let session = driver.open_session(&params).await.map_err(friendly)?;
    let entry = Arc::new(SessionEntry {
        asset_id: asset.id.clone(),
        kind: asset.kind,
        fingerprint,
        params,
        session: Arc::new(tokio::sync::Mutex::new(session)),
        tx: Arc::new(Mutex::new(wb::TxState::new())),
        database: Arc::new(Mutex::new(asset.database.clone())),
    });
    if let Ok(mut guard) = SESSIONS.lock() {
        guard.insert(tab_id.to_string(), entry.clone());
    }
    Ok(entry)
}

fn semaphore_for(state: &AppState, asset: &Asset, pool_size: usize) -> Arc<tokio::sync::Semaphore> {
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
    Arc::new(tokio::sync::Semaphore::new(pool_size))
}

/// 切库语句（标签目标库变化时在会话上执行）。
fn switch_database_sql(kind: AssetKind, database: &str) -> Option<String> {
    match kind {
        AssetKind::Mysql => Some(format!(
            "USE {}",
            lm_db::quote_ident(database, lm_db::IdentQuote::Backtick)
        )),
        AssetKind::Postgres => Some(format!(
            "SET search_path TO {}",
            lm_db::quote_ident(database, lm_db::IdentQuote::DoubleQuote)
        )),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// DB01/DB04/DB05 查询任务
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub(crate) struct WbQueryRequest {
    pub tab_id: String,
    pub sql: String,
    #[serde(default)]
    pub database: Option<String>,
    /// 参数化实参（DB09）：模板含 {{参数}} 时必填。
    #[serde(default)]
    pub param_values: Option<serde_json::Value>,
}

/// 启动查询任务（立即返回排队快照，前端轮询 wb_query_status）。
/// 同一标签已有任务运行则拒绝；不同标签并发互不影响。
#[tauri::command]
pub(crate) async fn wb_query_start(
    state: State<'_, AppState>,
    asset: Asset,
    request: WbQueryRequest,
) -> Result<wb::QueryTaskSnapshot, String> {
    let sql = match &request.param_values {
        Some(values) => wb::bind_template(asset.kind.as_str(), &request.sql, values)
            .map_err(friendly)?,
        None => {
            let params = wb::extract_template_params(&request.sql).map_err(friendly)?;
            if !params.is_empty() {
                return Err(format!(
                    "SQL 含 {} 个模板参数（{}），请先填写参数再执行",
                    params.len(),
                    params
                        .iter()
                        .map(|p| p.name.as_str())
                        .collect::<Vec<_>>()
                        .join("、")
                ));
            }
            request.sql.clone()
        }
    };
    if sql.trim().is_empty() {
        return Err("SQL 为空".into());
    }
    let entry = session_for_tab(state.inner(), &asset, &request.tab_id).await?;
    let task_id = new_id("task");
    let snapshot = TASKS
        .register(&task_id, &request.tab_id, &asset.id)
        .map_err(friendly)?;
    if let Ok(mut guard) = TASK_META.lock() {
        guard.insert(task_id.clone(), (asset.clone(), entry.params.clone()));
    }
    let wait_notify = Arc::new(tokio::sync::Notify::new());
    if let Ok(mut guard) = TASK_WAITS.lock() {
        guard.insert(task_id.clone(), wait_notify.clone());
    }

    let app_state = state.inner().clone();
    let timeout_secs = parse_setting_u64(
        read_global_setting(state.inner(), QUERY_TIMEOUT_KEY).as_deref(),
    )
    .unwrap_or(QUERY_TIMEOUT_DEFAULT_SECS);
    let pool_size =
        parse_setting_u64(read_global_setting(state.inner(), POOL_SIZE_KEY).as_deref())
            .map(|n| (n as usize).clamp(1, 128))
            .unwrap_or(POOL_SIZE_DEFAULT);
    let row_limit = lm_db::parse_query_row_limit(
        read_global_setting(state.inner(), QUERY_ROW_LIMIT_KEY).as_deref(),
    );
    let semaphore = semaphore_for(state.inner(), &asset, pool_size);
    let database = request.database.clone();
    let tab_id = request.tab_id.clone();

    tauri::async_runtime::spawn(async move {
        let started = std::time::Instant::now();
        // DB-06 排队阶段：取消唤醒 / 排队超时 / 许可三者竞速。
        // 取消或超时都在语句发往服务端之前退出，状态确知未执行。
        enum WaitOutcome {
            Permit(tokio::sync::OwnedSemaphorePermit),
            Cancelled,
            QueueTimeout,
            PoolClosed,
        }
        let wait = async move {
            tokio::select! {
                permit = semaphore.acquire_owned() => match permit {
                    Ok(p) => WaitOutcome::Permit(p),
                    Err(_) => WaitOutcome::PoolClosed,
                },
                _ = wait_notify.notified() => WaitOutcome::Cancelled,
            }
        };
        let waited = if timeout_secs == 0 {
            wait.await
        } else {
            match tokio::time::timeout(
                std::time::Duration::from_secs(timeout_secs),
                wait,
            )
            .await
            {
                Ok(w) => w,
                Err(_) => WaitOutcome::QueueTimeout,
            }
        };
        let _permit = match waited {
            WaitOutcome::Permit(permit) => permit,
            WaitOutcome::Cancelled => {
                // request_stop 已把排队任务终局为 Cancelled
                forget_task_meta(&task_id);
                if let Ok(mut guard) = TASK_WAITS.lock() {
                    guard.remove(&task_id);
                }
                return;
            }
            WaitOutcome::QueueTimeout => {
                TASKS.finish(
                    &task_id,
                    wb::QueryTaskState::Failed,
                    format!("排队超过 {timeout_secs} 秒未获得连接许可，查询未执行"),
                    wb::outcomes_from_batch(
                        &sql,
                        Err("排队超时，查询未执行".into()),
                        started.elapsed().as_millis() as u64,
                    ),
                );
                forget_task_meta(&task_id);
                if let Ok(mut guard) = TASK_WAITS.lock() {
                    guard.remove(&task_id);
                }
                return;
            }
            WaitOutcome::PoolClosed => {
                TASKS.finish(
                    &task_id,
                    wb::QueryTaskState::Failed,
                    "连接池已关闭，查询未执行",
                    wb::outcomes_from_batch(&sql, Err("连接池已关闭".into()), 0),
                );
                forget_task_meta(&task_id);
                if let Ok(mut guard) = TASK_WAITS.lock() {
                    guard.remove(&task_id);
                }
                return;
            }
        };
        if let Ok(mut guard) = TASK_WAITS.lock() {
            guard.remove(&task_id);
        }
        let server_id = {
            let session = entry.session.lock().await;
            session.server_id()
        };
        // DB-06：许可到手与取消竞态——mark_running 只认排队态，
        // 已取消/已请求停止则不执行（语句尚未发往服务端）
        match TASKS.mark_running(&task_id, server_id) {
            Some(snap) if snap.state == wb::QueryTaskState::Running => {}
            Some(snap) if snap.state == wb::QueryTaskState::StopRequested => {
                TASKS.finish(
                    &task_id,
                    wb::QueryTaskState::Cancelled,
                    "已取消（执行前停止，未执行）",
                    wb::outcomes_from_batch(
                        &sql,
                        Err("已取消，未执行".into()),
                        started.elapsed().as_millis() as u64,
                    ),
                );
                forget_task_meta(&task_id);
                return;
            }
            _ => {
                forget_task_meta(&task_id);
                return;
            }
        }

        let entry_run = entry.clone();
        let sql_run = sql.clone();
        let task_id_run = task_id.clone();
        let run = async move {
            let mut session = entry_run.session.lock().await;
            // DB-06：等会话锁期间被请求停止则不再发语句（确知未执行，
            // 哨兵错误由终局判定映射为 Cancelled 而非 Unknown）
            if TASKS
                .get(&task_id_run)
                .map(|s| s.state == wb::QueryTaskState::StopRequested)
                .unwrap_or(false)
            {
                return Err(CANCELLED_BEFORE_EXECUTE.to_string());
            }
            // 切库（目标库与会话当前库不同时）
            if let Some(db) = database.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
                let current = entry_run
                    .database
                    .lock()
                    .ok()
                    .and_then(|g| g.clone());
                if current.as_deref() != Some(db) {
                    if let Some(switch) = switch_database_sql(entry_run.kind, db) {
                        session.execute(&switch).await.map_err(|e| e.to_string())?;
                    }
                    if let Ok(mut guard) = entry_run.database.lock() {
                        *guard = Some(db.to_string());
                    }
                }
            }
            // 手动提交模式：执行前自动 BEGIN
            let tx_snapshot = entry_run
                .tx
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let pre = wb::tx_before_execute(entry_run.kind.as_str(), &tx_snapshot)
                .map_err(|e| e.to_string())?;
            for stmt in &pre {
                session.execute(stmt).await.map_err(|e| e.to_string())?;
                if let Ok(mut tx) = entry_run.tx.lock() {
                    wb::tx_apply(&mut tx, &wb::TxAction::Begin);
                }
            }
            let result = session
                .execute_limited(&sql_run, row_limit)
                .await
                .map_err(|e| e.to_string());
            if result.is_ok() {
                if let Ok(mut tx) = entry_run.tx.lock() {
                    wb::tx_note_executed(&mut tx, &sql_run);
                }
            }
            result
        };

        let (result, timed_out) = if timeout_secs == 0 {
            (run.await, false)
        } else {
            match tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), run).await {
                Ok(r) => (r, false),
                Err(_) => (
                    Err(format!(
                        "查询超时：超过 {timeout_secs} 秒未完成，已停止等待，服务端语句可能仍在执行"
                    )),
                    true,
                ),
            }
        };
        let duration_ms = started.elapsed().as_millis() as u64;
        let snapshot_before = TASKS.get(&task_id);
        let stop_requested = snapshot_before
            .as_ref()
            .map(|s| s.state == wb::QueryTaskState::StopRequested)
            .unwrap_or(false);
        let cancel_accepted = TASK_META
            .lock()
            .ok()
            .and_then(|g| {
                g.get(&format!("{task_id}:cancel-accepted"))
                    .map(|_| true)
            })
            .unwrap_or(false);
        let error_text = result.as_ref().err().cloned();
        let cancelled_before_execute =
            error_text.as_deref() == Some(CANCELLED_BEFORE_EXECUTE);
        let final_state = if cancelled_before_execute {
            wb::QueryTaskState::Cancelled
        } else {
            wb::classify_finish(
            stop_requested,
            cancel_accepted,
                timed_out,
                error_text.as_deref(),
            )
        };
        let message = match final_state {
            wb::QueryTaskState::Completed => format!("执行完成 · {duration_ms} ms"),
            wb::QueryTaskState::ServerTerminated => {
                "服务端已终止该查询".to_string()
            }
            wb::QueryTaskState::Cancelled => "已取消（未执行）".to_string(),
            wb::QueryTaskState::Unknown => {
                if timed_out {
                    "客户端超时，服务端状态未知（可能仍在执行）".to_string()
                } else {
                    "已停止等待，服务端状态未知".to_string()
                }
            }
            _ => error_text.clone().unwrap_or_else(|| "执行失败".into()),
        };
        let outcomes = match result {
            Ok(mut results) => {
                lm_db::truncate_results(&mut results, row_limit);
                lm_db::apply_result_budget(&mut results);
                wb::outcomes_from_batch(&sql, Ok(results), duration_ms)
            }
            Err(e) => wb::outcomes_from_batch(
                &sql,
                Err(if cancelled_before_execute {
                    "已取消，未执行".to_string()
                } else {
                    e
                }),
                duration_ms,
            ),
        };
        // 查询历史（P04，与 db_execute 同口径）：锁外生成有界摘要
        // （结果集数组格式，与 db_execute 历史一致可回放），再持锁落盘。
        let history_results: Vec<&lm_db::QueryResult> = outcomes.iter()
            .filter_map(|o| o.result.as_ref()).collect();
        let history_json = lm_db::bounded_history_json_refs(
            &history_results, lm_core::QUERY_HISTORY_RESULT_MAX_BYTES);
        if let Ok(guard) = app_state.store.lock() {
            if let Some(store) = guard.as_ref() {
                let success = final_state == wb::QueryTaskState::Completed;
                let _ = store.history_add(lm_core::QueryHistory {
                    asset_id: asset.id.clone(),
                    asset_name: asset.name.clone(),
                    kind: asset.kind.as_str().to_string(),
                    sql: sql.clone(),
                    result_json: history_json,
                    duration_ms: duration_ms as i64,
                    success,
                    error: error_text.clone(),
                    ..Default::default()
                });
            }
        }
        if timed_out {
            // 会话连接可能仍忙，丢弃会话下次重开，不把半截连接还给标签
            if let Ok(mut guard) = SESSIONS.lock() {
                guard.remove(&tab_id);
            }
        }
        TASKS.finish(&task_id, final_state, message, outcomes);
        forget_task_meta(&task_id);
    });
    Ok(snapshot)
}

#[tauri::command]
pub(crate) fn wb_query_status(task_id: String) -> Result<wb::QueryTaskSnapshot, String> {
    TASKS
        .get(&task_id)
        .ok_or_else(|| "查询任务不存在或已清理".to_string())
}

/// 停止指定任务：先标记停止请求，再发服务端中止；
/// 服务端不接受/不支持时任务保持「已请求停止」，执行方返回后
/// 按 classify_finish 标未知，绝不冒充已终止。
#[tauri::command]
pub(crate) async fn wb_query_stop(task_id: String) -> Result<wb::QueryTaskSnapshot, String> {
    let snapshot = TASKS.request_stop(&task_id).map_err(friendly)?;
    if snapshot.state == wb::QueryTaskState::Cancelled {
        // DB-06：排队中取消，唤醒等许可的执行方立即退出，
        // 不发服务端中止（语句从未发出）
        wake_task_wait(&task_id);
        forget_task_meta(&task_id);
        return Ok(snapshot);
    }
    let meta = TASK_META
        .lock()
        .ok()
        .and_then(|g| g.get(&task_id).cloned());
    if let (Some((asset, params)), Some(server_id)) = (meta, snapshot.server_id.clone()) {
        let driver = driver_for(asset.kind)?;
        match driver.cancel_server_query(&params, &server_id).await {
            Ok(true) => {
                if let Ok(mut guard) = TASK_META.lock() {
                    guard.insert(format!("{task_id}:cancel-accepted"), (asset, params));
                }
            }
            Ok(false) => {
                return Err("服务端未接受中止请求（语句可能已结束），等待执行结果确认".into());
            }
            Err(e) => {
                return Err(format!(
                    "服务端中止不可用（{e}），已标记停止请求，执行方返回后状态可能为未知"
                ));
            }
        }
    } else if snapshot.server_id.is_none() {
        return Err(
            "该连接无服务端会话标识，无法服务端中止；已标记停止请求，可放弃等待（状态未知）"
                .into(),
        );
    }
    TASKS
        .get(&task_id)
        .ok_or_else(|| "查询任务不存在".to_string())
}

/// 放弃等待：本地标状态未知并丢弃会话（服务端可能仍在执行）。
#[tauri::command]
pub(crate) fn wb_query_abandon(task_id: String) -> Result<wb::QueryTaskSnapshot, String> {
    let snapshot = TASKS
        .get(&task_id)
        .ok_or_else(|| "查询任务不存在或已清理".to_string())?;
    if snapshot.state.is_terminal() {
        return Ok(snapshot);
    }
    if snapshot.state == wb::QueryTaskState::Queued {
        // DB-06：排队中放弃等待 = 取消（确知未执行），不丢会话
        let cancelled = TASKS.request_stop(&task_id).map_err(friendly)?;
        wake_task_wait(&task_id);
        forget_task_meta(&task_id);
        return Ok(cancelled);
    }
    if let Ok(mut guard) = SESSIONS.lock() {
        guard.remove(&snapshot.tab_id);
    }
    let finished = TASKS
        .finish(
            &task_id,
            wb::QueryTaskState::Unknown,
            "已放弃等待，服务端状态未知（可能仍在执行）",
            snapshot.outcomes.clone(),
        )
        .unwrap_or(snapshot);
    // 已终局，元数据（含凭据）立即释放；执行方迟到返回不会改终局
    forget_task_meta(&task_id);
    Ok(finished)
}

/// 导出选中结果集（DB05：用已返回结果，不重跑原脚本）。
#[tauri::command]
pub(crate) fn wb_query_export_result(
    task_id: String,
    outcome_index: usize,
    format: String,
    path: String,
) -> Result<String, String> {
    let snapshot = TASKS
        .get(&task_id)
        .ok_or_else(|| "查询任务不存在或已清理".to_string())?;
    let outcome = snapshot
        .outcomes
        .get(outcome_index)
        .ok_or_else(|| "结果集序号不存在".to_string())?;
    let result = outcome
        .result
        .as_ref()
        .ok_or_else(|| "该语句没有可导出的结果集".to_string())?;
    let bytes: Vec<u8> = match format.as_str() {
        "csv" => wb::outcome_to_csv(outcome)
            .map_err(friendly)?
            .into_bytes(),
        "xlsx" => wb::write_xlsx(&[wb::XlsxSheet {
            name: format!("结果{}", outcome.index),
            columns: result.columns.clone(),
            rows: result.rows.clone(),
            text_columns: Vec::new(),
            date_columns: Vec::new(),
        }])
        .map_err(friendly)?,
        // DB-05：JSON 文件里大整数还原数字原文保精度
        "json" => serde_json::to_string_pretty(
            &result
                .rows
                .iter()
                .map(|row| {
                    row.iter()
                        .cloned()
                        .map(lm_db::untag_bigints)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
        )
            .map_err(friendly)?
            .into_bytes(),
        other => return Err(format!("导出格式 {other} 不支持（csv/xlsx/json）")),
    };
    std::fs::write(&path, &bytes).map_err(|e| format!("写导出文件失败: {e}"))?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// DB02 事务
// ---------------------------------------------------------------------------

#[tauri::command]
pub(crate) async fn wb_tx_action(
    state: State<'_, AppState>,
    asset: Asset,
    tab_id: String,
    action: wb::TxAction,
) -> Result<wb::TxState, String> {
    let entry = session_for_tab(state.inner(), &asset, &tab_id).await?;
    let tx_snapshot = entry.tx.lock().map(|g| g.clone()).unwrap_or_default();
    let statements =
        wb::tx_statements(asset.kind.as_str(), &tx_snapshot, &action).map_err(friendly)?;
    if !statements.is_empty() {
        let mut session = entry.session.lock().await;
        for stmt in &statements {
            session.execute(stmt).await.map_err(friendly)?;
        }
    }
    let mut tx = entry.tx.lock().map_err(friendly)?;
    wb::tx_apply(&mut tx, &action);
    Ok(tx.clone())
}

#[tauri::command]
pub(crate) fn wb_tx_state(tab_id: String) -> wb::TxState {
    SESSIONS
        .lock()
        .ok()
        .and_then(|g| g.get(&tab_id).cloned())
        .and_then(|entry| entry.tx.lock().ok().map(|tx| tx.clone()))
        .unwrap_or_default()
}

/// 关闭标签会话：有未提交事务且未 force 时返回警告不关；
/// force 时先回滚再关。返回提示文案。
#[tauri::command]
pub(crate) async fn wb_session_close(tab_id: String, force: bool) -> Result<String, String> {
    let entry = SESSIONS
        .lock()
        .ok()
        .and_then(|g| g.get(&tab_id).cloned());
    let Some(entry) = entry else {
        return Ok("会话已关闭".into());
    };
    let warning = entry
        .tx
        .lock()
        .ok()
        .and_then(|tx| tx.uncommitted_warning());
    if let Some(warning) = warning {
        if !force {
            return Err(warning);
        }
        let mut session = entry.session.lock().await;
        let _ = session.execute("ROLLBACK").await;
    }
    if let Ok(mut guard) = SESSIONS.lock() {
        guard.remove(&tab_id);
    }
    Ok("会话已关闭".into())
}

// ---------------------------------------------------------------------------
// DB03 服务端筛选
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub(crate) struct WbFilterResult {
    pub page: TablePage,
    pub where_sql: String,
    pub order_sql: String,
    pub count_sql: String,
    pub page_sql: String,
    /// 下一页 keyset 游标（本页最后一行键列值）；无键/键值不可用
    /// 为 None，前端顺序翻页时回传、否则走 OFFSET 精确跳页。
    pub next_cursor: Option<Vec<serde_json::Value>>,
    /// 本次是否走了 keyset 续读（无 COUNT、无 OFFSET）。
    pub keyset_applied: bool,
}

#[tauri::command]
pub(crate) async fn wb_table_filter(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    table: String,
    conditions: Vec<wb::FilterCondition>,
    sorts: Vec<wb::SortKey>,
    tiebreakers: Vec<String>,
    page: u32,
    page_size: u32,
    // P01：顺序翻下一页时回传上一页 next_cursor，走 keyset 续读
    // 不再 COUNT + 深 OFFSET；None/空/排序与键不一致回退 OFFSET。
    cursor: Option<Vec<serde_json::Value>>,
) -> Result<WbFilterResult, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    if let Some(values) = cursor.as_deref().filter(|v| !v.is_empty()) {
        if let Ok(scan) = wb::build_filtered_scan_sql(
            asset.kind.as_str(),
            schema.as_deref(),
            &table,
            &conditions,
            &sorts,
            &tiebreakers,
            Some(values),
            page_size,
        ) {
            let results = driver
                .execute(&params, &scan.page_sql)
                .await
                .map_err(friendly)?;
            let mut page_result = results.into_iter().next().unwrap_or_default();
            let (_, size) = lm_db::normalize_page(1, page_size);
            // LIMIT size+1 探 has_more，多出的一行截断不展示
            let has_next = page_result.rows.len() > size as usize;
            page_result.rows.truncate(size as usize);
            let next_cursor = page_result
                .rows
                .last()
                .and_then(|row| lm_db::extract_key_values(&tiebreakers, &page_result.columns, row));
            let (page_no, _) = lm_db::normalize_page(page, page_size);
            let lower_bound =
                i64::from(page_no - 1) * i64::from(size) + page_result.rows.len() as i64;
            return Ok(WbFilterResult {
                page: TablePage::unknown_total(
                    page_result.columns,
                    page_result.rows,
                    lower_bound,
                    has_next,
                ),
                where_sql: scan.where_sql,
                order_sql: scan.order_sql,
                count_sql: String::new(),
                page_sql: scan.page_sql,
                next_cursor,
                keyset_applied: scan.keyset_applied,
            });
        }
        // 排序与键列不一致/游标键值含 NULL：落回下方 OFFSET 分页
    }
    let sql = wb::build_filtered_page_sql(
        asset.kind.as_str(),
        schema.as_deref(),
        &table,
        &conditions,
        &sorts,
        &tiebreakers,
        page,
        page_size,
    )
    .map_err(friendly)?;
    let results = driver
        .execute(&params, &format!("{};\n{}", sql.count_sql, sql.page_sql))
        .await
        .map_err(friendly)?;
    let total = results
        .first()
        .and_then(|r| r.rows.first())
        .and_then(|row| row.first())
        .and_then(|v| {
            v.as_i64()
                .or_else(|| lm_db::bigint_text(v).and_then(|s| s.parse().ok()))
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .unwrap_or(0);
    let page_result = results.get(1).cloned().unwrap_or_default();
    let next_cursor = page_result
        .rows
        .last()
        .and_then(|row| lm_db::extract_key_values(&tiebreakers, &page_result.columns, row));
    Ok(WbFilterResult {
        page: TablePage::new(page_result.columns, page_result.rows, total),
        where_sql: sql.where_sql,
        order_sql: sql.order_sql,
        count_sql: sql.count_sql,
        page_sql: sql.page_sql,
        next_cursor,
        keyset_applied: false,
    })
}

#[tauri::command]
pub(crate) fn wb_filter_presets_list() -> Vec<wb::FilterPreset> {
    wb::load_json_collection(&workbench_dir().join("filter-presets.json"))
}

#[tauri::command]
pub(crate) fn wb_filter_preset_save(preset: wb::FilterPreset) -> Result<wb::FilterPreset, String> {
    let path = workbench_dir().join("filter-presets.json");
    let mut presets: Vec<wb::FilterPreset> = wb::load_json_collection(&path);
    let mut preset = preset;
    if preset.id.trim().is_empty() {
        preset.id = new_id("filter");
    }
    preset.updated_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    presets.retain(|p| p.id != preset.id);
    presets.push(preset.clone());
    wb::save_json_collection(&path, &presets).map_err(friendly)?;
    Ok(preset)
}

#[tauri::command]
pub(crate) fn wb_filter_preset_delete(id: String) -> Result<bool, String> {
    let path = workbench_dir().join("filter-presets.json");
    let mut presets: Vec<wb::FilterPreset> = wb::load_json_collection(&path);
    let before = presets.len();
    presets.retain(|p| p.id != id);
    wb::save_json_collection(&path, &presets).map_err(friendly)?;
    Ok(presets.len() != before)
}

// ---------------------------------------------------------------------------
// DB06 草稿 / DB09 片段模板
// ---------------------------------------------------------------------------

#[tauri::command]
pub(crate) fn wb_drafts_list() -> Vec<wb::QueryDraft> {
    wb::DraftStore::new(workbench_dir().join("drafts")).list()
}

#[tauri::command]
pub(crate) fn wb_draft_save(draft: wb::QueryDraft) -> Result<(), String> {
    wb::DraftStore::new(workbench_dir().join("drafts"))
        .save(&draft)
        .map_err(friendly)
}

#[tauri::command]
pub(crate) fn wb_draft_delete(id: String) -> Result<bool, String> {
    wb::DraftStore::new(workbench_dir().join("drafts"))
        .delete(&id)
        .map_err(friendly)
}

#[tauri::command]
pub(crate) fn wb_snippets_list() -> Vec<wb::SqlSnippet> {
    wb::load_json_collection(&workbench_dir().join("snippets.json"))
}

#[tauri::command]
pub(crate) fn wb_snippet_save(snippet: wb::SqlSnippet) -> Result<wb::SqlSnippet, String> {
    wb::validate_snippet(&snippet).map_err(friendly)?;
    let path = workbench_dir().join("snippets.json");
    let mut snippets: Vec<wb::SqlSnippet> = wb::load_json_collection(&path);
    let mut snippet = snippet;
    if snippet.id.trim().is_empty() {
        snippet.id = new_id("snippet");
    }
    snippet.updated_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    snippets.retain(|s| s.id != snippet.id);
    snippets.push(snippet.clone());
    wb::save_json_collection(&path, &snippets).map_err(friendly)?;
    Ok(snippet)
}

#[tauri::command]
pub(crate) fn wb_snippet_delete(id: String) -> Result<bool, String> {
    let path = workbench_dir().join("snippets.json");
    let mut snippets: Vec<wb::SqlSnippet> = wb::load_json_collection(&path);
    let before = snippets.len();
    snippets.retain(|s| s.id != id);
    wb::save_json_collection(&path, &snippets).map_err(friendly)?;
    Ok(snippets.len() != before)
}

#[tauri::command]
pub(crate) fn wb_template_params(sql: String) -> Result<Vec<wb::TemplateParam>, String> {
    wb::extract_template_params(&sql).map_err(friendly)
}

// ---------------------------------------------------------------------------
// DB13 执行计划
// ---------------------------------------------------------------------------

#[tauri::command]
pub(crate) async fn wb_explain(
    state: State<'_, AppState>,
    asset: Asset,
    sql: String,
    analyze: bool,
) -> Result<wb::ExplainResult, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let explain_sql = wb::explain_sql(asset.kind.as_str(), &sql, analyze).map_err(friendly)?;
    let results = driver
        .execute(&params, &explain_sql)
        .await
        .map_err(friendly)?;
    if results.is_empty() {
        return Err("执行计划无结果".to_string());
    }
    // 多结果集合并（SQLServer SHOWPLAN 三段、Cassandra TRACING 三段：
    // 计划在中间段，只取首段会拿到空结果）
    wb::parse_explain_results(asset.kind.as_str(), &sql, analyze, &results).map_err(friendly)
}

#[derive(Serialize)]
pub(crate) struct WbExplainCompare {
    pub before: wb::ExplainResult,
    pub after: wb::ExplainResult,
    pub comparison: wb::PlanComparison,
}

#[tauri::command]
pub(crate) async fn wb_explain_compare(
    state: State<'_, AppState>,
    asset: Asset,
    sql_before: String,
    sql_after: String,
    analyze: bool,
) -> Result<WbExplainCompare, String> {
    let before = wb_explain(state.clone(), asset.clone(), sql_before, analyze).await?;
    let after = wb_explain(state, asset, sql_after, analyze).await?;
    let comparison = wb::compare_plans(&before, &after);
    Ok(WbExplainCompare {
        before,
        after,
        comparison,
    })
}
