//! 磁盘分析：本地并行遍历（Windows 整卷优先 NTFS MFT 直读、失败回退遍历；
//! macOS/Linux 并行遍历 allocated 口径）+ 分类/禁删判定 + 本地回收站删除。
//! SSH 服务器采集在命令层拼只读脚本，解析函数在此复用同一聚合口径。
//!
//! 聚合保留 Top200 最大文件堆与分类增量合计，同时建立紧凑目录
//! 索引（disk_index：每级目录大小/文件数/父子关系），下钻与返回
//! 只查索引一级子项，不再扫磁盘。索引节点有上限，超限明示不完整。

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
    /// 目录为其下文件总数，文件为 1。
    pub file_count: u64,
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
    /// 命令层注册索引后回填，前端下钻凭此查索引；失效需重扫。
    pub index_id: String,
    pub index_nodes: u64,
    pub index_complete: bool,
    /// 索引本体只在后端流转，不序列化给前端。
    #[serde(skip)]
    pub index: Option<Arc<crate::disk_index::DiskIndex>>,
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
        file_count: if is_dir { 0 } else { 1 },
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
    child: HashMap<PathBuf, (u64, u64, u64)>,
    index: Option<crate::disk_index::DiskIndexBuilder>,
    largest: TopN,
    root_files: TopN,
    /// 本地遍历 finish 时可 read_dir+stat 直属文件，不必保留；远程/MFT 要留。
    keep_root_files: bool,
    /// 分类增量累加，键是知识库的 &'static str，不克隆字符串。
    cats: HashMap<&'static str, u64>,
    unread: Vec<String>,
    unread_count: u64,
    scanned: u64,
}

impl Acc {
    pub(crate) fn new(keep_root_files: bool) -> Self {
        Self {
            total_alloc: 0, total_app: 0, child: HashMap::new(), index: None,
            largest: TopN::new(LARGEST_CAP), root_files: TopN::new(ROOT_FILES_CAP),
            keep_root_files, cats: HashMap::new(),
            unread: Vec::new(), unread_count: 0, scanned: 0,
        }
    }

    /// 阶段性 reduce：把一线程的局部聚合合并进全局（P06）。
    /// 合计/分类/直属子目录逐项相加，TopN 逐个过堆顶门槛，
    /// 目录索引走嫁接合并；硬链接去重不在此层（遍历时已用分片
    /// 集合判定，局部聚合里不会有重复 inode 的第二份）。
    fn merge(&mut self, other: Acc) {
        self.total_alloc += other.total_alloc;
        self.total_app += other.total_app;
        self.scanned += other.scanned;
        self.unread_count += other.unread_count;
        for p in other.unread {
            if self.unread.len() < 50 { self.unread.push(p); }
        }
        for (dir, (alloc, app, count)) in other.child {
            let slot = self.child.entry(dir).or_default();
            slot.0 += alloc;
            slot.1 += app;
            slot.2 += count;
        }
        for (cat, v) in other.cats {
            *self.cats.entry(cat).or_default() += v;
        }
        for e in other.largest.iter() { self.largest.push(e.clone()); }
        for e in other.root_files.iter() { self.root_files.push(e.clone()); }
        match (&mut self.index, other.index) {
            (Some(ix), Some(other_ix)) => ix.merge_from(other_ix),
            (slot @ None, other_ix) => *slot = other_ix,
            (_, None) => {}
        }
    }

    pub(crate) fn with_index(root: &Path, keep_root_files: bool) -> Self {
        let mut acc = Self::new(keep_root_files);
        acc.index = Some(crate::disk_index::DiskIndexBuilder::new(root));
        acc
    }

    pub(crate) fn add_dir(&mut self, path: &Path, mtime: i64) {
        if let Some(ix) = &mut self.index { ix.add_dir(path, mtime); }
    }

