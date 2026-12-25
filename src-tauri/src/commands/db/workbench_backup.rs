//! 数据库工作台备份命令（路线图 DB07、DB08）：业务库备份恢复、
//! 备份计划与保留策略、连接库恢复向导。

use super::workbench::{new_id, workbench_dir};
use crate::*;
use lm_db::workbench as wb;
use std::io::Write as _;

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// DB07 业务库备份与恢复
// ---------------------------------------------------------------------------

async fn scalar_count(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    sql: &str,
) -> u64 {
    driver
        .execute(params, sql)
        .await
        .ok()
        .and_then(|results| {
            results
                .first()
                .and_then(|r| r.rows.first())
                .and_then(|row| row.first())
                .and_then(|v| v.as_u64().or_else(|| v.as_i64().map(|i| i.max(0) as u64)))
        })
        .unwrap_or(0)
}

/// DB-08：同目录临时文件 + fsync + rename 原子落盘，崩溃/断电
/// 不会在最终路径留下截断文件；失败清理临时文件。
fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = std::path::PathBuf::from(format!(
        "{}.tmp-{}", path.display(), new_id("w")));
    let result = (|| -> Result<(), String> {
        let mut f = std::fs::File::create(&tmp)
            .map_err(|e| format!("创建临时文件失败: {e}"))?;
        f.write_all(bytes).map_err(|e| format!("写临时文件失败: {e}"))?;
        f.sync_all().map_err(|e| format!("同步临时文件失败: {e}"))?;
        drop(f);
        std::fs::rename(&tmp, path)
            .map_err(|e| format!("原子替换 {} 失败: {e}", path.display()))?;
        sync_parent_dir(path);
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn sync_parent_dir(path: &std::path::Path) {
    // 目录 fsync 保证 rename 本身落盘（Windows 不支持打开目录，跳过）
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        if let Ok(dir) = std::fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// DB-08：复制到目标同目录临时文件并 fsync，返回临时路径；
/// 调用方核对完整性后再 rename 替换，核对不过绝不动现文件。
fn copy_to_tmp(src: &std::path::Path, dst: &std::path::Path)
    -> Result<std::path::PathBuf, String> {
    let tmp = std::path::PathBuf::from(format!(
        "{}.restore-tmp-{}", dst.display(), new_id("w")));
    let result = (|| -> Result<(), String> {
        std::fs::copy(src, &tmp).map_err(|e| format!("复制失败: {e}"))?;
        let f = std::fs::File::open(&tmp)
            .map_err(|e| format!("打开临时副本失败: {e}"))?;
        f.sync_all().map_err(|e| format!("同步临时副本失败: {e}"))?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(tmp)
}

fn remove_wal_shm(current: &std::path::Path) {
    for suffix in ["db-wal", "db-shm"] {
        let _ = std::fs::remove_file(current.with_extension(suffix));
    }
}

/// DB-08：SQLite integrity_check 核对（恢复/还原后必须真核对，
/// 不能复制完就宣称已还原）。
async fn sqlite_integrity_ok(path: &std::path::Path) -> Result<(), String> {
    let driver = driver_for(AssetKind::Sqlite)?;
    let params = lm_db::ConnectionParams {
        database: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let results = driver.execute(&params, "PRAGMA integrity_check").await
        .map_err(|e| format!("完整性检查执行失败: {}", friendly(e)))?;
    let verdict = results.first()
        .and_then(|r| r.rows.first())
        .and_then(|row| row.first())
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if verdict == "ok" {
        Ok(())
    } else {
        Err(format!("完整性检查未通过: {verdict}"))
    }
}

/// 计数查询失败返回 None（与「表为空 0 行」严格区分，DB-08 核对用）。
async fn scalar_count_opt(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    sql: &str,
) -> Option<u64> {
    driver.execute(params, sql).await.ok().and_then(|results| {
        results.first()
            .and_then(|r| r.rows.first())
            .and_then(|row| row.first())
            .and_then(|v| v.as_u64().or_else(|| v.as_i64().map(|i| i.max(0) as u64)))
    })
}

/// P05：边写边算 FNV+SHA-256+字节数的写入器，备份不再 Vec 聚合整库。
struct HashingWriter {
    inner: std::io::BufWriter<std::fs::File>,
    fnv: wb::Fnv1a,
    sha: lm_core::automation_backup::Sha256,
    bytes: u64,
}
impl HashingWriter {
    fn new(file: std::fs::File) -> Self {
        Self { inner: std::io::BufWriter::with_capacity(64 * 1024, file),
               fnv: wb::Fnv1a::new(),
               sha: lm_core::automation_backup::Sha256::new(), bytes: 0 }
    }
    fn finish(mut self) -> Result<(u64, String, String), String> {
        self.inner.flush().map_err(|e| format!("刷写备份临时文件失败: {e}"))?;
        self.inner.get_ref().sync_all()
            .map_err(|e| format!("同步备份临时文件失败: {e}"))?;
        Ok((self.bytes, self.fnv.hex(), self.sha.finalize_hex()))
    }
}
impl std::io::Write for HashingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.fnv.update(&buf[..n]);
        self.sha.update(&buf[..n]);
        self.bytes += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> { self.inner.flush() }
}

/// P05：分块回读校验（64KiB），不再整文件读回内存。
fn verify_backup_streaming(
    path: &std::path::Path, manifest: &wb::BackupManifest,
) -> Result<(), String> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)
        .map_err(|e| format!("回读备份文件失败: {e}"))?;
    let mut fnv = wb::Fnv1a::new();
    let mut sha = lm_core::automation_backup::Sha256::new();
    let mut bytes = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("回读备份文件失败: {e}"))?;
        if n == 0 { break; }
        fnv.update(&buf[..n]);
        sha.update(&buf[..n]);
        bytes += n as u64;
    }
    wb::verify_backup_digests(manifest, bytes, &fnv.hex(), &sha.finalize_hex())
        .map_err(friendly)
}

/// D02 备份来源：计划自动备份带 plan_id 参加该计划清理；
/// 手工/计划外备份 manual=true，永不被自动清理。
#[derive(Clone, Default)]
pub(crate) struct BackupOrigin {
    pub plan_id: Option<String>,
    pub manual: bool,
}

pub(crate) async fn create_backup(
    state: &AppState,
    asset: &Asset,
    schema: Option<&str>,
    scope: &wb::BackupScope,
    dir: &str,
) -> Result<wb::BackupManifest, String> {
    create_backup_with_origin(state, asset, schema, scope, dir,
        &BackupOrigin { plan_id: None, manual: true }).await
}

pub(crate) async fn create_backup_with_origin(
    state: &AppState,
    asset: &Asset,
    schema: Option<&str>,
    scope: &wb::BackupScope,
    dir: &str,
    origin: &BackupOrigin,
) -> Result<wb::BackupManifest, String> {
    if !scope.include_structure && !scope.include_data {
        return Err("备份范围至少包含结构或数据之一".into());
    }
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state, asset).await?;
    std::fs::create_dir_all(dir).map_err(|e| format!("创建备份目录失败: {e}"))?;

    // 表清单：指定表或整库
    let tables: Vec<String> = if scope.tables.is_empty() {
        let info = lm_db::sync::fetch_schema(driver.as_ref(), &params, asset.kind.as_str(), schema)
            .await
            .map_err(friendly)?;
        info.tables.iter().map(|t| t.name.clone()).collect()
    } else {
        scope.tables.clone()
    };
    if tables.is_empty() {
        return Err("没有可备份的表".into());
    }

    // P05：流式写同目录临时文件（边写边 hash），成功后原子 rename；
    // 任一步失败/取消都删半成品，清单最后写。
    let id = new_id("backup");
    let file = format!("{id}.sql");
    let dir_path = PathBuf::from(dir);
    let sql_path = dir_path.join(&file);
    let tmp_path = PathBuf::from(format!("{}.tmp-{}", sql_path.display(), new_id("w")));
    let streamed = async {
        let tmp_file = std::fs::File::create(&tmp_path)
            .map_err(|e| format!("创建备份临时文件失败: {e}"))?;
        let mut writer = HashingWriter::new(tmp_file);
        writeln!(
            writer,
            "-- LmDesk 业务库备份：{}（{}）{}",
            asset.name,
            asset.kind.as_str(),
            schema.map(|s| format!(" 库/模式 {s}")).unwrap_or_default()
        )
        .map_err(|e| e.to_string())?;
        if scope.include_structure {
            for table in &tables {
                lm_db::transfer::export_ddl(
                    driver.as_ref(), &params, schema, Some(table), &mut writer)
                    .await
                    .map_err(friendly)?;
                writer.write_all(b"\n").map_err(|e| e.to_string())?;
            }
        }
        let mut table_rows: Vec<(String, u64)> = Vec::new();
        let style = match asset.kind {
            AssetKind::Mysql => lm_db::IdentQuote::Backtick,
            _ => lm_db::IdentQuote::DoubleQuote,
        };
        for table in &tables {
            if scope.include_data {
                // P02：导出走 table_scan 无计数扫描，清单行数用实际
                // 写出行数（比预查 COUNT 更准，也省一次全表计数）
                writeln!(writer, "-- 表 {table} 数据").map_err(|e| e.to_string())?;
                let exported = lm_db::transfer::export_table(
                    driver.as_ref(),
                    &params,
                    schema,
                    table,
                    lm_db::transfer::ExportFormat::Sql,
                    &mut writer,
                )
                .await
                .map_err(friendly)?;
                writer.write_all(b"\n").map_err(|e| e.to_string())?;
                table_rows.push((table.clone(), exported));
            } else {
                // 只备结构时清单仍要行数，单表一次 COUNT（非每批）
                let count = scalar_count(
                    driver.as_ref(),
                    &params,
                    &format!(
                        "SELECT COUNT(*) FROM {}",
                        lm_db::qualified_name(schema, table, style)
                    ),
                )
                .await;
                table_rows.push((table.clone(), count));
            }
        }
        let (bytes, checksum, sha256) = writer.finish()?;
        Ok::<_, String>((table_rows, bytes, checksum, sha256))
    }
    .await;
    let (table_rows, bytes, checksum, sha256) = match streamed {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e);
        }
    };

    let server_version = match wb::server_version_sql(asset.kind.as_str()) {
        Some(sql) => driver
            .execute(&params, sql)
            .await
            .ok()
            .and_then(|results| {
                results
                    .first()
                    .and_then(|r| r.rows.first())
                    .and_then(|row| row.first())
                    .and_then(|v| v.as_str().map(str::to_string))
            }),
        None => None,
    };
    let (index_count, constraint_count, trigger_count) =
        match wb::object_count_sql(asset.kind.as_str(), schema) {
            Some((a, b, c)) => (
                scalar_count(driver.as_ref(), &params, &a).await,
                scalar_count(driver.as_ref(), &params, &b).await,
                scalar_count(driver.as_ref(), &params, &c).await,
            ),
            None => (0, 0, 0),
        };

    let manifest = wb::BackupManifest {
        id: id.clone(),
        asset_name: asset.name.clone(),
        kind: asset.kind.as_str().to_string(),
        server_version,
        schema: schema.map(str::to_string),
        scope: scope.clone(),
        file: file.clone(),
        bytes,
        checksum,
        sha256,
        table_rows,
        index_count,
        constraint_count,
        trigger_count,
        created_at: now_secs(),
        plan_id: origin.plan_id.clone(),
        asset_id: Some(asset.id.clone()),
        manual: origin.manual,
    };
    // 原子 rename + 分块回读校验，坏备份当场报错并清理半成品。
    if let Err(e) = std::fs::rename(&tmp_path, &sql_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("备份文件落盘失败，已清理半成品: {e}"));
    }
    sync_parent_dir(&sql_path);
    if let Err(e) = verify_backup_streaming(&sql_path, &manifest) {
        let _ = std::fs::remove_file(&sql_path);
        return Err(format!("备份落盘校验失败，已清理半成品: {e}"));
    }
    let manifest_json = serde_json::to_string_pretty(&manifest).map_err(|e| {
        let _ = std::fs::remove_file(&sql_path);
        friendly(e)
    })?;
    if let Err(e) = write_atomic(
        &dir_path.join(format!("{id}.manifest.json")),
        manifest_json.as_bytes(),
    ) {
        let _ = std::fs::remove_file(&sql_path);
        return Err(format!("写备份清单失败，已清理备份文件: {e}"));
    }
    Ok(manifest)
}

