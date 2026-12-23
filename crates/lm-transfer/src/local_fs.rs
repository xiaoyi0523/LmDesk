//! 本地目录浏览与文件操作。

use super::*;

// ---------- 本地目录浏览与文件操作 ----------

/// 本地目录中的一个条目（供文件管理界面双栏浏览的本地侧使用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalEntry {
    /// 文件/目录名（不含父路径）。
    pub name: String,
    /// 完整路径（入参目录与 `name` 拼接，不做规范化）。
    pub path: PathBuf,
    /// 是否为目录（符号链接按其指向目标判断；断链为 `false`）。
    pub is_dir: bool,
    /// 文件字节数；目录与断链为 0（不递归统计目录大小）。
    pub size: u64,
    /// 最后修改时间，Unix 秒（1970 年以前为负数）；取不到时为 `None`。
    pub modified: Option<i64>,
}

/// 列出本地目录内容。目录在前，其余按名称不区分大小写排序（同名再按原名）。
///
/// 路径为空或不是目录时返回 `InvalidParams`，不存在/无权限返回 `Io`。
/// 单个条目的元数据取不到时不整体失败：该条目 `size=0`、`modified=None`，
/// `is_dir` 退回按目录项本身类型判断。
pub fn list_local_dir(path: &Path) -> Result<Vec<LocalEntry>> {
    if path.as_os_str().is_empty() {
        return Err(TransferError::InvalidParams("path 不能为空".into()));
    }
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_dir() {
        return Err(TransferError::InvalidParams(format!(
            "不是目录: {}",
            path.display()
        )));
    }
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let entry_path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        // metadata 跟随符号链接：链接到目录时 is_dir=true 以便继续浏览；
        // 断链时退回 symlink_metadata（链接本身的大小/时间）。
        let (is_dir, size, modified) = match std::fs::metadata(&entry_path)
            .or_else(|_| std::fs::symlink_metadata(&entry_path))
        {
            Ok(md) => {
                let modified = md.modified().ok().map(|t| match t.duration_since(std::time::UNIX_EPOCH) {
                    Ok(d) => d.as_secs() as i64,
                    Err(e) => -(e.duration().as_secs() as i64),
                });
                (md.is_dir(), if md.is_file() { md.len() } else { 0 }, modified)
            }
            Err(_) => (
                entry.file_type().map(|t| t.is_dir()).unwrap_or(false),
                0,
                None,
            ),
        };
        entries.push(LocalEntry {
            name,
            path: entry_path,
            is_dir,
            size,
            modified,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

/// 在本地新建一级目录。父目录必须已存在，目标已存在（文件或目录）时报错，
/// 不做递归创建（避免拼写错误时静默建出一串目录）。
pub fn create_local_dir(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() {
        return Err(TransferError::InvalidParams("path 不能为空".into()));
    }
    std::fs::create_dir(path)?;
    Ok(())
}

/// 删除本地文件或空目录（不递归：非空目录报错，由调用方先清空）。
/// 符号链接只删链接本身，不跟随到目标。拒绝删除根目录、`.`、`..`。
pub fn remove_local(path: &Path) -> Result<()> {
    if path.file_name().is_none() {
        return Err(TransferError::InvalidParams(format!(
            "拒绝删除该路径: {}",
            path.display()
        )));
    }
    // symlink_metadata 不跟随链接：链接到目录时删链接而非目标目录。
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata.is_dir() {
        std::fs::remove_dir(path)?;
    } else {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

/// 本地重命名/移动。目标已存在时报错，不静默覆盖；`from == to` 为无操作成功。
/// 跨文件系统移动会由操作系统报错（不做拷贝+删除兜底）。
pub fn rename_local(from: &Path, to: &Path) -> Result<()> {
    if from.as_os_str().is_empty() || to.as_os_str().is_empty() {
        return Err(TransferError::InvalidParams("from/to 不能为空".into()));
    }
    if from == to {
        // 仍校验源存在，避免对不存在路径假报成功。
        std::fs::symlink_metadata(from)?;
        return Ok(());
    }
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(TransferError::InvalidParams(format!(
            "目标已存在: {}",
            to.display()
        )));
    }
    std::fs::rename(from, to)?;
    Ok(())
}


/// 本地复制文件/目录（目录递归）；目标已存在或复制进自身子目录时报错，不覆盖。
pub fn copy_local(from: &Path, to: &Path) -> Result<()> {
    if from.as_os_str().is_empty() || to.as_os_str().is_empty() {
        return Err(TransferError::InvalidParams("from/to 不能为空".into()));
    }
    let meta = std::fs::symlink_metadata(from)?;
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(TransferError::InvalidParams(format!(
            "目标已存在: {}",
            to.display()
        )));
    }
    if meta.is_dir() {
        let from_abs = std::fs::canonicalize(from)?;
        if let Ok(parent_abs) = to.parent().map(std::fs::canonicalize).transpose() {
            if let Some(parent_abs) = parent_abs {
                let to_abs = parent_abs.join(to.file_name().unwrap_or_default());
                if to_abs.starts_with(&from_abs) {
                    return Err(TransferError::InvalidParams(
                        "不能把目录复制到自身内部".into(),
                    ));
                }
            }
        }
        std::fs::create_dir(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_local(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else if meta.file_type().is_symlink() {
        #[cfg(unix)]
        {
            let target = std::fs::read_link(from)?;
            std::os::unix::fs::symlink(target, to)?;
            Ok(())
        }
        #[cfg(windows)]
        {
            // Windows 按目标类型重建链接；无建链权限（未开开发者模式）时
            // 回退复制目标内容，保证复制本身可用
            let target = std::fs::read_link(from)?;
            let target_abs = if target.is_absolute() {
                target.clone()
            } else {
                from.parent().map(|p| p.join(&target)).unwrap_or_else(|| target.clone())
            };
            let linked = if target_abs.is_dir() {
                std::os::windows::fs::symlink_dir(&target, to)
            } else {
                std::os::windows::fs::symlink_file(&target, to)
            };
            match linked {
                Ok(()) => Ok(()),
                Err(_) => {
                    std::fs::copy(from, to)?;
                    Ok(())
                }
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            std::fs::copy(from, to)?;
            Ok(())
        }
    } else {
        std::fs::copy(from, to)?;
        Ok(())
    }
}

/// 本地新建空文件；已存在报错不覆盖。
pub fn create_local_file(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() {
        return Err(TransferError::InvalidParams("path 不能为空".into()));
    }
    std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    Ok(())
}

/// 递归删除本地文件/目录（符号链接只删链接）。拒绝根目录/`.`/`..`。
pub fn remove_local_recursive(path: &Path) -> Result<()> {
    if path.file_name().is_none() {
        return Err(TransferError::InvalidParams(format!(
            "拒绝删除该路径: {}",
            path.display()
        )));
    }
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path)?;
    } else {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

/// 本地改权限（Unix chmod，mode 如 0o755；recursive 时目录递归）。
/// 非 Unix 平台按所有者写位映射只读属性。
pub fn chmod_local(path: &Path, mode: u32, recursive: bool) -> Result<()> {
    if mode > 0o7777 {
        return Err(TransferError::InvalidParams(format!("权限值无效: {mode:o}")));
    }
    let meta = std::fs::symlink_metadata(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !meta.file_type().is_symlink() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
        }
    }
    #[cfg(not(unix))]
    {
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_readonly(mode & 0o200 == 0);
        std::fs::set_permissions(path, perms)?;
    }
    if recursive && meta.is_dir() {
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            chmod_local(&entry.path(), mode, true)?;
        }
    }
    Ok(())
}

/// 本地压缩为同目录 `<name>.tar.gz`。目标已存在时报错不覆盖。返回 tar 路径。
pub fn compress_local(path: &Path) -> Result<PathBuf> {
    compress_local_with_format(path, ArchiveFormat::TarGz, None)
}