    /// 喂一个文件。增量累加 + 进目录索引；只有进了 Top 堆才构造 DiskEntry。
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
                    slot.2 += 1;
                } else {
                    direct = true;
                }
            }
        }
        let path_str = path.to_string_lossy();
        let cat = category_of(&path_str).0;
        *self.cats.entry(cat).or_default() += allocated;
        if let Some(ix) = &mut self.index {
            ix.add_file(path, allocated, apparent, mtime, hardlinks, cat);
        }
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
    let index = acc.index.take().map(|b| Arc::new(b.finish()));
    let root_lookup: HashMap<&str, &DiskEntry> = acc.root_files.iter().map(|f| (f.path.as_str(), f)).collect();
    let mut children: Vec<DiskEntry> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            let ft = e.file_type().ok();
            let is_dir = ft.map(|t| t.is_dir()).unwrap_or(false);
            let is_link = ft.map(|t| t.is_symlink()).unwrap_or(false);
            let (alloc, app, count) = if is_dir {
                acc.child.get(&p).copied().unwrap_or((0, 0, 0))
            } else if is_link {
                (0, 0, 0) // 符号链接不跟随，目标大小不算在本目录
            } else if let Some(f) = root_lookup.get(p.to_string_lossy().as_ref()) {
                (f.allocated, f.apparent, 1)
            } else {
                // 本地遍历未保留直属文件（或已被 Top5000 挤出）：现场 stat
                e.metadata().map(|md| (file_alloc(&md).0, md.len(), 1)).unwrap_or((0, 0, 0))
            };
            let mtime = e.metadata().and_then(|m| m.modified()).ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64).unwrap_or(0);
            let mut e = entry(&p, is_dir, alloc, app, mtime, 1);
            e.file_count = index.as_ref()
                .and_then(|ix| ix.file_count_of(&e.path)).unwrap_or(count);
            children.push(e);
        }
    }
    children.sort_by_key(|c| Reverse(c.allocated));
    let largest = std::mem::replace(&mut acc.largest, TopN::new(0)).into_sorted_desc();
    let categories = acc.finish_categories();
    if acc.unread_count > 0 {
        notes.push(format!("{} 个目录无权限未读，未计入合计（提权/完全磁盘访问后重扫）", acc.unread_count));
    }
    if let Some(ix) = &index {
        if !ix.complete {
            notes.push("目录索引节点超上限，下钻可能缺项；缩小扫描根目录重扫可恢复完整".into());
        }
    }
    let (index_nodes, index_complete) = index.as_ref()
        .map(|ix| (ix.node_count() as u64, ix.complete)).unwrap_or((0, false));
    DiskScan {
        root: root.to_string_lossy().to_string(), engine: engine.into(),
        total_allocated: acc.total_alloc, total_apparent: acc.total_app, scanned: acc.scanned,
        elapsed_ms: started.elapsed().as_millis() as u64,
        children, largest, categories,
        unread: acc.unread.into_iter().take(50).collect(),
        unread_count: acc.unread_count, notes, reconcile: None, cancelled,
        index_id: String::new(), index_nodes, index_complete, index,
    }
}

