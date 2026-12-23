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

/// 回收站移动（原子占位/跨卷清单校验隔离删除）在 disk_trash。
#[path = "disk_trash.rs"]
pub mod disk_trash;
pub use disk_trash::trash_local;

#[cfg(test)]
#[path = "disk_tests.rs"]
mod tests;
