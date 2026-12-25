//! DB07 业务数据库备份与恢复：范围（整库/指定表、结构/数据）、
//! 清单（引擎/版本/对象范围/校验）、保留策略、计划任务到期判断、
//! 恢复后核对。实际导出/导入复用 transfer 引擎（DDL + SQL 数据），
//! 命令层负责文件与执行。

use super::*;

/// 备份范围。未知字段直接拒绝（D01）：前端误传 structure/data 等
/// 旧字段名时宁可报错，也不能静默按默认 true 扩大导出范围。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    /// D02 清理隔离：产生该备份的计划 id。手工/计划外备份为 None，
    /// 永不参加任何计划的自动清理；旧清单无此字段同样受保护。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    /// D02：连接 id（同名连接靠它区分，不靠 asset_name）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
    /// D02：是否手工创建（true = 永不自动清理）。
    /// 旧清单缺字段默认 true（默认保护，不猜测来源）。
    #[serde(default = "default_true_backup")]
    pub manual: bool,
}

/// 备份计划（计划任务 + 保留策略；命令层落盘并在到期时执行）。
/// 未知字段拒绝（D01：retain 等误传字段不能静默失效）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    /// D02 乐观并发版本：每次保存/更新 last_run_at 递增，
    /// 写回时版本对不上说明计划已被别处编辑，拒绝覆盖。
    #[serde(default)]
    pub version: u64,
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

/// D02 清理隔离：清单是否属于指定计划的自动备份。
/// 只有 plan_id 精确匹配、非手工、且 asset_id/schema/scope 与计划
/// 一致的清单才可参加该计划清理；旧清单（无 plan_id）默认保护。
pub fn manifest_belongs_to_plan(manifest: &BackupManifest, plan: &BackupPlan) -> bool {
    !manifest.manual
        && manifest.plan_id.as_deref() == Some(plan.id.as_str())
        && manifest.asset_id.as_deref() == Some(plan.asset_id.as_str())
        && manifest.schema == plan.schema
        && manifest.scope == plan.scope
}

/// 保留策略（D02）：只在同计划自动备份内按保留份数淘汰，
/// 同名连接、异库、异范围、手工与旧清单一律不碰。
/// 同秒创建时按 id 倒序稳定排序，避免淘汰刚生成的备份。
pub fn backups_to_prune_for_plan(
    manifests: &[BackupManifest], plan: &BackupPlan,
) -> Vec<String> {
    if plan.keep == 0 {
        return Vec::new();
    }
    let mut mine: Vec<&BackupManifest> = manifests
        .iter()
        .filter(|m| manifest_belongs_to_plan(m, plan))
        .collect();
    if mine.len() <= plan.keep {
        return Vec::new();
    }
    mine.sort_by(|a, b| {
        b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id))
    });
    mine[plan.keep..].iter().map(|m| m.id.clone()).collect()
}

/// 旧入口保留给既有调用方：无计划上下文时不做任何清理（D02），
/// 防止按 asset_name 等弱标识误删。计划清理走
/// [`backups_to_prune_for_plan`]。
pub fn backups_to_prune(_manifests: &[BackupManifest], _keep: usize) -> Vec<String> {
    Vec::new()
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
