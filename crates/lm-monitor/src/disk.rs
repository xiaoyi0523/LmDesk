//! 磁盘分析：本地并行遍历（Windows 整卷优先 NTFS MFT 直读、失败回退遍历；
//! macOS/Linux 并行遍历 allocated 口径）+ 分类/禁删判定 + 本地回收站删除。
//! SSH 服务器采集在命令层拼只读脚本，解析函数在此复用同一聚合口径。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskEntry {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub allocated: u64,
    pub apparent: u64,
    pub mtime: i64,
    pub category: String,
    pub title: String,
    pub source: String,
    pub level: String,
    pub what: String,
    pub impact: String,
    pub advice: String,
    pub cleanable: bool,
    pub forbidden: bool,
    pub hardlinks: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskReconcile {
    pub df_total: u64,
    pub df_used: u64,
    pub df_avail: u64,
    pub inode_total: u64,
    pub inode_used: u64,
    pub deleted_open_bytes: u64,
    pub deleted_open: Vec<String>,
    pub checked_deleted_open: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskScan {
    pub root: String,
    pub engine: String,
    pub total_allocated: u64,
    pub total_apparent: u64,
    pub scanned: u64,
    pub elapsed_ms: u64,
    pub children: Vec<DiskEntry>,
    pub largest: Vec<DiskEntry>,
    pub categories: Vec<(String, u64)>,
    pub unread: Vec<String>,
    pub unread_count: u64,
    pub notes: Vec<String>,
    pub reconcile: Option<DiskReconcile>,
    pub cancelled: bool,
}

pub fn category_of(path: &str) -> (&'static str, bool, bool) {
    let k = crate::disk_knowledge::identify(path);
    (k.category, k.level == "safe", k.level == "forbidden")
}

pub fn entry(path: &Path, is_dir: bool, allocated: u64, apparent: u64, mtime: i64, hardlinks: u64) -> DiskEntry {
    let s = path.to_string_lossy().to_string();
    let k = crate::disk_knowledge::identify(&s);
    DiskEntry {
        name: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| s.clone()),
        path: s, is_dir, allocated, apparent, mtime,
        category: k.category.into(), title: k.title.into(), source: k.source.into(),
        level: k.level.into(), what: k.what.into(), impact: k.impact.into(), advice: k.advice.into(),
        cleanable: k.level == "safe", forbidden: k.level == "forbidden", hardlinks,
    }
}

struct Acc {
    dir_alloc: HashMap<PathBuf, u64>,
    dir_app: HashMap<PathBuf, u64>,
    files: Vec<DiskEntry>,
    unread: Vec<String>,
    unread_count: u64,
    scanned: u64,
    seen_inodes: HashSet<(u64, u64)>,
}

impl Acc {
    fn add_file(&mut self, root: &Path, e: DiskEntry) {
        let mut dir = Path::new(&e.path).parent().map(|p| p.to_path_buf());
        while let Some(d) = dir {
            *self.dir_alloc.entry(d.clone()).or_default() += e.allocated;
            *self.dir_app.entry(d.clone()).or_default() += e.apparent;
            if d == root { break; }
            dir = d.parent().map(|p| p.to_path_buf());
        }
        self.files.push(e);
    }
}

fn finish(root: &Path, engine: &str, acc: Acc, started: std::time::Instant, cancelled: bool, mut notes: Vec<String>) -> DiskScan {
    let total_allocated = acc.dir_alloc.get(root).copied().unwrap_or(0);
    let total_apparent = acc.dir_app.get(root).copied().unwrap_or(0);
    let mut children: Vec<DiskEntry> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let (alloc, app) = if is_dir {
                (acc.dir_alloc.get(&p).copied().unwrap_or(0), acc.dir_app.get(&p).copied().unwrap_or(0))
            } else {
                acc.files.iter().find(|f| f.path == p.to_string_lossy())
                    .map(|f| (f.allocated, f.apparent)).unwrap_or((0, 0))
            };
            let mtime = e.metadata().and_then(|m| m.modified()).ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64).unwrap_or(0);
            children.push(entry(&p, is_dir, alloc, app, mtime, 1));
        }
    }
    children.sort_by_key(|c| std::cmp::Reverse(c.allocated));
    let mut largest = acc.files.clone();
    largest.sort_by_key(|c| std::cmp::Reverse(c.allocated));
    largest.truncate(200);
    let mut cats: HashMap<String, u64> = HashMap::new();
    for f in &acc.files { *cats.entry(f.category.clone()).or_default() += f.allocated; }
    let mut categories: Vec<(String, u64)> = cats.into_iter().collect();
    categories.sort_by_key(|c| std::cmp::Reverse(c.1));
    if acc.unread_count > 0 {
        notes.push(format!("{} 个目录无权限未读，未计入合计（提权/完全磁盘访问后重扫）", acc.unread_count));
    }
    DiskScan {
        root: root.to_string_lossy().to_string(), engine: engine.into(),
        total_allocated, total_apparent, scanned: acc.scanned,
        elapsed_ms: started.elapsed().as_millis() as u64,
        children, largest, categories,
        unread: acc.unread.into_iter().take(50).collect(),
        unread_count: acc.unread_count, notes, reconcile: None, cancelled,
    }
}

