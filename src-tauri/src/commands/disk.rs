//! 磁盘分析命令：本地扫描（进度事件+取消）、SSH 流式采集+df 对账、
//! 目录索引下钻查询（一次扫描逐级浏览）、收集器删除（本地回收站 /
//! SSH 永久删，禁删清单后端复核）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tauri::Emitter;

use crate::*;

/// M01：进行中扫描注册表 scan_id -> (source_id, 取消标志)。
/// 取消按 source_id+scan_id 精确命中，本地/SSH 都消费同一标志：
/// 本地扫描循环查标志停，SSH 流式回调查标志返回 Err 关 channel
/// （远端 find 随通道关闭停止），不再是无参数全局取消。
static DISK_SCANS: Mutex<Option<HashMap<String, (String, Arc<AtomicBool>)>>> =
    Mutex::new(None);
static DISK_SCAN_SEQ: AtomicU64 = AtomicU64::new(0);

fn register_scan(source_id: &str, scan_id: Option<String>)
    -> Result<(String, Arc<AtomicBool>), String> {
    let scan_id = scan_id.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| {
        format!("scan-{}-{}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0),
            DISK_SCAN_SEQ.fetch_add(1, Ordering::Relaxed) + 1)
    });
    let mut guard = DISK_SCANS.lock().unwrap();
    let map = guard.get_or_insert_with(HashMap::new);
    if map.contains_key(&scan_id) {
        return Err(format!("scan_id 已有扫描在运行: {scan_id}"));
    }
    if map.values().any(|(src, _)| src == source_id) {
        return Err("该数据源已有扫描在进行，请等其完成或取消后再扫".into());
    }
    let flag = Arc::new(AtomicBool::new(false));
    map.insert(scan_id.clone(), (source_id.to_string(), flag.clone()));
    Ok((scan_id, flag))
}
fn unregister_scan(scan_id: &str) {
    if let Ok(mut guard) = DISK_SCANS.lock() {
        if let Some(map) = guard.as_mut() { map.remove(scan_id); }
    }
}
struct ScanGuard(String);
impl Drop for ScanGuard {
    fn drop(&mut self) { unregister_scan(&self.0); }
}

/// 目录索引注册表：按数据源只留最近一次扫描的索引（新扫描替换旧的，
/// 旧 index_id 随即失效，前端收到失效错误后重新扫描）。下钻/返回
/// 只查这里，不再扫磁盘；手动刷新或删除后重扫才会换新索引。
static DISK_INDEXES: Mutex<Option<HashMap<String, (String, Arc<lm_monitor::disk_index::DiskIndex>)>>> =
    Mutex::new(None);
static DISK_INDEX_SEQ: AtomicU64 = AtomicU64::new(0);

/// M02 跨源留存上限：索引估算字节总量与源数量双封顶，超限淘汰
/// 最久未更新的其他源索引（其下钻会收到失效错误并提示重扫）。
const DISK_INDEX_TOTAL_BYTES_CAP: u64 = 256 * 1024 * 1024;
const DISK_INDEX_SOURCE_CAP: usize = 8;
/// 根目录首屏 top-K：children 只回最大 N 项，余下走索引下钻。
const DISK_ROOT_CHILDREN_CAP: usize = 2000;
static DISK_INDEX_ORDER: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn register_index(source_id: &str, scan: &mut lm_monitor::disk::DiskScan) {
    if scan.children.len() > DISK_ROOT_CHILDREN_CAP {
        let total = scan.children.len();
        scan.children.sort_by_key(|c| std::cmp::Reverse(c.allocated));
        scan.children.truncate(DISK_ROOT_CHILDREN_CAP);
        scan.notes.push(format!(
            "根目录一级子项共 {total} 项，首屏仅显示最大的 {DISK_ROOT_CHILDREN_CAP} 项，下钻查看其余目录"));
    }
    if let Some(index) = scan.index.take() {
        let id = format!("{}#{}", scan.root,
            DISK_INDEX_SEQ.fetch_add(1, Ordering::Relaxed) + 1);
        scan.index_id = id.clone();
        let mut guard = DISK_INDEXES.lock().unwrap();
        let map = guard.get_or_insert_with(HashMap::new);
        map.insert(source_id.to_string(), (id, index));
        let mut order = DISK_INDEX_ORDER.lock().unwrap();
        order.retain(|src| src != source_id);
        order.push(source_id.to_string());
        // 超限淘汰最旧的其他源（当前源永不淘汰自己）
        loop {
            let total_bytes: u64 = map.values()
                .map(|(_, ix)| ix.estimated_bytes()).sum();
            if map.len() <= DISK_INDEX_SOURCE_CAP
                && total_bytes <= DISK_INDEX_TOTAL_BYTES_CAP { break; }
            let Some(victim) = order.iter()
                .find(|src| src.as_str() != source_id).cloned() else { break };
            map.remove(&victim);
            order.retain(|src| src != &victim);
        }
    }
}