#[tauri::command]
pub(crate) async fn wb_backup_create(
    state: State<'_, AppState>,
    asset: Asset,
    schema: Option<String>,
    scope: wb::BackupScope,
    dir: String,
) -> Result<wb::BackupManifest, String> {
    create_backup(state.inner(), &asset, schema.as_deref(), &scope, &dir).await
}

pub(crate) fn list_manifests(dir: &str) -> Vec<wb::BackupManifest> {
    let mut manifests = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.ends_with(".manifest.json"))
                .unwrap_or(false)
            {
                if let Ok(body) = std::fs::read_to_string(&path) {
                    if let Ok(manifest) = serde_json::from_str::<wb::BackupManifest>(&body) {
                        manifests.push(manifest);
                    }
                }
            }
        }
    }
    manifests.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    manifests
}

#[tauri::command]
pub(crate) fn wb_backup_list(dir: String) -> Vec<wb::BackupManifest> {
    list_manifests(&dir)
}

#[derive(Serialize)]
pub(crate) struct WbBackupRestoreResult {
    pub manifest: wb::BackupManifest,
    pub verify: wb::RestoreVerify,
    /// DB-08：是否单事务原子恢复（非事务引擎如实为 false）。
    pub atomic: bool,
    /// DB-08：恢复前对目标表的自动备份路径（补偿恢复用）。
    pub pre_backup_path: Option<String>,
    /// 恢复前备份失败原因（目标表尚不存在时属正常，见 pre_backup_path）。
    pub pre_backup_error: Option<String>,
}