/// 本地扫描：Windows 整卷先试 MFT，其余并行遍历。progress(scanned, bytes)。
pub fn scan_local(root: &str, cancel: &AtomicBool, progress: &(dyn Fn(u64, u64) + Sync)) -> Result<DiskScan, String> {
    let root_path = PathBuf::from(root);
    if !root_path.exists() { return Err(format!("路径不存在：{root}")); }
    let started = std::time::Instant::now();
    #[cfg(windows)]
    {
        if let Some(scan) = crate::disk_mft::try_scan(&root_path, cancel, started) {
            return Ok(scan);
        }
    }
    #[allow(unused_mut)]
    let mut notes = Vec::new();
    #[cfg(target_os = "macos")]
    notes.push("APFS 克隆/快照/purgeable 会让预计释放与实际不同；无完全磁盘访问时部分目录未读".into());
    #[cfg(windows)]
    notes.push("MFT 直读不可用（需管理员且整卷 NTFS），已回退并行遍历".into());
    let acc = Arc::new(Mutex::new(Acc {
        dir_alloc: HashMap::new(), dir_app: HashMap::new(), files: Vec::new(),
        unread: Vec::new(), unread_count: 0, scanned: 0, seen_inodes: HashSet::new(),
    }));
    let queue = Arc::new(Mutex::new(vec![root_path.clone()]));
    let active = Arc::new(AtomicU64::new(1));
    let scanned = Arc::new(AtomicU64::new(0));
    let bytes = Arc::new(AtomicU64::new(0));
    let root_dev = dev_of(&root_path);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
    std::thread::scope(|s| {
        for _ in 0..threads {
            let (acc, queue, active, scanned, bytes) = (acc.clone(), queue.clone(), active.clone(), scanned.clone(), bytes.clone());
            let root_path = root_path.clone();
            s.spawn(move || loop {
                if cancel.load(Ordering::Relaxed) { break; }
                let dir = { queue.lock().unwrap().pop() };
                let Some(dir) = dir else {
                    if active.load(Ordering::Relaxed) == 0 { break; }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    continue;
                };
                let rd = match std::fs::read_dir(&dir) {
                    Ok(r) => r,
                    Err(_) => {
                        let mut a = acc.lock().unwrap();
                        a.unread_count += 1;
                        if a.unread.len() < 50 { a.unread.push(dir.to_string_lossy().to_string()); }
                        active.fetch_sub(1, Ordering::Relaxed);
                        continue;
                    }
                };
                for e in rd.flatten() {
                    if cancel.load(Ordering::Relaxed) { break; }
                    let p = e.path();
                    let Ok(ft) = e.file_type() else { continue };
                    if ft.is_symlink() { continue; }
                    if ft.is_dir() {
                        if dev_of(&p) != root_dev && root_dev.is_some() { continue; }
                        queue.lock().unwrap().push(p);
                        active.fetch_add(1, Ordering::Relaxed);
                    } else if ft.is_file() {
                        let Ok(md) = e.metadata() else { continue };
                        let (alloc, hardlinks, inode_key) = file_alloc(&md);
                        let mut a = acc.lock().unwrap();
                        if hardlinks > 1 {
                            if let Some(k) = inode_key {
                                if !a.seen_inodes.insert(k) { continue; }
                            }
                        }
                        a.scanned += 1;
                        let mtime = md.modified().ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_secs() as i64).unwrap_or(0);
                        a.add_file(&root_path, entry(&p, false, alloc, md.len(), mtime, hardlinks));
                        let n = scanned.fetch_add(1, Ordering::Relaxed);
                        bytes.fetch_add(alloc, Ordering::Relaxed);
                        if n % 2000 == 0 { progress(n, bytes.load(Ordering::Relaxed)); }
                    }
                }
                active.fetch_sub(1, Ordering::Relaxed);
            });
        }
    });
    let acc = Arc::try_unwrap(acc).map(|m| m.into_inner().unwrap())
        .unwrap_or_else(|_| Acc { dir_alloc: HashMap::new(), dir_app: HashMap::new(), files: vec![], unread: vec![], unread_count: 0, scanned: 0, seen_inodes: HashSet::new() });
    Ok(finish(&root_path, if cfg!(windows) { "并行遍历（MFT 回退）" } else { "并行遍历" },
        acc, started, cancel.load(Ordering::Relaxed), notes))
}

