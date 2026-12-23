//! 磁盘分析：本地并行遍历（Windows 整卷优先 NTFS MFT 直读、失败回退遍历；
//! macOS/Linux 并行遍历 allocated 口径）+ 分类/禁删判定 + 本地回收站删除。
//! SSH 服务器采集在命令层拼只读脚本，解析函数在此复用同一聚合口径。
//!
//! 聚合是流式的：不驻留全部文件。最大文件用固定容量 Top200 最小堆、
//! 根目录直属文件用 Top5000 堆、分类与目录合计只做增量累加，且目录
//! 合计只保留根目录总量与根目录直属子目录（children 展示所需），
//! 不再为每个祖先目录建表。扫整盘数百万文件时内存与文件数无关
//! （硬链接去重集合只收 nlink>1 的 inode、遍历队列只装待扫目录）。

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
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

/// 最大文件保留数（largest 展示上限）。
pub(crate) const LARGEST_CAP: usize = 200;
/// 根目录直属文件保留数（远程/MFT 无 read_dir 时拼 children 用）。
const ROOT_FILES_CAP: usize = 5000;

/// 按 (allocated, apparent, path) 排序的条目，path 做决胜键保证结果确定。
struct Ranked(DiskEntry);
impl PartialEq for Ranked {
    fn eq(&self, other: &Self) -> bool { self.cmp(other) == std::cmp::Ordering::Equal }
}
impl Eq for Ranked {}
impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(other)) }
}
impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.0.allocated, self.0.apparent, &self.0.path)
            .cmp(&(other.0.allocated, other.0.apparent, &other.0.path))
    }
}

/// 固定容量 TopN 最小堆：堆顶是已保留里最小的，新文件只有比它大才
/// 换入（O(log N)），其余直接丢弃、连 DiskEntry 都不构造。
struct TopN {
    cap: usize,
    heap: BinaryHeap<Reverse<Ranked>>,
}
impl TopN {
    fn new(cap: usize) -> Self { Self { cap, heap: BinaryHeap::with_capacity(cap + 1) } }
    fn len(&self) -> usize { self.heap.len() }
    fn qualifies(&self, allocated: u64, apparent: u64, path: &str) -> bool {
        if self.heap.len() < self.cap { return true; }
        match self.heap.peek() {
            Some(Reverse(min)) => (allocated, apparent, path) > (min.0.allocated, min.0.apparent, min.0.path.as_str()),
            None => true,
        }
    }
    fn push(&mut self, e: DiskEntry) {
        if self.heap.len() < self.cap {
            self.heap.push(Reverse(Ranked(e)));
        } else if self.qualifies(e.allocated, e.apparent, &e.path) {
            self.heap.pop();
            self.heap.push(Reverse(Ranked(e)));
        }
    }
    fn iter(&self) -> impl Iterator<Item = &DiskEntry> { self.heap.iter().map(|r| &r.0.0) }
    fn into_sorted_desc(self) -> Vec<DiskEntry> {
        let mut v: Vec<DiskEntry> = self.heap.into_iter().map(|r| r.0.0).collect();
        v.sort_by(|a, b| (b.allocated, b.apparent, &b.path).cmp(&(a.allocated, a.apparent, &a.path)));
        v
    }
}

/// 流式聚合器：本地遍历、SSH 远程、Windows MFT 三条路共用。
pub(crate) struct Acc {
    total_alloc: u64,
    total_app: u64,
    /// 根目录直属子目录合计（allocated, apparent），只此一层。
    child: HashMap<PathBuf, (u64, u64)>,
    largest: TopN,
    root_files: TopN,
    /// 本地遍历 finish 时可 read_dir+stat 直属文件，不必保留；远程/MFT 要留。
    keep_root_files: bool,
    /// 分类增量累加，键是知识库的 &'static str，不克隆字符串。
    cats: HashMap<&'static str, u64>,
    unread: Vec<String>,
    unread_count: u64,
    scanned: u64,
    seen_inodes: HashSet<(u64, u64)>,
}

impl Acc {
    pub(crate) fn new(keep_root_files: bool) -> Self {
        Self {
            total_alloc: 0, total_app: 0, child: HashMap::new(),
            largest: TopN::new(LARGEST_CAP), root_files: TopN::new(ROOT_FILES_CAP),
            keep_root_files, cats: HashMap::new(),
            unread: Vec::new(), unread_count: 0, scanned: 0, seen_inodes: HashSet::new(),
        }
    }