/// 恢复备份到目标连接：校验完整性 -> 备份目标现状 -> 原子导入
/// （首错即停，事务型方言整体回滚）-> 核对行数与对象计数。
#[tauri::command]
pub(crate) async fn wb_backup_restore(
    state: State<'_, AppState>,
    asset: Asset,
    dir: String,
    manifest_id: String,
) -> Result<WbBackupRestoreResult, String> {
    ensure_asset_writable(&asset, "备份恢复")?;
    let manifest = list_manifests(&dir)
        .into_iter()
        .find(|m| m.id == manifest_id)
        .ok_or_else(|| "备份清单不存在".to_string())?;
    // P05：先分块流式校验，校验不过不整读；导入仍需全文（import 接口收 &str）。
    verify_backup_streaming(&PathBuf::from(&dir).join(&manifest.file), &manifest)?;
    let content = std::fs::read(PathBuf::from(&dir).join(&manifest.file))
        .map_err(|e| format!("读备份文件失败: {e}"))?;
    let text = lm_db::transfer::decode_import_bytes(&content, None).map_err(friendly)?;
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let style = match asset.kind {
        AssetKind::Mysql => lm_db::IdentQuote::Backtick,
        _ => lm_db::IdentQuote::DoubleQuote,
    };
    // DB-08：恢复前先备份目标表现状作补偿。非事务引擎无法回滚，
    // 目标表已存在却备份失败时拒绝恢复（没有补偿手段不许硬上）；
    // 目标表尚不存在（恢复到空库）则无可备份，记录原因后继续。
    let pre_scope = wb::BackupScope {
        tables: manifest.table_rows.iter().map(|(t, _)| t.clone()).collect(),
        include_structure: true,
        include_data: true,
    };
    let pre_dir = format!("{}/pre-restore", dir.trim_end_matches('/'));
    let (pre_backup_path, pre_backup_error) =
        match create_backup(state.inner(), &asset, manifest.schema.as_deref(),
            &pre_scope, &pre_dir).await {
            Ok(m) => (Some(format!("{pre_dir}/{}", m.file)), None),
            Err(e) => (None, Some(e)),
        };
    if pre_backup_path.is_none()
        && !lm_db::transfer::restore_is_transactional(asset.kind.as_str()) {
        let mut any_existing = false;
        for (table, _) in &manifest.table_rows {
            let sql = format!("SELECT COUNT(*) FROM {}",
                lm_db::qualified_name(manifest.schema.as_deref(), table, style));
            if scalar_count_opt(driver.as_ref(), &params, &sql).await.is_some() {
                any_existing = true;
                break;
            }
        }
        if any_existing {
            return Err(format!(
                "恢复前备份目标表失败，且该引擎不支持事务回滚，                 已拒绝恢复以免部分恢复后无补偿手段: {}",
                pre_backup_error.clone().unwrap_or_default()));
        }
    }
    let report = lm_db::transfer::import_sql_atomic(
        driver.as_ref(), &params, &text, &mut |_, _| {})
        .await
        .map_err(friendly)?;
    if report.failed > 0 {
        let first = report.errors.first()
            .map(|e| format!("第 {} 条语句: {}", e.index, e.error))
            .unwrap_or_default();
        let compensation = match &pre_backup_path {
            Some(path) => format!("恢复前备份在 {path}，可用它补偿恢复"),
            None => "无恢复前备份（目标表恢复前不存在或备份失败）".to_string(),
        };
        return Err(if report.rolled_back {
            format!("恢复导入失败，已整体回滚，目标库保持恢复前状态: {first}")
        } else if report.atomic {
            format!("恢复导入失败且回滚未确认，目标库状态未知需人工核对；{compensation}: {first}")
        } else {
            format!(
                "恢复导入失败（该引擎不支持事务回滚，已成功 {} 条可能已落库，                 目标库可能部分恢复，已停在首错未继续执行；{compensation}）: {first}",
                report.succeeded)
        });
    }
    // 核对行数与对象计数；计数查询失败与 0 行严格区分，不假装匹配
    let mut actual_rows = Vec::new();
    let mut count_failures: Vec<String> = Vec::new();
    for (table, _) in &manifest.table_rows {
        let sql = format!("SELECT COUNT(*) FROM {}",
            lm_db::qualified_name(manifest.schema.as_deref(), table, style));
        match scalar_count_opt(driver.as_ref(), &params, &sql).await {
            Some(count) => actual_rows.push((table.clone(), count)),
            None => {
                count_failures.push(format!("表 {table} 行数核对查询失败"));
                actual_rows.push((table.clone(), 0));
            }
        }
    }
    let (indexes, constraints, triggers) =
        match wb::object_count_sql(asset.kind.as_str(), manifest.schema.as_deref()) {
            Some((a, b, c)) => {
                let mut counts = [0u64; 3];
                for (slot, sql) in counts.iter_mut().zip([a, b, c]) {
                    match scalar_count_opt(driver.as_ref(), &params, &sql).await {
                        Some(n) => *slot = n,
                        None => count_failures.push("对象计数核对查询失败".into()),
                    }
                }
                (counts[0], counts[1], counts[2])
            }
            None => (0, 0, 0),
        };
    let mut verify = wb::verify_restore(&manifest, &actual_rows, indexes, constraints, triggers);
    if !count_failures.is_empty() {
        verify.matched = false;
        verify.notes.extend(count_failures);
    }
    Ok(WbBackupRestoreResult {
        manifest,
        verify,
        atomic: report.atomic,
        pre_backup_path,
        pre_backup_error,
    })
}

