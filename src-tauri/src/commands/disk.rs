//! 磁盘分析命令：本地扫描（进度事件+取消）、SSH 流式采集+df 对账、
//! 目录索引下钻查询（一次扫描逐级浏览）、收集器删除（本地回收站 /
//! SSH 永久删，禁删清单后端复核）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tauri::Emitter;

use crate::*;

static DISK_CANCEL: AtomicBool = AtomicBool::new(false);

/// 目录索引注册表：按数据源只留最近一次扫描的索引（新扫描替换旧的，
/// 旧 index_id 随即失效，前端收到失效错误后重新扫描）。下钻/返回
/// 只查这里，不再扫磁盘；手动刷新或删除后重扫才会换新索引。
static DISK_INDEXES: Mutex<Option<HashMap<String, (String, Arc<lm_monitor::disk_index::DiskIndex>)>>> =
    Mutex::new(None);
static DISK_INDEX_SEQ: AtomicU64 = AtomicU64::new(0);

fn register_index(source_id: &str, scan: &mut lm_monitor::disk::DiskScan) {
    if let Some(index) = scan.index.take() {
        let id = format!("{}#{}", scan.root,
            DISK_INDEX_SEQ.fetch_add(1, Ordering::Relaxed) + 1);
        scan.index_id = id.clone();
        let mut guard = DISK_INDEXES.lock().unwrap();
        guard.get_or_insert_with(HashMap::new)
            .insert(source_id.to_string(), (id, index));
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
    index.view(&path)
}

#[tauri::command]
pub(crate) async fn disk_scan_local<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    path: String,
    source_id: Option<String>,
) -> Result<lm_monitor::disk::DiskScan, String> {
    DISK_CANCEL.store(false, Ordering::Relaxed);
    let mut scan = tokio::task::spawn_blocking(move || {
        let progress = |scanned: u64, bytes: u64| {
            let _ = app.emit("disk-scan-progress", serde_json::json!({ "scanned": scanned, "bytes": bytes }));
        };
        lm_monitor::disk::scan_local(&path, &DISK_CANCEL, &progress)
    }).await.map_err(|e| e.to_string())??;
    register_index(source_id.as_deref().unwrap_or("local"), &mut scan);
    Ok(scan)
}

#[tauri::command]
pub(crate) fn disk_scan_cancel() {
    DISK_CANCEL.store(true, Ordering::Relaxed);
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[tauri::command]
pub(crate) async fn disk_scan_ssh(
    state: State<'_, AppState>,
    asset: Asset,
    path: String,
    source_id: Option<String>,
) -> Result<lm_monitor::disk::DiskScan, String> {
    let started = std::time::Instant::now();
    let conn = ssh_conn_state(state.inner(), &asset).await?;
    let root = if path.trim().is_empty() { "/".to_string() } else { path };
    let q = shell_quote(&root);
    // 只读采集：文件 allocated(512B块)/apparent/mtime + 全部目录
    // （建目录索引供下钻，含空目录）+ 未读目录
    let cmd = format!(
        "find {q} -xdev \\( -path /proc -o -path /sys -o -path /dev \\) -prune -o -type f -printf 'f\\t%b\\t%s\\t%T@\\t%p\\n' 2>/tmp/.lm-disk-err; \
         find {q} -xdev \\( -path /proc -o -path /sys -o -path /dev \\) -prune -o -type d -printf 'd\\t0\\t0\\t%T@\\t%p\\n' 2>/dev/null; \
         sed -n \"s/^find: '\\(.*\\)': Permission denied/u\\t0\\t0\\t0\\t\\1/p\" /tmp/.lm-disk-err 2>/dev/null; rm -f /tmp/.lm-disk-err"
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
    let outcome = conn
        .exec_command_streaming(&cmd, MAX_TOTAL_BYTES, |chunk| {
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
        .map_err(friendly)?;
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
    register_index(source_id.as_deref().unwrap_or("ssh"), &mut scan);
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
