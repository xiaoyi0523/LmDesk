//! AI 文件变更账本（审计三·1）：写/删/复制覆盖前快照原内容到受管目录，
//! 撤销校验当前哈希（用户再改则冲突不覆盖），支持 redo。单文件/总量上限，
//! 超限返回 Err 由调用方在写入前告知不可撤销（args.allow_irreversible 确认）。
//!
//! A01/A02/A03/A18 修复要点：
//! - 恢复前预检备份存在/类型/哈希，先在目标同目录建 staging 并验证，
//!   再 rename 交换（当前→保留、staging→目标），失败回滚，当前文件原样不变。
//! - revert 与 redo 都做 CAS：revert 当前须等于 after，redo 当前须等于
//!   before（含 absent）；当前状态备份失败一律报错中止，不忽略。
//! - entry_type 明确区分 regular/directory/symlink/absent，链接目标单独
//!   存 link_target，绝不按备份正文前缀猜类型。旧账本无 entry_type 时按
//!   existed/is_dir 推导，其余按普通文件恢复——旧链接记录与正文以 link:
//!   开头的普通文件无法区分，宁可按普通文件恢复也不误转链接。
//! - hash 流式分块（保持 fnv_hex 结果不变）、遍历有界、snapshot 总量预留。
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const LEDGER_FILE_CAP: u64 = 16 * 1024 * 1024;
pub const LEDGER_TOTAL_CAP: u64 = 256 * 1024 * 1024;
/// 遍历有界上限（A18）：深度与条数，防链接环/超大目录拖死账本操作。
const MAX_DEPTH: usize = 32;
const MAX_ENTRIES: usize = 100_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub id: String,
    pub path: String,
    pub existed: bool,
    pub is_dir: bool,
    /// regular|directory|symlink|absent；空串=旧账本（按 existed/is_dir 推导）。
    #[serde(default)] pub entry_type: String,
    /// entry_type=symlink 时的链接目标（与文件正文分开存，A03）。
    #[serde(default)] pub link_target: String,
    #[serde(default)] pub mode: Option<u32>,
    #[serde(default)] pub mtime_ms: i64,
    pub before_hash: String,
    #[serde(default)] pub after_hash: String,
    #[serde(default)] pub backup: String,
    #[serde(default)] pub redo_backup: String,
    /// redo 目标状态的类型/链接目标/期望哈希（A02）；空=旧账本。
    #[serde(default)] pub redo_entry_type: String,
    #[serde(default)] pub redo_link_target: String,
    #[serde(default)] pub redo_hash: String,
    pub created_at: i64,
    #[serde(default)] pub state: String, // applied|reverted
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind { Regular, Directory, Symlink, Absent }
impl Kind {
    fn as_str(self) -> &'static str {
        match self { Kind::Regular => "regular", Kind::Directory => "directory",
            Kind::Symlink => "symlink", Kind::Absent => "absent" }
    }
    fn parse(s: &str) -> Option<Kind> {
        match s { "regular" => Some(Kind::Regular), "directory" => Some(Kind::Directory),
            "symlink" => Some(Kind::Symlink), "absent" => Some(Kind::Absent), _ => None }
    }
}
impl LedgerEntry {
    /// before 状态类型；旧账本无 entry_type 时推导（绝不看正文前缀，A03）。
    fn before_kind(&self) -> Kind {
        Kind::parse(&self.entry_type).unwrap_or(if !self.existed { Kind::Absent }
            else if self.is_dir { Kind::Directory } else { Kind::Regular })
    }
    /// redo 目标类型；旧账本按 redo_backup/after_hash 推导，无从判断则 Err。
    fn redo_kind(&self) -> Result<Kind, String> {
        if let Some(k) = Kind::parse(&self.redo_entry_type) { return Ok(k); }
        if self.redo_backup.is_empty() {
            // 旧账本：after 为 absent 说明 redo 是重做删除；其余无备份不可靠。
            if self.after_hash == "absent" { return Ok(Kind::Absent); }
            return Err("该变更无 redo 备份（撤销时当前状态超限未备份）".into());
        }
        // 旧 redo 备份：目录即 directory，其余 regular（不按 link: 前缀猜）。
        Ok(if Path::new(&self.redo_backup).is_dir() { Kind::Directory } else { Kind::Regular })
    }
    fn redo_expected_hash(&self) -> &str {
        if !self.redo_hash.is_empty() { &self.redo_hash } else { &self.after_hash }
    }
}

