//! DB02 事务管理：状态机 + 各方言事务控制语句生成。
//!
//! 固定会话由 [`crate::DbDriver::open_session`] 提供（MySQL/PostgreSQL/
//! SQLite）；本模块只管状态与语句：自动提交开关、手动提交、回滚、
//! 保存点、未提交提示。同一事务固定同一会话由命令层按标签持有
//! 会话保证，其他标签拿不到该会话也就无法提交其事务。

use super::*;

/// 事务状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TxState {
    /// 自动提交开关（关 = 执行写语句前自动 BEGIN，手动提交/回滚）。
    pub autocommit: bool,
    /// 当前是否在显式事务中。
    pub in_transaction: bool,
    /// 已建立的保存点（按建立顺序）。
    #[serde(default)]
    pub savepoints: Vec<String>,
    /// 事务内已执行语句数（未提交提示用）。
    #[serde(default)]
    pub pending_statements: u64,
}

impl TxState {
    pub fn new() -> Self {
        TxState {
            autocommit: true,
            in_transaction: false,
            savepoints: Vec::new(),
            pending_statements: 0,
        }
    }

    /// 是否有未提交内容（关页/断线时必须明确告知）。
    pub fn has_uncommitted(&self) -> bool {
        self.in_transaction && self.pending_statements > 0
    }

    pub fn uncommitted_warning(&self) -> Option<String> {
        if self.has_uncommitted() {
            Some(format!(
                "当前事务有 {} 条语句未提交，关闭将回滚这些修改",
                self.pending_statements
            ))
        } else if self.in_transaction {
            Some("当前处于事务中（尚无语句），关闭将结束事务".into())
        } else {
            None
        }
    }
}

/// 事务动作。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TxAction {
    /// 开关自动提交。
    SetAutocommit { enabled: bool },
    Begin,
    Commit,
    Rollback,
    Savepoint { name: String },
    RollbackToSavepoint { name: String },
    ReleaseSavepoint { name: String },
}

fn validate_savepoint_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        || name.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return Err(DbError::Query(format!(
            "保存点名称不合法: {name:?}（字母/数字/下划线，不以数字开头，最长 64）"
        )));
    }
    Ok(name.to_string())
}

/// 事务动作 -> 要执行的语句列表（可能为空，如 PG/SQLite 的自动提交
/// 只是本地开关语义：关自动提交靠执行前 BEGIN 实现，不发 SET）。
/// 同时校验状态迁移合法性，非法迁移直接报错不发语句。
pub fn tx_statements(kind: &str, state: &TxState, action: &TxAction) -> Result<Vec<String>> {
    let canonical = workbench_kind(kind)?;
    // 全部 kind 均有事务语义（审计第 1 条）：真事务（mysql/pg/sqlite/
    // duckdb/sql_server/doris/starrocks/mongo 副本集）、CH 实验事务、
    // Cassandra BATCH 收集、TDengine/ES 补偿批收集、Redis MULTI。
    // 非 SQL kind 的 BEGIN/COMMIT/ROLLBACK 由驱动会话拦截实现，
    // 这里统一生成标记语句，状态机口径一致。
    let begin = match canonical {
        "mysql" | "doris" | "starrocks" => "START TRANSACTION",
        "sql_server" | "clickhouse" => "BEGIN TRANSACTION",
        "redis" => "MULTI",
        _ => "BEGIN",
    };
    Ok(match action {
        TxAction::SetAutocommit { enabled } => {
            if state.in_transaction && *enabled {
                // MySQL SET autocommit=1 会隐式提交当前事务；其余方言
                // 本地开关切换同样等价于提交，先明确拒绝让用户先处理。
                return Err(DbError::Query(
                    "事务进行中不能开启自动提交（会隐式提交），请先提交或回滚".into(),
                ));
            }
            match canonical {
                "mysql" | "doris" | "starrocks" => vec![format!(
                    "SET autocommit = {}",
                    if *enabled { 1 } else { 0 }
                )],
                _ => Vec::new(),
            }
        }
        TxAction::Begin => {
            if state.in_transaction {
                return Err(DbError::Query("已在事务中，不能重复开启".into()));
            }
            vec![begin.to_string()]
        }
        TxAction::Commit => {
            if !state.in_transaction && state.autocommit {
                return Err(DbError::Query("当前不在事务中，无可提交内容".into()));
            }
            vec![if canonical == "redis" {
                "EXEC".to_string()
            } else {
                "COMMIT".to_string()
            }]
        }
        TxAction::Rollback => {
            if !state.in_transaction && state.autocommit {
                return Err(DbError::Query("当前不在事务中，无可回滚内容".into()));
            }
            vec![if canonical == "redis" {
                "DISCARD".to_string()
            } else {
                "ROLLBACK".to_string()
            }]
        }
        TxAction::Savepoint { name } => {
            if !matches!(
                canonical,
                "mysql" | "postgres" | "sqlite" | "duckdb" | "sql_server" | "doris"
                    | "starrocks"
            ) {
                return Err(DbError::Unsupported(format!(
                    "{} 的事务为批处理/补偿语义，无保存点",
                    display_kind(kind)
                )));
            }
            if !state.in_transaction {
                return Err(DbError::Query("保存点只能在事务内建立，请先开启事务".into()));
            }
            let name = validate_savepoint_name(name)?;
            vec![format!("SAVEPOINT {}", quote_ident(&name, quote_style(canonical)))]
        }
        TxAction::RollbackToSavepoint { name } => {
            let name = validate_savepoint_name(name)?;
            if !state.savepoints.iter().any(|s| s == &name) {
                return Err(DbError::Query(format!("保存点 {name} 不存在")));
            }
            vec![format!(
                "ROLLBACK TO SAVEPOINT {}",
                quote_ident(&name, quote_style(canonical))
            )]
        }
        TxAction::ReleaseSavepoint { name } => {
            let name = validate_savepoint_name(name)?;
            if !state.savepoints.iter().any(|s| s == &name) {
                return Err(DbError::Query(format!("保存点 {name} 不存在")));
            }
            match canonical {
                // SQL Server 无 RELEASE SAVEPOINT 语法
                "sql_server" => {
                    return Err(DbError::Unsupported(
                        "SQL Server 不支持释放保存点".into(),
                    ))
                }
                _ => vec![format!(
                    "RELEASE SAVEPOINT {}",
                    quote_ident(&name, quote_style(canonical))
                )],
            }
        }
    })
}

