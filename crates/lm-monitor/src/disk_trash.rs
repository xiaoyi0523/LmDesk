//! 本地回收站删除：同卷原子 rename；跨卷复制校验后按已验证
//! 身份清单隔离删除（R12），并发写入检测到变化立即留源。
use super::category_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// 本地删除：进回收站（macOS ~/.Trash、Linux XDG Trash、Windows 回收站）。
/// 符号链接只移链接本身、永不跟随目标（断链也可删）；禁删清单先行拦截。
pub fn trash_local(path: &str) -> Result<(), String> {
    let p = Path::new(path);
    if category_of(path).2 { return Err(format!("禁删清单内，拒绝删除：{path}")); }
    if p.file_name().is_none() { return Err(format!("拒绝删除根路径或无文件名的路径：{path}")); }
    // symlink_metadata：断链也存在；is_dir 只对真实目录为真，链接走删链接
    let md = std::fs::symlink_metadata(p).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound { format!("不存在：{path}") }
        else { format!("无法读取 {path}：{e}") }
    })?;
    trash_platform(p, &md)
}

#[cfg(windows)]
fn trash_platform(p: &Path, md: &std::fs::Metadata) -> Result<(), String> {
    let path = p.to_string_lossy();
    let method = if md.is_dir() { "DeleteDirectory" } else { "DeleteFile" };
    let script = format!(
        "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::{method}('{}','OnlyErrorDialogs','SendToRecycleBin')",
        path.replace('\'', "''"));
    let out = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script])
        .output().map_err(|e| e.to_string())?;
    if out.status.success() { return Ok(()); }
    Err(String::from_utf8_lossy(&out.stderr).to_string())
}

#[cfg(unix)]
fn trash_platform(p: &Path, md: &std::fs::Metadata) -> Result<(), String> {
    let home = std::env::var("HOME").map_err(|_| "无 HOME".to_string())?;
    let (trash, info) = if cfg!(target_os = "macos") {
        (PathBuf::from(&home).join(".Trash"), None)
    } else {
        let base = PathBuf::from(&home).join(".local/share/Trash");
        (base.join("files"), Some(base.join("info")))
    };
    move_to_trash(p, md, &trash, info.as_deref(), false)
}

#[cfg(not(any(windows, unix)))]
fn trash_platform(_p: &Path, _md: &std::fs::Metadata) -> Result<(), String> {
    Err("当前平台不支持移入回收站".into())
}

// ---------- 回收站移动（Unix）：原子占位 + 跨盘复制校验 ----------
//
// 安全顺序：先在回收站原子占位目标名（create_new/mkdir，杜绝 exists
// 检查与落位之间的竞态覆盖），同盘直接 rename 到占位上；只有 rename
// 报 EXDEV（跨文件系统）才走复制，且复制先进回收站内的暂存名、逐文件
// 哈希校验+整树复核通过后才 rename 落位；删源走 R12 清单隔离
// 删除（源同卷改名隔离、逐项复核身份、只删清单内未变条目），
// 并发写入被发现即留源。删源前失败清暂存与占位、源原样保留。
// 复制永不跟随符号链接（链接按链接重建并核对目标），特殊文件
// （管道/套接字/设备）直接拒绝，避免 fs::copy 读管道阻塞或丢数据。

