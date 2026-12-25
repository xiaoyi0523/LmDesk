//! FILE03 目录对比与同步计划、FILE05 远程编辑草稿与大日志分块、FILE06 服务器间传输计划。
//!
//! 同步先出计划（新增/覆盖/删除/冲突）再执行；首次同步默认保留双方文件
//! （冲突不覆盖、删除不执行），用户逐项选跳过/改名/覆盖后才落计划。

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::resumable::{sha256_file, sha256_hex};
use super::*;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FileEntryInfo {
    pub rel_path: String,
    pub size: u64,
    pub mtime_secs: i64,
    /// 内容哈希（本地可算；远端清单可为空，比较退化为大小+mtime 并标注）。
    #[serde(default)]
    pub sha256: String,
    pub is_dir: bool,
}

/// 递归扫描本地目录（相对路径清单）。符号链接不跟随目录（防环），深度上限 32。
pub fn scan_local_dir(root: &Path, with_hash: bool) -> Result<Vec<FileEntryInfo>> {
    if !root.is_dir() {
        return Err(TransferError::InvalidParams(format!("不是目录: {}", root.display())));
    }
    let mut out = Vec::new();
    scan_into(root, root, 0, with_hash, &mut out)?;
    out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(out)
}

fn scan_into(
    root: &Path,
    dir: &Path,
    depth: usize,
    with_hash: bool,
    out: &mut Vec<FileEntryInfo>,
) -> Result<()> {
    if depth > 32 {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let meta = entry.metadata()?;
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if meta.is_dir() {
            out.push(FileEntryInfo { rel_path: rel, is_dir: true, mtime_secs, ..Default::default() });
            scan_into(root, &path, depth + 1, with_hash, out)?;
        } else if meta.is_file() {
            out.push(FileEntryInfo {
                rel_path: rel,
                size: meta.len(),
                mtime_secs,
                sha256: if with_hash { sha256_file(&path).unwrap_or_default() } else { String::new() },
                is_dir: false,
            });
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncAction {
    /// 目标缺失，新增拷贝。
    Add,
    /// 双方都有且源更新，覆盖目标。
    Overwrite,
    /// 目标独有，同步删除（仅用户明确开启删除时执行）。
    Delete,
    /// 双方都改过/无法判定新旧，冲突待用户选。
    Conflict,
    /// 内容一致，跳过。
    Skip,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SyncItem {
    pub rel_path: String,
    pub action: SyncAction,
    pub reason: String,
    pub source_size: Option<u64>,
    pub target_size: Option<u64>,
    /// 冲突处理选择：skip/rename/overwrite（默认 skip，保留双方）。
    #[serde(default = "default_conflict_choice")]
    pub choice: String,
}

fn default_conflict_choice() -> String {
    "skip".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SyncPlan {
    pub items: Vec<SyncItem>,
    pub mode: String,
    /// 首次同步默认保留双方：删除与冲突覆盖默认不执行。
    pub first_sync_safe: bool,
    pub notes: Vec<String>,
}

fn same_content(a: &FileEntryInfo, b: &FileEntryInfo) -> Option<bool> {
    if !a.sha256.is_empty() && !b.sha256.is_empty() {
        return Some(a.sha256 == b.sha256);
    }
    if a.size != b.size {
        return Some(false);
    }
    // 大小相同但无哈希：mtime 接近才判一致，否则无法判定
    if (a.mtime_secs - b.mtime_secs).abs() <= 2 {
        Some(true)
    } else {
        None
    }
}

/// 生成同步计划。mode: one_way（源->目标增量）/ two_way（双向，双方新增互补、
/// 冲突待选）。first_sync=true 时删除项降级为冲突保留（不删）。
pub fn build_sync_plan(
    source: &[FileEntryInfo],
    target: &[FileEntryInfo],
    mode: &str,
    first_sync: bool,
) -> Result<SyncPlan> {
    if !matches!(mode, "one_way" | "two_way") {
        return Err(TransferError::InvalidParams(format!("未知同步模式: {mode}")));
    }
    let src: BTreeMap<&str, &FileEntryInfo> = source
        .iter()
        .filter(|e| !e.is_dir)
        .map(|e| (e.rel_path.as_str(), e))
        .collect();
    let dst: BTreeMap<&str, &FileEntryInfo> = target
        .iter()
        .filter(|e| !e.is_dir)
        .map(|e| (e.rel_path.as_str(), e))
        .collect();
    let mut items = Vec::new();
    let mut notes = Vec::new();
    if first_sync {
        notes.push("首次同步默认保留双方文件：删除与冲突覆盖不会执行，需逐项确认".into());
    }
    for (rel, s) in &src {
        match dst.get(rel) {
            None => items.push(SyncItem {
                rel_path: rel.to_string(),
                action: SyncAction::Add,
                reason: "目标缺失".into(),
                source_size: Some(s.size),
                target_size: None,
                choice: default_conflict_choice(),
            }),
            Some(t) => match same_content(s, t) {
                Some(true) => items.push(SyncItem {
                    rel_path: rel.to_string(),
                    action: SyncAction::Skip,
                    reason: "内容一致".into(),
                    source_size: Some(s.size),
                    target_size: Some(t.size),
                    choice: default_conflict_choice(),
                }),
                Some(false) => {
                    if mode == "one_way" && s.mtime_secs >= t.mtime_secs {
                        items.push(SyncItem {
                            rel_path: rel.to_string(),
                            action: SyncAction::Overwrite,
                            reason: "源文件较新".into(),
                            source_size: Some(s.size),
                            target_size: Some(t.size),
                            choice: default_conflict_choice(),
                        });
                    } else {
                        items.push(SyncItem {
                            rel_path: rel.to_string(),
                            action: SyncAction::Conflict,
                            reason: if mode == "two_way" {
                                "双向同步双方内容不同".into()
                            } else {
                                "目标文件较新，覆盖会丢失目标修改".into()
                            },
                            source_size: Some(s.size),
                            target_size: Some(t.size),
                            choice: default_conflict_choice(),
                        });
                    }
                }
                None => items.push(SyncItem {
                    rel_path: rel.to_string(),
                    action: SyncAction::Conflict,
                    reason: "大小相同但修改时间不同且无哈希，无法判定".into(),
                    source_size: Some(s.size),
                    target_size: Some(t.size),
                    choice: default_conflict_choice(),
                }),
            },
        }
    }
    for (rel, t) in &dst {
        if src.contains_key(rel) {
            continue;
        }
        if mode == "two_way" {
            items.push(SyncItem {
                rel_path: rel.to_string(),
                action: SyncAction::Add,
                reason: "仅目标有，双向同步补回源端".into(),
                source_size: None,
                target_size: Some(t.size),
                choice: default_conflict_choice(),
            });
        } else if first_sync {
            items.push(SyncItem {
                rel_path: rel.to_string(),
                action: SyncAction::Conflict,
                reason: "仅目标有，首次同步默认保留（不删除）".into(),
                source_size: None,
                target_size: Some(t.size),
                choice: default_conflict_choice(),
            });
        } else {
            items.push(SyncItem {
                rel_path: rel.to_string(),
                action: SyncAction::Delete,
                reason: "仅目标有，单向同步删除".into(),
                source_size: None,
                target_size: Some(t.size),
                choice: default_conflict_choice(),
            });
        }
    }
    items.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(SyncPlan {
        items,
        mode: mode.to_string(),
        first_sync_safe: first_sync,
        notes,
    })
}

/// 冲突改名目标：`name.ext` -> `name (冲突 2026-12-22).ext`，已存在再加序号。
pub fn conflict_rename(rel_path: &str, existing: &[String], date_label: &str) -> String {
    let (dir, file) = match rel_path.rsplit_once('/') {
        Some((d, f)) => (format!("{d}/"), f),
        None => (String::new(), rel_path),
    };
    let (stem, ext) = match file.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (file.to_string(), String::new()),
    };
    let mut candidate = format!("{dir}{stem} (冲突 {date_label}){ext}");
    let mut n = 2;
    while existing.iter().any(|e| e == &candidate) {
        candidate = format!("{dir}{stem} (冲突 {date_label} {n}){ext}");
        n += 1;
    }
    candidate
}

// ---------- FILE05 远程编辑草稿 / 大日志分块 ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DraftVersion {
    pub saved_at: i64,
    pub content: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RemoteDraft {
    /// 草稿键：asset_id + 远端路径。
    pub key: String,
    pub remote_path: String,
    /// 打开时远端内容哈希（冲突检测基准）。
    pub base_sha256: String,
    pub content: String,
    pub updated_at: i64,
    #[serde(default)]
    pub versions: Vec<DraftVersion>,
}

/// 草稿存储（JSON 文件）：自动保存、旧版本恢复、远端冲突检测。
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct DraftStore {
    pub drafts: Vec<RemoteDraft>,
}

impl DraftStore {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        serde_json::from_str(&text)
            .map_err(|e| TransferError::InvalidParams(format!("草稿文件损坏: {e}")))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// 自动保存草稿：内容变化时旧版入 versions（保留最近 10 版）。
    pub fn autosave(&mut self, key: &str, remote_path: &str, base_sha256: &str, content: &str) -> RemoteDraft {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if let Some(d) = self.drafts.iter_mut().find(|d| d.key == key) {
            if d.content != content && !d.content.is_empty() {
                d.versions.push(DraftVersion {
                    saved_at: d.updated_at,
                    sha256: sha256_hex(d.content.as_bytes()),
                    content: d.content.clone(),
                });
                if d.versions.len() > 10 {
                    d.versions.drain(..d.versions.len() - 10);
                }
            }
            d.content = content.to_string();
            d.updated_at = now;
            if d.base_sha256.is_empty() {
                d.base_sha256 = base_sha256.to_string();
            }
            return d.clone();
        }
        let draft = RemoteDraft {
            key: key.to_string(),
            remote_path: remote_path.to_string(),
            base_sha256: base_sha256.to_string(),
            content: content.to_string(),
            updated_at: now,
            versions: Vec::new(),
        };
        self.drafts.push(draft.clone());
        draft
    }

    pub fn get(&self, key: &str) -> Option<&RemoteDraft> {
        self.drafts.iter().find(|d| d.key == key)
    }

    /// 恢复旧版本为当前草稿（当前内容先入 versions，可再切回）。
    pub fn restore_version(&mut self, key: &str, index: usize) -> Result<RemoteDraft> {
        let draft = self
            .drafts
            .iter()
            .find(|d| d.key == key)
            .ok_or_else(|| TransferError::Queue(format!("草稿不存在: {key}")))?
            .clone();
        let version = draft
            .versions
            .get(index)
            .ok_or_else(|| TransferError::Queue(format!("草稿版本不存在: {index}")))?
            .clone();
        Ok(self.autosave(key, &draft.remote_path, &draft.base_sha256, &version.content))
    }

    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.drafts.len();
        self.drafts.retain(|d| d.key != key);
        self.drafts.len() != before
    }
}

/// 远端冲突检测：保存前远端当前哈希与打开时基准不一致 = 他人已改，阻止直接覆盖。
pub fn remote_conflict(base_sha256: &str, current_remote_sha256: &str) -> bool {
    !base_sha256.is_empty()
        && !current_remote_sha256.is_empty()
        && base_sha256 != current_remote_sha256
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LogChunk {
    pub offset: u64,
    pub next_offset: u64,
    pub total_size: u64,
    pub text: String,
    pub eof: bool,
}

/// 大日志分块读取（本地文件）：按字节偏移读一块，UTF-8 边界回退不乱码。
pub fn read_log_chunk(path: &Path, offset: u64, max_bytes: usize) -> Result<LogChunk> {
    let total_size = std::fs::metadata(path)?.len();
    let max_bytes = max_bytes.clamp(1024, 1024 * 1024);
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(offset.min(total_size)))?;
    let mut buf = vec![0u8; max_bytes];
    let n = file.read(&mut buf)?;
    buf.truncate(n);
    // 回退到完整 UTF-8 边界（除非已 EOF）
    let eof = offset + n as u64 >= total_size;
    let mut valid = n;
    if !eof {
        while valid > 0 && std::str::from_utf8(&buf[..valid]).is_err() {
            valid -= 1;
            if n - valid > 4 {
                break;
            }
        }
    }
    Ok(LogChunk {
        offset,
        next_offset: offset + valid as u64,
        total_size,
        text: String::from_utf8_lossy(&buf[..valid]).into_owned(),
        eof,
    })
}

/// 内容搜索定位：返回命中字节偏移列表（上限 limit）。
///
/// P13 流式分块：64KiB 一块顺序读，不再整文件驻内存；块间保留
/// needle.len()-1 字节重叠尾，跨界命中不漏。命中含重叠匹配
/// （与旧逐字节窗口口径一致，命中后只前进 1 字节）；达到 limit
/// 立即停读，大文件搜首个命中不再扫全文件。内存上限约
/// 64KiB + needle 长度。
pub fn search_in_file(path: &Path, keyword: &str, limit: usize) -> Result<Vec<u64>> {
    if keyword.is_empty() {
        return Err(TransferError::InvalidParams("搜索关键词不能为空".into()));
    }
    let needle = keyword.as_bytes();
    let limit = limit.max(1);
    let mut file = std::fs::File::open(path)?;
    const CHUNK: usize = 64 * 1024;
    let overlap = needle.len() - 1;
    let mut buf: Vec<u8> = Vec::with_capacity(CHUNK + overlap);
    let mut chunk = vec![0u8; CHUNK];
    // buf[0] 在文件中的绝对偏移
    let mut base: u64 = 0;
    let mut out: Vec<u64> = Vec::new();
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 { break; }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() >= needle.len() {
            // 首字节锚定扫描：只在首字节命中处做全串比对，
            // 避免每个偏移都切窗口比较。
            let last_start = buf.len() - needle.len();
            let mut i = 0usize;
            while i <= last_start {
                match buf[i..=last_start].iter().position(|&b| b == needle[0]) {
                    Some(rel) => {
                        i += rel;
                        if &buf[i..i + needle.len()] == needle {
                            out.push(base + i as u64);
                            if out.len() >= limit { return Ok(out); }
                        }
                        i += 1;
                    }
                    None => break,
                }
            }
        }
        // 只保留可能与下一块拼成命中的重叠尾；已确认无命中的
        // 前缀全部丢弃（其中起始的命中都已判定完毕）。
        let keep = overlap.min(buf.len());
        let drop = buf.len() - keep;
        buf.drain(..drop);
        base += drop as u64;
        // 短读不等于 EOF，只认 n==0
    }
    Ok(out)
}

// ---------- FILE06 服务器间传输 ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServerTransferPlan {
    /// direct（源服务器直传目标）/ relay（经本机中转）。
    pub mode: String,
    pub source_label: String,
    pub source_path: String,
    pub target_label: String,
    pub target_path: String,
    pub note: String,
    /// 直传命令（源服务器上执行 scp）；relay 时为空，由本机下载+上传两段完成。
    pub direct_command: String,
}

/// 服务器间传输计划：直传需源服务器能连目标且有凭据（scp 交互密码无法自动），
/// 因此仅当用户确认源端已配密钥免密时给直传；否则明确提示选择本机中转，
/// 不静默中转（流量经本机，用户应知情）。
pub fn server_transfer_plan(
    source_label: &str,
    source_path: &str,
    target_label: &str,
    target_user: &str,
    target_host: &str,
    target_port: u16,
    target_path: &str,
    source_has_key_auth: bool,
    user_chose_relay: bool,
) -> Result<ServerTransferPlan> {
    if source_path.trim().is_empty() || target_path.trim().is_empty() {
        return Err(TransferError::InvalidParams("源/目标路径不能为空".into()));
    }
    if source_has_key_auth {
        let quote = |v: &str| format!("'{}'", v.replace('\'', "'\\''"));
        return Ok(ServerTransferPlan {
            mode: "direct".into(),
            source_label: source_label.into(),
            source_path: source_path.into(),
            target_label: target_label.into(),
            target_path: target_path.into(),
            note: "直传：源服务器直接 scp 到目标服务器，流量不经本机".into(),
            direct_command: format!(
                "scp -P {} -o BatchMode=yes -o StrictHostKeyChecking=accept-new -- {} {}",
                if target_port == 0 { 22 } else { target_port },
                quote(source_path),
                quote(&format!("{target_user}@{target_host}:{target_path}"))
            ),
        });
    }
    if !user_chose_relay {
        return Err(TransferError::Queue(
            "源服务器未确认密钥免密直传，且用户未选择本机中转，已停止（请确认直传条件或选择中转）".into(),
        ));
    }
    Ok(ServerTransferPlan {
        mode: "relay".into(),
        source_label: source_label.into(),
        source_path: source_path.into(),
        target_label: target_label.into(),
        target_path: target_path.into(),
        note: "本机中转：先下载到本机临时文件（校验后）再上传目标，流量经本机".into(),
        direct_command: String::new(),
    })
}

/// 中转临时文件路径（本机），与源文件名关联，完成后由调用方清理。
pub fn relay_temp_path(dir: &Path, source_path: &str) -> PathBuf {
    let name = source_path.rsplit('/').next().unwrap_or("relay-file");
    let safe: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    dir.join(format!("lm-relay-{}-{safe}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(rel: &str, size: u64, mtime: i64, hash: &str) -> FileEntryInfo {
        FileEntryInfo {
            rel_path: rel.into(),
            size,
            mtime_secs: mtime,
            sha256: hash.into(),
            is_dir: false,
        }
    }

    #[test]
    fn sync_plan_first_sync_keeps_both() {
        let source = vec![
            entry("a.txt", 10, 200, "h1"),
            entry("b.txt", 20, 200, "h2"),
            entry("new.txt", 5, 200, "h3"),
        ];
        let target = vec![
            entry("a.txt", 10, 100, "h1"),
            entry("b.txt", 25, 300, "h9"),
            entry("only-target.txt", 7, 100, "h4"),
        ];
        let plan = build_sync_plan(&source, &target, "one_way", true).unwrap();
        let by = |rel: &str| plan.items.iter().find(|i| i.rel_path == rel).unwrap().action;
        assert_eq!(by("a.txt"), SyncAction::Skip);
        assert_eq!(by("b.txt"), SyncAction::Conflict); // 目标较新
        assert_eq!(by("new.txt"), SyncAction::Add);
        assert_eq!(by("only-target.txt"), SyncAction::Conflict); // 首次不删
        assert!(plan.first_sync_safe);
        let plan2 = build_sync_plan(&source, &target, "one_way", false).unwrap();
        assert_eq!(
            plan2.items.iter().find(|i| i.rel_path == "only-target.txt").unwrap().action,
            SyncAction::Delete
        );
        let plan3 = build_sync_plan(&source, &target, "two_way", false).unwrap();
        assert_eq!(
            plan3.items.iter().find(|i| i.rel_path == "only-target.txt").unwrap().action,
            SyncAction::Add
        );
        assert!(build_sync_plan(&source, &target, "mirror", false).is_err());
        assert_eq!(
            conflict_rename("dir/a.txt", &["dir/a (冲突 2026-12-22).txt".into()], "2026-12-22"),
            "dir/a (冲突 2026-12-22 2).txt"
        );
    }

    #[test]
    fn scan_and_draft_and_log_chunk() {
        let dir = std::env::temp_dir().join(format!("lm-sync-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), "hello").unwrap();
        std::fs::write(dir.join("sub/b.log"), "line1 ERROR here\nline2\n").unwrap();
        let entries = scan_local_dir(&dir, true).unwrap();
        assert!(entries.iter().any(|e| e.rel_path == "sub/b.log" && !e.sha256.is_empty()));
        let chunk = read_log_chunk(&dir.join("sub/b.log"), 0, 1024).unwrap();
        assert!(chunk.eof && chunk.text.contains("ERROR"));
        let hits = search_in_file(&dir.join("sub/b.log"), "ERROR", 10).unwrap();
        assert_eq!(hits, vec![6]);
        let mut store = DraftStore::default();
        store.autosave("k1", "/etc/app.conf", "basehash", "v1");
        store.autosave("k1", "/etc/app.conf", "basehash", "v2");
        let draft = store.get("k1").unwrap();
        assert_eq!(draft.versions.len(), 1);
        let restored = store.restore_version("k1", 0).unwrap();
        assert_eq!(restored.content, "v1");
        assert!(remote_conflict("basehash", "otherhash"));
        assert!(!remote_conflict("basehash", "basehash"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn search_in_file_streaming_boundary_overlap_limit() {
        let dir = std::env::temp_dir().join(format!("lm-search-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 跨 64KiB 块边界命中：needle 起点在块尾前 2 字节
        let mut data = vec![b'x'; 64 * 1024 - 2];
        data.extend_from_slice(b"NEEDLE");
        data.extend_from_slice(&vec![b'y'; 1000]);
        data.extend_from_slice(b"NEEDLE");
        let f = dir.join("big.log");
        std::fs::write(&f, &data).unwrap();
        let hits = search_in_file(&f, "NEEDLE", 10).unwrap();
        assert_eq!(hits, vec![(64 * 1024 - 2) as u64, (64 * 1024 + 4 + 1000) as u64]);
        // limit=1 早停只回首个
        assert_eq!(search_in_file(&f, "NEEDLE", 1).unwrap().len(), 1);
        // 重叠匹配与旧口径一致
        std::fs::write(dir.join("o.txt"), "aaaa").unwrap();
        assert_eq!(search_in_file(&dir.join("o.txt"), "aa", 10).unwrap(), vec![0, 1, 2]);
        // needle 比文件长 / 单字节 / 空关键词
        assert!(search_in_file(&dir.join("o.txt"), "aaaaa", 10).unwrap().is_empty());
        assert_eq!(search_in_file(&dir.join("o.txt"), "a", 2).unwrap(), vec![0, 1]);
        assert!(search_in_file(&dir.join("o.txt"), "", 10).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn server_transfer_modes() {
        let direct = server_transfer_plan(
            "源机", "/data/a.zip", "目标机", "deploy", "10.0.0.2", 2222, "/data/a.zip", true, false,
        )
        .unwrap();
        assert_eq!(direct.mode, "direct");
        assert!(direct.direct_command.contains("scp -P 2222"));
        assert!(direct.direct_command.contains("BatchMode=yes"));
        // 未确认直传又未选中转：拒绝，不静默中转
        assert!(server_transfer_plan("源机", "/a", "目标机", "u", "h", 22, "/b", false, false).is_err());
        let relay = server_transfer_plan("源机", "/a", "目标机", "u", "h", 22, "/b", false, true).unwrap();
        assert_eq!(relay.mode, "relay");
        assert!(relay.note.contains("经本机"));
    }
}