    /// 喂一个文件。只做增量累加；只有进了 Top 堆才构造 DiskEntry。
    pub(crate) fn add_file(&mut self, root: &Path, path: &Path, allocated: u64, apparent: u64, mtime: i64, hardlinks: u64) {
        self.scanned += 1;
        let mut direct = false;
        if let Ok(rel) = path.strip_prefix(root) {
            self.total_alloc += allocated;
            self.total_app += apparent;
            let mut comps = rel.components();
            if let Some(std::path::Component::Normal(first)) = comps.next() {
                if comps.next().is_some() {
                    let slot = self.child.entry(root.join(first)).or_default();
                    slot.0 += allocated;
                    slot.1 += apparent;
                } else {
                    direct = true;
                }
            }
        }
        let path_str = path.to_string_lossy();
        *self.cats.entry(category_of(&path_str).0).or_default() += allocated;
        let want_largest = self.largest.qualifies(allocated, apparent, &path_str);
        let want_root = direct && self.keep_root_files && self.root_files.qualifies(allocated, apparent, &path_str);
        if want_largest || want_root {
            let e = entry(path, false, allocated, apparent, mtime, hardlinks);
            if want_largest { self.largest.push(e.clone()); }
            if want_root { self.root_files.push(e); }
        }
    }

    fn finish_categories(&mut self) -> Vec<(String, u64)> {
        let mut categories: Vec<(String, u64)> =
            std::mem::take(&mut self.cats).into_iter().map(|(c, v)| (c.to_string(), v)).collect();
        categories.sort_by_key(|c| Reverse(c.1));
        categories
    }
}

pub(crate) fn finish(root: &Path, engine: &str, mut acc: Acc, started: std::time::Instant, cancelled: bool, mut notes: Vec<String>) -> DiskScan {
    let root_lookup: HashMap<&str, &DiskEntry> = acc.root_files.iter().map(|f| (f.path.as_str(), f)).collect();
    let mut children: Vec<DiskEntry> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            let ft = e.file_type().ok();
            let is_dir = ft.map(|t| t.is_dir()).unwrap_or(false);
            let is_link = ft.map(|t| t.is_symlink()).unwrap_or(false);
            let (alloc, app) = if is_dir {
                acc.child.get(&p).copied().unwrap_or((0, 0))
            } else if is_link {
                (0, 0) // 符号链接不跟随，目标大小不算在本目录
            } else if let Some(f) = root_lookup.get(p.to_string_lossy().as_ref()) {
                (f.allocated, f.apparent)
            } else {
                // 本地遍历未保留直属文件（或已被 Top5000 挤出）：现场 stat
                e.metadata().map(|md| (file_alloc(&md).0, md.len())).unwrap_or((0, 0))
            };
            let mtime = e.metadata().and_then(|m| m.modified()).ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64).unwrap_or(0);
            children.push(entry(&p, is_dir, alloc, app, mtime, 1));
        }
    }
    children.sort_by_key(|c| Reverse(c.allocated));
    let largest = std::mem::replace(&mut acc.largest, TopN::new(0)).into_sorted_desc();
    let categories = acc.finish_categories();
    if acc.unread_count > 0 {
        notes.push(format!("{} 个目录无权限未读，未计入合计（提权/完全磁盘访问后重扫）", acc.unread_count));
    }
    DiskScan {
        root: root.to_string_lossy().to_string(), engine: engine.into(),
        total_allocated: acc.total_alloc, total_apparent: acc.total_app, scanned: acc.scanned,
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
    let acc = Arc::new(Mutex::new(Acc::new(false)));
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
                        let mtime = md.modified().ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_secs() as i64).unwrap_or(0);
                        a.add_file(&root_path, &p, alloc, md.len(), mtime, hardlinks);
                        let n = scanned.fetch_add(1, Ordering::Relaxed);
                        bytes.fetch_add(alloc, Ordering::Relaxed);
                        if n % 2000 == 0 { progress(n, bytes.load(Ordering::Relaxed)); }
                    }
                }
                active.fetch_sub(1, Ordering::Relaxed);
            });
        }
    });
    let acc = Arc::try_unwrap(acc).map(|m| m.into_inner().unwrap()).unwrap_or_else(|_| Acc::new(false));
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
    let mut acc = Acc::new(true);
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
        acc.add_file(&root_path, Path::new(path),
            alloc.parse().unwrap_or(0), app.parse().unwrap_or(0),
            mtime.parse::<f64>().map(|v| v as i64).unwrap_or(0), 1);
    }
    // children 用聚合结果拼（远程不能 read_dir）
    let mut scan = finish_remote_children(&root_path, acc, started, child_dirs);
    scan.engine = "SSH 流式采集".into();
    scan
}