#[cfg(unix)]
pub(crate) fn move_to_trash(p: &Path, md: &std::fs::Metadata, trash: &Path, info_dir: Option<&Path>, force_cross_device: bool) -> Result<(), String> {
    // 词法预检（建目录前）：回收站不能在待删目录里、待删物不能已在回收站里
    let trash_abs = std::path::absolute(trash).unwrap_or_else(|_| trash.to_path_buf());
    let src_abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    if src_abs == trash_abs || src_abs.starts_with(&trash_abs) {
        return Err(format!("已在回收站内，拒绝重复移入：{}", p.display()));
    }
    if md.is_dir() && trash_abs.starts_with(&src_abs) {
        return Err(format!("回收站位于待删目录内，拒绝删除：{}", p.display()));
    }
    std::fs::create_dir_all(trash).map_err(|e| format!("无法创建回收站目录 {}：{e}", trash.display()))?;
    if let Some(info) = info_dir {
        std::fs::create_dir_all(info).map_err(|e| format!("无法创建回收站 info 目录 {}：{e}", info.display()))?;
    }
    // 规范路径复检（挡 HOME 等路径含符号链接时词法比较漏判）
    let trash_canon = trash.canonicalize().unwrap_or_else(|_| trash_abs.clone());
    let loc = location_canon(p);
    if loc == trash_canon || loc.starts_with(&trash_canon) {
        return Err(format!("已在回收站内，拒绝重复移入：{}", p.display()));
    }
    if md.is_dir() {
        let src_canon = p.canonicalize().unwrap_or_else(|_| loc.clone());
        if trash_canon.starts_with(&src_canon) {
            return Err(format!("回收站位于待删目录内，拒绝删除：{}", p.display()));
        }
    }
    let name = p.file_name().ok_or("路径无文件名")?;
    let (dest, info_path) = reserve_dest(trash, name, md.is_dir(), info_dir, p)?;
    if !force_cross_device {
        match std::fs::rename(p, &dest) {
            Ok(()) => {
                sync_dir(trash);
                if let Some(parent) = p.parent() { sync_dir(parent); }
                return Ok(());
            }
            // EXDEV=18（Linux/macOS 一致）：跨文件系统，转复制校验路径
            Err(e) if e.raw_os_error() == Some(18) => {}
            Err(e) => {
                cleanup_reservation(&dest, md.is_dir(), &info_path);
                return Err(format!("移入回收站失败（未做复制删除，源文件保留）：{e}"));
            }
        }
    }
    // 跨文件系统（R12）：复制到暂存名并生成已验证身份清单 ->
    // 落位回收站 -> 源同卷隔离改名 -> 按清单复核 -> 只删清单内
    // 身份未变的条目。复制早期完成的文件之后被改、目录新增文件，
    // 都会在隔离复核时被发现并留源，绝不整树 remove_tree 盲删。
    let staging = unique_staging(trash);
    let (manifest, staged) = match copy_tree_verified(p, &staging) {
        Ok((_stats, manifest)) => {
            let staged = std::fs::rename(&staging, &dest)
                .map_err(|e| format!("复制校验通过但落位回收站失败：{e}"));
            (manifest, staged)
        }
        Err(e) => (Vec::new(), Err(e)),
    };
    if let Err(e) = staged {
        let cleanup = remove_tree(&staging);
        cleanup_reservation(&dest, md.is_dir(), &info_path);
        return Err(match cleanup {
            Ok(()) => format!("{e}；源文件保留，未删除"),
            Err(ce) => format!("{e}；源文件保留，暂存副本清理失败请手动删除 {}：{ce}", staging.display()),
        });
    }
    sync_dir(trash);
    // 隔离：同卷原子改名到不可预测的隔离名。改名后按原路径的
    // 新写入落到新文件上、不进隔离树；无法隔离（父目录不可写等）
    // 就拒绝删源，宁可回收站与源各一份也不冒并发丢失风险。
    let quarantine = match quarantine_source(p, md.is_dir()) {
        Ok(q) => q,
        Err(e) => return Err(format!(
            "已完整复制到回收站 {}，但无法隔离源 {}（{e}），为防并发写入丢失未删除源，请核对后手动处理",
            dest.display(), p.display())),
    };
    match delete_manifest_tree(&quarantine, &manifest) {
        Ok(()) => {
            if let Some(parent) = p.parent() { sync_dir(parent); }
            Ok(())
        }
        Err(failure) => {
            // 尝试把剩余源恢复回原路径（原路径已被新文件占用则不覆盖）
            let restored = std::fs::symlink_metadata(p).is_err()
                && std::fs::rename(&quarantine, p).is_ok();
            if !failure.deleted_any && restored {
                // 一条未删且源已恢复：清掉回收站副本，整单中止
                let _ = remove_tree(&dest);
                if let Some(info) = &info_path { let _ = std::fs::remove_file(info); }
                Err(format!("源在复制后发生变化，已中止移入回收站并恢复源，未删除任何内容：{}",
                    failure.message))
            } else if restored {
                Err(format!("已复制到回收站 {}，删除源中途发现变化已停止：已删部分在回收站，剩余源已恢复到 {}：{}",
                    dest.display(), p.display(), failure.message))
            } else {
                Err(format!("已复制到回收站 {}，但源在复制后发生变化，未继续删除（剩余源在隔离路径 {}，原路径 {}）：{}",
                    dest.display(), quarantine.display(), p.display(), failure.message))
            }
        }
    }
}

