//! DB07 业务数据库备份与恢复：范围（整库/指定表、结构/数据）、
//! 清单（引擎/版本/对象范围/校验）、保留策略、计划任务到期判断、
//! 恢复后核对。实际导出/导入复用 transfer 引擎（DDL + SQL 数据），
//! 命令层负责文件与执行。

use super::*;

/// 备份范围。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupScope {
    /// 指定表（空 = 整库全部表）。
    #[serde(default)]
    pub tables: Vec<String>,
    #[serde(default = "default_true_backup")]
    pub include_structure: bool,
    #[serde(default = "default_true_backup")]
    pub include_data: bool,
}

fn default_true_backup() -> bool {
    true
}

impl Default for BackupScope {
    fn default() -> Self {
        BackupScope {
            tables: Vec::new(),
            include_structure: true,
            include_data: true,
        }
    }
}

/// 备份清单（与备份 SQL 文件同目录 manifest.json）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupManifest {
    pub id: String,
    /// 连接名（展示用，不含密码）。
    pub asset_name: String,
    /// 引擎种类（mysql/postgres/sqlite…）。
    pub kind: String,
    /// 服务端版本（能取到时填，如 MySQL 8.0.36）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub scope: BackupScope,
    /// 备份文件相对名（同目录）。
    pub file: String,
    pub bytes: u64,
    /// 文件校验和（fnv1a64:…，防截断/损坏，不冒充签名）。
    pub checksum: String,
    /// 文件 SHA-256（R08 流式校验依据；旧清单无此字段为空串，
    /// 校验时如实 unknown，不拿 fnv 冒充 sha256）。
    #[serde(default)]
    pub sha256: String,
    /// 每表行数（备份时统计，恢复核对基准）。
    #[serde(default)]
    pub table_rows: Vec<(String, u64)>,
    /// 对象计数：索引/约束/触发器（能统计时填，恢复核对基准）。
    #[serde(default)]
    pub index_count: u64,
    #[serde(default)]
    pub constraint_count: u64,
    #[serde(default)]
    pub trigger_count: u64,
    pub created_at: i64,
}

/// 备份计划（计划任务 + 保留策略；命令层落盘并在到期时执行）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupPlan {
    pub id: String,
    pub asset_id: String,
    #[serde(default)]
    pub asset_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub scope: BackupScope,
    /// 备份目录。
    pub dir: String,
    /// 间隔小时（0 = 不自动执行，仅手动）。
    #[serde(default)]
    pub interval_hours: u64,
    /// 保留份数（同计划旧备份超出删除；0 = 不清理）。
    #[serde(default)]
    pub keep: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<i64>,
    #[serde(default = "default_true_backup")]
    pub enabled: bool,
}

/// 计划是否到期（启用、间隔>0、距上次运行达到间隔）。
pub fn backup_plan_due(plan: &BackupPlan, now: i64) -> bool {
    if !plan.enabled || plan.interval_hours == 0 {
        return false;
    }
    match plan.last_run_at {
        None => true,
        Some(last) => now - last >= (plan.interval_hours as i64) * 3600,
    }
}

/// 保留策略：给定同计划备份清单（任意顺序），返回应删除的旧备份 id。
pub fn backups_to_prune(manifests: &[BackupManifest], keep: usize) -> Vec<String> {
    if keep == 0 || manifests.len() <= keep {
        return Vec::new();
    }
    let mut sorted: Vec<&BackupManifest> = manifests.iter().collect();
    sorted.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    sorted[keep..].iter().map(|m| m.id.clone()).collect()
}

/// 流式校验入口（P05）：调用方分块读文件算出大小/FNV/SHA 后比对，
/// 不整文件进内存。sha256 为空（旧清单）时只核大小+FNV。
pub fn verify_backup_digests(
    manifest: &BackupManifest, bytes: u64, fnv_hex: &str, sha256_hex: &str,
) -> Result<()> {
    if bytes != manifest.bytes {
        return Err(DbError::Query(format!(
            "备份文件大小不符：清单 {} 字节，实际 {} 字节，文件可能已损坏",
            manifest.bytes, bytes
        )));
    }
    if fnv_hex != manifest.checksum {
        return Err(DbError::Query(
            "备份文件校验和不符，文件可能已损坏或被改动，已拒绝恢复".into(),
        ));
    }
    if !manifest.sha256.is_empty() && sha256_hex != manifest.sha256 {
        return Err(DbError::Query(
            "备份文件 SHA-256 不符，文件可能已损坏或被改动，已拒绝恢复".into(),
        ));
    }
    Ok(())
}

