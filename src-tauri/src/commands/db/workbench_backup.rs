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

pub(crate) async fn create_backup(
    state: &AppState,
    asset: &Asset,
    schema: Option<&str>,
    scope: &wb::BackupScope,
    dir: &str,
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

    let mut content: Vec<u8> = Vec::new();
    writeln!(
        content,
        "-- LmDesk 业务库备份：{}（{}）{}",
        asset.name,
        asset.kind.as_str(),
        schema.map(|s| format!(" 库/模式 {s}")).unwrap_or_default()
    )
    .map_err(friendly)?;
    if scope.include_structure {
        for table in &tables {
            let mut ddl: Vec<u8> = Vec::new();
            lm_db::transfer::export_ddl(driver.as_ref(), &params, schema, Some(table), &mut ddl)
                .await
                .map_err(friendly)?;
            content.extend_from_slice(&ddl);
            content.push(b'\n');
        }
    }
    let mut table_rows: Vec<(String, u64)> = Vec::new();
    let style = match asset.kind {
        AssetKind::Mysql => lm_db::IdentQuote::Backtick,
        _ => lm_db::IdentQuote::DoubleQuote,
    };
    for table in &tables {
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
        if scope.include_data {
            writeln!(content, "-- 表 {table} 数据").map_err(friendly)?;
            lm_db::transfer::export_table(
                driver.as_ref(),
                &params,
                schema,
                table,
                lm_db::transfer::ExportFormat::Sql,
                &mut content,
            )
            .await
            .map_err(friendly)?;
            content.push(b'\n');
        }
    }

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

    let id = new_id("backup");
    let file = format!("{id}.sql");
    let manifest = wb::BackupManifest {
        id: id.clone(),
        asset_name: asset.name.clone(),
        kind: asset.kind.as_str().to_string(),
        server_version,
        schema: schema.map(str::to_string),
        scope: scope.clone(),
        file: file.clone(),
        bytes: content.len() as u64,
        checksum: wb::fnv1a_hex(&content),
        table_rows,
        index_count,
        constraint_count,
        trigger_count,
        created_at: now_secs(),
    };
    std::fs::write(PathBuf::from(dir).join(&file), &content)
        .map_err(|e| format!("写备份文件失败: {e}"))?;
    std::fs::write(
        PathBuf::from(dir).join(format!("{id}.manifest.json")),
        serde_json::to_string_pretty(&manifest).map_err(friendly)?,
    )
    .map_err(|e| format!("写备份清单失败: {e}"))?;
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
}