thread_local! { static LEDGER_OVERRIDE: std::cell::RefCell<Option<PathBuf>> =
    const { std::cell::RefCell::new(None) }; }
pub fn set_ledger_dir_override(dir: Option<PathBuf>) {
    LEDGER_OVERRIDE.with(|c| *c.borrow_mut() = dir);
}
pub fn ledger_dir() -> PathBuf {
    if let Some(d) = LEDGER_OVERRIDE.with(|c| c.borrow().clone()) { return d; }
    if let Ok(d) = std::env::var("LMDESK_AI_LEDGER_DIR") { return PathBuf::from(d); }
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".lmdesk").join("ai-file-ledger")
}
pub fn hash_bytes(data: &[u8]) -> String { lm_core::guard::fnv_hex(data) }
fn now_ms() -> i64 { std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }
fn unique_suffix() -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!("{}-{}-{}", std::process::id(), now_ms(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst))
}

/// 流式文件哈希（A18）：分块正向算 h、再分块倒读算 h2，
/// 结果与 hash_bytes(整文件) 完全一致，旧账本哈希可继续比对。
fn hash_file_streaming(path: &Path) -> Result<String, String> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    const P: u64 = 0x100_0000_01b3;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        for b in &buf[..n] { h ^= u64::from(*b); h = h.wrapping_mul(P); }
    }
    let mut h2 = h ^ 0x9e37_79b9_7f4a_7c15;
    let mut remaining = len;
    while remaining > 0 {
        let chunk = remaining.min(buf.len() as u64);
        f.seek(SeekFrom::Start(remaining - chunk)).map_err(|e| e.to_string())?;
        f.read_exact(&mut buf[..chunk as usize]).map_err(|e| e.to_string())?;
        for b in buf[..chunk as usize].iter().rev() {
            h2 ^= u64::from(*b); h2 = h2.wrapping_mul(P);
        }
        remaining -= chunk;
    }
    Ok(format!("{h:016x}{h2:016x}"))
}

/// 有界目录总量（A18）：迭代遍历，深度/条数封顶，超总量上限提前返回。
fn dir_total(dir: &Path) -> u64 {
    let mut total: u64 = 0;
    let mut seen = 0usize;
    let mut stack: Vec<(PathBuf, usize)> = vec![(dir.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES { return total.max(LEDGER_TOTAL_CAP + 1); }
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if depth < MAX_DEPTH { stack.push((e.path(), depth + 1)); }
            } else {
                total = total.saturating_add(m.len());
                if total > LEDGER_TOTAL_CAP { return total; }
            }
        }
    }
    total
}
/// 有界估算路径占用（文件=len，目录=子树文件总和封顶，链接=目标长度）。
fn estimate_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if meta.file_type().is_symlink() {
        return std::fs::read_link(path).map(|t| t.as_os_str().len() as u64).unwrap_or(0);
    }
    if !meta.is_dir() { return meta.len(); }
    let mut total: u64 = 0;
    let mut seen = 0usize;
    let mut stack: Vec<(PathBuf, usize)> = vec![(path.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES { return LEDGER_FILE_CAP + 1; }
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() && !e.path().is_symlink() {
                if depth < MAX_DEPTH { stack.push((e.path(), depth + 1)); }
                else { return LEDGER_FILE_CAP + 1; }
            } else if !e.path().is_symlink() {
                total = total.saturating_add(m.len());
                if total > LEDGER_FILE_CAP { return total; }
            }
        }
    }
    total
}

fn make_symlink(target: &Path, link: &Path) -> Result<(), String> {
    #[cfg(unix)] std::os::unix::fs::symlink(target, link).map_err(|e| e.to_string())?;
    #[cfg(windows)] std::os::windows::fs::symlink_file(target, link).map_err(|e| e.to_string())?;
    #[cfg(not(any(unix, windows)))] return Err("当前平台不支持符号链接恢复".into());
    Ok(())
}
fn remove_tree(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        std::fs::remove_dir_all(path).map_err(|e| e.to_string())
    } else {
        std::fs::remove_file(path).map_err(|e| e.to_string())
    }
}