/// 校验备份文件内容与清单一致（大小+校验和）。
pub fn verify_backup_file(manifest: &BackupManifest, content: &[u8]) -> Result<()> {
    if content.len() as u64 != manifest.bytes {
        return Err(DbError::Query(format!(
            "备份文件大小不符：清单 {} 字节，实际 {} 字节，文件可能已损坏",
            manifest.bytes,
            content.len()
        )));
    }
    let actual = fnv1a_hex(content);
    if actual != manifest.checksum {
        return Err(DbError::Query(
            "备份文件校验和不符，文件可能已损坏或被改动，已拒绝恢复".into(),
        ));
    }
    Ok(())
}

/// 恢复后核对：行数/索引/约束/触发器与清单对比。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestoreVerify {
    pub matched: bool,
    pub notes: Vec<String>,
    /// (表, 清单行数, 实际行数)
    pub table_rows: Vec<(String, u64, u64)>,
}

pub fn verify_restore(
    manifest: &BackupManifest,
    actual_rows: &[(String, u64)],
    actual_indexes: u64,
    actual_constraints: u64,
    actual_triggers: u64,
) -> RestoreVerify {
    let mut notes = Vec::new();
    let mut table_rows = Vec::new();
    for (table, expected) in &manifest.table_rows {
        let actual = actual_rows
            .iter()
            .find(|(t, _)| t == table)
            .map(|(_, n)| *n)
            .unwrap_or(0);
        if actual != *expected {
            notes.push(format!(
                "表 {table} 行数不符：备份 {expected} 行，恢复后 {actual} 行"
            ));
        }
        table_rows.push((table.clone(), *expected, actual));
    }
    if manifest.index_count > 0 && actual_indexes != manifest.index_count {
        notes.push(format!(
            "索引数不符：备份 {} 个，恢复后 {} 个",
            manifest.index_count, actual_indexes
        ));
    }
    if manifest.constraint_count > 0 && actual_constraints != manifest.constraint_count {
        notes.push(format!(
            "约束数不符：备份 {} 个，恢复后 {} 个",
            manifest.constraint_count, actual_constraints
        ));
    }
    if manifest.trigger_count > 0 && actual_triggers != manifest.trigger_count {
        notes.push(format!(
            "触发器数不符：备份 {} 个，恢复后 {} 个",
            manifest.trigger_count, actual_triggers
        ));
    }
    RestoreVerify {
        matched: notes.is_empty(),
        notes,
        table_rows,
    }
}

/// 对象计数查询 SQL（索引/约束/触发器），不支持的方言返回 None
/// （清单记 0 并在核对时跳过，不假装统计过）。
pub fn object_count_sql(kind: &str, schema: Option<&str>) -> Option<(String, String, String)> {
    let canonical = canonical_kind(kind)?;
    let schema_lit = schema.map(|s| str_literal(canonical, s));
    match canonical {
        "mysql" => {
            let filter = schema_lit
                .map(|s| format!("TABLE_SCHEMA = {s}"))
                .unwrap_or_else(|| "TABLE_SCHEMA = DATABASE()".into());
            Some((
                format!("SELECT COUNT(*) FROM information_schema.STATISTICS WHERE {filter}"),
                format!("SELECT COUNT(*) FROM information_schema.TABLE_CONSTRAINTS WHERE {filter}"),
                format!(
                    "SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = {}",
                    schema.map(|s| str_literal(canonical, s)).unwrap_or_else(|| "DATABASE()".into())
                ),
            ))
        }
        "postgres" => {
            let filter = schema_lit
                .map(|s| format!("schemaname = {s}"))
                .unwrap_or_else(|| "schemaname NOT IN ('pg_catalog','information_schema')".into());
            Some((
                format!("SELECT COUNT(*) FROM pg_indexes WHERE {filter}"),
                "SELECT COUNT(*) FROM information_schema.table_constraints WHERE constraint_schema NOT IN ('pg_catalog','information_schema')".into(),
                "SELECT COUNT(*) FROM information_schema.triggers WHERE trigger_schema NOT IN ('pg_catalog','information_schema')".into(),
            ))
        }
        "sqlite" => Some((
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name NOT LIKE 'sqlite_%'".into(),
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table'".into(),
            "SELECT COUNT(*) FROM sqlite_master WHERE type='trigger'".into(),
        )),
        _ => None,
    }
}

/// 服务端版本查询 SQL。
pub fn server_version_sql(kind: &str) -> Option<&'static str> {
    match canonical_kind(kind)? {
        "mysql" => Some("SELECT VERSION()"),
        "postgres" => Some("SELECT version()"),
        "sqlite" => Some("SELECT sqlite_version()"),
        _ => None,
    }
}