/// 动作成功后推进状态（语句执行成功才调用）。
pub fn tx_apply(state: &mut TxState, action: &TxAction) {
    match action {
        TxAction::SetAutocommit { enabled } => state.autocommit = *enabled,
        TxAction::Begin => {
            state.in_transaction = true;
            state.pending_statements = 0;
            state.savepoints.clear();
        }
        TxAction::Commit | TxAction::Rollback => {
            state.in_transaction = false;
            state.pending_statements = 0;
            state.savepoints.clear();
        }
        TxAction::Savepoint { name } => {
            if let Ok(name) = validate_savepoint_name(name) {
                if !state.savepoints.contains(&name) {
                    state.savepoints.push(name);
                }
            }
        }
        TxAction::RollbackToSavepoint { name } => {
            // 回滚到保存点后，该保存点之后的保存点失效，本保存点保留
            if let Ok(name) = validate_savepoint_name(name) {
                if let Some(pos) = state.savepoints.iter().position(|s| s == &name) {
                    state.savepoints.truncate(pos + 1);
                }
            }
        }
        TxAction::ReleaseSavepoint { name } => {
            if let Ok(name) = validate_savepoint_name(name) {
                if let Some(pos) = state.savepoints.iter().position(|s| s == &name) {
                    state.savepoints.truncate(pos);
                }
            }
        }
    }
}

/// 执行用户 SQL 前需要的事务前置语句：自动提交关且不在事务中时
/// 自动 BEGIN（手动提交模式）；其余情况无前置。
pub fn tx_before_execute(kind: &str, state: &TxState) -> Result<Vec<String>> {
    if state.autocommit || state.in_transaction {
        return Ok(Vec::new());
    }
    tx_statements(kind, state, &TxAction::Begin)
}

/// 用户语句成功后记账：事务内计数 +1（自动提交且不在事务中不计）。
/// 用户自己在 SQL 里写 BEGIN/COMMIT/ROLLBACK 时同步状态，避免提示失真。
pub fn tx_note_executed(state: &mut TxState, sql: &str) {
    for stmt in split_sql_statements(sql) {
        let kw = crate::first_keyword(&stmt);
        match kw.as_str() {
            "begin" | "start" => {
                state.in_transaction = true;
                state.pending_statements = 0;
                state.savepoints.clear();
            }
            "commit" | "rollback" => {
                // ROLLBACK TO SAVEPOINT 不结束事务
                let upper = stmt.to_ascii_uppercase();
                if kw == "rollback" && upper.contains("TO") && upper.contains("SAVEPOINT") {
                    state.pending_statements += 1;
                } else {
                    state.in_transaction = false;
                    state.pending_statements = 0;
                    state.savepoints.clear();
                }
            }
            _ => {
                if state.in_transaction {
                    state.pending_statements += 1;
                }
            }
        }
    }
}
