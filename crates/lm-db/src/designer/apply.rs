//! 设计器 apply 执行器（审计数据源第 9 条）：
//! - 支持事务 DDL 的库（PG/SQLite/DuckDB/SQLServer）整批一个事务；
//! - 不支持的库执行前生成回滚脚本（逆向 DDL，由调用方按原设计
//!   生成 build_alter_sql(original<-design) 传入），逐条执行逐条
//!   记录，失败停在出错语句并报告第几条/内容/服务端错误，可一键
//!   执行回滚脚本恢复；
//! - 迁移类变更（建新表->拷贝->校验->切换）由语句序列本身承载，
//!   校验语句失败同样停住并报告。

use super::*;

/// 单条语句执行结局。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApplyStatementOutcome {
    /// 1 起序号。
    pub index: usize,
    pub statement: String,
    /// success / failed / not_run
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// apply 报告。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ApplyReport {
    pub total: usize,
    pub succeeded: usize,
    /// 失败语句序号（1 起），None 表示全部成功。
    #[serde(default)]
    pub failed_index: Option<usize>,
    pub outcomes: Vec<ApplyStatementOutcome>,
    /// 回滚脚本（非事务库预生成；事务库为空，失败已自动回滚）。
    #[serde(default)]
    pub rollback_statements: Vec<String>,
    /// 是否已自动回滚（事务库失败时 true）。
    #[serde(default)]
    pub rolled_back: bool,
}

/// 该 kind 的 DDL 是否可放进事务。
pub fn transactional_ddl(kind: &str) -> bool {
    matches!(
        canonical_kind(kind),
        Some("postgres" | "sqlite" | "duckdb" | "sql_server")
    )
}

/// 执行设计器语句批。`rollback_statements` 为预生成的逆向 DDL
/// （非事务库必填才能一键恢复；为空时报告中如实标注无回滚脚本）。
pub async fn apply_design_statements(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    kind: &str,
    statements: &[String],
    rollback_statements: &[String],
    mut on_progress: impl FnMut(usize, usize),
) -> ApplyReport {
    let statements: Vec<String> = statements
        .iter()
        .map(|s| s.trim().trim_end_matches(';').trim().to_string())
        .filter(|s| !s.is_empty() && !crate::sync::is_comment_only_sql(s))
        .collect();
    let mut report = ApplyReport {
        total: statements.len(),
        rollback_statements: rollback_statements.to_vec(),
        ..Default::default()
    };
    if statements.is_empty() {
        return report;
    }
    if transactional_ddl(kind) {
        // 固定会话内整批一个事务，逐条执行精确定位失败语句。
        // 脚本自带 BEGIN/COMMIT 时（如 SQLite 重建表：PRAGMA
        // foreign_keys 必须在事务外切换）不再外包 BEGIN——外包会让
        // PRAGMA 变空操作且内层 BEGIN 直接报错；失败时回滚并恢复
        // foreign_keys，避免会话连接带着关外键状态回池。
        let self_managed_tx = statements.iter().any(|s| {
            s.trim_start()
                .get(..5)
                .is_some_and(|p| p.eq_ignore_ascii_case("BEGIN"))
        });
        match driver.open_session(params).await {
            Ok(mut session) => {
                if !self_managed_tx {
                    let _ = session.execute("BEGIN").await;
                }
                let mut failed: Option<(usize, String)> = None;
                for (i, stmt) in statements.iter().enumerate() {
                    match session.execute(stmt).await {
                        Ok(_) => {
                            report.succeeded += 1;
                            report.outcomes.push(ApplyStatementOutcome {
                                index: i + 1,
                                statement: stmt.clone(),
                                status: "success".into(),
                                error: None,
                            });
                        }
                        Err(e) => {
                            failed = Some((i + 1, e.to_string()));
                            report.outcomes.push(ApplyStatementOutcome {
                                index: i + 1,
                                statement: stmt.clone(),
                                status: "failed".into(),
                                error: Some(e.to_string()),
                            });
                            for (j, rest) in statements.iter().enumerate().skip(i + 1) {
                                report.outcomes.push(ApplyStatementOutcome {
                                    index: j + 1,
                                    statement: rest.clone(),
                                    status: "not_run".into(),
                                    error: None,
                                });
                            }
                            break;
                        }
                    }
                    on_progress(i + 1, statements.len());
                }
                if let Some((index, _)) = failed {
                    let _ = session.execute("ROLLBACK").await;
                    if self_managed_tx && canonical_kind(kind) == Some("sqlite") {
                        let _ = session.execute("PRAGMA foreign_keys = ON").await;
                    }
                    report.rolled_back = true;
                    report.failed_index = Some(index);
                    report.succeeded = 0;
                    for outcome in &mut report.outcomes {
                        if outcome.status == "success" {
                            outcome.status = "rolled_back".into();
                        }
                    }
                } else if !self_managed_tx {
                    let _ = session.execute("COMMIT").await;
                }
                let _ = session.close().await;
                return report;
            }
            Err(_) => {
                // 会话打不开时退回逐条执行（下方非事务路径）
            }
        }
    }
    // 非事务库：逐条执行，失败停住
    for (i, stmt) in statements.iter().enumerate() {
        match driver.execute(params, stmt).await {
            Ok(_) => {
                report.succeeded += 1;
                report.outcomes.push(ApplyStatementOutcome {
                    index: i + 1,
                    statement: stmt.clone(),
                    status: "success".into(),
                    error: None,
                });
            }
            Err(e) => {
                report.failed_index = Some(i + 1);
                report.outcomes.push(ApplyStatementOutcome {
                    index: i + 1,
                    statement: stmt.clone(),
                    status: "failed".into(),
                    error: Some(e.to_string()),
                });
                for (j, rest) in statements.iter().enumerate().skip(i + 1) {
                    report.outcomes.push(ApplyStatementOutcome {
                        index: j + 1,
                        statement: rest.clone(),
                        status: "not_run".into(),
                        error: None,
                    });
                }
                break;
            }
        }
        on_progress(i + 1, statements.len());
    }
    report
}

/// 执行回滚脚本（逆向 DDL），逐条报告。
pub async fn apply_rollback(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    rollback_statements: &[String],
) -> ApplyReport {
    apply_design_statements(
        driver,
        params,
        "mysql", // 回滚逐条执行，不包事务（逆向 DDL 多为非事务库）
        rollback_statements,
        &[],
        |_, _| {},
    )
    .await
}

/// 由原/新设计生成回滚脚本：把新设计改回原设计的 alter 语句。
pub fn rollback_plan(
    kind: &str,
    original: &TableDesign,
    design: &TableDesign,
) -> Result<Vec<String>> {
    Ok(build_alter_sql(kind, design, original)?.statements)
}