/// 把源同卷原子改名到父目录下的隔离名（占位 create_new/mkdir
/// 防覆盖，名字带 pid+序号+纳秒不可预测）。
#[cfg(unix)]
pub(crate) fn quarantine_source(p: &Path, is_dir: bool) -> Result<PathBuf, String> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = match p.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "item".into());
    for _ in 0..100 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos()).unwrap_or(0);
        let cand = parent.join(format!(".{name}.lmdesk-trash-{}-{}-{nanos:x}",
            std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        let reserved = if is_dir {
            std::fs::create_dir(&cand)
        } else {
            std::fs::OpenOptions::new().write(true).create_new(true)
                .open(&cand).map(|_| ())
        };
        match reserved {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("无法创建隔离占位 {}：{e}", cand.display())),
        }
        match std::fs::rename(p, &cand) {
            Ok(()) => { sync_dir(&parent); return Ok(cand); }
            Err(e) => {
                cleanup_reservation(&cand, is_dir, &None);
                return Err(format!("隔离改名失败：{e}"));
            }
        }
    }
    Err("隔离名冲突过多".into())
}

/// 待删物自身位置的规范路径（父目录规范化+文件名，不解析最后一截链接）。
#[cfg(unix)]
fn location_canon(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    match (abs.parent(), abs.file_name()) {
        (Some(parent), Some(name)) => parent.canonicalize().map(|c| c.join(name)).unwrap_or(abs),
        _ => abs,
    }
}

/// 原子占位目标名：目录用 mkdir、文件/链接用 create_new 占位文件，
/// 同名已存在就换 .1/.2…；Linux 同时以 create_new 写 .trashinfo
/// （无 info 文件的条目在回收站管理器里无法还原），任一冲突都换名重试。
#[cfg(unix)]
fn reserve_dest(trash: &Path, name: &std::ffi::OsStr, is_dir: bool, info_dir: Option<&Path>, src: &Path)
    -> Result<(PathBuf, Option<PathBuf>), String>
{
    for i in 0..10_000u32 {
        let cand: std::ffi::OsString = if i == 0 { name.to_os_string() }
            else { format!("{}.{i}", name.to_string_lossy()).into() };
        let dest = trash.join(&cand);
        let reserved = if is_dir {
            std::fs::create_dir(&dest)
        } else {
            std::fs::OpenOptions::new().write(true).create_new(true).open(&dest).map(|_| ())
        };
        match reserved {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("无法在回收站占位 {}：{e}", dest.display())),
        }
        if let Some(info) = info_dir {
            match write_trashinfo(info, &cand, src) {
                Ok(info_path) => return Ok((dest, Some(info_path))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    cleanup_reservation(&dest, is_dir, &None);
                    continue;
                }
                Err(e) => {
                    cleanup_reservation(&dest, is_dir, &None);
                    return Err(format!("无法写回收站 info 文件：{e}"));
                }
            }
        }
        return Ok((dest, None));
    }
    Err("回收站内同名文件过多，无法占位".into())
}

#[cfg(unix)]
fn cleanup_reservation(dest: &Path, is_dir: bool, info_path: &Option<PathBuf>) {
    if is_dir { let _ = std::fs::remove_dir(dest); } else { let _ = std::fs::remove_file(dest); }
    if let Some(info) = info_path { let _ = std::fs::remove_file(info); }
}

