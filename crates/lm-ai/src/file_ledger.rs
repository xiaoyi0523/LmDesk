//! AI 文件变更账本（审计三·1）：写/删/复制覆盖前快照原内容到受管目录，
//! 撤销校验当前哈希（用户再改则冲突不覆盖），支持 redo。单文件/总量上限，
//! 超限返回 Err 由调用方在写入前告知不可撤销（args.allow_irreversible 确认）。
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const LEDGER_FILE_CAP: u64 = 16 * 1024 * 1024;
pub const LEDGER_TOTAL_CAP: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub id: String,
    pub path: String,
    pub existed: bool,
    pub is_dir: bool,
    #[serde(default)] pub mode: Option<u32>,
    #[serde(default)] pub mtime_ms: i64,
    pub before_hash: String,
    #[serde(default)] pub after_hash: String,
    #[serde(default)] pub backup: String,
    #[serde(default)] pub redo_backup: String,
    pub created_at: i64,
    #[serde(default)] pub state: String, // applied|reverted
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
fn dir_total(dir: &Path) -> u64 {
    let mut total = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if let Ok(m) = e.metadata() { total += if m.is_dir() { dir_total(&e.path()) } else { m.len() }; }
        }
    }
    total
}
fn copy_tree_capped(from: &Path, to: &Path, budget: &mut u64) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(from).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() {
        return Err("符号链接不进快照（撤销只处理链接本身）".into());
    }
    if meta.is_dir() {
        std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
        for e in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
            copy_tree_capped(&e.path(), &to.join(e.file_name()), budget)?;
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
fn tree_hash(path: &Path) -> String {
    if !path.exists() && std::fs::symlink_metadata(path).is_err() { return "absent".into(); }
    let meta = match std::fs::symlink_metadata(path) { Ok(m) => m, Err(_) => return "absent".into() };
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(path).map(|p| p.display().to_string()).unwrap_or_default();
        return hash_bytes(format!("link:{target}").as_bytes());
    }
    if meta.is_dir() {
        let mut parts = Vec::new();
        let mut stack = vec![path.to_path_buf()];
        while let Some(d) = stack.pop() {
            if let Ok(rd) = std::fs::read_dir(&d) {
                let mut entries: Vec<_> = rd.flatten().collect();
                entries.sort_by_key(|e| e.file_name());
                for e in entries {
                    let p = e.path();
                    let rel = p.strip_prefix(path).unwrap_or(&p).display().to_string();
                    if p.is_dir() && !p.is_symlink() { stack.push(p); }
                    else { parts.push(format!("{rel}:{}", tree_hash(&p))); }
                }
            }
        }
        parts.sort();
        hash_bytes(parts.join("|").as_bytes())
    } else {
        std::fs::read(path).map(|b| hash_bytes(&b)).unwrap_or_else(|_| "unreadable".into())
    }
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
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = format!("chg-{}-{}-{}", now_ms(), std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst));
    let meta = std::fs::symlink_metadata(path).ok();
    let existed = meta.is_some();
    let is_dir = meta.as_ref().map(|m| m.is_dir() && !m.file_type().is_symlink()).unwrap_or(false);
    let mut backup = String::new();
    if existed {
        let m = meta.as_ref().unwrap();
        if !m.file_type().is_symlink() && !is_dir && m.len() > LEDGER_FILE_CAP {
            return Err(format!("文件 {} 字节超过可撤销上限 {} 字节，写入将不可撤销，需确认",
                m.len(), LEDGER_FILE_CAP));
        }
        let dest = dir.join(format!("{id}.bak"));
        let mut budget = LEDGER_FILE_CAP;
        if m.file_type().is_symlink() {
            let target = std::fs::read_link(path).map_err(|e| e.to_string())?;
            std::fs::write(&dest, format!("link:{}", target.display())).map_err(|e| e.to_string())?;
        } else {
            copy_tree_capped(path, &dest, &mut budget)
                .map_err(|e| format!("{e}，写入将不可撤销，需确认"))?;
        }
        backup = dest.display().to_string();
    }
    #[cfg(unix)] let mode = { use std::os::unix::fs::PermissionsExt as _;
        meta.as_ref().map(|m| m.permissions().mode()) };
    #[cfg(not(unix))] let mode: Option<u32> = None;
    let entry = LedgerEntry { id: id.clone(), path: path.display().to_string(),
        existed, is_dir, mode, mtime_ms: meta.as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64).unwrap_or(0),
        before_hash: tree_hash(path), after_hash: String::new(),
        backup, redo_backup: String::new(), created_at: now_ms(), state: "applied".into() };
    save_entry(&entry)?;
    Ok(entry)
}
fn entry_path(id: &str) -> PathBuf { ledger_dir().join(format!("{id}.json")) }
pub fn save_entry(entry: &LedgerEntry) -> Result<(), String> {
    std::fs::create_dir_all(ledger_dir()).map_err(|e| e.to_string())?;
    std::fs::write(entry_path(&entry.id),
        serde_json::to_string(entry).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
pub fn mark_after(entry: &mut LedgerEntry) {
    entry.after_hash = tree_hash(Path::new(&entry.path));
    let _ = save_entry(entry);
}
pub fn list_entries() -> Vec<LedgerEntry> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(ledger_dir()) {
        for e in rd.flatten() {
            if e.path().extension().map(|x| x == "json").unwrap_or(false) {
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
fn restore_from(entry: &LedgerEntry, backup: &str, existed: bool) -> Result<(), String> {
    let path = Path::new(&entry.path);
    // 先清当前（文件/链接/目录）
    if std::fs::symlink_metadata(path).is_ok() {
        if path.is_dir() && !path.is_symlink() { std::fs::remove_dir_all(path).map_err(|e| e.to_string())?; }
        else { std::fs::remove_file(path).map_err(|e| e.to_string())?; }
    }
    if !existed { return Ok(()); }
    let src = Path::new(backup);
    if src.is_file() {
        if let Ok(text) = std::fs::read_to_string(src) {
            if let Some(target) = text.strip_prefix("link:") {
                #[cfg(unix)] std::os::unix::fs::symlink(target, path).map_err(|e| e.to_string())?;
                #[cfg(windows)]
                {
                    let target_path = Path::new(target);
                    let target_abs = if target_path.is_absolute() {
                        target_path.to_path_buf()
                    } else {
                        path.parent().map(|p| p.join(target_path)).unwrap_or_else(|| target_path.to_path_buf())
                    };
                    if target_abs.is_dir() {
                        std::os::windows::fs::symlink_dir(target, path)
                    } else {
                        std::os::windows::fs::symlink_file(target, path)
                    }
                    .map_err(|e| e.to_string())?;
                }
                return Ok(());
            }
        }
    }
    let mut budget = LEDGER_TOTAL_CAP;
    copy_tree_capped(src, path, &mut budget)?;
    #[cfg(unix)] if let Some(mode) = entry.mode {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    Ok(())
}
/// 撤销：当前哈希与 AI 写入后不一致（用户再改）且未 force 时报冲突不覆盖。
pub fn revert(id_or_path: &str, force: bool) -> Result<LedgerEntry, String> {
    let mut entry = load(id_or_path)?;
    if entry.state == "reverted" { return Err("该变更已撤销，可用 redo 重做".into()); }
    let current = tree_hash(Path::new(&entry.path));
    if !force && !entry.after_hash.is_empty() && current != entry.after_hash {
        return Err(format!("冲突：{} 在 AI 修改后又被改动，撤销会覆盖新内容；确认覆盖请 force=true",
            entry.path));
    }
    // redo 备份当前状态
    let redo = ledger_dir().join(format!("{}.redo", entry.id));
    if std::fs::symlink_metadata(&entry.path).is_ok() {
        let mut budget = LEDGER_FILE_CAP;
        let _ = copy_tree_capped(Path::new(&entry.path), &redo, &mut budget);
        entry.redo_backup = redo.display().to_string();
    }
    restore_from(&entry, &entry.backup.clone(), entry.existed)?;
    entry.state = "reverted".into();
    save_entry(&entry)?;
    Ok(entry)
}
pub fn redo(id_or_path: &str) -> Result<LedgerEntry, String> {
    let mut entry = list_entries().into_iter()
        .find(|e| (e.id == id_or_path || e.path == id_or_path) && e.state == "reverted")
        .ok_or_else(|| format!("没有可重做的变更：{id_or_path}"))?;
    if entry.redo_backup.is_empty() {
        // 原本新建后撤销=删除，redo 需 after 内容；无备份则明示
        return Err("该变更无 redo 备份（撤销时当前状态超限未备份）".into());
    }
    restore_from(&entry, &entry.redo_backup.clone(), true)?;
    entry.state = "applied".into();
    entry.after_hash = tree_hash(Path::new(&entry.path));
    save_entry(&entry)?;
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revert_create_overwrite_delete_and_conflict() {
        let base = std::env::temp_dir().join(format!("lm-ledger-{}", now_ms()));
        std::fs::create_dir_all(&base).unwrap();
        set_ledger_dir_override(Some(base.join("ledger")));
        let f = base.join("a.txt");
        // 新建 -> 撤销删除
        let mut e = snapshot_before(&f).unwrap();
        std::fs::write(&f, "new").unwrap(); mark_after(&mut e);
        revert(&e.id, false).unwrap(); assert!(!f.exists());
        // redo 恢复新建内容
        redo(&e.id).unwrap(); assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        // 覆盖 -> 撤销恢复
        let mut e2 = snapshot_before(&f).unwrap();
        std::fs::write(&f, "v2").unwrap(); mark_after(&mut e2);
        // 用户再改 -> 冲突
        std::fs::write(&f, "user").unwrap();
        assert!(revert(&e2.id, false).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "user");
        revert(&e2.id, true).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        // 删除 -> 撤销恢复
        let mut e3 = snapshot_before(&f).unwrap();
        std::fs::remove_file(&f).unwrap(); mark_after(&mut e3);
        revert(&e3.id, false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        set_ledger_dir_override(None);
        std::fs::remove_dir_all(&base).ok();
    }
}