/// 有界复制树（A18）：深度/条数/字节预算；符号链接复制为链接本身不跟随。
fn copy_tree_capped(from: &Path, to: &Path, budget: &mut u64) -> Result<(), String> {
    fn inner(from: &Path, to: &Path, budget: &mut u64, depth: usize,
        seen: &mut usize) -> Result<(), String> {
        if depth > MAX_DEPTH { return Err("快照目录深度超过上限".into()); }
        *seen += 1;
        if *seen > MAX_ENTRIES { return Err("快照条数超过上限".into()); }
        let meta = std::fs::symlink_metadata(from).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            let target = std::fs::read_link(from).map_err(|e| e.to_string())?;
            if let Some(p) = to.parent() { std::fs::create_dir_all(p).map_err(|e| e.to_string())?; }
            return make_symlink(&target, to);
        }
        if meta.is_dir() {
            std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
            for e in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
                inner(&e.path(), &to.join(e.file_name()), budget, depth + 1, seen)?;
            }
            Ok(())
        } else {
            if meta.len() > *budget { return Err("快照超过上限".into()); }
            *budget -= meta.len();
            if let Some(p) = to.parent() { std::fs::create_dir_all(p).map_err(|e| e.to_string())?; }
            std::fs::copy(from, to).map_err(|e| e.to_string())?;
            Ok(())
        }
    }
    inner(from, to, budget, 0, &mut 0)
}

fn kind_of(path: &Path) -> Kind {
    match std::fs::symlink_metadata(path) {
        Err(_) => Kind::Absent,
        Ok(m) if m.file_type().is_symlink() => Kind::Symlink,
        Ok(m) if m.is_dir() => Kind::Directory,
        Ok(_) => Kind::Regular,
    }
}

/// 目录/文件/链接哈希。目录包含每个条目的相对路径+类型标记，
/// 空目录也计入（A03）；遍历有界（A18），文件流式哈希。
fn tree_hash(path: &Path) -> String {
    match kind_of(path) {
        Kind::Absent => "absent".into(),
        Kind::Symlink => {
            let target = std::fs::read_link(path).map(|p| p.display().to_string()).unwrap_or_default();
            hash_bytes(format!("link:{target}").as_bytes())
        }
        Kind::Regular => hash_file_streaming(path).unwrap_or_else(|_| "unreadable".into()),
        Kind::Directory => {
            let mut parts: Vec<String> = Vec::new();
            let mut seen = 0usize;
            collect_hash_parts(path, path, 0, &mut seen, &mut parts, true);
            parts.sort();
            hash_bytes(parts.join("|").as_bytes())
        }
    }
}
fn collect_hash_parts(root: &Path, dir: &Path, depth: usize, seen: &mut usize,
    parts: &mut Vec<String>, include_dirs: bool) {
    if depth > MAX_DEPTH { parts.push(format!("{}:oversized-depth",
        dir.strip_prefix(root).unwrap_or(dir).display())); return; }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        *seen += 1;
        if *seen > MAX_ENTRIES { parts.push("oversized-entries".into()); return; }
        let p = e.path();
        let rel = p.strip_prefix(root).unwrap_or(&p).display().to_string();
        match kind_of(&p) {
            Kind::Directory => {
                if include_dirs { parts.push(format!("{rel}:dir")); }
                collect_hash_parts(root, &p, depth + 1, seen, parts, include_dirs);
            }
            Kind::Absent => parts.push(format!("{rel}:absent")),
            _ => parts.push(format!("{rel}:{}", tree_hash(&p))),
        }
    }
}
/// 旧版目录哈希（不记目录条目），仅用于兼容旧账本的目录哈希比对。
fn legacy_dir_hash(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    collect_hash_parts(path, path, 0, &mut 0, &mut parts, false);
    parts.sort();
    hash_bytes(parts.join("|").as_bytes())
}
/// 当前路径是否与期望哈希一致（含 absent、旧目录哈希兼容）。
fn hash_matches(path: &Path, expected: &str) -> bool {
    if expected == "absent" { return kind_of(path) == Kind::Absent; }
    if tree_hash(path) == expected { return true; }
    kind_of(path) == Kind::Directory && legacy_dir_hash(path) == expected
}