#[cfg(unix)]
fn dev_of(p: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| m.dev())
}
#[cfg(not(unix))]
fn dev_of(_p: &Path) -> Option<u64> { None }

#[cfg(unix)]
fn file_alloc(md: &std::fs::Metadata) -> (u64, u64, Option<(u64, u64)>) {
    use std::os::unix::fs::MetadataExt;
    (md.blocks() * 512, md.nlink(), Some((md.dev(), md.ino())))
}
#[cfg(not(unix))]
fn file_alloc(md: &std::fs::Metadata) -> (u64, u64, Option<(u64, u64)>) {
    // Windows 簇取整近似（4K）；MFT 路径有真实 allocated
    (md.len().div_ceil(4096) * 4096, 1, None)
}

/// 解析 SSH 远程采集输出并聚合（与本地同口径）。
/// 行格式：类型(f/d)\tallocated\tapparent\tmtime\tpath
pub fn aggregate_remote(root: &str, lines: &str, started: std::time::Instant) -> DiskScan {
    let root_path = PathBuf::from(root);
    let mut acc = Acc { dir_alloc: HashMap::new(), dir_app: HashMap::new(), files: vec![],
        unread: vec![], unread_count: 0, scanned: 0, seen_inodes: HashSet::new() };
    let mut child_dirs: HashSet<String> = HashSet::new();
    for line in lines.lines() {
        let mut it = line.splitn(5, '\t');
        let (Some(kind), Some(alloc), Some(app), Some(mtime), Some(path)) =
            (it.next(), it.next(), it.next(), it.next(), it.next()) else { continue };
        if kind == "u" { acc.unread_count += 1; if acc.unread.len() < 50 { acc.unread.push(path.into()); } continue; }
        if kind == "d" {
            let rel = path.trim_start_matches(root).trim_start_matches('/');
            if !rel.is_empty() && !rel.contains('/') { child_dirs.insert(path.into()); }
            continue;
        }
        acc.scanned += 1;
        acc.add_file(&root_path, entry(Path::new(path), false,
            alloc.parse().unwrap_or(0), app.parse().unwrap_or(0),
            mtime.parse::<f64>().map(|v| v as i64).unwrap_or(0), 1));
    }
    // children 用聚合结果拼（远程不能 read_dir）
    let mut scan = finish_remote_children(&root_path, acc, started, child_dirs);
    scan.engine = "SSH 流式采集".into();
    scan
}

fn finish_remote_children(root: &Path, acc: Acc, started: std::time::Instant, child_dirs: HashSet<String>) -> DiskScan {
    let mut children: Vec<DiskEntry> = child_dirs.iter().map(|p| {
        let pb = PathBuf::from(p);
        entry(&pb, true, acc.dir_alloc.get(&pb).copied().unwrap_or(0),
            acc.dir_app.get(&pb).copied().unwrap_or(0), 0, 1)
    }).collect();
    for f in &acc.files {
        if Path::new(&f.path).parent() == Some(root) { children.push(f.clone()); }
    }
    children.sort_by_key(|c| std::cmp::Reverse(c.allocated));
    let mut largest = acc.files.clone();
    largest.sort_by_key(|c| std::cmp::Reverse(c.allocated));
    largest.truncate(200);
    let mut cats: HashMap<String, u64> = HashMap::new();
    for f in &acc.files { *cats.entry(f.category.clone()).or_default() += f.allocated; }
    let mut categories: Vec<(String, u64)> = cats.into_iter().collect();
    categories.sort_by_key(|c| std::cmp::Reverse(c.1));
    let mut notes = vec!["服务器只读采集（find -xdev），不跨文件系统".to_string()];
    if acc.unread_count > 0 { notes.push(format!("{} 个目录无权限未读", acc.unread_count)); }
    DiskScan {
        root: root.to_string_lossy().to_string(), engine: String::new(),
        total_allocated: acc.dir_alloc.get(root).copied().unwrap_or(0),
        total_apparent: acc.dir_app.get(root).copied().unwrap_or(0),
        scanned: acc.scanned, elapsed_ms: started.elapsed().as_millis() as u64,
        children, largest, categories,
        unread: acc.unread.into_iter().take(50).collect(),
        unread_count: acc.unread_count, notes, reconcile: None, cancelled: false,
    }
}