// ---- 备份计划（计划任务 + 保留策略） ----

#[tauri::command]
pub(crate) fn wb_backup_plans_list() -> Vec<wb::BackupPlan> {
    wb::load_json_collection(&workbench_dir().join("backup-plans.json"))
}

#[tauri::command]
pub(crate) fn wb_backup_plan_save(plan: wb::BackupPlan) -> Result<wb::BackupPlan, String> {
    if plan.dir.trim().is_empty() {
        return Err("请填写备份目录".into());
    }
    if !plan.scope.include_structure && !plan.scope.include_data {
        return Err("备份范围至少包含结构或数据之一".into());
    }
    let path = workbench_dir().join("backup-plans.json");
    let mut plans: Vec<wb::BackupPlan> = wb::load_json_collection(&path);
    let mut plan = plan;
    if plan.id.trim().is_empty() {
        plan.id = new_id("plan");
        plan.version = 1;
    } else if let Some(existing) = plans.iter().find(|p| p.id == plan.id) {
        // D02 乐观并发：版本对不上说明计划已被别处编辑，拒绝覆盖
        if plan.version != existing.version {
            return Err(format!(
                "备份计划已被修改（当前版本 {}，提交版本 {}），请刷新后重试",
                existing.version, plan.version));
        }
        plan.version = existing.version + 1;
        // last_run_at 以落盘为准，编辑保存不回滚执行记录
        plan.last_run_at = existing.last_run_at;
    } else {
        plan.version = 1;
    }
    plans.retain(|p| p.id != plan.id);
    plans.push(plan.clone());
    wb::save_json_collection(&path, &plans).map_err(friendly)?;
    Ok(plan)
}

