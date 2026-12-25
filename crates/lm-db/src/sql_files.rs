//! SQL 文件扫描与回写：递归收集目录下 `.sql` 文件供前端编辑，
//! 保存时先备份 `<path>.bak-lmdesk` 再写入。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{DbError, Result};

/// 一个 SQL 文件（扫描结果 / 回写编辑项同形）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlFile {
    pub path: String,
    pub text: String,
}

/// 扫描返回上限。
pub const SQL_SCAN_MAX_FILES: usize = 500;
/// 单文件大小上限（超过跳过，不截断冒充全文）。
pub const SQL_SCAN_MAX_BYTES: u64 = 1024 * 1024;

fn other(msg: impl Into<String>) -> DbError {
    DbError::Other(msg.into())
}

fn is_sql(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("sql"))
        .unwrap_or(false)
}

/// 递归扫描 `dir` 下 `.sql` 文件：跳过 `.git` 目录、不跟随符号链接、
/// 跳过超过 1MB 与非 UTF-8 文件，最多返回 500 个（按路径排序）。
pub fn scan_sql_files(dir: &Path) -> Result<Vec<SqlFile>> {
    if dir.as_os_str().is_empty() {
        return Err(other("扫描目录不能为空"));
    }
    if !dir.is_dir() {
        return Err(other(format!("目录不存在或不是文件夹：{}", dir.display())));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    let mut stack: Vec<PathBuf> = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let read = match std::fs::read_dir(&current) {
            Ok(r) => r,
            Err(e) if current == dir => {
                return Err(other(format!("读取目录「{}」失败：{e}", current.display())));
            }
            Err(_) => continue, // 子目录无权限等跳过，不拖垮整次扫描
        };
        for item in read.flatten() {
            let path = item.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                if path.file_name().and_then(|n| n.to_str()) == Some(".git") {
                    continue;
                }
                stack.push(path);
            } else if meta.is_file() && is_sql(&path) {
                candidates.push(path);
            }
        }
    }
    candidates.sort();
    let mut files = Vec::new();
    for path in candidates {
        if files.len() >= SQL_SCAN_MAX_FILES {
            break;
        }
        match std::fs::metadata(&path) {
            Ok(m) if m.len() > SQL_SCAN_MAX_BYTES => continue,
            Ok(_) => {}
            Err(_) => continue,
        }
        // 非 UTF-8 跳过（编辑器打开也只会乱码），不让单个坏文件拖垮扫描
        if let Ok(text) = std::fs::read_to_string(&path) {
            files.push(SqlFile {
                path: path.to_string_lossy().to_string(),
                text,
            });
        }
    }
    Ok(files)
}

/// 回写编辑后的 SQL 文件：只允许 `.sql` 路径；已有文件先备份为
/// `<path>.bak-lmdesk`（覆盖上一份备份）再写入。返回已写入路径清单。
/// 全部编辑项先校验再动手，避免校验失败时已写一半。
pub fn apply_sql_edits(edits: &[SqlFile]) -> Result<Vec<String>> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for edit in edits {
        let path = Path::new(&edit.path);
        if edit.path.trim().is_empty() || !is_sql(path) {
            return Err(other(format!("只允许回写 .sql 文件：{}", edit.path)));
        }
        if path.is_dir() {
            return Err(other(format!("路径是目录，不能写入：{}", edit.path)));
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() && !parent.is_dir() {
                return Err(other(format!("目标目录不存在：{}", parent.display())));
            }
        }
        if !seen.insert(edit.path.as_str()) {
            return Err(other(format!("同一文件重复编辑：{}", edit.path)));
        }
    }
    let mut applied = Vec::with_capacity(edits.len());
    for edit in edits {
        let path = Path::new(&edit.path);
        if path.exists() {
            let backup = format!("{}.bak-lmdesk", edit.path);
            std::fs::copy(path, &backup)
                .map_err(|e| other(format!("备份「{}」失败，未写入：{e}", edit.path)))?;
        }
        std::fs::write(path, &edit.text)
            .map_err(|e| other(format!("写入「{}」失败：{e}", edit.path)))?;
        applied.push(edit.path.clone());
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lmdb-sqlfiles-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scan_recursive_skips_git_and_oversize() {
        let dir = temp_dir("scan");
        std::fs::create_dir_all(dir.join("tables")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join("tables/users.sql"), "CREATE TABLE users (id INT);").unwrap();
        std::fs::write(dir.join("top.SQL"), "SELECT 1;").unwrap();
        std::fs::write(dir.join("readme.md"), "不是 SQL").unwrap();
        std::fs::write(dir.join(".git/hidden.sql"), "SELECT 'git';").unwrap();
        std::fs::write(
            dir.join("big.sql"),
            vec![b'-'; (SQL_SCAN_MAX_BYTES + 1) as usize],
        )
        .unwrap();

        let files = scan_sql_files(&dir).unwrap();
        let names: Vec<String> = files
            .iter()
            .map(|f| {
                Path::new(&f.path)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        // 按全路径排序：tables/users.sql 在 top.SQL 之前
        assert_eq!(names, vec!["users.sql", "top.SQL"]);
        assert!(files.iter().any(|f| f.text.contains("CREATE TABLE users")));
        assert!(scan_sql_files(&dir.join("nope")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_backs_up_then_writes() {
        let dir = temp_dir("apply");
        let file = dir.join("users.sql");
        std::fs::write(&file, "旧内容").unwrap();
        let applied = apply_sql_edits(&[SqlFile {
            path: file.to_string_lossy().to_string(),
            text: "新内容".into(),
        }])
        .unwrap();
        assert_eq!(applied.len(), 1);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "新内容");
        let backup = format!("{}.bak-lmdesk", file.display());
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "旧内容");

        // 非 .sql 拒绝，且不产生文件
        let txt = dir.join("evil.txt");
        assert!(apply_sql_edits(&[SqlFile {
            path: txt.to_string_lossy().to_string(),
            text: "x".into(),
        }])
        .is_err());
        assert!(!txt.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
