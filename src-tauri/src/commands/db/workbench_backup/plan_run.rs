//! 备份计划到期执行（D02 时隙唯一占用 + 清理隔离 + 版本写回）。

use super::super::workbench::workbench_dir;
use super::{create_backup_with_origin, list_manifests, now_secs, BackupOrigin};
use crate::*;
use lm_db::workbench as wb;

/// D02 时隙唯一占用（进程内）：同一计划同一到期时隙只执行一次，
/// 并行打开两个工作台不会重复备份。跨进程靠 version 写回校验兜底。
fn claim_backup_slot(plan: &wb::BackupPlan) -> Option<BackupSlotClaim> {
    use std::sync::{Mutex, OnceLock};
    static RUNNING: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    let slot = plan.last_run_at
        .map(|last| last + (plan.interval_hours as i64) * 3600)
        .unwrap_or(0);
    let key = format!("{}@{slot}", plan.id);
    let set = RUNNING.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
    let mut guard = set.lock().ok()?;
    if !guard.insert(key.clone()) {
        return None;
    }
    Some(BackupSlotClaim { key, set })
}

struct BackupSlotClaim {
    key: String,
    set: &'static std::sync::Mutex<std::collections::HashSet<String>>,
}
impl Drop for BackupSlotClaim {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.set.lock() {
            guard.remove(&self.key);
        }
    }
}

/// 清单文件名必须为同目录普通文件名，防伪造清单路径穿越删除。
fn plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && name != "."
        && name != ".."
}

/// 执行到期备份计划并按保留策略清理（前端打开工作台时调用；
/// 后台调度集成点见汇报）。
/// D02：时隙唯一占用；清理只删同计划自动备份（plan_id/asset_id/
/// schema/scope 全匹配且非手工），候选先记录、失败逐条报告；
/// 写回 last_run_at 带 version 校验，不覆盖期间被编辑的计划。
#[tauri::command]
pub(crate) async fn wb_backup_run_due(
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let path = workbench_dir().join("backup-plans.json");
    let plans: Vec<wb::BackupPlan> = wb::load_json_collection(&path);
    let now = now_secs();
    let mut messages = Vec::new();
    // (plan_id, 快照 version) 成功执行待写回
    let mut executed: Vec<(String, u64)> = Vec::new();
    for plan in &plans {
        if !wb::backup_plan_due(plan, now) {
            continue;
        }
        let Some(_claim) = claim_backup_slot(plan) else {
            messages.push(format!("计划 {}：同一时隙已在执行，跳过", plan.asset_name));
            continue;
        };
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
        let origin = BackupOrigin {
            plan_id: Some(plan.id.clone()),
            manual: false,
        };
        match create_backup_with_origin(
            state.inner(), &asset, plan.schema.as_deref(), &plan.scope, &plan.dir, &origin)
            .await
        {
            Ok(manifest) => {
                executed.push((plan.id.clone(), plan.version));
                messages.push(format!(
                    "已备份 {} -> {}",
                    plan.asset_name, manifest.file
                ));
                if plan.keep > 0 {
                    let manifests = list_manifests(&plan.dir);
                    let candidates = wb::backups_to_prune_for_plan(&manifests, plan);
                    for id in &candidates {
                        let Some(old) = manifests.iter().find(|m| &m.id == id) else {
                            continue;
                        };
                        messages.push(format!(
                            "计划 {} 清理候选（保留 {} 份）：{}",
                            plan.asset_name, plan.keep, old.file));
                        if !plain_file_name(&old.file) || !plain_file_name(&old.id) {
                            messages.push(format!(
                                "计划 {} 清理跳过：清单文件名异常 {}",
                                plan.asset_name, old.file));
                            continue;
                        }
                        let sql_path = PathBuf::from(&plan.dir).join(&old.file);
                        let manifest_path = PathBuf::from(&plan.dir)
                            .join(format!("{}.manifest.json", old.id));
                        match std::fs::remove_file(&sql_path) {
                            Ok(()) => {
                                if let Err(e) = std::fs::remove_file(&manifest_path) {
                                    messages.push(format!(
                                        "计划 {} 已删备份 {} 但删清单失败: {e}",
                                        plan.asset_name, old.file));
                                } else {
                                    messages.push(format!(
                                        "计划 {} 已清理旧备份 {}",
                                        plan.asset_name, old.file));
                                }
                            }
                            Err(e) => messages.push(format!(
                                "计划 {} 清理旧备份 {} 失败（保留待下次重试）: {e}",
                                plan.asset_name, old.file)),
                        }
                    }
                }
            }
            Err(e) => messages.push(format!("计划 {} 备份失败: {e}", plan.asset_name)),
        }
    }
    if !executed.is_empty() {
        // 写回时重读落盘计划：只更新本次执行的 last_run_at，
        // 期间被编辑（version 变化）的计划不覆盖、如实报告。
        let mut current: Vec<wb::BackupPlan> = wb::load_json_collection(&path);
        for (plan_id, snapshot_version) in &executed {
            match current.iter_mut().find(|p| &p.id == plan_id) {
                Some(p) if p.version == *snapshot_version => {
                    p.last_run_at = Some(now);
                    p.version += 1;
                }
                Some(p) => messages.push(format!(
                    "计划 {} 执行期间已被编辑（版本 {}），未覆盖其设置，\
                     下次打开可能再次执行该时隙",
                    p.asset_name, p.version)),
                None => messages.push(
                    "备份计划执行期间已被删除，未写回执行记录".to_string()),
            }
        }
        wb::save_json_collection(&path, &current).map_err(friendly)?;
    }
    Ok(messages)
}