#[cfg(unix)]
fn unique_staging(trash: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    loop {
        let cand = trash.join(format!(".lmdesk-partial-{}-{}",
            std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        if std::fs::symlink_metadata(&cand).is_err() { return cand; }
    }
}

#[cfg(unix)]
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CopyStats { pub files: u64, pub dirs: u64, pub links: u64, pub bytes: u64 }

/// 已验证身份清单条目（R12）：复制时记录每个条目的相对路径、
/// 类型、dev/ino、大小、mtime/ctime、权限、链接目标与文件哈希。
/// 删源前对隔离树逐项复核，任一变化/新增/消失都中止留源。
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryKind { File, Dir, Link }
#[cfg(unix)]
#[derive(Debug, Clone)]
pub(crate) struct ManifestEntry {
    pub rel: PathBuf,
    pub kind: EntryKind,
    pub dev: u64,
    pub ino: u64,
    pub len: u64,
    pub mtime: (i64, i64),
    pub ctime: (i64, i64),
    pub mode: u32,
    pub link_target: Option<PathBuf>,
    pub hash: Option<(u64, u64)>,
}
#[cfg(unix)]
fn manifest_entry(rel: PathBuf, kind: EntryKind, md: &std::fs::Metadata,
    link_target: Option<PathBuf>, hash: Option<(u64, u64)>) -> ManifestEntry {
    use std::os::unix::fs::MetadataExt;
    ManifestEntry { rel, kind, dev: md.dev(), ino: md.ino(), len: md.len(),
        mtime: (md.mtime(), md.mtime_nsec()),
        ctime: (md.ctime(), md.ctime_nsec()), mode: md.mode(),
        link_target, hash }
}

#[cfg(unix)]
enum CopyJob {
    Copy(PathBuf, PathBuf, PathBuf),
    /// 子项复制完后再设目录权限并登记清单（目录 mtime 以此刻为准，
    /// 之后新增/删除子项都会改变它，隔离复核能发现）
    FinishDir(PathBuf, PathBuf, PathBuf),
}

/// 迭代复制整棵树（不递归、深目录不爆栈）并校验：逐文件哈希、
/// 链接目标核对、整树计数复核、硬链接关系保留、稀疏洞不写实。
/// 返回统计 + 身份清单；任一失败 Err，调用方清暂存、留源。
#[cfg(unix)]
pub(crate) fn copy_tree_verified(src: &Path, dst: &Path)
    -> Result<(CopyStats, Vec<ManifestEntry>), String> {
    use std::os::unix::fs::{symlink, MetadataExt};
    let mut stats = CopyStats::default();
    let mut manifest: Vec<ManifestEntry> = Vec::new();
    // 硬链接：同一 (dev,ino) 只复制一份，其余在副本内建硬链接
    let mut hardlinks: std::collections::HashMap<(u64, u64), (PathBuf, (u64, u64))> =
        std::collections::HashMap::new();
    let mut stack = vec![CopyJob::Copy(
        src.to_path_buf(), dst.to_path_buf(), PathBuf::new())];
    while let Some(job) = stack.pop() {
        match job {
            CopyJob::FinishDir(s, d, rel) => {
                let md = std::fs::symlink_metadata(&s)
                    .map_err(|e| format!("读取目录 {} 失败：{e}", s.display()))?;
                std::fs::set_permissions(&d, md.permissions())
                    .map_err(|e| format!("设置目录权限 {} 失败：{e}", d.display()))?;
                sync_dir(&d);
                manifest.push(manifest_entry(rel, EntryKind::Dir, &md, None, None));
            }
            CopyJob::Copy(s, d, rel) => {
                let md = std::fs::symlink_metadata(&s)
                    .map_err(|e| format!("读取 {} 失败：{e}", s.display()))?;
                let ft = md.file_type();
                if ft.is_symlink() {
                    let target = std::fs::read_link(&s)
                        .map_err(|e| format!("读取链接 {} 失败：{e}", s.display()))?;
                    symlink(&target, &d)
                        .map_err(|e| format!("重建链接 {} 失败：{e}", d.display()))?;
                    let back = std::fs::read_link(&d)
                        .map_err(|e| format!("复核链接 {} 失败：{e}", d.display()))?;
                    if back != target {
                        return Err(format!("链接复核不一致：{}", s.display()));
                    }
                    stats.links += 1;
                    manifest.push(manifest_entry(rel, EntryKind::Link, &md,
                        Some(target), None));
                } else if ft.is_dir() {
                    std::fs::create_dir(&d)
                        .map_err(|e| format!("创建目录 {} 失败：{e}", d.display()))?;
                    stats.dirs += 1;
                    stack.push(CopyJob::FinishDir(s.clone(), d.clone(), rel.clone()));
                    let rd = std::fs::read_dir(&s)
                        .map_err(|e| format!("读取目录 {} 失败：{e}", s.display()))?;
                    for e in rd {
                        let e = e.map_err(|e| format!("读取目录 {} 失败：{e}", s.display()))?;
                        stack.push(CopyJob::Copy(e.path(), d.join(e.file_name()),
                            rel.join(e.file_name())));
                    }
                } else if ft.is_file() {
                    let key = (md.dev(), md.ino());
                    if md.nlink() > 1 {
                        if let Some((first_dest, hash)) = hardlinks.get(&key) {
                            std::fs::hard_link(first_dest, &d).map_err(|e|
                                format!("重建硬链接 {} 失败：{e}", d.display()))?;
                            stats.files += 1;
                            stats.bytes += md.len();
                            manifest.push(manifest_entry(rel, EntryKind::File,
                                &md, None, Some(*hash)));
                            continue;
                        }
                    }
                    let (len, hash, file_md) = copy_file_verified(&s, &d, &md)?;
                    if md.nlink() > 1 {
                        hardlinks.insert(key, (d.clone(), hash));
                    }
                    stats.bytes += len;
                    stats.files += 1;
                    manifest.push(manifest_entry(rel, EntryKind::File,
                        &file_md, None, Some(hash)));
                } else {
                    return Err(format!(
                        "含特殊文件（管道/套接字/设备），拒绝跨文件系统复制以免阻塞或丢数据：{}", s.display()));
                }
            }
        }
    }
    let counted = count_tree(dst)?;
    if counted != stats {
        return Err(format!("复制后整树复核不一致：源统计 {stats:?}，副本统计 {counted:?}"));
    }
    Ok((stats, manifest))
}

#[cfg(unix)]
fn count_tree(root: &Path) -> Result<CopyStats, String> {
    let mut stats = CopyStats::default();
    let mut stack = vec![root.to_path_buf()];
    while let Some(p) = stack.pop() {
        let md = std::fs::symlink_metadata(&p)
            .map_err(|e| format!("复核读取 {} 失败：{e}", p.display()))?;
        let ft = md.file_type();
        if ft.is_symlink() {
            stats.links += 1;
        } else if ft.is_dir() {
            stats.dirs += 1;
            let rd = std::fs::read_dir(&p)
                .map_err(|e| format!("复核读取目录 {} 失败：{e}", p.display()))?;
            for e in rd {
                stack.push(e.map_err(|e| e.to_string())?.path());
            }
        } else if ft.is_file() {
            stats.files += 1;
            stats.bytes += md.len();
        } else {
            return Err(format!("副本含特殊文件：{}", p.display()));
        }
    }
    Ok(stats)
}

/// 对隔离树逐项复核身份清单：条目集合必须完全一致（新增/消失
/// 都中止），每项 dev/ino/大小/mtime/ctime/权限/链接目标/文件
/// 哈希必须未变。根条目 ctime 因隔离改名必然变化，跳过该项。
#[cfg(unix)]
pub(crate) fn verify_source_manifest(root: &Path,
    manifest: &[ManifestEntry]) -> Result<(), String> {
    let mut current: std::collections::HashMap<PathBuf, (EntryKind, std::fs::Metadata, Option<PathBuf>)> =
        std::collections::HashMap::new();
    let mut stack = vec![(root.to_path_buf(), PathBuf::new())];
    while let Some((path, rel)) = stack.pop() {
        let md = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("复核读取 {} 失败：{e}", path.display()))?;
        let ft = md.file_type();
        let (kind, target) = if ft.is_symlink() {
            (EntryKind::Link, Some(std::fs::read_link(&path)
                .map_err(|e| format!("复核读取链接 {} 失败：{e}", path.display()))?))
        } else if ft.is_dir() {
            let rd = std::fs::read_dir(&path)
                .map_err(|e| format!("复核读取目录 {} 失败：{e}", path.display()))?;
            for e in rd {
                let e = e.map_err(|e| format!("复核读取目录 {} 失败：{e}", path.display()))?;
                stack.push((e.path(), rel.join(e.file_name())));
            }
            (EntryKind::Dir, None)
        } else if ft.is_file() {
            (EntryKind::File, None)
        } else {
            return Err(format!("源中出现特殊文件，中止删除：{}", path.display()));
        };
        current.insert(rel, (kind, md, target));
    }
    if current.len() != manifest.len() {
        let known: std::collections::HashSet<&PathBuf> =
            manifest.iter().map(|e| &e.rel).collect();
        if let Some(extra) = current.keys().find(|rel| !known.contains(rel)) {
            return Err(format!("源在复制后新增了文件 {}，中止删除",
                root.join(extra).display()));
        }
        return Err("源在复制后有条目消失，中止删除".into());
    }
    for entry in manifest {
        let Some((kind, md, target)) = current.get(&entry.rel) else {
            return Err(format!("源条目 {} 已消失，中止删除",
                root.join(&entry.rel).display()));
        };
        let now = manifest_entry(entry.rel.clone(), *kind, md,
            target.clone(), None);
        let is_root = entry.rel.as_os_str().is_empty();
        let changed = now.kind != entry.kind || now.dev != entry.dev
            || now.ino != entry.ino || now.mode != entry.mode
            || now.mtime != entry.mtime
            || (!is_root && now.ctime != entry.ctime)
            || (entry.kind != EntryKind::Dir && now.len != entry.len)
            || now.link_target != entry.link_target;
        if changed {
            return Err(format!("源条目 {} 在复制后发生变化，中止删除",
                root.join(&entry.rel).display()));
        }
        if entry.kind == EntryKind::File {
            if let Some((fnv, hash)) = entry.hash {
                verify_file_hash(&root.join(&entry.rel), entry.len, fnv, hash)
                    .map_err(|_| format!(
                        "源文件 {} 内容在复制后发生变化，中止删除",
                        root.join(&entry.rel).display()))?;
            }
        }
    }
    Ok(())
}

/// 按清单删除隔离树：先全量复核，再逐项（深到浅）删前复查身份
/// 只删清单内条目；目录用 remove_dir（非空即失败留源），绝不
/// remove_dir_all 盲删。失败带 deleted_any 供调用方决定恢复口径。
#[cfg(unix)]
#[derive(Debug)]
pub(crate) struct DeleteFailure { pub message: String, pub deleted_any: bool }
#[cfg(unix)]
pub(crate) fn delete_manifest_tree(quarantine: &Path,
    manifest: &[ManifestEntry]) -> Result<(), DeleteFailure> {
    verify_source_manifest(quarantine, manifest)
        .map_err(|message| DeleteFailure { message, deleted_any: false })?;
    if quarantine.is_dir() { make_dirs_writable(quarantine); }
    let mut entries: Vec<&ManifestEntry> = manifest.iter().collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.rel.components().count()));
    let mut deleted_any = false;
    for entry in entries {
        // 根条目 rel 为空：join("") 会带尾斜杠，symlink_metadata
        // 对链接尾斜杠会跟随目标，必须用隔离路径本身
        let path = if entry.rel.as_os_str().is_empty() {
            quarantine.to_path_buf()
        } else { quarantine.join(&entry.rel) };
        // 删前最后一刻复查身份（目录权限刚被补写，跳过 mode/ctime）
        let md = std::fs::symlink_metadata(&path).map_err(|e| DeleteFailure {
            message: format!("删除前读取 {} 失败：{e}", path.display()),
            deleted_any })?;
        let now = manifest_entry(entry.rel.clone(), entry.kind, &md,
            if entry.kind == EntryKind::Link {
                std::fs::read_link(&path).ok()
            } else { None }, None);
        let is_root = entry.rel.as_os_str().is_empty();
        let changed = now.dev != entry.dev || now.ino != entry.ino
            || (entry.kind == EntryKind::File
                && (now.len != entry.len || now.mtime != entry.mtime
                    || (!is_root && now.ctime != entry.ctime)))
            || (entry.kind == EntryKind::Link
                && now.link_target != entry.link_target);
        if changed {
            return Err(DeleteFailure { deleted_any, message: format!(
                "源条目 {} 在删除前发生变化，已停止删除", path.display()) });
        }
        let removed = if entry.kind == EntryKind::Dir {
            std::fs::remove_dir(&path)
        } else {
            std::fs::remove_file(&path)
        };
        removed.map_err(|e| DeleteFailure { deleted_any, message: format!(
            "删除 {} 失败（可能有新文件写入）：{e}", path.display()) })?;
        deleted_any = true;
    }
    Ok(())
}