/// 本地扫描：Windows 整卷先试 MFT，其余并行遍历。progress(scanned, bytes)。
///
/// P06 并发结构：每线程持局部 Acc（聚合/分类/TopN/目录索引全在
/// 本地无锁累加），攒满 LOCAL_FLUSH_ENTRIES 条才锁全局做一次
/// reduce；不再每文件争抢同一把 Acc 锁。硬链接去重走 64 分片
/// 集合（仅 nlink>1 的文件触碰），判定在计入局部聚合之前，
/// 跨线程同 inode 只计第一份，合计口径不变。目录队列批量
/// pop/push + Condvar 等待（无 2ms 轮询），子目录一部分留本地
/// 栈减少队列往返。进度回调按 150ms 节流、锁外发送，结束补发
/// 一次终值。
pub fn scan_local(root: &str, cancel: &AtomicBool, progress: &(dyn Fn(u64, u64) + Sync)) -> Result<DiskScan, String> {
    /// 局部聚合阶段性 reduce 的条目阈值（文件+目录）：8 线程时
    /// 局部索引驻留上限约 8×此值个节点，不随整盘规模膨胀。
    const LOCAL_FLUSH_ENTRIES: u64 = 32_768;
    const PROGRESS_THROTTLE_MS: u64 = 150;
    const INODE_SHARDS: usize = 64;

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

    let global = Arc::new(Mutex::new(Acc::with_index(&root_path, false)));
    // 目录队列：dirs 待处理，active = 正在处理或本地栈有活的线程数。
    // 队列空且 active==0 即全部完成，唤醒所有等待者退出。
    struct WorkQueue { dirs: Vec<PathBuf>, active: usize }
    let queue = Arc::new((Mutex::new(WorkQueue { dirs: vec![root_path.clone()], active: 0 }),
        std::sync::Condvar::new()));
    let inode_shards: Arc<Vec<Mutex<HashSet<(u64, u64)>>>> =
        Arc::new((0..INODE_SHARDS).map(|_| Mutex::new(HashSet::new())).collect());
    let scanned = Arc::new(AtomicU64::new(0));
    let bytes = Arc::new(AtomicU64::new(0));
    let last_progress_ms = Arc::new(AtomicU64::new(0));
    let root_dev = dev_of(&root_path);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
    std::thread::scope(|s| {
        for _ in 0..threads {
            let (global, queue, inode_shards, scanned, bytes, last_progress_ms) = (
                global.clone(), queue.clone(), inode_shards.clone(),
                scanned.clone(), bytes.clone(), last_progress_ms.clone());
            let root_path = root_path.clone();
            s.spawn(move || {
                let mut local = Acc::with_index(&root_path, false);
                let mut local_entries: u64 = 0;
                let mut local_stack: Vec<PathBuf> = Vec::new();
                let mut busy = false; // 本线程是否已计入 queue.active
                let mut since_progress_check: u64 = 0;
                'outer: loop {
                    if cancel.load(Ordering::Relaxed) { break; }
                    if local_stack.is_empty() {
                        let (lock, cvar) = &*queue;
                        let mut q = lock.lock().unwrap();
                        if busy {
                            q.active -= 1;
                            busy = false;
                            if q.active == 0 && q.dirs.is_empty() { cvar.notify_all(); }
                        }
                        loop {
                            if cancel.load(Ordering::Relaxed) { break 'outer; }
                            if !q.dirs.is_empty() {
                                // 批量取活：一次锁拿多个目录进本地栈
                                let take = q.dirs.len().min(16);
                                let split = q.dirs.len() - take;
                                local_stack.extend(q.dirs.drain(split..));
                                q.active += 1;
                                busy = true;
                                break;
                            }
                            if q.active == 0 {
                                cvar.notify_all();
                                break 'outer;
                            }
                            // 超时只为复查 cancel，正常靠 notify 唤醒
                            let (guard, _) = cvar.wait_timeout(q,
                                std::time::Duration::from_millis(50)).unwrap();
                            q = guard;
                        }
                    }
                    let dir = local_stack.pop().expect("stack checked non-empty");
                    let rd = match std::fs::read_dir(&dir) {
                        Ok(r) => r,
                        Err(_) => {
                            local.unread_count += 1;
                            if local.unread.len() < 50 {
                                local.unread.push(dir.to_string_lossy().to_string());
                            }
                            continue;
                        }
                    };
                    let mut subdirs: Vec<PathBuf> = Vec::new();
                    for e in rd.flatten() {
                        if cancel.load(Ordering::Relaxed) { break; }
                        let p = e.path();
                        let Ok(ft) = e.file_type() else { continue };
                        if ft.is_symlink() { continue; }
                        if ft.is_dir() {
                            if dev_of(&p) != root_dev && root_dev.is_some() { continue; }
                            let mtime = e.metadata().and_then(|m| m.modified()).ok()
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|d| d.as_secs() as i64).unwrap_or(0);
                            local.add_dir(&p, mtime);
                            local_entries += 1;
                            subdirs.push(p);
                        } else if ft.is_file() {
                            let Ok(md) = e.metadata() else { continue };
                            let (alloc, hardlinks, inode_key) = file_alloc(&md);
                            if hardlinks > 1 {
                                if let Some(k) = inode_key {
                                    let shard = ((k.1.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                                        ^ k.0.wrapping_mul(0xC2B2_AE3D_27D4_EB4F)) >> 58)
                                        as usize % INODE_SHARDS;
                                    if !inode_shards[shard].lock().unwrap().insert(k) {
                                        continue; // 硬链接第二份不计
                                    }
                                }
                            }
                            let mtime = md.modified().ok()
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|d| d.as_secs() as i64).unwrap_or(0);
                            local.add_file(&root_path, &p, alloc, md.len(), mtime, hardlinks);
                            local_entries += 1;
                            scanned.fetch_add(1, Ordering::Relaxed);
                            bytes.fetch_add(alloc, Ordering::Relaxed);
                            since_progress_check += 1;
                            if since_progress_check >= 512 {
                                since_progress_check = 0;
                                let now_ms = started.elapsed().as_millis() as u64;
                                let last = last_progress_ms.load(Ordering::Relaxed);
                                if now_ms.saturating_sub(last) >= PROGRESS_THROTTLE_MS
                                    && last_progress_ms.compare_exchange(last, now_ms,
                                        Ordering::Relaxed, Ordering::Relaxed).is_ok() {
                                    // 锁外发送：此处不持任何锁
                                    progress(scanned.load(Ordering::Relaxed),
                                        bytes.load(Ordering::Relaxed));
                                }
                            }
                        }
                    }
                    // 子目录分发：本地栈不深时留几个自己接着干，
                    // 其余批量入队一次锁 + 一次唤醒。
                    if !subdirs.is_empty() {
                        let keep = if local_stack.len() < 16 {
                            subdirs.len().min(4)
                        } else { 0 };
                        let split = subdirs.len() - keep;
                        let push: Vec<PathBuf> = subdirs.drain(..split).collect();
                        local_stack.extend(subdirs);
                        if !push.is_empty() {
                            let (lock, cvar) = &*queue;
                            lock.lock().unwrap().dirs.extend(push);
                            cvar.notify_all();
                        }
                    }
                    if local_entries >= LOCAL_FLUSH_ENTRIES {
                        local_entries = 0;
                        let done = std::mem::replace(&mut local,
                            Acc::with_index(&root_path, false));
                        global.lock().unwrap().merge(done);
                    }
                }
                if busy {
                    let (lock, cvar) = &*queue;
                    let mut q = lock.lock().unwrap();
                    q.active -= 1;
                    if q.active == 0 { cvar.notify_all(); }
                }
                // 终局 reduce：局部剩余全部并入全局
                global.lock().unwrap().merge(local);
            });
        }
    });
    progress(scanned.load(Ordering::Relaxed), bytes.load(Ordering::Relaxed));
    let acc = Arc::try_unwrap(global).map(|m| m.into_inner().unwrap())
        .unwrap_or_else(|_| Acc::with_index(&root_path, false));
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