/// 下钻/返回上级：只查索引中该目录的一级子项，瞬间切换。
#[tauri::command]
pub(crate) fn disk_index_children(
    source_id: String,
    index_id: String,
    path: String,
) -> Result<lm_monitor::disk_index::DiskDirView, String> {
    let index = {
        let guard = DISK_INDEXES.lock().unwrap();
        let map = guard.as_ref()
            .ok_or_else(|| "目录索引已失效，请重新扫描".to_string())?;
        let (id, index) = map.get(&source_id)
            .ok_or_else(|| "目录索引已失效，请重新扫描".to_string())?;
        if *id != index_id {
            return Err("目录索引已失效，请重新扫描".into());
        }
        index.clone()
    };
    // M02：下钻只回 top-K 首屏（totalChildren/hasMore 明示截断）
    index.view_paged(&path, 0, DISK_ROOT_CHILDREN_CAP)
}

#[tauri::command]
pub(crate) async fn disk_scan_local<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    path: String,
    source_id: Option<String>,
    scan_id: Option<String>,
) -> Result<lm_monitor::disk::DiskScan, String> {
    let source = source_id.as_deref().unwrap_or("local").to_string();
    let (scan_id, cancel) = register_scan(&source, scan_id)?;
    let _guard = ScanGuard(scan_id.clone());
    let progress_source = source.clone();
    let progress_scan = scan_id.clone();
    let mut scan = tokio::task::spawn_blocking(move || {
        let progress = |scanned: u64, bytes: u64| {
            let _ = app.emit("disk-scan-progress", serde_json::json!({
                "sourceId": progress_source, "scanId": progress_scan,
                "scanned": scanned, "bytes": bytes,
            }));
        };
        lm_monitor::disk::scan_local(&path, &cancel, &progress)
    }).await.map_err(|e| e.to_string())??;
    register_index(&source, &mut scan);
    Ok(scan)
}