/// 流式复制单文件：边拷边算双哈希（全零块 seek 跳过保稀疏），
/// 落盘 sync 后重读副本比对，并复查源身份未在复制期间变化。
/// 返回 (长度, 哈希, 打开时源文件身份)。
#[cfg(unix)]
pub(crate) fn copy_file_verified(src: &Path, dst: &Path,
    src_md: &std::fs::Metadata)
    -> Result<(u64, (u64, u64), std::fs::Metadata), String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::unix::fs::MetadataExt;
    let mut input = std::fs::File::open(src)
        .map_err(|e| format!("打开 {} 失败：{e}", src.display()))?;
    let opened_md = input.metadata()
        .map_err(|e| format!("读取 {} 失败：{e}", src.display()))?;
    if opened_md.dev() != src_md.dev() || opened_md.ino() != src_md.ino() {
        return Err(format!("源文件在打开前已被替换：{}", src.display()));
    }
    let mut output = std::fs::OpenOptions::new().write(true).create_new(true).open(dst)
        .map_err(|e| format!("创建副本 {} 失败：{e}", dst.display()))?;
    let mut buf = vec![0u8; 256 * 1024];
    let (mut len, mut fnv, mut hasher) = (0u64, 0xcbf2_9ce4_8422_2325u64, std::collections::hash_map::DefaultHasher::new());
    loop {
        let n = input.read(&mut buf).map_err(|e| format!("读取 {} 失败：{e}", src.display()))?;
        if n == 0 { break; }
        if buf[..n].iter().all(|&b| b == 0) {
            output.seek(SeekFrom::Current(n as i64))
                .map_err(|e| format!("写入副本 {} 失败：{e}", dst.display()))?;
        } else {
            output.write_all(&buf[..n]).map_err(|e| format!("写入副本 {} 失败：{e}", dst.display()))?;
        }
        len += n as u64;
        fnv = fnv1a(fnv, &buf[..n]);
        std::hash::Hasher::write(&mut hasher, &buf[..n]);
    }
    output.set_len(len).map_err(|e| format!("副本定长 {} 失败：{e}", dst.display()))?;
    output.sync_all().map_err(|e| format!("副本落盘 {} 失败：{e}", dst.display()))?;
    drop(output);
    std::fs::set_permissions(dst, src_md.permissions())
        .map_err(|e| format!("设置副本权限 {} 失败：{e}", dst.display()))?;
    if len != opened_md.len() {
        return Err(format!("源文件在复制期间大小变化：{}", src.display()));
    }
    let hash = std::hash::Hasher::finish(&hasher);
    verify_file_hash(dst, len, fnv, hash)?;
    let after = std::fs::symlink_metadata(src)
        .map_err(|e| format!("复查源文件 {} 失败：{e}", src.display()))?;
    if after.dev() != opened_md.dev() || after.ino() != opened_md.ino()
        || after.len() != opened_md.len()
        || after.mtime() != opened_md.mtime()
        || after.mtime_nsec() != opened_md.mtime_nsec()
        || after.ctime() != opened_md.ctime()
        || after.ctime_nsec() != opened_md.ctime_nsec() {
        return Err(format!("源文件在复制期间发生变化：{}", src.display()));
    }
    Ok((len, (fnv, hash), opened_md))
}