fn finish_remote_children(root: &Path, mut acc: Acc, started: std::time::Instant, child_dirs: HashSet<String>) -> DiskScan {
    let mut children: Vec<DiskEntry> = child_dirs.iter().map(|p| {
        let pb = PathBuf::from(p);
        let (alloc, app) = acc.child.get(&pb).copied().unwrap_or((0, 0));
        entry(&pb, true, alloc, app, 0, 1)
    }).collect();
    let root_files_full = acc.root_files.len() >= ROOT_FILES_CAP;
    children.extend(std::mem::replace(&mut acc.root_files, TopN::new(0)).into_sorted_desc());
    children.sort_by_key(|c| Reverse(c.allocated));
    let largest = std::mem::replace(&mut acc.largest, TopN::new(0)).into_sorted_desc();
    let categories = acc.finish_categories();
    let mut notes = vec!["服务器只读采集（find -xdev），不跨文件系统".to_string()];
    if root_files_full {
        notes.push(format!("根目录直属文件过多，children 仅保留最大的 {ROOT_FILES_CAP} 个（合计与分类不受影响）"));
    }
    if acc.unread_count > 0 { notes.push(format!("{} 个目录无权限未读", acc.unread_count)); }
    DiskScan {
        root: root.to_string_lossy().to_string(), engine: String::new(),
        total_allocated: acc.total_alloc, total_apparent: acc.total_app,
        scanned: acc.scanned, elapsed_ms: started.elapsed().as_millis() as u64,
        children, largest, categories,
        unread: acc.unread.into_iter().take(50).collect(),
        unread_count: acc.unread_count, notes, reconcile: None, cancelled: false,
    }
}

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
// 哈希校验+整树复核通过后才 rename 落位、最后才删源。任何一步在删源
// 前失败都清掉暂存与占位、源原样保留；删源阶段失败则完整副本已在
// 回收站，报错带副本路径，不回滚删除副本（源可能已部分删除）。
// 复制永不跟随符号链接（链接按链接重建并核对目标），特殊文件
// （管道/套接字/设备）直接拒绝，避免 fs::copy 读管道阻塞或丢数据。