/// M01 取消：带 scan_id 只取消该次扫描（source_id 一并核对）；
/// 只带 source_id 取消该源在途扫描；都不带为旧调用兼容（取消全部）。
/// 返回 true 表示命中在途扫描并已发出停止信号。
#[tauri::command]
pub(crate) fn disk_scan_cancel(
    source_id: Option<String>,
    scan_id: Option<String>,
) -> bool {
    let guard = DISK_SCANS.lock().unwrap();
    let Some(map) = guard.as_ref() else { return false };
    let mut hit = false;
    for (id, (src, flag)) in map {
        let id_match = scan_id.as_deref().is_none_or(|want| want == id);
        let src_match = source_id.as_deref().is_none_or(|want| want == src);
        if id_match && src_match {
            flag.store(true, Ordering::Relaxed);
            hit = true;
        }
    }
    hit
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[tauri::command]
pub(crate) async fn disk_scan_ssh<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    asset: Asset,
    path: String,
    source_id: Option<String>,
    scan_id: Option<String>,
) -> Result<lm_monitor::disk::DiskScan, String> {
    let started = std::time::Instant::now();
    let source = source_id.as_deref().unwrap_or("ssh").to_string();
    let (scan_id, cancel) = register_scan(&source, scan_id)?;
    let _guard = ScanGuard(scan_id.clone());
    let conn = ssh_conn_state(state.inner(), &asset).await?;
    let root = if path.trim().is_empty() { "/".to_string() } else { path };
    let q = shell_quote(&root);
    let err_file = format!("/tmp/.lm-disk-err-{}",
        scan_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect::<String>());
    // 只读采集：文件 allocated(512B块)/apparent/mtime + 全部目录
    // （建目录索引供下钻，含空目录）+ 未读目录
    let cmd = format!(
        "find {q} -xdev \\( -path /proc -o -path /sys -o -path /dev \\) -prune -o -type f -printf 'f\\t%b\\t%s\\t%T@\\t%p\\n' 2>{err_file}; \
         find {q} -xdev \\( -path /proc -o -path /sys -o -path /dev \\) -prune -o -type d -printf 'd\\t0\\t0\\t%T@\\t%p\\n' 2>/dev/null; \
         sed -n \"s/^find: '\\(.*\\)': Permission denied/u\\t0\\t0\\t0\\t\\1/p\" {err_file} 2>/dev/null; rm -f {err_file}"
    );
    // P05：逐 chunk 切行增量聚合，限单行 64KiB / 总输出 1GiB，
    // 不再全量 String 收集。超限行跳过并计数，超总限停拉并注明。
    const MAX_LINE_BYTES: usize = 64 * 1024;
    const MAX_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
    let mut agg = lm_monitor::disk::RemoteDiskAggregator::new(&root);
    let mut pending: Vec<u8> = Vec::new();
    let mut skipping_long_line = false;
    let mut skipped_long_lines = 0u64;
    let feed = |agg: &mut lm_monitor::disk::RemoteDiskAggregator, raw: &[u8]| {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim_end_matches('\r');
        // %b 是 512 字节块数，换算 allocated 字节
        let mut it = line.splitn(5, '\t');
        if let (Some("f"), Some(blocks), Some(app), Some(mt), Some(p)) =
            (it.next(), it.next(), it.next(), it.next(), it.next())
        {
            let alloc = blocks.parse::<u64>().unwrap_or(0).saturating_mul(512);
            agg.feed_line(&format!("f\t{alloc}\t{app}\t{mt}\t{p}"));
        } else {
            agg.feed_line(line);
        }
    };
    let mut fed_lines: u64 = 0;
    let mut fed_bytes: u64 = 0;
    let mut last_progress = std::time::Instant::now();
    let outcome = conn
        .exec_command_streaming(&cmd, MAX_TOTAL_BYTES, |chunk| {
            // M01：取消即返回 Err，流式执行随即关 channel，
            // 远端 find 失去输出通道停止；进度带 source/scan 路由。
            if cancel.load(Ordering::Relaxed) {
                return Err("扫描已取消".to_string());
            }
            fed_bytes += chunk.len() as u64;
            fed_lines += chunk.iter().filter(|b| **b == b'\n').count() as u64;
            if last_progress.elapsed() >= std::time::Duration::from_millis(250) {
                last_progress = std::time::Instant::now();
                let _ = app.emit("disk-scan-progress", serde_json::json!({
                    "sourceId": source, "scanId": scan_id,
                    "scanned": fed_lines, "bytes": fed_bytes,
                }));
            }
            let mut rest = chunk;
            while !rest.is_empty() {
                if skipping_long_line {
                    match rest.iter().position(|b| *b == b'\n') {
                        Some(pos) => {
                            skipping_long_line = false;
                            rest = &rest[pos + 1..];
                        }
                        None => return Ok(()),
                    }
                    continue;
                }
                match rest.iter().position(|b| *b == b'\n') {
                    Some(pos) => {
                        if pending.len() + pos > MAX_LINE_BYTES {
                            skipped_long_lines += 1;
                        } else {
                            pending.extend_from_slice(&rest[..pos]);
                            feed(&mut agg, &pending);
                        }
                        pending.clear();
                        rest = &rest[pos + 1..];
                    }
                    None => {
                        if pending.len() + rest.len() > MAX_LINE_BYTES {
                            skipped_long_lines += 1;
                            skipping_long_line = true;
                            pending.clear();
                        } else {
                            pending.extend_from_slice(rest);
                        }
                        return Ok(());
                    }
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| {
            if cancel.load(Ordering::Relaxed) {
                "扫描已取消（远端采集通道已关闭）".to_string()
            } else { friendly(e) }
        })?;
    if cancel.load(Ordering::Relaxed) {
        return Err("扫描已取消（远端采集通道已关闭）".into());
    }
    if !pending.is_empty() && !skipping_long_line {
        feed(&mut agg, &pending);
    }
    let mut scan = agg.finish(started);
    if outcome.truncated {
        scan.notes.push("远程采集输出超过 1GiB 上限已停拉，结果不完整；缩小扫描根目录重扫".into());
    }
    if skipped_long_lines > 0 {
        scan.notes.push(format!("{skipped_long_lines} 行路径超过 64KiB 已跳过"));
    }
    // df 对账 + inode + 已删未释放
    let df_cmd = format!(
        "df -B1 --output=size,used,avail {q} 2>/dev/null | tail -1; \
         df -i --output=itotal,iused {q} 2>/dev/null | tail -1; \
         (lsof +L1 2>/dev/null | awk 'NR>1 {{print $7\"\\t\"$1\"\\t\"$2\"\\t\"$9}}' | head -50) || echo __NO_LSOF__"
    );
    if let Ok(df) = conn.exec_command(&df_cmd).await {
        let mut rec = lm_monitor::disk::DiskReconcile::default();
        let mut ls = df.stdout.lines();
        if let Some(l) = ls.next() {
            let v: Vec<u64> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if v.len() == 3 { rec.df_total = v[0]; rec.df_used = v[1]; rec.df_avail = v[2]; }
        }
        if let Some(l) = ls.next() {
            let v: Vec<u64> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if v.len() == 2 { rec.inode_total = v[0]; rec.inode_used = v[1]; }
        }
        for l in ls {
            if l.contains("__NO_LSOF__") { continue; }
            rec.checked_deleted_open = true;
            let mut it = l.splitn(4, '\t');
            if let (Some(size), Some(proc), Some(pid), Some(p)) = (it.next(), it.next(), it.next(), it.next()) {
                rec.deleted_open_bytes += size.parse::<u64>().unwrap_or(0);
                if rec.deleted_open.len() < 20 {
                    rec.deleted_open.push(format!("{proc}({pid}) {p}"));
                }
            }
        }
        if !rec.checked_deleted_open {
            scan.notes.push("已删未释放未查（服务器无 lsof 或无权限）".into());
        }
        scan.reconcile = Some(rec);
    }
    register_index(&source, &mut scan);
    Ok(scan)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiskDeleteResult {
    pub path: String,
    pub ok: bool,
    pub error: String,
}

#[tauri::command]
pub(crate) async fn disk_delete_local(paths: Vec<String>) -> Vec<DiskDeleteResult> {
    paths.into_iter().map(|p| match lm_monitor::disk::trash_local(&p) {
        Ok(()) => DiskDeleteResult { path: p, ok: true, error: String::new() },
        Err(e) => DiskDeleteResult { path: p, ok: false, error: e },
    }).collect()
}

#[tauri::command]
pub(crate) async fn disk_delete_ssh(
    state: State<'_, AppState>,
    asset: Asset,
    paths: Vec<String>,
) -> Result<Vec<DiskDeleteResult>, String> {
    let conn = ssh_conn_state(state.inner(), &asset).await?;
    let mut results = Vec::new();
    for p in paths {
        let (_, _, forbidden) = lm_monitor::disk::category_of(&p);
        if forbidden || p == "/" || !p.starts_with('/') {
            results.push(DiskDeleteResult { path: p, ok: false, error: "禁删清单内或路径不合法".into() });
            continue;
        }
        let cmd = format!("rm -rf -- {}", shell_quote(&p));
        match conn.exec_command(&cmd).await {
            Ok(out) if out.exit_code == Some(0) =>
                results.push(DiskDeleteResult { path: p, ok: true, error: String::new() }),
            Ok(out) => results.push(DiskDeleteResult {
                path: p, ok: false,
                error: if out.stderr.trim().is_empty() { "删除失败".into() } else { out.stderr.trim().to_string() },
            }),
            Err(e) => results.push(DiskDeleteResult { path: p, ok: false, error: friendly(e) }),
        }
    }
    Ok(results)
}