/// rename 交换事务（A01）：staging（None=目标应 absent）换入 target。
/// 当前先 rename 到同目录保留位，staging rename 到目标并验证期望哈希；
/// 任一步失败回滚保留位，当前数据原样不变。成功后删保留位。
fn swap_into(staging: Option<PathBuf>, target: &Path, expected_hash: &str) -> Result<(), String> {
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    if staging.is_some() && !parent.is_dir() {
        std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
    }
    let retained = parent.join(format!(".lmdesk-ledger-retain-{}", unique_suffix()));
    let had_current = std::fs::symlink_metadata(target).is_ok();
    if had_current {
        if let Err(e) = std::fs::rename(target, &retained) {
            if let Some(s) = &staging { let _ = remove_tree(s); }
            return Err(format!("保留当前状态失败，未做任何替换：{e}"));
        }
    }
    let rollback = |staging: &Option<PathBuf>| {
        if std::fs::symlink_metadata(target).is_ok() { let _ = remove_tree(target); }
        if had_current { let _ = std::fs::rename(&retained, target); }
        if let Some(s) = staging { let _ = remove_tree(s); }
    };
    if let Some(s) = &staging {
        if let Err(e) = std::fs::rename(s, target) {
            rollback(&staging);
            return Err(format!("替换目标失败，已回滚当前状态：{e}"));
        }
    }
    if !expected_hash.is_empty() && !hash_matches(target, expected_hash) {
        rollback(&None);
        return Err("恢复后哈希验证失败，已回滚当前状态".into());
    }
    if had_current { let _ = remove_tree(&retained); }
    Ok(())
}

struct Captured { kind: Kind, backup: String, link_target: String, hash: String }

/// 把 path 当前状态完整备份到 dest（文件/目录走 staging+验证+交换）。
/// 失败返回 Err 且不触碰 path 本身（A02：调用方必须中止）。
fn capture_current(path: &Path, dest: &Path) -> Result<Captured, String> {
    let kind = kind_of(path);
    let hash = tree_hash(path);
    match kind {
        Kind::Absent => Ok(Captured { kind, backup: String::new(), link_target: String::new(), hash }),
        Kind::Symlink => {
            let target = std::fs::read_link(path).map_err(|e| e.to_string())?;
            Ok(Captured { kind, backup: String::new(),
                link_target: target.display().to_string(), hash })
        }
        Kind::Regular | Kind::Directory => {
            let estimate = estimate_size(path);
            if estimate > LEDGER_FILE_CAP {
                return Err(format!("{} 字节超过可撤销上限 {} 字节，写入将不可撤销，需确认",
                    estimate, LEDGER_FILE_CAP));
            }
            // 总量预留（A18）：当前总量 + 新增净估算超限直接报错，不写一半。
            let existing = if dest.exists() || dest.is_symlink() { estimate_size(dest) } else { 0 };
            let net = estimate.saturating_sub(existing);
            if net > 0 && dir_total(&ledger_dir()).saturating_add(net) > LEDGER_TOTAL_CAP {
                return Err(format!("AI 文件账本已达上限 {}MB，请清理后再写（或确认不可撤销）",
                    LEDGER_TOTAL_CAP / 1024 / 1024));
            }
            let dir = ledger_dir();
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let staging = dir.join(format!(".stage-{}", unique_suffix()));
            let build = (|| -> Result<(), String> {
                if kind == Kind::Regular {
                    std::fs::copy(path, &staging).map_err(|e| e.to_string())?;
                    let f = std::fs::File::open(&staging).map_err(|e| e.to_string())?;
                    f.sync_all().map_err(|e| e.to_string())?;
                } else {
                    let mut budget = LEDGER_FILE_CAP;
                    copy_tree_capped(path, &staging, &mut budget)?;
                }
                if !hash_matches(&staging, &hash) {
                    return Err("备份验证失败（哈希不一致）".into());
                }
                Ok(())
            })();
            if let Err(e) = build { let _ = remove_tree(&staging); return Err(e); }
            swap_into(Some(staging), dest, &hash)?;
            Ok(Captured { kind, backup: dest.display().to_string(),
                link_target: String::new(), hash })
        }
    }
}

