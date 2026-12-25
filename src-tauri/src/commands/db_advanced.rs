//! 命令层：可版本化数据库模型 + Git 集成 + SQL 文件扫描。
//!
//! 业务逻辑在 lm-db（`model::versioned` / `git_ops` / `sql_files`），
//! 这里只做参数转换与转发；文件/Git 操作走 spawn_blocking，不堵 UI 线程。
//! 错误统一中文 String（lm-db 侧已是中文文案，friendly 做兜底翻译）。

use std::path::PathBuf;

use crate::*;

use lm_db::git_ops::{GitBranch, GitLogEntry, GitStatus};
use lm_db::sql_files::SqlFile;
use lm_db::{ModelDiff, ModelObject, ModelSnapshot, ModelVersion};

/// 在阻塞线程池跑同步业务函数，错误转中文 String。
async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> lm_db::Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("后台任务异常结束：{e}"))?
        .map_err(friendly)
}

fn dir_path(dir: String) -> Result<PathBuf, String> {
    if dir.trim().is_empty() {
        return Err("目录不能为空".to_string());
    }
    Ok(PathBuf::from(dir.trim()))
}

// ---------- 可版本化模型 ----------

/// 导出模型到目录：写 tables/views/routines 下一对象一文件 + model.json，
/// 返回写入的相对文件清单。
#[tauri::command]
pub(crate) async fn db_model_export(
    dir: String,
    dialect: String,
    database: String,
    objects: Vec<ModelObject>,
) -> Result<Vec<String>, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::export_model(&dir, &dialect, &database, &objects)).await
}

/// 读取目录式模型：{manifest, objects:[{kind,name,ddl,path}]}。
#[tauri::command]
pub(crate) async fn db_model_read(dir: String) -> Result<ModelSnapshot, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::read_model(&dir)).await
}

/// 模型 vs 现网对象 diff：added=现网新增未纳入模型，removed=模型有现网已删，
/// changed=两边都有但 DDL 不同（kind+name 对齐，DDL 规范化比较）。
#[tauri::command]
pub(crate) async fn db_model_diff(
    dir: String,
    objects: Vec<ModelObject>,
) -> Result<ModelDiff, String> {
    let dir = dir_path(dir)?;
    blocking(move || {
        let snap = lm_db::read_model(&dir)?;
        let model_objects: Vec<ModelObject> = snap
            .objects
            .into_iter()
            .map(|o| ModelObject {
                kind: o.kind,
                name: o.name,
                ddl: o.ddl,
            })
            .collect();
        Ok(lm_db::diff_model(&model_objects, &objects))
    })
    .await
}

/// 保存版本脚本到 `<dir>/.lmdesk/versions/`。
#[tauri::command]
pub(crate) async fn db_model_version_save(
    dir: String,
    note: String,
    script: String,
) -> Result<ModelVersion, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::save_version(&dir, &note, &script)).await
}

/// 已保存版本列表（新到旧，含脚本内容）。
#[tauri::command]
pub(crate) async fn db_model_versions(dir: String) -> Result<Vec<ModelVersion>, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::list_versions(&dir)).await
}

// ---------- Git（系统 git 白名单封装，见 lm_db::git_ops） ----------

#[tauri::command]
pub(crate) async fn git_status(dir: String) -> Result<GitStatus, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::git_ops::git_status(&dir)).await
}

/// 相对 HEAD 的 diff（含已暂存+未暂存）；path 为空看全部。
#[tauri::command]
pub(crate) async fn git_diff(dir: String, path: Option<String>) -> Result<String, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::git_ops::git_diff(&dir, path.as_deref())).await
}

/// 提交：paths 非空时先暂存这些文件；为空提交已暂存内容。
#[tauri::command]
pub(crate) async fn git_commit(
    dir: String,
    message: String,
    paths: Vec<String>,
) -> Result<String, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::git_ops::git_commit(&dir, &message, &paths)).await
}

/// 最近 50 条提交（空仓库返回空列表）。
#[tauri::command]
pub(crate) async fn git_log(dir: String) -> Result<Vec<GitLogEntry>, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::git_ops::git_log(&dir)).await
}

#[tauri::command]
pub(crate) async fn git_branches(dir: String) -> Result<Vec<GitBranch>, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::git_ops::git_branches(&dir)).await
}

#[tauri::command]
pub(crate) async fn git_checkout(dir: String, branch: String) -> Result<String, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::git_ops::git_checkout(&dir, &branch)).await
}

/// 推送到已配置 upstream（不带参数，凭据走系统 git 配置）。
#[tauri::command]
pub(crate) async fn git_push(dir: String) -> Result<String, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::git_ops::git_push(&dir)).await
}

#[tauri::command]
pub(crate) async fn git_pull(dir: String) -> Result<String, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::git_ops::git_pull(&dir)).await
}

/// 初始化 Git 仓库（目录不存在时先创建）。
#[tauri::command]
pub(crate) async fn git_init(dir: String) -> Result<String, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::git_ops::git_init(&dir)).await
}

// ---------- SQL 文件扫描/回写 ----------

/// 递归扫描 .sql 文件（上限 500、单文件 1MB、跳过 .git），返回 [{path,text}]。
#[tauri::command]
pub(crate) async fn sql_files_scan(dir: String) -> Result<Vec<SqlFile>, String> {
    let dir = dir_path(dir)?;
    blocking(move || lm_db::sql_files::scan_sql_files(&dir)).await
}

/// 回写编辑后的 .sql 文件：已有文件先备份 `<path>.bak-lmdesk` 再写，
/// 返回已写入路径清单。
#[tauri::command]
pub(crate) async fn sql_files_apply(edits: Vec<SqlFile>) -> Result<Vec<String>, String> {
    blocking(move || lm_db::sql_files::apply_sql_edits(&edits)).await
}