/// 远程磁盘增量聚合器（P05）：逐行喂入即聚合，调用方流式读
/// SSH chunk 切行，不再把全部输出攒成大 String。
/// 行格式：类型(f/d)\tallocated\tapparent\tmtime\tpath
pub struct RemoteDiskAggregator {
    root: String,
    root_path: PathBuf,
    acc: Acc,
    child_dirs: HashSet<String>,
}

impl RemoteDiskAggregator {
    pub fn new(root: &str) -> Self {
        let root_path = PathBuf::from(root);
        Self {
            root: root.to_string(),
            acc: Acc::with_index(&root_path, true),
            root_path,
            child_dirs: HashSet::new(),
        }
    }

    /// 喂一行 `kind\talloc\tapparent\tmtime\tpath`（alloc 已是字节）。
    pub fn feed_line(&mut self, line: &str) {
        let mut it = line.splitn(5, '\t');
        let (Some(kind), Some(alloc), Some(app), Some(mtime), Some(path)) =
            (it.next(), it.next(), it.next(), it.next(), it.next()) else { return };
        if kind == "u" {
            self.acc.unread_count += 1;
            if self.acc.unread.len() < 50 { self.acc.unread.push(path.into()); }
            return;
        }
        if kind == "d" {
            let rel = path.trim_start_matches(&self.root).trim_start_matches('/');
            if !rel.is_empty() && !rel.contains('/') {
                self.child_dirs.insert(path.into());
            }
            self.acc.add_dir(Path::new(path),
                mtime.parse::<f64>().map(|v| v as i64).unwrap_or(0));
            return;
        }
        self.acc.add_file(&self.root_path, Path::new(path),
            alloc.parse().unwrap_or(0), app.parse().unwrap_or(0),
            mtime.parse::<f64>().map(|v| v as i64).unwrap_or(0), 1);
    }