/// 恢复前预检（A01）：备份存在、类型正确、哈希与期望一致，否则不许动当前文件。
fn validate_backup(kind: Kind, backup: &str, link_target: &str, expected_hash: &str)
    -> Result<(), String> {
    match kind {
        Kind::Absent => Ok(()),
        Kind::Symlink => {
            if link_target.is_empty() { return Err("账本缺少链接目标，拒绝恢复".into()); }
            if !expected_hash.is_empty()
                && hash_bytes(format!("link:{link_target}").as_bytes()) != expected_hash {
                return Err("账本链接目标与期望哈希不一致，拒绝恢复".into());
            }
            Ok(())
        }
        Kind::Regular | Kind::Directory => {
            if backup.is_empty() { return Err("账本备份缺失，拒绝恢复（当前文件未动）".into()); }
            let src = Path::new(backup);
            let actual = kind_of(src);
            if actual != kind {
                return Err(format!("账本备份类型不符（期望 {}，实际 {}），拒绝恢复（当前文件未动）",
                    kind.as_str(), actual.as_str()));
            }
            if estimate_size(src) > LEDGER_FILE_CAP {
                return Err("账本备份超过可撤销上限，拒绝恢复（当前文件未动）".into());
            }
            if !expected_hash.is_empty() && !hash_matches(src, expected_hash) {
                return Err("账本备份哈希与期望不一致，拒绝恢复（当前文件未动）".into());
            }
            Ok(())
        }
    }
}

/// 按预检过的备份在目标同目录建 staging、验证，再 rename 交换恢复（A01）。
fn restore_staged(entry: &LedgerEntry, kind: Kind, backup: &str, link_target: &str,
    expected_hash: &str, apply_mode: bool) -> Result<(), String> {
    let target = Path::new(&entry.path);
    if kind == Kind::Absent {
        return swap_into(None, target, expected_hash);
    }
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
    let staging = parent.join(format!(".lmdesk-ledger-stage-{}", unique_suffix()));
    let build = (|| -> Result<(), String> {
        match kind {
            Kind::Regular => {
                std::fs::copy(backup, &staging).map_err(|e| e.to_string())?;
                let f = std::fs::File::open(&staging).map_err(|e| e.to_string())?;
                f.sync_all().map_err(|e| e.to_string())?;
            }
            Kind::Directory => {
                let mut budget = LEDGER_FILE_CAP;
                copy_tree_capped(Path::new(backup), &staging, &mut budget)?;
            }
            Kind::Symlink => make_symlink(Path::new(link_target), &staging)?,
            Kind::Absent => unreachable!(),
        }
        #[cfg(unix)] if apply_mode && kind != Kind::Symlink {
            if let Some(mode) = entry.mode {
                use std::os::unix::fs::PermissionsExt as _;
                let _ = std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(mode));
            }
        }
        if kind_of(&staging) != kind { return Err("staging 类型验证失败".into()); }
        if !expected_hash.is_empty() && !hash_matches(&staging, expected_hash) {
            return Err("staging 哈希验证失败".into());
        }
        Ok(())
    })();
    if let Err(e) = build { let _ = remove_tree(&staging); return Err(e); }
    swap_into(Some(staging), target, expected_hash)
}

