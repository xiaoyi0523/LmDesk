use super::*;

// ---------- disk_cleanup_safe：只删知识库 safe 级垃圾 ----------
// SSH 扫描候选文件 -> lm-monitor 磁盘知识库分级，只删 safe；
// forbidden/caution/unknown 一律不删。未预授权只产出待确认清单进动态；
// 预授权范围受 max_bytes/max_items 上限约束，超限中止不删并告警；
// 删除逐项记录，删后复扫对账，结果进智能动态。
pub(crate) async fn disk_cleanup_safe_action<R: tauri::Runtime>(ctx: &Ctx<R>, _step: &Value, target: &Value, cfg: &Value) -> ActionOut {
    let asset_id = { let a = s(target, "asset_id");
        if a.is_empty() { s(cfg, "asset_id") } else { a } };
    let roots: Vec<String> = cfg.get("paths").and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()) .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| {
            let p = s(cfg, "path");
            if p.is_empty() { vec!["/var/log".into(), "/tmp".into(), "/var/cache".into()] } else { vec![p] } });
    let max_bytes = u(cfg, "max_bytes", 5 * 1024 * 1024 * 1024);
    let max_items = u(cfg, "max_items", 1000) as usize;
    let min_age_days = u(cfg, "min_age_days", 1);
    let scan_limit = u(cfg, "scan_limit", 20000).clamp(100, 100000);
    let preauthorized = b(cfg, "preauthorized") || b(&ctx.spec, "preauthorized"); enum Chan { Ssh(Asset), Local }
    let chan = if asset_id.is_empty() { Chan::Local } else {
        let assets = with_store_state(&ctx.state, |st| st.list(None).map_err(friendly))?;
        let asset = assets.into_iter().find(|a|
            lm_core::safety::normalize_id(&a.id)
                == lm_core::safety::normalize_id(&asset_id)) .ok_or_else(|| format!("目标缺失：SSH 连接 {asset_id} 已被删除"))?;
        if asset.kind != AssetKind::Ssh {
            return Err("disk_cleanup_safe 目标须为 SSH 服务器（或本机）".into()); }
        Chan::Ssh(asset) };
    let run = |cmd: String| {
        let chan_ref = &chan;
        let state = ctx.state.clone(); async move {
            match chan_ref { Chan::Ssh(asset) => {
                    let conn = ssh_conn_state(&state, asset).await?;
                    let out = conn.exec_command(&cmd).await.map_err(friendly)?; Ok::<String, String>(out.stdout) }
                Chan::Local => {
                    let out = tokio::process::Command::new("sh") .args(["-c", &cmd]).kill_on_drop(true)
                        .output().await.map_err(friendly)?; Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } } } };
    let df_avail = |text: String| text.trim().parse::<i64>().unwrap_or(0);
    let df_before = df_avail(run( "df -B1 --output=avail / 2>/dev/null | tail -1".into()) .await.unwrap_or_default());
    let age = if min_age_days > 0 { format!("-mmin +{}", min_age_days * 1440) } else { String::new() };
    let scan_cmd = format!( "for d in {}; do find \"$d\" -xdev -type f {age} \
         -printf '%s\\t%p\\n' 2>/dev/null; done | head -n {scan_limit}", roots.iter().map(|r| shell_quote_pub(r))
            .collect::<Vec<_>>().join(" "));
    let scan_out = run(scan_cmd.clone()).await?;
    let mut candidates: Vec<(u64, String, String)> = Vec::new();
    let mut skipped = std::collections::BTreeMap::new();
    for line in scan_out.lines() {
        let Some((size, path)) = line.split_once('\t') else { continue; };
        let Ok(size) = size.trim().parse::<u64>() else { continue; };
        let knowledge = lm_monitor::disk_knowledge::identify(path);
        if knowledge.level == "safe" { candidates.push((size, path.to_string(), knowledge.title.to_string())); } else {
            *skipped.entry(knowledge.level).or_insert(0usize) += 1; } }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let total_bytes: u64 = candidates.iter().map(|c| c.0).sum();
    let summary = json!({ "roots": roots, "candidate_count": candidates.len(), "candidate_bytes": total_bytes,
        "skipped_by_level": skipped, "max_bytes": max_bytes, "max_items": max_items, "preauthorized": preauthorized,
        "items": candidates.iter().take(100).map(|(size, path, title)| json!({
            "path": path, "bytes": size, "title": title, "level": "safe" })) .collect::<Vec<_>>() });
    let feed = |title: &str, level: &str, text: String| {
        let _ = ctx.app.emit("schedule-feed", json!({ "title": title,
            "text": text, "level": level, "schedule_id": ctx.schedule.id, "at": now_secs() * 1000 })); };
    if total_bytes > max_bytes || candidates.len() > max_items { feed("磁盘清理超限中止", "warning", format!(
            "任务「{}」safe 候选 {} 项 {} 字节，超过预授权上限 \
             （{max_items} 项/{max_bytes} 字节），未删除任何文件", ctx.schedule.name, candidates.len(), total_bytes));
        return fail(format!("safe 候选 {} 项 {} 字节超过上限 \
            （{max_items} 项/{max_bytes} 字节），中止不删\n{}", candidates.len(), total_bytes, trunc_pub(&summary.to_string()))); }
    if !preauthorized { feed("磁盘清理待确认", "info", format!( "任务「{}」发现可清理垃圾 {} 项共 {} 字节（仅 safe 级），\
             未预授权，未自动删除；确认后在任务中开启 preauthorized", ctx.schedule.name, candidates.len(), total_bytes));
        let mut extracted = Map::new(); extracted.insert("pending_confirmation".into(), json!(true));
        extracted.insert("candidate_count".into(), json!(candidates.len()));
        extracted.insert("candidate_bytes".into(), json!(total_bytes));
        return Ok((format!("待确认：可清理 {} 项共 {} 字节（仅 safe 级，\
            禁删/谨慎/未识别已跳过），未预授权未删除\n{}", candidates.len(), total_bytes, trunc_pub(&summary.to_string())), extracted)); }
    let sudo = if b(cfg, "sudo") { "sudo -n " } else { "" };
    let mut records: Vec<Value> = Vec::new();
    let mut deleted_bytes = 0u64;
    for chunk in candidates.chunks(100) {
        let list = chunk.iter().map(|(_, p, _)| shell_quote_pub(p)) .collect::<Vec<_>>().join(" ");
        let cmd = format!("{sudo}rm -f -- {list}; \
            for f in {list}; do [ -e \"$f\" ] && echo \"FAIL\\t$f\"; done; echo DONE");
        let out = run(cmd).await.unwrap_or_else(|e| format!("FAIL\t{e}"));
        let failed: std::collections::HashSet<String> = out.lines()
            .filter_map(|l| l.strip_prefix("FAIL\t").map(str::to_string)) .collect();
        for (size, path, title) in chunk {
            let ok = !failed.contains(path);
            if ok { deleted_bytes += size; }
            records.push(json!({ "path": path, "bytes": size, "title": title,
                "status": if ok { "deleted" } else { "failed" } })); } }
    let rescan_out = run(scan_cmd).await.unwrap_or_default();
    let remaining_bytes: u64 = rescan_out.lines().filter_map(|line| {
        let (size, path) = line.split_once('\t')?;
        if lm_monitor::disk_knowledge::identify(path).level == "safe" { size.trim().parse::<u64>().ok() } else { None }
    }).sum();
    let df_after = df_avail(run( "df -B1 --output=avail / 2>/dev/null | tail -1".into()) .await.unwrap_or_default());
    let deleted_count = records.iter() .filter(|r| r["status"] == "deleted").count();
    let result = json!({ "deleted_count": deleted_count, "deleted_bytes": deleted_bytes,
        "remaining_safe_bytes": remaining_bytes, "df_avail_before": df_before, "df_avail_after": df_after,
        "df_freed_bytes": df_after - df_before, "records": records }); feed("磁盘清理完成", "info", format!(
        "任务「{}」删除 safe 垃圾 {deleted_count} 项共 {deleted_bytes} 字节，\
         复扫剩余 safe {remaining_bytes} 字节，df 可用变化 {} 字节", ctx.schedule.name, df_after - df_before));
    audit_event(&ctx.state, "schedule", "disk_cleanup_safe", lm_core::AuditResult::Completed, &ctx.schedule.id,
        &format!("删除 safe 垃圾 {deleted_count} 项 {deleted_bytes} 字节"));
    let mut extracted = Map::new(); extracted.insert("deleted_count".into(), json!(deleted_count));
    extracted.insert("deleted_bytes".into(), json!(deleted_bytes));
    extracted.insert("pending_confirmation".into(), json!(false));
    Ok((format!("磁盘清理完成：删除 {deleted_count}/{} 项共 {deleted_bytes} 字节，\
        复扫剩余 safe {remaining_bytes} 字节，df 可用变化 {} 字节\n{}", candidates.len(), df_after - df_before,
        trunc_pub(&result.to_string())), extracted)) }