#[tauri::command]
pub(crate) fn wb_backup_plan_delete(id: String) -> Result<bool, String> {
    let path = workbench_dir().join("backup-plans.json");
    let mut plans: Vec<wb::BackupPlan> = wb::load_json_collection(&path);
    let before = plans.len();
    plans.retain(|p| p.id != id);
    wb::save_json_collection(&path, &plans).map_err(friendly)?;
    Ok(plans.len() != before)
}

mod plan_run;
pub(crate) use plan_run::wb_backup_run_due;

// ---------------------------------------------------------------------------
// DB08 连接库恢复向导
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub(crate) struct WbStorePreview {
    pub asset_count: usize,
    pub asset_names: Vec<String>,
    pub file_bytes: u64,
}

/// 校验备份文件并预览恢复范围：在副本上验主密码，绝不改动原备份文件
/// （AssetStore::open 对无 meta 的文件会写校验器，故先查表结构）。
async fn preview_store_backup(path: &str, password: &str) -> Result<WbStorePreview, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("读备份文件失败: {e}"))?;
    if bytes.len() < 16 || &bytes[..15] != b"SQLite format 3" {
        return Err("所选文件不是 LmDesk 连接库备份（SQLite 格式校验失败）".into());
    }
    let tmp = std::env::temp_dir().join(format!("{}-preview.db", new_id("store")));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("写临时副本失败: {e}"))?;
    let result = async {
        // 先确认是连接库结构（assets/meta 表存在），避免 open 在副本上误初始化
        let driver = driver_for(AssetKind::Sqlite)?;
        let params = lm_db::ConnectionParams {
            database: Some(tmp.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let tables = driver
            .execute(
                &params,
                "SELECT name FROM sqlite_master WHERE type='table' AND name IN ('assets','meta')",
            )
            .await
            .map_err(friendly)?;
        let found = tables.first().map(|r| r.rows.len()).unwrap_or(0);
        if found < 2 {
            return Err("所选文件不是 LmDesk 连接库备份（缺少 assets/meta 表）".into());
        }
        let store = AssetStore::open(&tmp, password).map_err(|e| {
            let text = e.to_string();
            if text.contains("WrongPassword") || text.contains("主密码") {
                "主密码不正确，无法打开该备份".to_string()
            } else {
                friendly(e)
            }
        })?;
        let assets = store.list(None).map_err(friendly)?;
        Ok(WbStorePreview {
            asset_count: assets.len(),
            asset_names: assets.iter().map(|a| a.name.clone()).collect(),
            file_bytes: bytes.len() as u64,
        })
    }
    .await;
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::remove_file(tmp.with_extension("db-wal"));
    let _ = std::fs::remove_file(tmp.with_extension("db-shm"));
    result
}

#[tauri::command]
pub(crate) async fn wb_store_backup_preview(
    path: String,
    password: String,
) -> Result<WbStorePreview, String> {
    preview_store_backup(&path, &password).await
}

#[derive(Serialize)]
pub(crate) struct WbStoreRestoreResult {
    pub preview: WbStorePreview,
    /// 替换前自动保存的当前库备份路径。
    pub pre_backup_path: String,
}

/// 恢复连接库：校验 -> 自动备份当前库 -> 副本完整性核对 ->
/// 原子替换 -> 用备份主密码重新解锁并核对连接数/名单与预览一致；
/// 任一步失败都还原原库并核对还原结果，还原失败如实报告
/// （DB-08：旧实现忽略还原 copy 错误却宣称「已还原」）。
#[tauri::command]
pub(crate) async fn wb_store_restore(
    state: State<'_, AppState>,
    path: String,
    password: String,
) -> Result<WbStoreRestoreResult, String> {
    let preview = preview_store_backup(&path, &password).await?;
    let current = store_path();
    let backup_dir = current
        .parent()
        .map(|p| p.join("backups"))
        .unwrap_or_else(|| PathBuf::from("backups"));
    std::fs::create_dir_all(&backup_dir).map_err(|e| format!("创建备份目录失败: {e}"))?;
    let pre_backup = backup_dir.join(format!("{}-pre-restore.db", new_id("assets")));
    let had_current = current.exists();
    if had_current {
        AssetStore::backup_file_to(&current, &pre_backup).map_err(friendly)?;
    }

    // 关闭当前库连接后再替换文件（WAL 一并清理）
    {
        let mut guard = state.store.lock().map_err(friendly)?;
        *guard = None;
    }
    let restore_result: Result<(), String> = async {
        // 先复制到同目录临时文件并核对完整性，核对不过不动现库
        let tmp = copy_to_tmp(std::path::Path::new(&path), &current)?;
        let staged = async {
            sqlite_integrity_ok(&tmp).await?;
            remove_wal_shm(&current);
            std::fs::rename(&tmp, &current)
                .map_err(|e| format!("替换连接库失败: {e}"))?;
            sync_parent_dir(&current);
            let store = AssetStore::open(&current, &password).map_err(friendly)?;
            // 核对恢复结果与预览一致（连接数 + 名单），不一致不当成功
            let assets = store.list(None).map_err(friendly)?;
            let mut names: Vec<String> =
                assets.iter().map(|a| a.name.clone()).collect();
            let mut expected = preview.asset_names.clone();
            names.sort();
            expected.sort();
            if assets.len() != preview.asset_count || names != expected {
                return Err(format!(
                    "恢复后核对不一致：预览 {} 个连接，实际 {} 个",
                    preview.asset_count, assets.len()));
            }
            let mut guard = state.store.lock().map_err(friendly)?;
            *guard = Some(store);
            Ok::<(), String>(())
        }.await;
        if staged.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        staged
    }.await;
    if let Err(e) = restore_result {
        // 还原原库：同样走临时副本 + 完整性核对 + 原子替换，
        // 每一步错误都收集报告，绝不忽略后宣称已还原。
        let rollback_result: Result<(), String> = async {
            // 先清掉失败恢复可能留下的 WAL/SHM，避免套到原库文件上
            remove_wal_shm(&current);
            if pre_backup.exists() {
                let tmp = copy_to_tmp(&pre_backup, &current)?;
                let staged = async {
                    sqlite_integrity_ok(&tmp).await?;
                    remove_wal_shm(&current);
                    std::fs::rename(&tmp, &current)
                        .map_err(|err| format!("还原替换连接库失败: {err}"))?;
                    sync_parent_dir(&current);
                    sqlite_integrity_ok(&current).await
                }.await;
                if staged.is_err() {
                    let _ = std::fs::remove_file(&tmp);
                }
                staged
            } else if !had_current {
                // 恢复前本无连接库：清掉失败恢复留下的文件即还原
                let _ = std::fs::remove_file(&current);
                remove_wal_shm(&current);
                Ok(())
            } else {
                Err("恢复前备份不存在，无法还原".to_string())
            }
        }.await;
        return Err(match rollback_result {
            Ok(()) => format!(
                "恢复失败已还原原连接库并核对完整性通过（备份在 {}）: {e}",
                pre_backup.display()),
            Err(re) => format!(
                "恢复失败且还原原连接库失败，连接库状态未知需人工处理                 （恢复前备份在 {}）: 原始错误 {e}；还原错误 {re}",
                pre_backup.display()),
        });
    }
    Ok(WbStoreRestoreResult {
        preview,
        pre_backup_path: pre_backup.to_string_lossy().into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sqlite_asset(path: &std::path::Path, name: &str) -> Asset {
        let mut asset = Asset::new(name, AssetKind::Sqlite);
        asset.id = format!("wb-test-{name}");
        asset.database = Some(path.to_string_lossy().into_owned());
        asset
    }

    #[tokio::test]
    async fn backup_create_and_restore_sqlite_roundtrip() {
        let dir = std::env::temp_dir().join(format!("lm-wb-backup-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let src_path = dir.join("src.db");
        let dst_path = dir.join("dst.db");
        let backup_dir = dir.join("backups");
        let state = AppState::new();
        let src = sqlite_asset(&src_path, "源库");
        let driver = driver_for(src.kind).unwrap();
        let params = resolve_db_params(&state, &src).await.unwrap();
        driver
            .execute(
                &params,
                "CREATE TABLE orders (id INTEGER PRIMARY KEY, code TEXT); \
                 INSERT INTO orders VALUES (1, '007'), (2, '008'); \
                 CREATE INDEX idx_code ON orders(code)",
            )
            .await
            .unwrap();

        let manifest = create_backup(
            &state,
            &src,
            None,
            &wb::BackupScope::default(),
            backup_dir.to_str().unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(manifest.table_rows, vec![("orders".to_string(), 2)]);
        assert_eq!(list_manifests(backup_dir.to_str().unwrap()).len(), 1);

        // 恢复到空库并核对
        let dst = sqlite_asset(&dst_path, "目标库");
        let dst_params = resolve_db_params(&state, &dst).await.unwrap();
        let content = std::fs::read(backup_dir.join(&manifest.file)).unwrap();
        wb::verify_backup_file(&manifest, &content).unwrap();
        let text = String::from_utf8(content).unwrap();
        let report = lm_db::transfer::import_sql(driver.as_ref(), &dst_params, &text, &mut |_, _| {})
            .await
            .unwrap();
        assert_eq!(report.failed, 0, "{report:?}");
        let rows = driver
            .execute(&dst_params, "SELECT code FROM orders ORDER BY id")
            .await
            .unwrap();
        assert_eq!(
            rows[0].rows,
            vec![
                vec![serde_json::json!("007")],
                vec![serde_json::json!("008")]
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn d01_structure_only_backup_has_no_data_insert() {
        let dir = std::env::temp_dir().join(format!("lm-wb-d01-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let src_path = dir.join("src.db");
        let state = AppState::new();
        let src = sqlite_asset(&src_path, "源库");
        let driver = driver_for(src.kind).unwrap();
        let params = resolve_db_params(&state, &src).await.unwrap();
        driver.execute(&params,
            "CREATE TABLE books (id INTEGER PRIMARY KEY, title TEXT, cover BLOB); \
             INSERT INTO books VALUES (1, 'base64:SGVsbG8=', X'00FF')")
            .await.unwrap();
        // 整库（tables 空）+ 仅结构：不得出现数据 INSERT
        let scope = wb::BackupScope {
            tables: vec![], include_structure: true, include_data: false };
        let manifest = create_backup(&state, &src, None, &scope,
            dir.join("b1").to_str().unwrap()).await.unwrap();
        assert!(manifest.manual && manifest.plan_id.is_none());
        let sql = std::fs::read_to_string(dir.join("b1").join(&manifest.file)).unwrap();
        assert!(sql.contains("CREATE TABLE"), "{sql}");
        assert!(!sql.contains("INSERT INTO"), "结构包带出数据: {sql}");
        // 指定表 + 仅数据：有 INSERT、无 CREATE；TEXT base64: 保持文本，
        // BLOB 列写二进制字面量（D06）
        let scope = wb::BackupScope {
            tables: vec!["books".into()], include_structure: false, include_data: true };
        let manifest = create_backup(&state, &src, None, &scope,
            dir.join("b2").to_str().unwrap()).await.unwrap();
        let sql = std::fs::read_to_string(dir.join("b2").join(&manifest.file)).unwrap();
        assert!(sql.contains("INSERT INTO"), "{sql}");
        assert!(!sql.contains("CREATE TABLE"), "{sql}");
        assert!(sql.contains("'base64:SGVsbG8='"), "TEXT 被改类型: {sql}");
        assert!(sql.contains("X'00FF'"), "BLOB 未写二进制: {sql}");
        // 都不选拒绝
        let scope = wb::BackupScope {
            tables: vec![], include_structure: false, include_data: false };
        assert!(create_backup(&state, &src, None, &scope,
            dir.join("b3").to_str().unwrap()).await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn db08_atomic_restore_rolls_back_sqlite() {
        // DB-08 真 SQLite：恢复脚本中途失败整体回滚，
        // 已执行的前置语句不落库，后续语句不执行
        let dir = std::env::temp_dir().join(format!("lm-wb-atomic-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("dst.db");
        let asset = sqlite_asset(&db_path, "目标库");
        let state = AppState::new();
        let driver = driver_for(asset.kind).unwrap();
        let params = resolve_db_params(&state, &asset).await.unwrap();
        driver.execute(&params,
            "CREATE TABLE orders (id INTEGER PRIMARY KEY, code TEXT);              INSERT INTO orders VALUES (1, 'orig')").await.unwrap();
        let report = lm_db::transfer::import_sql_atomic(
            driver.as_ref(), &params,
            "INSERT INTO orders VALUES (2, 'new');              INSERT INTO missing_table VALUES (3);              INSERT INTO orders VALUES (4, 'never');",
            &mut |_, _| {}).await.unwrap();
        assert!(report.atomic);
        assert!(report.rolled_back, "{report:?}");
        assert_eq!(report.failed, 1);
        let rows = driver.execute(&params,
            "SELECT code FROM orders ORDER BY id").await.unwrap();
        assert_eq!(rows[0].rows, vec![vec![serde_json::json!("orig")]],
            "回滚后只剩恢复前数据");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn db08_write_atomic_and_integrity_check() {
        let dir = std::env::temp_dir().join(format!("lm-wb-atomic-w-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("backup.sql");
        write_atomic(&path, b"SELECT 1;").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"SELECT 1;");
        // 无临时文件残留
        let leftovers: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        // 覆盖写同样原子
        write_atomic(&path, b"SELECT 2;").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"SELECT 2;");
        // 完整性核对：真库通过、垃圾文件不通过
        let db_path = dir.join("ok.db");
        {
            let store = AssetStore::open(&db_path, "pw").unwrap();
            store.create(Asset::new("连接", AssetKind::Mysql)).unwrap();
        }
        sqlite_integrity_ok(&db_path).await.unwrap();
        let junk = dir.join("junk.db");
        std::fs::write(&junk, b"not a sqlite file at all").unwrap();
        assert!(sqlite_integrity_ok(&junk).await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn store_backup_preview_checks_password_without_mutating() {
        let dir = std::env::temp_dir().join(format!("lm-wb-store-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("assets.db");
        {
            let store = AssetStore::open(&path, "master-pw").unwrap();
            store
                .create(Asset::new("我的连接", AssetKind::Mysql))
                .unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        let preview = preview_store_backup(path.to_str().unwrap(), "master-pw").await.unwrap();
        assert_eq!(preview.asset_count, 1);
        assert_eq!(preview.asset_names, vec!["我的连接"]);
        assert!(preview_store_backup(path.to_str().unwrap(), "wrong").await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before, "预览不改动备份文件");
        // 普通 SQLite 文件不是连接库，必须明确拒绝
        let plain = dir.join("plain.db");
        let driver = driver_for(AssetKind::Sqlite).unwrap();
        let params = lm_db::ConnectionParams {
            database: Some(plain.to_string_lossy().into_owned()),
            ..Default::default()
        };
        driver.execute(&params, "CREATE TABLE t (id INTEGER)").await.unwrap();
        let err = preview_store_backup(plain.to_str().unwrap(), "master-pw")
            .await
            .unwrap_err();
        assert!(err.contains("不是 LmDesk 连接库备份"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