#[cfg(unix)]
fn move_to_trash(p: &Path, md: &std::fs::Metadata, trash: &Path, info_dir: Option<&Path>, force_cross_device: bool) -> Result<(), String> {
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
    // 跨文件系统：复制到暂存名 -> 校验 -> 落位 -> 删源
    let staging = unique_staging(trash);
    let staged = copy_tree_verified(p, &staging)
        .and_then(|_| std::fs::rename(&staging, &dest)
            .map_err(|e| format!("复制校验通过但落位回收站失败：{e}")));
    if let Err(e) = staged {
        let cleanup = remove_tree(&staging);
        cleanup_reservation(&dest, md.is_dir(), &info_path);
        return Err(match cleanup {
            Ok(()) => format!("{e}；源文件保留，未删除"),
            Err(ce) => format!("{e}；源文件保留，暂存副本清理失败请手动删除 {}：{ce}", staging.display()),
        });
    }
    sync_dir(trash);
    match remove_tree(p) {
        Ok(()) => {
            if let Some(parent) = p.parent() { sync_dir(parent); }
            Ok(())
        }
        Err(e) => Err(format!(
            "已完整复制到回收站 {}，但删除源失败，源可能残留请核对后再手动处理：{e}", dest.display())),
    }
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
struct CopyStats { files: u64, dirs: u64, links: u64, bytes: u64 }

#[cfg(unix)]
enum CopyJob {
    Copy(PathBuf, PathBuf),
    /// 子项复制完后再设目录权限（只读目录先设会写不进去）
    FinishDir(PathBuf, PathBuf),
}

/// 迭代复制整棵树（不递归、深目录不爆栈）并校验：逐文件哈希、
/// 链接目标核对、整树计数复核。任一失败返回 Err，调用方清暂存、留源。
#[cfg(unix)]
fn copy_tree_verified(src: &Path, dst: &Path) -> Result<CopyStats, String> {
    use std::os::unix::fs::symlink;
    let mut stats = CopyStats::default();
    let mut stack = vec![CopyJob::Copy(src.to_path_buf(), dst.to_path_buf())];
    while let Some(job) = stack.pop() {
        match job {
            CopyJob::FinishDir(s, d) => {
                let md = std::fs::symlink_metadata(&s)
                    .map_err(|e| format!("读取目录 {} 失败：{e}", s.display()))?;
                std::fs::set_permissions(&d, md.permissions())
                    .map_err(|e| format!("设置目录权限 {} 失败：{e}", d.display()))?;
                sync_dir(&d);
            }
            CopyJob::Copy(s, d) => {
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
                } else if ft.is_dir() {
                    std::fs::create_dir(&d)
                        .map_err(|e| format!("创建目录 {} 失败：{e}", d.display()))?;
                    stats.dirs += 1;
                    stack.push(CopyJob::FinishDir(s.clone(), d.clone()));
                    let rd = std::fs::read_dir(&s)
                        .map_err(|e| format!("读取目录 {} 失败：{e}", s.display()))?;
                    for e in rd {
                        let e = e.map_err(|e| format!("读取目录 {} 失败：{e}", s.display()))?;
                        stack.push(CopyJob::Copy(e.path(), d.join(e.file_name())));
                    }
                } else if ft.is_file() {
                    stats.bytes += copy_file_verified(&s, &d, &md)?;
                    stats.files += 1;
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
    Ok(stats)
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

/// 流式复制单文件：边拷边算双哈希，落盘 sync 后重读副本比对，
/// 并复查源大小/mtime 未在复制期间变化；权限随源。
#[cfg(unix)]
fn copy_file_verified(src: &Path, dst: &Path, src_md: &std::fs::Metadata) -> Result<u64, String> {
    use std::io::{Read, Write};
    let mut input = std::fs::File::open(src)
        .map_err(|e| format!("打开 {} 失败：{e}", src.display()))?;
    let mut output = std::fs::OpenOptions::new().write(true).create_new(true).open(dst)
        .map_err(|e| format!("创建副本 {} 失败：{e}", dst.display()))?;
    let mut buf = vec![0u8; 256 * 1024];
    let (mut len, mut fnv, mut hasher) = (0u64, 0xcbf2_9ce4_8422_2325u64, std::collections::hash_map::DefaultHasher::new());
    loop {
        let n = input.read(&mut buf).map_err(|e| format!("读取 {} 失败：{e}", src.display()))?;
        if n == 0 { break; }
        output.write_all(&buf[..n]).map_err(|e| format!("写入副本 {} 失败：{e}", dst.display()))?;
        len += n as u64;
        fnv = fnv1a(fnv, &buf[..n]);
        std::hash::Hasher::write(&mut hasher, &buf[..n]);
    }
    output.sync_all().map_err(|e| format!("副本落盘 {} 失败：{e}", dst.display()))?;
    drop(output);
    std::fs::set_permissions(dst, src_md.permissions())
        .map_err(|e| format!("设置副本权限 {} 失败：{e}", dst.display()))?;
    if len != src_md.len() {
        return Err(format!("源文件在复制期间大小变化：{}", src.display()));
    }
    verify_file_hash(dst, len, fnv, std::hash::Hasher::finish(&hasher))?;
    let after = std::fs::symlink_metadata(src)
        .map_err(|e| format!("复查源文件 {} 失败：{e}", src.display()))?;
    if after.len() != src_md.len() || after.modified().ok() != src_md.modified().ok() {
        return Err(format!("源文件在复制期间发生变化：{}", src.display()));
    }
    Ok(len)
}

#[cfg(unix)]
fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(unix)]
fn verify_file_hash(path: &Path, len: u64, fnv: u64, hash: u64) -> Result<(), String> {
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
fn percent_encode_path(p: &Path) -> String {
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
fn format_utc(secs: i64) -> String {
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

#[cfg(test)]
#[path = "disk_tests.rs"]
mod tests;