/// 变更前快照。超限 Err（调用方须在写入前确认不可撤销）。
pub fn snapshot_before(path: &Path) -> Result<LedgerEntry, String> {
    let dir = ledger_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)); }
    if dir_total(&dir) > LEDGER_TOTAL_CAP {
        return Err(format!("AI 文件账本已达上限 {}MB，请清理后再写（或确认不可撤销）",
            LEDGER_TOTAL_CAP / 1024 / 1024));
    }
    let id = format!("chg-{}", unique_suffix());
    let meta = std::fs::symlink_metadata(path).ok();
    let dest = dir.join(format!("{id}.bak"));
    let captured = capture_current(path, &dest)
        .map_err(|e| format!("{e}，写入将不可撤销，需确认"))?;
    #[cfg(unix)] let mode = { use std::os::unix::fs::PermissionsExt as _;
        meta.as_ref().map(|m| m.permissions().mode()) };
    #[cfg(not(unix))] let mode: Option<u32> = None;
    let entry = LedgerEntry { id, path: path.display().to_string(),
        existed: captured.kind != Kind::Absent,
        is_dir: captured.kind == Kind::Directory,
        entry_type: captured.kind.as_str().into(), link_target: captured.link_target,
        mode, mtime_ms: meta.as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64).unwrap_or(0),
        before_hash: captured.hash, after_hash: String::new(),
        backup: captured.backup, redo_backup: String::new(),
        redo_entry_type: String::new(), redo_link_target: String::new(), redo_hash: String::new(),
        created_at: now_ms(), state: "applied".into() };
    if let Err(e) = save_entry(&entry) {
        if !entry.backup.is_empty() { let _ = remove_tree(Path::new(&entry.backup)); }
        return Err(e);
    }
    Ok(entry)
}
fn entry_path(id: &str) -> PathBuf { ledger_dir().join(format!("{id}.json")) }
pub fn save_entry(entry: &LedgerEntry) -> Result<(), String> {
    std::fs::create_dir_all(ledger_dir()).map_err(|e| e.to_string())?;
    // 原子写账本元数据：临时文件 + fsync + rename。
    let tmp = ledger_dir().join(format!("{}.json.tmp-{}", entry.id, unique_suffix()));
    let write = (|| -> Result<(), String> {
        use std::io::Write as _;
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(serde_json::to_string(entry).map_err(|e| e.to_string())?.as_bytes())
            .map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())
    })();
    if let Err(e) = write { let _ = std::fs::remove_file(&tmp); return Err(e); }
    std::fs::rename(&tmp, entry_path(&entry.id))
        .map_err(|e| { let _ = std::fs::remove_file(&tmp); e.to_string() })
}
/// 记录 AI 写入后哈希并落盘；保存失败返回 Err 由调用方告知用户（A18）。
pub fn mark_after(entry: &mut LedgerEntry) -> Result<(), String> {
    entry.after_hash = tree_hash(Path::new(&entry.path));
    save_entry(entry)
}
pub fn list_entries() -> Vec<LedgerEntry> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(ledger_dir()) {
        for e in rd.flatten().take(MAX_ENTRIES) {
            if e.path().extension().map(|x| x == "json").unwrap_or(false) {
                if e.metadata().map(|m| m.len() > 1024 * 1024).unwrap_or(true) { continue; }
                if let Ok(text) = std::fs::read_to_string(e.path()) {
                    if let Ok(entry) = serde_json::from_str::<LedgerEntry>(&text) { out.push(entry); }
                }
            }
        }
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    out
}
fn load(id_or_path: &str) -> Result<LedgerEntry, String> {
    if let Ok(text) = std::fs::read_to_string(entry_path(id_or_path)) {
        return serde_json::from_str(&text).map_err(|e| e.to_string());
    }
    list_entries().into_iter().find(|e| e.path == id_or_path && e.state == "applied")
        .ok_or_else(|| format!("没有可撤销的 AI 变更记录：{id_or_path}"))
}
/// 撤销：当前哈希与 AI 写入后不一致（用户再改）且未 force 时报冲突不覆盖。
/// 备份预检或当前状态备份失败时中止，当前文件原样不变（A01/A02）。
pub fn revert(id_or_path: &str, force: bool) -> Result<LedgerEntry, String> {
    let mut entry = load(id_or_path)?;
    if entry.state == "reverted" { return Err("该变更已撤销，可用 redo 重做".into()); }
    let path = Path::new(&entry.path).to_path_buf();
    if !force && !entry.after_hash.is_empty() && !hash_matches(&path, &entry.after_hash) {
        return Err(format!("冲突：{} 在 AI 修改后又被改动，撤销会覆盖新内容；确认覆盖请 force=true",
            entry.path));
    }
    let kind = entry.before_kind();
    validate_backup(kind, &entry.backup, &entry.link_target, &entry.before_hash)?;
    // 先完整备份当前状态供 redo；失败报错中止，绝不忽略（A02）。
    let redo_dest = ledger_dir().join(format!("{}.redo", entry.id));
    let captured = capture_current(&path, &redo_dest)
        .map_err(|e| format!("撤销前备份当前状态失败，已中止（当前文件未动）：{e}"))?;
    entry.redo_entry_type = captured.kind.as_str().into();
    entry.redo_link_target = captured.link_target;
    entry.redo_backup = captured.backup;
    entry.redo_hash = captured.hash;
    save_entry(&entry)?; // redo 信息先落盘，再动目标文件
    restore_staged(&entry, kind, &entry.backup.clone(), &entry.link_target.clone(),
        &entry.before_hash.clone(), true)?;
    entry.state = "reverted".into();
    save_entry(&entry).map_err(|e| format!("文件已撤销，但账本状态保存失败：{e}"))?;
    Ok(entry)
}
/// 重做：CAS 要求当前状态仍等于撤销后的 before 状态（含 absent），
/// 用户改过则报错不覆盖；当前状态备份失败中止（A02）。
pub fn redo(id_or_path: &str) -> Result<LedgerEntry, String> {
    let mut entry = list_entries().into_iter()
        .find(|e| (e.id == id_or_path || e.path == id_or_path) && e.state == "reverted")
        .ok_or_else(|| format!("没有可重做的变更：{id_or_path}"))?;
    let path = Path::new(&entry.path).to_path_buf();
    if entry.before_hash.is_empty() {
        return Err("账本缺少 before 哈希，无法安全 redo".into());
    }
    if !hash_matches(&path, &entry.before_hash) {
        return Err(format!("冲突：{} 在撤销后又被改动，redo 会覆盖新内容，已拒绝", entry.path));
    }
    let kind = entry.redo_kind()?;
    let expected = entry.redo_expected_hash().to_string();
    validate_backup(kind, &entry.redo_backup, &entry.redo_link_target, &expected)?;
    // 备份当前（before）状态刷新 before 备份，供再次撤销；失败中止（A02）。
    let dest = if entry.backup.is_empty() {
        ledger_dir().join(format!("{}.bak", entry.id))
    } else { PathBuf::from(&entry.backup) };
    let captured = capture_current(&path, &dest)
        .map_err(|e| format!("redo 前备份当前状态失败，已中止（当前文件未动）：{e}"))?;
    entry.entry_type = captured.kind.as_str().into();
    entry.link_target = captured.link_target;
    entry.backup = captured.backup;
    entry.existed = captured.kind != Kind::Absent;
    entry.is_dir = captured.kind == Kind::Directory;
    save_entry(&entry)?;
    restore_staged(&entry, kind, &entry.redo_backup.clone(), &entry.redo_link_target.clone(),
        &expected, false)?;
    entry.state = "applied".into();
    entry.after_hash = if expected.is_empty() { tree_hash(&path) } else { expected };
    save_entry(&entry).map_err(|e| format!("文件已重做，但账本状态保存失败：{e}"))?;
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn test_base(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("lm-ledger-{tag}-{}", unique_suffix()));
        std::fs::create_dir_all(&base).unwrap();
        set_ledger_dir_override(Some(base.join("ledger")));
        base
    }
    fn cleanup(base: &Path) {
        set_ledger_dir_override(None);
        std::fs::remove_dir_all(base).ok();
    }

    #[test]
    fn revert_create_overwrite_delete_and_conflict() {
        let base = test_base("basic");
        let f = base.join("a.txt");
        // 新建 -> 撤销删除
        let mut e = snapshot_before(&f).unwrap();
        std::fs::write(&f, "new").unwrap(); mark_after(&mut e).unwrap();
        revert(&e.id, false).unwrap(); assert!(!f.exists());
        // redo 恢复新建内容
        redo(&e.id).unwrap(); assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        // 覆盖 -> 撤销恢复
        let mut e2 = snapshot_before(&f).unwrap();
        std::fs::write(&f, "v2").unwrap(); mark_after(&mut e2).unwrap();
        // 用户再改 -> 冲突
        std::fs::write(&f, "user").unwrap();
        assert!(revert(&e2.id, false).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "user");
        revert(&e2.id, true).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        // 删除 -> 撤销恢复 -> redo 再次删除 -> 再撤销恢复
        let mut e3 = snapshot_before(&f).unwrap();
        std::fs::remove_file(&f).unwrap(); mark_after(&mut e3).unwrap();
        revert(&e3.id, false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        redo(&e3.id).unwrap();
        assert!(!f.exists(), "redo 应重做删除");
        revert(&e3.id, false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        cleanup(&base);
    }

    #[test]
    fn a01_missing_backup_revert_keeps_current() {
        let base = test_base("a01");
        let f = base.join("a.txt");
        std::fs::write(&f, "v1").unwrap();
        let mut e = snapshot_before(&f).unwrap();
        std::fs::write(&f, "v2-current").unwrap(); mark_after(&mut e).unwrap();
        // 模拟备份缺失/损坏：撤销必须失败且当前文件原样还在
        std::fs::remove_file(&e.backup).unwrap();
        assert!(revert(&e.id, false).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "v2-current");
        // 备份内容被篡改（哈希不符）同样拒绝
        std::fs::write(&e.backup, "tampered").unwrap();
        assert!(revert(&e.id, false).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "v2-current");
        cleanup(&base);
    }

    #[test]
    fn a02_redo_rejects_user_edit_after_revert() {
        let base = test_base("a02");
        let f = base.join("a.txt");
        std::fs::write(&f, "before").unwrap();
        let mut e = snapshot_before(&f).unwrap();
        std::fs::write(&f, "after").unwrap(); mark_after(&mut e).unwrap();
        revert(&e.id, false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "before");
        std::fs::write(&f, "user edit").unwrap();
        assert!(redo(&e.id).is_err(), "redo 不得覆盖撤销后的用户修改");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "user edit");
        // absent 情形：新建->撤销(删除)->用户新建同名文件->redo 拒绝
        let g = base.join("g.txt");
        let mut e2 = snapshot_before(&g).unwrap();
        std::fs::write(&g, "created").unwrap(); mark_after(&mut e2).unwrap();
        revert(&e2.id, false).unwrap(); assert!(!g.exists());
        std::fs::write(&g, "user created").unwrap();
        assert!(redo(&e2.id).is_err());
        assert_eq!(std::fs::read_to_string(&g).unwrap(), "user created");
        cleanup(&base);
    }

    #[test]
    fn a03_link_prefix_regular_file_stays_regular() {
        let base = test_base("a03");
        let f = base.join("note.txt");
        let content = "link:/etc/passwd\n这只是正文，不是链接";
        std::fs::write(&f, content).unwrap();
        let mut e = snapshot_before(&f).unwrap();
        assert_eq!(e.entry_type, "regular");
        std::fs::write(&f, "overwritten").unwrap(); mark_after(&mut e).unwrap();
        revert(&e.id, false).unwrap();
        assert!(!f.is_symlink(), "普通文件不得被恢复成符号链接");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), content);
        redo(&e.id).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "overwritten");
        cleanup(&base);
    }

    #[test]
    fn directory_empty_subdir_and_symlink_roundtrip() {
        let base = test_base("dir");
        let d = base.join("tree");
        std::fs::create_dir_all(d.join("empty")).unwrap();
        std::fs::write(d.join("f.txt"), "v1").unwrap();
        let hash_with_empty = tree_hash(&d);
        std::fs::remove_dir(d.join("empty")).unwrap();
        assert_ne!(hash_with_empty, tree_hash(&d), "空目录须计入目录哈希");
        std::fs::create_dir_all(d.join("empty")).unwrap();
        let mut e = snapshot_before(&d).unwrap();
        assert_eq!(e.entry_type, "directory");
        std::fs::write(d.join("f.txt"), "v2").unwrap();
        std::fs::write(d.join("extra.txt"), "x").unwrap();
        mark_after(&mut e).unwrap();
        revert(&e.id, false).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("f.txt")).unwrap(), "v1");
        assert!(!d.join("extra.txt").exists());
        assert!(d.join("empty").is_dir());
        redo(&e.id).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("f.txt")).unwrap(), "v2");
        assert!(d.join("extra.txt").exists());
        #[cfg(unix)]
        {
            let target = base.join("target.txt");
            std::fs::write(&target, "t").unwrap();
            let link = base.join("link.txt");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            let mut e2 = snapshot_before(&link).unwrap();
            assert_eq!(e2.entry_type, "symlink");
            assert_eq!(e2.link_target, target.display().to_string());
            std::fs::remove_file(&link).unwrap();
            std::fs::write(&link, "plain").unwrap();
            mark_after(&mut e2).unwrap();
            revert(&e2.id, false).unwrap();
            assert!(link.is_symlink());
            assert_eq!(std::fs::read_link(&link).unwrap(), target);
            redo(&e2.id).unwrap();
            assert!(!link.is_symlink());
            assert_eq!(std::fs::read_to_string(&link).unwrap(), "plain");
        }
        cleanup(&base);
    }

    #[test]
    fn streaming_hash_matches_hash_bytes() {
        let base = test_base("hash");
        let f = base.join("big.bin");
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&f, &data).unwrap();
        assert_eq!(hash_file_streaming(&f).unwrap(), hash_bytes(&data));
        assert_eq!(tree_hash(&f), hash_bytes(&data));
        cleanup(&base);
    }
}