/// 本地删除：进回收站（macOS ~/.Trash、Linux XDG Trash、Windows 回收站）。
pub fn trash_local(path: &str) -> Result<(), String> {
    let p = Path::new(path);
    let (_, _, forbidden) = category_of(path);
    if forbidden { return Err(format!("禁删清单内，拒绝删除：{path}")); }
    if !p.exists() { return Err(format!("不存在：{path}")); }
    if p.parent().is_none() { return Err("拒绝删除根路径".into()); }
    #[cfg(target_os = "windows")]
    {
        let script = format!(
            "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile('{}','OnlyErrorDialogs','SendToRecycleBin')",
            path.replace('\'', "''"));
        let script = if p.is_dir() { script.replace("DeleteFile", "DeleteDirectory") } else { script };
        let out = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script])
            .output().map_err(|e| e.to_string())?;
        if out.status.success() { return Ok(()); }
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    #[cfg(not(target_os = "windows"))]
    {
        let home = std::env::var("HOME").map_err(|_| "无 HOME")?;
        let trash = if cfg!(target_os = "macos") {
            PathBuf::from(&home).join(".Trash")
        } else {
            PathBuf::from(&home).join(".local/share/Trash/files")
        };
        std::fs::create_dir_all(&trash).map_err(|e| e.to_string())?;
        let name = p.file_name().ok_or("路径无文件名")?.to_string_lossy().to_string();
        let mut dest = trash.join(&name);
        let mut i = 1;
        while dest.exists() { dest = trash.join(format!("{name}.{i}")); i += 1; }
        if std::fs::rename(p, &dest).is_ok() { return Ok(()); }
        // 跨文件系统：复制后删
        if p.is_dir() { copy_dir(p, &dest)?; std::fs::remove_dir_all(p).map_err(|e| e.to_string()) }
        else { std::fs::copy(p, &dest).map_err(|e| e.to_string())?; std::fs::remove_file(p).map_err(|e| e.to_string()) }
    }
}

#[cfg(not(target_os = "windows"))]
fn copy_dir(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        let (s, d) = (e.path(), dst.join(e.file_name()));
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) { copy_dir(&s, &d)?; }
        else { std::fs::copy(&s, &d).map_err(|e| e.to_string())?; }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_tmp_tree() {
        let dir = std::env::temp_dir().join(format!("lm-disk-test-{}", std::process::id()));
        let sub = dir.join("node_modules/pkg");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("big.bin"), vec![7u8; 100_000]).unwrap();
        std::fs::write(dir.join("a.log"), vec![1u8; 5_000]).unwrap();
        let cancel = AtomicBool::new(false);
        let scan = scan_local(dir.to_str().unwrap(), &cancel, &|_, _| {}).unwrap();
        assert!(scan.total_allocated >= 100_000);
        assert_eq!(scan.children[0].name, "node_modules");
        assert!(scan.categories.iter().any(|(c, _)| c == "构建产物"));
        assert!(category_of("/var/lib/mysql/x.ibd").2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn remote_aggregate() {
        let lines = "d\t0\t0\t0\t/var/log\nd\t0\t0\t0\t/var/lib\nf\t4096\t100\t1700000000\t/var/log/a.log\nf\t8192\t200\t1700000000\t/var/lib/b.bin\nu\t0\t0\t0\t/var/secret\n";
        let scan = aggregate_remote("/var", lines, std::time::Instant::now());
        assert_eq!(scan.total_allocated, 12288);
        assert_eq!(scan.unread_count, 1);
        assert_eq!(scan.children.len(), 2);
    }
}