/// 恢复备份到目标连接：先校验文件完整性，再导入，最后核对。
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
    let content = std::fs::read(PathBuf::from(&dir).join(&manifest.file))
        .map_err(|e| format!("读备份文件失败: {e}"))?;
    wb::verify_backup_file(&manifest, &content).map_err(friendly)?;
    let text = lm_db::transfer::decode_import_bytes(&content, None).map_err(friendly)?;
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state.inner(), &asset).await?;
    let report = lm_db::transfer::import_sql(driver.as_ref(), &params, &text, &mut |_, _| {})
        .await
        .map_err(friendly)?;
    if report.failed > 0 {
        let first = report
            .errors
            .first()
            .map(|e| e.error.clone())
            .unwrap_or_default();
        return Err(format!("恢复导入失败: {first}"));
    }
    // 核对行数与对象计数
    let style = match asset.kind {
        AssetKind::Mysql => lm_db::IdentQuote::Backtick,
        _ => lm_db::IdentQuote::DoubleQuote,
    };
    let mut actual_rows = Vec::new();
    for (table, _) in &manifest.table_rows {
        let count = scalar_count(
            driver.as_ref(),
            &params,
            &format!(
                "SELECT COUNT(*) FROM {}",
                lm_db::qualified_name(manifest.schema.as_deref(), table, style)
            ),
        )
        .await;
        actual_rows.push((table.clone(), count));
    }
    let (indexes, constraints, triggers) =
        match wb::object_count_sql(asset.kind.as_str(), manifest.schema.as_deref()) {
            Some((a, b, c)) => (
                scalar_count(driver.as_ref(), &params, &a).await,
                scalar_count(driver.as_ref(), &params, &b).await,
                scalar_count(driver.as_ref(), &params, &c).await,
            ),
            None => (0, 0, 0),
        };
    let verify = wb::verify_restore(&manifest, &actual_rows, indexes, constraints, triggers);
    Ok(WbBackupRestoreResult { manifest, verify })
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
    let path = workbench_dir().join("backup-plans.json");
    let mut plans: Vec<wb::BackupPlan> = wb::load_json_collection(&path);
    let mut plan = plan;
    if plan.id.trim().is_empty() {
        plan.id = new_id("plan");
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

/// 执行到期备份计划并按保留策略清理（前端打开工作台时调用；
/// 后台调度集成点见汇报）。
#[tauri::command]
pub(crate) async fn wb_backup_run_due(
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let path = workbench_dir().join("backup-plans.json");
    let mut plans: Vec<wb::BackupPlan> = wb::load_json_collection(&path);
    let now = now_secs();
    let mut messages = Vec::new();
    for plan in plans.iter_mut() {
        if !wb::backup_plan_due(plan, now) {
            continue;
        }
        let asset = {
            let guard = state.store.lock().map_err(friendly)?;
            let store = guard
                .as_ref()
                .ok_or_else(|| "连接库未解锁".to_string())?;
            store
                .list(None)
                .map_err(friendly)?
                .into_iter()
                .find(|a| a.id == plan.asset_id)
        };
        let Some(asset) = asset else {
            messages.push(format!("计划 {}：连接已不存在，跳过", plan.asset_name));
            continue;
        };
        match create_backup(state.inner(), &asset, plan.schema.as_deref(), &plan.scope, &plan.dir)
            .await
        {
            Ok(manifest) => {
                plan.last_run_at = Some(now);
                messages.push(format!(
                    "已备份 {} -> {}",
                    plan.asset_name, manifest.file
                ));
                if plan.keep > 0 {
                    let manifests: Vec<wb::BackupManifest> = list_manifests(&plan.dir)
                        .into_iter()
                        .filter(|m| m.asset_name == plan.asset_name)
                        .collect();
                    for id in wb::backups_to_prune(&manifests, plan.keep) {
                        if let Some(old) = manifests.iter().find(|m| m.id == id) {
                            let _ = std::fs::remove_file(PathBuf::from(&plan.dir).join(&old.file));
                            let _ = std::fs::remove_file(
                                PathBuf::from(&plan.dir).join(format!("{id}.manifest.json")),
                            );
                        }
                    }
                }
            }
            Err(e) => messages.push(format!("计划 {} 备份失败: {e}", plan.asset_name)),
        }
    }
    wb::save_json_collection(&path, &plans).map_err(friendly)?;
    Ok(messages)
}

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

/// 恢复连接库：校验 -> 自动备份当前库 -> 原子替换 -> 用备份主密码
/// 重新解锁；任一步失败都保留/还原原库。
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
    if current.exists() {
        AssetStore::backup_file_to(&current, &pre_backup).map_err(friendly)?;
    }

    // 关闭当前库连接后再替换文件（WAL 一并清理）
    {
        let mut guard = state.store.lock().map_err(friendly)?;
        *guard = None;
    }
    let restore_result = (|| -> Result<(), String> {
        let tmp = current.with_extension("db.restore-tmp");
        std::fs::copy(&path, &tmp).map_err(|e| format!("复制备份失败: {e}"))?;
        for suffix in ["db-wal", "db-shm"] {
            let _ = std::fs::remove_file(current.with_extension(suffix));
        }
        std::fs::rename(&tmp, &current).map_err(|e| format!("替换连接库失败: {e}"))?;
        let store = AssetStore::open(&current, &password).map_err(friendly)?;
        let mut guard = state.store.lock().map_err(friendly)?;
        *guard = Some(store);
        Ok(())
    })();
    if let Err(e) = restore_result {
        // 还原原库并尝试重新打开（原主密码未知时保持未解锁，文件已还原）
        if pre_backup.exists() {
            let _ = std::fs::copy(&pre_backup, &current);
            for suffix in ["db-wal", "db-shm"] {
                let _ = std::fs::remove_file(current.with_extension(suffix));
            }
        }
        return Err(format!(
            "恢复失败已还原原连接库（备份在 {}）: {e}",
            pre_backup.display()
        ));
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