#[cfg(unix)]
pub(crate) fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(unix)]
pub(crate) fn verify_file_hash(path: &Path, len: u64, fnv: u64, hash: u64) -> Result<(), String> {
    use std::io::Read;
    let mut input = std::fs::File::open(path)
        .map_err(|e| format!("复核打开副本 {} 失败：{e}", path.display()))?;
    let mut buf = vec![0u8; 256 * 1024];
    let (mut got_len, mut got_fnv, mut hasher) = (0u64, 0xcbf2_9ce4_8422_2325u64, std::collections::hash_map::DefaultHasher::new());
    loop {
        let n = input.read(&mut buf).map_err(|e| format!("复核读取副本 {} 失败：{e}", path.display()))?;
        if n == 0 { break; }
        got_len += n as u64;
        got_fnv = fnv1a(got_fnv, &buf[..n]);
        std::hash::Hasher::write(&mut hasher, &buf[..n]);
    }
    if got_len != len || got_fnv != fnv || std::hash::Hasher::finish(&hasher) != hash {
        return Err(format!("副本完整性校验失败（长度或哈希不一致）：{}", path.display()));
    }
    Ok(())
}

/// 删除整棵树（不跟随链接）：只读目录先补 owner 写权限再删；
/// 不存在视为已删。用于删源与清暂存副本。
#[cfg(unix)]
fn remove_tree(path: &Path) -> std::io::Result<()> {
    let md = match std::fs::symlink_metadata(path) {
        Ok(md) => md,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if md.is_dir() {
        make_dirs_writable(path);
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

#[cfg(unix)]
fn make_dirs_writable(root: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(md) = std::fs::symlink_metadata(&dir) {
            let mode = md.permissions().mode();
            if mode & 0o700 != 0o700 {
                let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode | 0o700));
            }
        }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) { stack.push(e.path()); }
            }
        }
    }
}

#[cfg(unix)]
fn sync_dir(dir: &Path) {
    if let Ok(f) = std::fs::File::open(dir) { let _ = f.sync_all(); }
}

/// XDG Trash info：Path 为百分号编码的绝对路径，DeletionDate 为
/// ISO8601（此处用 UTC，本 crate 无时区依赖；日期仅供管理器展示）。
#[cfg(unix)]
fn write_trashinfo(info_dir: &Path, dest_name: &std::ffi::OsStr, src: &Path) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let mut info_name = dest_name.to_os_string();
    info_name.push(".trashinfo");
    let info_path = info_dir.join(info_name);
    let abs = std::path::absolute(src).unwrap_or_else(|_| src.to_path_buf());
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64).unwrap_or(0);
    let body = format!("[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode_path(&abs), format_utc(secs));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&info_path)?;
    f.write_all(body.as_bytes())?;
    f.sync_all()?;
    Ok(info_path)
}

#[cfg(unix)]
pub(crate) fn percent_encode_path(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::new();
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'~' | b'-') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(unix)]
pub(crate) fn format_utc(secs: i64) -> String {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // civil-from-days（Howard Hinnant 算法）
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        rem / 3600, (rem % 3600) / 60, rem % 60)
}