    pub fn finish(self, started: std::time::Instant) -> DiskScan {
        let mut scan = finish_remote_children(
            &self.root_path, self.acc, started, self.child_dirs);
        scan.engine = "SSH 流式采集".into();
        scan
    }
}

/// 解析 SSH 远程采集输出并聚合（与本地同口径，增量聚合器的批量入口）。
pub fn aggregate_remote(root: &str, lines: &str, started: std::time::Instant) -> DiskScan {
    let mut agg = RemoteDiskAggregator::new(root);
    for line in lines.lines() {
        agg.feed_line(line);
    }
    agg.finish(started)
}

fn finish_remote_children(root: &Path, mut acc: Acc, started: std::time::Instant, child_dirs: HashSet<String>) -> DiskScan {
    let index = acc.index.take().map(|b| Arc::new(b.finish()));
    // children 直接取索引根目录一级子项（含空目录与全部直属文件，
    // 不再受 Top5000 截断）；无索引时回退旧拼法。
    let children: Vec<DiskEntry> = match index.as_ref()
        .and_then(|ix| ix.view(&root.to_string_lossy()).ok()) {
        Some(view) => view.children,
        None => {
            let mut v: Vec<DiskEntry> = child_dirs.iter().map(|p| {
                let pb = PathBuf::from(p);
                let (alloc, app, count) = acc.child.get(&pb).copied().unwrap_or((0, 0, 0));
                let mut e = entry(&pb, true, alloc, app, 0, 1);
                e.file_count = count;
                e
            }).collect();
            v.extend(std::mem::replace(&mut acc.root_files, TopN::new(0)).into_sorted_desc());
            v.sort_by_key(|c| Reverse(c.allocated));
            v
        }
    };
    let root_files_full = index.as_ref().map(|ix| !ix.complete).unwrap_or(false)
        && acc.root_files.len() >= ROOT_FILES_CAP;
    let largest = std::mem::replace(&mut acc.largest, TopN::new(0)).into_sorted_desc();
    let categories = acc.finish_categories();
    let mut notes = vec!["服务器只读采集（find -xdev），不跨文件系统".to_string()];
    if root_files_full {
        notes.push(format!("根目录直属文件过多且索引不完整，children 可能缺项（合计与分类不受影响）"));
    }
    if let Some(ix) = &index {
        if !ix.complete {
            notes.push("目录索引节点超上限，下钻可能缺项；缩小扫描根目录重扫可恢复完整".into());
        }
    }
    let (index_nodes, index_complete) = index.as_ref()
        .map(|ix| (ix.node_count() as u64, ix.complete)).unwrap_or((0, false));
    if acc.unread_count > 0 { notes.push(format!("{} 个目录无权限未读", acc.unread_count)); }
    DiskScan {
        root: root.to_string_lossy().to_string(), engine: String::new(),
        total_allocated: acc.total_alloc, total_apparent: acc.total_app,
        scanned: acc.scanned, elapsed_ms: started.elapsed().as_millis() as u64,
        children, largest, categories,
        unread: acc.unread.into_iter().take(50).collect(),
        unread_count: acc.unread_count, notes, reconcile: None, cancelled: false,
        index_id: String::new(), index_nodes, index_complete, index,
    }
}

/// 回收站移动（原子占位/跨卷清单校验隔离删除）在 disk_trash。
#[path = "disk_trash.rs"]
pub mod disk_trash;
pub use disk_trash::trash_local;

#[cfg(test)]
#[path = "disk_tests.rs"]
mod tests;
