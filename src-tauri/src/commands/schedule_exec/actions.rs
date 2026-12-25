use super::*;

// ---------- 动作执行（全集） ----------
pub(super) fn shell_quote(v: &str) -> String { format!("'{}'", v.replace('\'', "'\\''")) }
pub(super) async fn local_cmd(cmdline: &str, cfg: &Value, extra_env: &[(&str, String)])
    -> Result<String, ActionFailure> {
    if cmdline.trim().is_empty() {
        return Err(ActionFailure::pre_dispatch("命令为空")); }
    let mut cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("cmd"); c.args(["/C", cmdline]); c } else {
        let shell = { let sh = s(cfg, "shell");
            if sh.is_empty() { "sh".into() } else { sh } };
        let mut c = tokio::process::Command::new(shell); c.args(["-c", cmdline]); c }; cmd.env_clear().kill_on_drop(true);
    for k in ["PATH", "HOME", "USER", "LANG", "TERM", "SHELL", "TMPDIR", "TZ", "SystemRoot", "windir", "ComSpec", "PATHEXT"] {
        if let Ok(v) = std::env::var(k) { cmd.env(k, v); } }
    if let Some(env) = cfg.get("env").and_then(|v| v.as_object()) {
        for (k, v) in env { cmd.env(k, v.as_str().unwrap_or("")); } }
    for (k, v) in extra_env { cmd.env(k, v); }
    let cwd = s(cfg, "cwd");
    if !cwd.is_empty() { cmd.current_dir(crate::settings_backend::expand_home(&cwd)); }
    // spawn 失败 = 没派发；退出码非零 = 可能已部分生效
    let out = cmd.output().await
        .map_err(|e| ActionFailure::pre_dispatch(format!("启动命令失败：{e}")))?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    if !err.trim().is_empty() { text.push_str("\n[stderr]\n"); text.push_str(&err); }
    if out.status.success() { Ok(if text.trim().is_empty() { "执行成功（无输出）".into() } else { text }) } else {
        Err(ActionFailure::unknown(format!("退出码 {:?}\n{}", out.status.code(), text))) } }
pub(super) async fn ssh_cmd(state: &AppState, asset: &Asset, cmdline: &str)
    -> Result<String, ActionFailure> {
    // 建连失败 = 没送达；exec 断开/退出码非零 = 可能已生效
    let conn = ssh_conn_state(state, asset).await
        .map_err(ActionFailure::pre_dispatch)?;
    let out = conn.exec_command(cmdline).await
        .map_err(|e| ActionFailure::unknown(friendly(e)))?;
    let mut text = out.stdout.clone();
    if !out.stderr.trim().is_empty() { text.push_str("\n[stderr]\n"); text.push_str(&out.stderr); }
    match out.exit_code { Some(0) | None => Ok(if text.trim().is_empty() {
            "执行成功（无输出）".into() } else { text }),
            Some(code) => Err(ActionFailure::unknown(format!("远端退出码 {code}\n{text}"))), } }
pub(super) fn danger_gate<R: tauri::Runtime>(ctx: &Ctx<R>, step: &Value, cfg: &Value, asset: Option<&Asset>)
    -> Result<(), String> {
    let action = s(step, "action");
    if action == "disk_cleanup_safe" { return Ok(()); } // 自带预授权门禁
    // S07 递归分类：url 写方法/loop 内层/subtask/report/notify 按写
    if !step_is_write(step) { return Ok(()); }
    let preauthorized = b(cfg, "preauthorized") || b(&ctx.spec, "preauthorized")
        || ctx.schedule.payload.get("preauthorized") .and_then(|v| v.as_bool()).unwrap_or(false);
    let level = {
        let d = s(&ctx.spec, "danger_level");
        match d.as_str() { "high" | "critical" => 3, "medium" => 2, "low" => 1,
            // 递归判写但动作名危险级为 0 的（url POST/loop 等）至少按普通写
            _ => sl::danger_of(&action).max(1) } };
    if let Some(asset) = asset {
        let env = lm_core::safety::env_of_extra(&asset.extra);
        if env.needs_protection() && level >= 2 && !preauthorized {
            return Err(format!("目标「{}」为{}环境，{}为敏感动作，\
                需在任务中预授权（preauthorized）或加审批步，未执行", asset.name, env.label(), action)); }
        if matches!(action.as_str(), "sql" | "sync" | "cleanup_data") { ensure_asset_writable(asset, "定时任务写入")?; } }
    Ok(()) }
pub(super) fn done(text: String) -> ActionOut { Ok((text, Map::new())) }
pub(crate) fn extract_from(step: &Value, output: &str, parsed: &Value, headers: &StdHashMap<String, String>) -> Map<String, Value> {
    match step.get("extract") {
        Some(spec) if !spec.is_null() => sl::extract_vars(spec, output, parsed, headers), _ => Map::new(), } }
pub(super) fn run_action<R: tauri::Runtime>(ctx_o: Ctx<R>, step_o: Value, target_o: Value, vars_o: Map<String, Value>)
    -> std::pin::Pin<Box<dyn std::future::Future<Output = ActionOut> + Send>> {
    Box::pin(async move {
    let (ctx, step, target, vars) = (&ctx_o, &step_o, &target_o, &vars_o);
    // S06：每目标派发前查取消（含 loop/subtask 内层），已取消不派发
    if ctx.cancelled() {
        return Err(ActionFailure::cancelled("运行已取消，未派发"));
    }
    let action = s(step, "action");
    let raw_cfg = step.get("config").cloned().unwrap_or_else(|| json!({}));
    // 目标变量注入后渲染 config（密钥渲染后只进执行、不进日志：输出统一脱敏）
    let mut v = vars.clone(); v.insert("target".into(), json!({ "name": s(target, "label"), "type": s(target, "type"),
        "host": s(target, "host"), "port": target.get("port").cloned() .unwrap_or(Value::Null),
        "asset_id": s(target, "asset_id"), "container": s(target, "container"),
        "idempotency_key": s(target, "_idempotency_key") }));
    // 派发前失败（渲染/找连接/危险门禁）明确分类，可安全重试
    let cfg = sl::render_value(&raw_cfg, &v)
        .map_err(|e| ActionFailure::pre_dispatch(format!("变量渲染失败：{e}")))?;
    let asset_id = {
        let a = s(target, "asset_id");
        if a.is_empty() { s(&cfg, "asset_id") } else { a } };
    let asset = if asset_id.is_empty() { None }
        else { Some(find_asset_id(&ctx.state, &asset_id)
            .map_err(ActionFailure::pre_dispatch)?) };
    danger_gate(ctx, step, &cfg, asset.as_ref())
        .map_err(ActionFailure::no_effect)?;
    let need_asset = |what: &str| asset.clone() .ok_or_else(|| format!("{what} 须选择目标连接"));
    let body = { let b1 = s(&cfg, "command"); let b2 = s(&cfg, "body");
        let b3 = s(&cfg, "script"); let b4 = s(&cfg, "sql");
        [b1, b2, b3, b4].into_iter().find(|x| !x.is_empty()).unwrap_or_default() };
    match action.as_str() { "local_command" | "script" => {
            let out = local_cmd(&body, &cfg,
                &[("LM_IDEMPOTENCY_KEY", s(target, "_idempotency_key"))]).await?;
            Ok((out.clone(), extract_from(step, &out, &Value::Null, &Default::default()))) }
        "ssh_command" => {
            let a = need_asset("SSH 命令")?;
            let cmd = if b(&cfg, "sudo") { format!("sudo -n {body}") } else { body };
            let out = ssh_cmd(&ctx.state, &a, &cmd).await?;
            Ok((out.clone(), extract_from(step, &out, &Value::Null, &Default::default()))) }
        "docker_command" => {
            let a = need_asset("Docker 命令")?;
            let container = { let c = s(target, "container");
                if c.is_empty() { s(&cfg, "container") } else { c } };
            if container.is_empty() { return Err("Docker 命令须填容器名/ID".into()); }
            let client = docker_client_cached(&ctx.state, &a).await?;
            let out = client.exec(&container, vec!["sh".into(), "-c".into(), body]).await.map_err(friendly)?;
            Ok((out.clone(), extract_from(step, &out, &Value::Null, &Default::default()))) }
        "terminal_script" => {
            // 逐行发送并等每行完成（非交互 PTY 提示符等待，交互式程序请用命令类）
            let mut lines_out = Vec::new();
            for line in body.lines().map(str::trim).filter(|l| !l.is_empty()) {
                if ctx.cancelled() {
                    return Err(ActionFailure::applied(
                        "终端脚本已取消：后续行未执行（已执行行见运行记录）"));
                }
                let r = match &asset { Some(a) if a.kind == AssetKind::Ssh => ssh_cmd(&ctx.state, a, line).await,
                    _ => local_cmd(line, &cfg, &[]).await, };
                match r { Ok(o) => lines_out.push(format!("$ {line}\n{o}")), Err(e) => {
                        lines_out.push(format!("$ {line}\n{e}"));
                        if cfg.get("stop_on_error").and_then(|x| x.as_bool())
                            != Some(false) {
                            return fail(lines_out.join("\n")); } } } }
            done(lines_out.join("\n")) }
        "sql" => {
            let a = need_asset("执行 SQL")?;
            if lm_ai::tools::sql_is_write(&body) {
                let env = lm_core::safety::env_of_extra(&a.extra);
                if env.needs_protection() && !b(&cfg, "preauthorized")
                    && !b(&ctx.spec, "preauthorized") {
                    return fail(format!("目标「{}」为{}环境，写 SQL 需预授权，未执行", a.name, env.label())); }
                ensure_asset_writable(&a, "定时 SQL 写入")?; }
            let driver = driver_for(a.kind)?;
            let params = resolve_db_params(&ctx.state, &a).await?;
            let results = driver.execute(&params, &body).await.map_err(friendly)?;
            let first = results.first().and_then(|r| r.rows.first()).cloned() .unwrap_or_default();
            let parsed = json!({ "rows": results.iter().map(|r| json!({ "columns": r.columns, "rows": r.rows.iter().take(100)
                    .cloned().collect::<Vec<_>>(), "affected": r.affected })) .collect::<Vec<_>>(), "first_row": first });
            let summary = results.iter().map(|r| format!( "返回 {} 行，影响 {} 行{}", r.rows.len(), r.affected,
                if r.truncated { "（已截断）" } else { "" })) .collect::<Vec<_>>().join("；");
            let out = format!("{summary}\n{}", trunc(&parsed.to_string(), 4096));
            Ok((out, extract_from(step, &parsed.to_string(), &parsed, &Default::default()))) }
        "backup_db" => {
            let a = need_asset("备份库")?;
            let dir = { let d = s(&cfg, "dir");
                if d.is_empty() { "~/lmdesk-backups".into() } else { d } };
            let dir_path = crate::settings_backend::expand_home(&dir);
            let scope = lm_db::workbench::BackupScope { tables: cfg.get("tables").and_then(|x| x.as_array())
                    .map(|arr| arr.iter().filter_map(|t| t.as_str() .map(str::to_string)).collect()).unwrap_or_default(),
                include_structure: cfg.get("include_structure") .and_then(|x| x.as_bool()).unwrap_or(true),
                include_data: cfg.get("include_data") .and_then(|x| x.as_bool()).unwrap_or(true), };
            let schema = { let sc = s(&cfg, "schema");
                if sc.is_empty() { a.database.clone() } else { Some(sc) } };
            // D02 隔离：定时备份带本任务 plan_id 且非手工，轮换只清同任务
            // 同连接/同库/同范围的自动备份；手工与旧清单永不参加。
            let plan_id = format!("schedule:{}", ctx.schedule.id);
            let manifest = create_backup_with_origin(&ctx.state, &a, schema.as_deref(), &scope,
                &dir_path.to_string_lossy(),
                &BackupOrigin { plan_id: Some(plan_id.clone()), manual: false }).await?;
            let keep = u(&cfg, "keep", 0) as usize;
            let mut rotated = 0usize;
            let mut rotate_errors: Vec<String> = Vec::new();
            if keep > 0 {
                let mut all = list_manifests(&dir_path.to_string_lossy());
                all.retain(|m| !m.manual
                    && m.plan_id.as_deref() == Some(plan_id.as_str())
                    && m.asset_id.as_deref() == Some(a.id.as_str())
                    && m.schema == schema && m.scope == scope);
                all.sort_by(|x, y| y.created_at.cmp(&x.created_at));
                for old in all.iter().skip(keep) {
                    // 文件名防路径穿越：只允许同目录纯文件名
                    let plain = |n: &str| !n.is_empty() && !n.contains(['/', '\\'])
                        && n != "." && n != "..";
                    if !plain(&old.file) || !plain(&old.id) {
                        rotate_errors.push(format!("{}：清单文件名异常，未删除", old.id));
                        continue; }
                    match std::fs::remove_file(dir_path.join(&old.file)) {
                        Ok(()) => { rotated += 1;
                            if let Err(e) = std::fs::remove_file(
                                dir_path.join(format!("{}.manifest.json", old.id))) {
                                rotate_errors.push(format!("{}：清单删除失败 {e}", old.id)); } }
                        Err(e) => rotate_errors.push(
                            format!("{}：备份文件删除失败 {e}", old.file)), } } }
            let rotate_note = if rotate_errors.is_empty() { String::new() }
                else { format!("；轮换失败 {} 项：{}", rotate_errors.len(),
                    rotate_errors.join("；")) };
            done(format!("备份完成：{}（{} 字节，{} 张表），轮换清理 {rotated} 份{rotate_note}",
                dir_path.join(&manifest.file).display(), manifest.bytes, manifest.table_rows.len())) }
        "backup" => {
            if asset.is_some() {
                let mut st = step.clone(); st["action"] = json!("backup_db");
                return run_action(ctx.clone(), st, target.clone(), vars.clone()).await; }
            let dir = { let d = s(&cfg, "dir");
                if d.is_empty() { "~/lmdesk-backups".into() } else { d } };
            done(format!("连接库已备份到 {}", backup_to_dir(&ctx.state, &dir)?)) }
        "sync" => {
            let a = need_asset("数据同步")?;
            let items_raw = cfg.get("items").cloned() .ok_or("同步步骤未配置 items（同步项）")?;
            let items: Vec<lm_db::sync::SyncItem> = serde_json::from_value(items_raw) .map_err(|e| format!("同步项格式无效：{e}"))?;
            if items.is_empty() { return Err("同步项为空，未执行".into()); }
            let report = db_sync_execute(ctx.app.clone(), ctx.app.state::<AppState>(), a, items).await?;
            if report.failed.is_empty() { done(format!("同步完成 {}/{} 项", report.success, report.total)) } else {
                let msg = format!("同步部分失败 {}/{}：{}", report.success, report.total,
                    report.failed.iter().map(|f| f.error.clone()) .collect::<Vec<_>>().join("；"));
                // 已有项成功 = 已部分生效，重试整步会重复写成功项
                Err(if report.success > 0 { ActionFailure::applied(msg) }
                    else { ActionFailure::unknown(msg) }) } }
        "cleanup_data" => {
            let a = need_asset("清理旧数据")?; ensure_asset_writable(&a, "清理旧数据")?;
            let table = s(&cfg, "table");
            let where_clause = s(&cfg, "where");
            if table.is_empty() { return Err("清理须填表名".into()); }
            if where_clause.is_empty() && !b(&cfg, "allow_all") {
                return Err("清理须填 where 条件（全表清理须显式 allow_all）".into()); }
            if !table.chars().all(|c| c.is_alphanumeric() || "._".contains(c)) {
                return Err("表名含非法字符".into()); }
            let driver = driver_for(a.kind)?;
            let params = resolve_db_params(&ctx.state, &a).await?;
            let cond = if where_clause.is_empty() { "1=1".into() } else { where_clause };
            // S10：不能可靠限行的数据库直接拒绝，不走整条 DELETE
            if !matches!(a.kind, AssetKind::Mysql | AssetKind::Doris
                | AssetKind::Starrocks | AssetKind::Postgres | AssetKind::Sqlite) {
                return Err(ActionFailure::pre_dispatch(format!(
                    "{} 不支持限行删除，拒绝执行清理（未删除任何行）", a.kind.as_str())));
            }
            let count_sql = format!("SELECT COUNT(*) FROM {table} WHERE {cond}");
            // S10：COUNT 失败/结果无法解析一律拒绝，不默认 0 放行
            let preview = driver.execute(&params, &count_sql).await
                .map_err(|e| ActionFailure::pre_dispatch(format!(
                    "清理前 COUNT 失败，拒绝执行：{}", friendly(e))))?
                .first().and_then(|r| r.rows.first()).and_then(|r| r.first())
                .and_then(|x| x.as_u64()
                    .or_else(|| x.as_i64().filter(|i| *i >= 0).map(|i| i as u64))
                    .or_else(|| x.as_str().and_then(|s| s.parse::<u64>().ok())))
                .ok_or_else(|| ActionFailure::pre_dispatch(
                    "清理前 COUNT 结果无法解析，拒绝执行（未删除任何行）"))?;
            let max_rows = u(&cfg, "max_rows", 100_000);
            if preview > max_rows {
                return fail(format!("预览影响 {preview} 行，超过上限 {max_rows}，未执行")); }
            let batch = u(&cfg, "batch_size", 1000).clamp(1, 100_000);
            let mut deleted = 0u64;
            loop {
                // S10 硬上限：逐批按剩余额度限行，deleted 不得超 max_rows
                let limit = cleanup_batch_limit(deleted, max_rows, batch);
                if limit == 0 { break; }
                if ctx.cancelled() {
                    return Err(ActionFailure::applied(format!(
                        "清理已取消：已删除 {deleted} 行（上限 {max_rows}），后续批次未执行")));
                }
                let sql = match a.kind { AssetKind::Mysql | AssetKind::Doris | AssetKind::Starrocks =>
                        format!("DELETE FROM {table} WHERE {cond} LIMIT {limit}"),
                    AssetKind::Postgres => format!( "DELETE FROM {table} WHERE ctid IN \
                         (SELECT ctid FROM {table} WHERE {cond} LIMIT {limit})"), AssetKind::Sqlite => format!(
                        "DELETE FROM {table} WHERE rowid IN \
                         (SELECT rowid FROM {table} WHERE {cond} LIMIT {limit})"),
                    _ => unreachable!("已在上方拒绝不支持限行的数据库"), };
                let affected = driver.execute(&params, &sql).await
                    .map_err(|e| ActionFailure::unknown(format!(
                        "清理批次失败（已删除 {deleted} 行，本批是否生效未知）：{}",
                        friendly(e))))?
                    .iter().map(|r| r.affected).sum::<u64>();
                if affected > limit {
                    return Err(ActionFailure::applied(format!(
                        "清理实际删除 {affected} 行超过本批额度 {limit}（累计 {} 行），已停止后续批次，请核对",
                        deleted + affected)));
                }
                deleted += affected;
                if affected < limit { break; } }
            done(format!("清理完成：预览 {preview} 行，实际删除 {deleted} 行（上限 {max_rows}）")) }
        "slow_query" => {
            let a = need_asset("慢查询采集")?;
            let limit = u(&cfg, "limit", 20).clamp(1, 200);
            let sql = match a.kind { AssetKind::Mysql => format!( "SELECT DIGEST_TEXT AS sql_text, COUNT_STAR AS calls, \
                     ROUND(AVG_TIMER_WAIT/1e9,2) AS avg_ms, \
                     ROUND(MAX_TIMER_WAIT/1e9,2) AS max_ms \
                     FROM performance_schema.events_statements_summary_by_digest \
                     WHERE DIGEST_TEXT IS NOT NULL ORDER BY AVG_TIMER_WAIT DESC \
                     LIMIT {limit}"), AssetKind::Postgres => format!( "SELECT query AS sql_text, calls, \
                     ROUND(mean_exec_time::numeric,2) AS avg_ms, \
                     ROUND(max_exec_time::numeric,2) AS max_ms \
                     FROM pg_stat_statements ORDER BY mean_exec_time DESC LIMIT {limit}"),
                kind => return fail(format!( "{} 暂不支持慢查询采集（仅 MySQL/PostgreSQL），未假装成功", kind.as_str())), };
            let driver = driver_for(a.kind)?;
            let params = resolve_db_params(&ctx.state, &a).await?;
            let results = driver.execute(&params, &sql).await.map_err(friendly)?;
            let rows = results.first().map(|r| r.rows.clone()).unwrap_or_default();
            let parsed = json!({ "slow_queries": rows });
            Ok((format!("采集慢查询 {} 条\n{}", rows.len(), trunc(&parsed.to_string(), 4096)),
                extract_from(step, &parsed.to_string(), &parsed, &Default::default()))) }
        "transfer" => {
            let local = s(&cfg, "local_path");
            let remote = s(&cfg, "remote_path");
            if local.is_empty() || remote.is_empty() {
                return Err("传输须填 local_path 与 remote_path".into()); }
            let direction = { let d = s(&cfg, "direction");
                if d.is_empty() { "upload".into() } else { d } };
            let tid = Some(ctx.run_id.clone());
            let n = match (&asset, direction.as_str()) { (Some(a), "upload") if a.kind == AssetKind::Ssh => sftp_upload(
                    ctx.app.clone(), ctx.app.state::<AppState>(), a.clone(), local, remote, tid).await?,
                (Some(a), _) if a.kind == AssetKind::Ssh => sftp_download(
                    ctx.app.clone(), ctx.app.state::<AppState>(), a.clone(), remote, local, tid).await?,
                (Some(a), "upload") if a.kind == AssetKind::Ftp => ftp_upload(
                    ctx.app.clone(), ctx.app.state::<AppState>(), a.clone(), local, remote, tid).await?,
                (Some(a), _) if a.kind == AssetKind::Ftp => ftp_download(
                    ctx.app.clone(), ctx.app.state::<AppState>(), a.clone(), remote, local, tid).await?, (None, _) => {
                    let from = crate::settings_backend::expand_home(&local);
                    let to = crate::settings_backend::expand_home(&remote);
                    lm_transfer::copy_local(&from, &to).map_err(friendly)?;
                    std::fs::metadata(&to).map(|m| m.len()).unwrap_or(0) }
                (Some(a), _) => return fail(format!( "{} 连接不支持文件传输", a.kind.as_str())), }; done(format!("传输完成 {n} 字节")) }
        "compress" | "decompress" => {
            let path = { let p = s(&cfg, "path");
                if p.is_empty() { s(&cfg, "local_path") } else { p } };
            if path.is_empty() { return Err("压缩/解压须填 path".into()); }
            match &asset { Some(a) if a.kind == AssetKind::Ssh => {
                    let dest = s(&cfg, "dest");
                    let cmd = if action == "compress" {
                        let out = if dest.is_empty() { format!("{path}.tar.gz") }
                            else { dest }; format!("tar -czf {} -C {} {} && echo {}", shell_quote(&out),
                            shell_quote(&format!("{}/..", path.trim_end_matches('/'))),
                            shell_quote(path.trim_end_matches('/') .rsplit('/').next().unwrap_or(&path)),
                            shell_quote(&out)) } else {
                        let out = if dest.is_empty() { ".".into() } else { dest };
                        format!("mkdir -p {} && tar -xzf {} -C {} && echo ok",
                            shell_quote(&out), shell_quote(&path), shell_quote(&out)) };
                    done(ssh_cmd(&ctx.state, a, &cmd).await?) }
                Some(a) => fail(format!("{} 目标不支持压缩/解压（本机/SSH）", a.kind.as_str())), None => {
                    let expanded = crate::settings_backend::expand_home(&path);
                    if action == "compress" {
                        let format = { let f = s(&cfg, "format");
                            if f.is_empty() { None } else { Some(f) } };
                        done(format!("已压缩到 {}", local_compress( expanded.to_string_lossy().into_owned(), format,
                            cfg.get("level").and_then(|x| x.as_u64()) .map(|n| n as u32))?)) } else {
                        let dest = { let d = s(&cfg, "dest");
                            if d.is_empty() { None } else { Some( crate::settings_backend::expand_home(&d)
                                    .to_string_lossy().into_owned()) } }; done(format!("已解压到 {}", local_decompress(
                            expanded.to_string_lossy().into_owned(), dest)?)) } } } }
        "cleanup_files" => {
            let path = { let p = s(&cfg, "path");
                if p.is_empty() { s(&cfg, "dir") } else { p } };
            if path.is_empty() { return Err("清理文件须填 path".into()); }
            let keep_days = u(&cfg, "keep_days", 14);
            let max_delete = u(&cfg, "max_delete", 500) as usize;
            match &asset { Some(a) if a.kind == AssetKind::Ssh => {
                    let cmd = format!( "find {p} -type f -mtime +{keep_days} | head -n {cap} | wc -l; \
                         find {p} -type f -mtime +{keep_days} -print0 | head -z -n {max_delete} \
                         | xargs -0 -r rm -f; echo cleaned", p = shell_quote(&path), cap = max_delete + 1);
                    done(ssh_cmd(&ctx.state, a, &cmd).await?) }
                Some(a) => fail(format!("{} 目标不支持清理文件（本机/SSH）", a.kind.as_str())), None => {
                    let root = crate::settings_backend::expand_home(&path);
                    let canon = root.canonicalize() .map_err(|e| format!("路径不存在：{e}"))?;
                    let forbidden = ["/", "/etc", "/usr", "/bin", "/sbin", "/System", "/Library", "/Windows"];
                    if forbidden.iter().any(|f| canon == std::path::Path::new(f))
                        || canon.parent().is_none() {
                        return fail(format!("禁删清单拦截：{} 不允许批量清理", canon.display())); }
                    let cutoff = std::time::SystemTime::now()
                        - std::time::Duration::from_secs(keep_days * 86400);
                    let pattern = s(&cfg, "pattern");
                    let mut stack = vec![canon.clone()];
                    let (mut deleted, mut bytes) = (0usize, 0u64);
                    while let Some(dir) = stack.pop() {
                        let Ok(entries) = std::fs::read_dir(&dir) else { continue; };
                        for entry in entries.flatten() {
                            let p = entry.path();
                            let Ok(meta) = entry.metadata() else { continue; };
                            if meta.is_dir() { stack.push(p); continue; }
                            let old = meta.modified().map(|m| m < cutoff) .unwrap_or(false);
                            let name_ok = pattern.is_empty()
                                || p.file_name().map(|n| n.to_string_lossy() .contains(&pattern)).unwrap_or(false);
                            if old && name_ok && deleted < max_delete { bytes += meta.len();
                                if std::fs::remove_file(&p).is_ok() { deleted += 1; } } } }
                    done(format!("清理完成：删除 {deleted} 个文件，共 {bytes} 字节\
                        （保留 {keep_days} 天，上限 {max_delete} 个）")) } } }
        "disk_analysis" => {
            let path = { let p = s(&cfg, "path");
                if p.is_empty() { "~".into() } else { p } };
            let threshold = cfg.get("threshold_percent") .and_then(|x| x.as_f64()).unwrap_or(0.0);
            match &asset { Some(a) if a.kind == AssetKind::Ssh => {
                    let out = ssh_cmd(&ctx.state, a, &format!( "df -P {} | tail -1; du -sb {} 2>/dev/null | cut -f1",
                        shell_quote(&path), shell_quote(&path))).await?;
                    let percent = out.split_whitespace() .find(|w| w.ends_with('%'))
                        .and_then(|w| w.trim_end_matches('%').parse::<f64>().ok()) .unwrap_or(0.0);
                    if threshold > 0.0 && percent > threshold {
                        return fail(format!("磁盘使用率 {percent}% 超阈值 {threshold}%\n{out}")); }
                    done(format!("远端磁盘分析 {path}：使用率 {percent}%\n{out}")) }
                Some(a) => fail(format!("{} 目标不支持磁盘分析（本机/SSH）", a.kind.as_str())), None => {
                    let expanded = crate::settings_backend::expand_home(&path) .to_string_lossy().into_owned();
                    let cancel = Arc::new(AtomicBool::new(false));
                    let scan = tokio::task::spawn_blocking(move || {
                        lm_monitor::disk::scan_local(&expanded, &cancel, &|_, _| {}) }).await.map_err(friendly)??;
                    let top = scan.largest.iter().take(10).map(|e| format!( "{} {} 字节", e.path, e.allocated))
                        .collect::<Vec<_>>().join("\n"); done(format!("磁盘分析 {}：共 {} 字节，扫描 {} 项，耗时 {}ms\n最大项：\n{top}",
                        scan.root, scan.total_allocated, scan.scanned, scan.elapsed_ms)) } } }
        "health" | "check" => {
            let mut lines = Vec::new();
            if let Some(a) = &asset {
                let health = health_check_one_state(&ctx.state, a).await?;
                let online = health.status == "online";
                lines.push(format!("连接「{}」{}（{}ms）{}", a.name, if online { "在线" } else { "离线" },
                    health.latency_ms.unwrap_or(0), health.error.clone().unwrap_or_default()));
                if !online { return fail(lines.join("\n")); } }
            let thresholds = cfg.get("thresholds").cloned().unwrap_or_else(|| json!({}));
            if thresholds.as_object().map(|o| !o.is_empty()).unwrap_or(false)
                || asset.is_none() {
                let monitor = ctx.state.monitor.clone();
                let sample = tokio::task::spawn_blocking(move || { monitor.sample_local(lm_monitor::SampleOptions {
                        include_processes: false, ..Default::default() }) }).await.map_err(friendly)??;
                let mut breaches = Vec::new();
                for (name, value) in [("cpu", sample.cpu_usage_percent), ("memory", sample.memory.used_percent),
                    ("disk", sample.disks.iter().map(|d| d.used_percent) .fold(0.0f64, f64::max))] {
                    if let Some(limit) = thresholds.get(name).and_then(|x| x.as_f64()) {
                        lines.push(format!("{name} {value:.1}%（阈值 {limit}%）"));
                        if value > limit { breaches.push(format!("{name} {value:.1}% 超阈值 {limit}%")); } } }
                if !breaches.is_empty() {
                    return fail(format!("{}\n{}", lines.join("\n"), breaches.join("；"))); } }
            if lines.is_empty() { lines.push("本机状态正常".into()); }
            done(lines.join("\n")) }
        "restart_service" => {
            let service = { let sv = s(&cfg, "service");
                if sv.is_empty() { s(target, "container") } else { sv } };
            if service.is_empty() { return Err("重启须填 service/容器名".into()); }
            if !service.chars().all(|c| c.is_alphanumeric() || "-_@.".contains(c)) {
                return Err("服务名含非法字符".into()); }
            match &asset { Some(a) if a.kind == AssetKind::Docker => {
                    let client = docker_client_cached(&ctx.state, a).await?;
                    client.restart_container(&service, 10).await.map_err(friendly)?; done(format!("容器 {service} 已重启")) }
                Some(a) if a.kind == AssetKind::Ssh => {
                    let cmd = if b(&cfg, "sudo") { format!("sudo -n systemctl restart {service}")
                    } else { format!("systemctl restart {service}") };
                    done(format!("服务 {service} 已重启：{}", ssh_cmd(&ctx.state, a, &cmd).await?)) }
                Some(a) => fail(format!("{} 目标不支持服务重启（SSH/Docker/本机）", a.kind.as_str())), None => {
                    let cmd = { let c = s(&cfg, "command");
                        if c.is_empty() { format!("systemctl restart {service}") } else { c } };
                    done(local_cmd(&cmd, &cfg, &[]).await?) } } }
        "cert_check" => {
            let host = { let h = s(&cfg, "host");
                if h.is_empty() { s(target, "host") } else { h } };
            let host = host.trim_start_matches("https://") .trim_start_matches("http://").split('/').next()
                .unwrap_or("").split(':').next().unwrap_or("").to_string();
            if host.is_empty() {
                // 退回连接配置里已登记的到期时间（没有则如实报错）
                if let Some(a) = &asset {
                    for key in ["cert_expires_at", "certExpiresAt", "expires_at"] {
                        if let Some(ts) = a.extra.get(key).and_then(|x| x.as_i64())
                            .or_else(|| a.extra.pointer(&format!("/config/{key}")) .and_then(|x| x.as_i64())) {
                            let days = (ts - now_secs()) / 86400;
                            let warn = u(&cfg, "warn_days", 14) as i64;
                            if days < warn {
                                return fail(format!("证书剩余 {days} 天，低于预警 {warn} 天")); }
                            return done(format!("证书剩余 {days} 天（连接登记值）")); } } }
                return Err("证书检查须填 host 或在连接中登记到期时间".into()); }
            let port = cfg.get("port").and_then(|x| x.as_u64())
                .or_else(|| target.get("port").and_then(|x| x.as_u64())) .unwrap_or(443);
            // 真 TLS 握手取证书：依赖系统 openssl（缺失如实报错，不编造到期日）
            let script = format!( "echo | openssl s_client -servername {h} -connect {h}:{port} \
                 2>/dev/null | openssl x509 -noout -enddate -subject", h = shell_quote(&host));
            let out = local_cmd(&script, &cfg, &[]).await .map_err(|e| format!("证书获取失败（需系统 openssl 且可达 {host}:{port}）：{e}"))?;
            let not_after = out.lines().find_map(|l| l.strip_prefix("notAfter=")) .ok_or_else(|| format!("未解析到证书到期时间：{out}"))?;
            let parsed = chrono::NaiveDateTime::parse_from_str( not_after.trim(), "%b %e %H:%M:%S %Y %Z")
                .or_else(|_| chrono::NaiveDateTime::parse_from_str( not_after.trim(), "%b %d %H:%M:%S %Y %Z"))
                .map_err(|e| format!("证书日期解析失败 {not_after}：{e}"))?;
            let days = (parsed.and_utc().timestamp() - now_secs()) / 86400;
            let warn = u(&cfg, "warn_days", 14) as i64;
            if days < warn {
                return fail(format!("{host} 证书剩余 {days} 天（到期 {not_after}），\
                    低于预警 {warn} 天")); }
            done(format!("{host}:{port} 证书剩余 {days} 天（到期 {not_after}）\n{out}")) }
        "patrol" => {
            // 一键巡检：全部（或指定）连接探活 + 本机指标汇总落运行记录
            let assets = match &asset { Some(a) => vec![a.clone()], None => with_store_state(&ctx.state,
                    |st| st.list(None).map_err(friendly))?, };
            let mut lines = Vec::new();
            let mut offline = 0usize;
            for a in &assets {
                if ctx.cancelled() {
                    return Err(ActionFailure::cancelled("巡检已取消，未继续派发"));
                }
                match health_check_one_state(&ctx.state, a).await { Ok(h) => {
                        if h.status != "online" { offline += 1; }
                        lines.push(format!("{} {} {}ms", a.name, h.status, h.latency_ms.unwrap_or(0))); }
                    Err(e) => { offline += 1; lines.push(format!("{} 探活失败 {e}", a.name)); } } }
            let monitor = ctx.state.monitor.clone();
            if let Ok(Ok(sample)) = tokio::task::spawn_blocking(move || { monitor.sample_local(lm_monitor::SampleOptions {
                    include_processes: false, ..Default::default() }) }).await {
                lines.push(format!("本机 CPU {:.1}% 内存 {:.1}% 磁盘最高 {:.1}%", sample.cpu_usage_percent, sample.memory.used_percent,
                    sample.disks.iter().map(|d| d.used_percent) .fold(0.0f64, f64::max))); }
            let report = format!("巡检 {} 个连接，离线 {offline} 个\n{}", assets.len(), lines.join("\n"));
            if offline > 0 && !b(&cfg, "allow_offline") { return fail(report); }
            done(report) }
        "redis_bigkeys" => {
            let a = need_asset("Redis 大 key 分析")?;
            let pattern = { let p = s(&cfg, "pattern");
                if p.is_empty() { "*".into() } else { p } };
            let threshold = u(&cfg, "threshold_bytes", 1_048_576);
            let max_chunks = u(&cfg, "max_chunks", 50).clamp(1, 1000);
            let mut cursor = 0u64;
            let mut big: Vec<Value> = Vec::new();
            let mut scanned = 0u64;
            for _ in 0..max_chunks {
                if ctx.cancelled() {
                    return Err(ActionFailure::cancelled("大 key 分析已取消，未继续派发"));
                }
                let chunk = redis_big_keys_chunk(ctx.app.state::<AppState>(), a.clone(), pattern.clone(), cursor, 500).await?;
                cursor = chunk.get("cursor").and_then(|x| x.as_u64())
                    .or_else(|| chunk.get("next_cursor").and_then(|x| x.as_u64())) .unwrap_or(0);
                let items = chunk.get("keys").and_then(|x| x.as_array())
                    .or_else(|| chunk.get("items").and_then(|x| x.as_array())) .cloned().unwrap_or_default();
                scanned += items.len() as u64;
                for item in items {
                    let bytes = item.get("bytes").and_then(|x| x.as_u64())
                        .or_else(|| item.get("size").and_then(|x| x.as_u64()))
                        .or_else(|| item.get("memory").and_then(|x| x.as_u64())) .unwrap_or(0);
                    if bytes >= threshold { big.push(item); } }
                if cursor == 0 { break; } }
            big.sort_by(|x, y| y.get("bytes").and_then(|v| v.as_u64()) .cmp(&x.get("bytes").and_then(|v| v.as_u64())));
            let parsed = json!({ "scanned": scanned, "big_keys": big });
            let out = format!("扫描 {scanned} 个 key，大 key（≥{threshold} 字节）{} 个\n{}", big.len(), trunc(&parsed.to_string(), 4096));
            if b(&cfg, "fail_if_big") && !big.is_empty() { return fail(out); }
            Ok((out, extract_from(step, &parsed.to_string(), &parsed, &Default::default()))) }
        "port_probe" => {
            let host = { let h = s(&cfg, "host");
                if h.is_empty() { s(target, "host") } else { h } };
            let host = if host.is_empty() { asset.as_ref().and_then(|a| a.host.clone()).unwrap_or_default() } else { host };
            let port = cfg.get("port").and_then(|x| x.as_u64()) .or_else(|| target.get("port").and_then(|x| x.as_u64()))
                .or_else(|| asset.as_ref().and_then(|a| a.port).map(u64::from)) .unwrap_or(0);
            if host.is_empty() || port == 0 {
                return Err("端口探活须填 host 与 port".into()); }
            let timeout = std::time::Duration::from_secs(u(&cfg, "timeout_secs", 5).clamp(1, 60));
            let proto = s(&cfg, "protocol").to_lowercase();
            let t0 = std::time::Instant::now();
            if proto == "udp" {
                // UDP 无连接：发出探测包，有回应或 ICMP 不可达才可判定；
                // 超时无回应如实报「未知」并按失败处理（不假装在线）
                let sock = tokio::net::UdpSocket::bind("0.0.0.0:0").await .map_err(friendly)?;
                sock.connect((host.as_str(), port as u16)).await.map_err(friendly)?;
                sock.send(b"lmdesk-probe").await.map_err(friendly)?;
                let mut buf = [0u8; 64];
                match tokio::time::timeout(timeout, sock.recv(&mut buf)).await {
                    Ok(Ok(n)) => done(format!( "UDP {host}:{port} 有回应（{n} 字节，{}ms）", t0.elapsed().as_millis())),
                    Ok(Err(e)) => fail(format!("UDP {host}:{port} 不可达：{e}")), Err(_) => fail(format!(
                        "UDP {host}:{port} 超时无回应（状态未知，不假装在线）")), } } else {
                match tokio::time::timeout(timeout, tokio::net::TcpStream::connect((host.as_str(), port as u16))).await {
                    Ok(Ok(_)) => done(format!("TCP {host}:{port} 可达（{}ms）", t0.elapsed().as_millis())),
                    Ok(Err(e)) => fail(format!("TCP {host}:{port} 不可达：{e}")),
                    Err(_) => fail(format!("TCP {host}:{port} 连接超时")), } } }
        "url" => url_action(ctx, step, target, &cfg).await,
        "disk_cleanup_safe" => disk_cleanup_safe_action(ctx, step, target, &cfg).await, "dns" => {
            let host = { let h = s(&cfg, "host");
                if h.is_empty() { s(target, "host") } else { h } };
            if host.is_empty() { return Err("DNS 检查须填 host".into()); }
            let record = { let r = s(&cfg, "record_type");
                if r.is_empty() { "A".into() } else { r.to_uppercase() } };
            let values: Vec<String> = if record == "A" || record == "AAAA" {
                tokio::net::lookup_host((host.as_str(), 0)).await .map_err(|e| format!("DNS 解析失败 {host}：{e}"))?
                    .map(|a| a.ip().to_string()).collect() } else {
                // TXT/MX/CNAME 等走系统 nslookup（缺失如实报错）
                let out = local_cmd(&format!("nslookup -type={record} {}", shell_quote(&host)), &cfg, &[]).await
                    .map_err(|e| format!("nslookup 查询 {record} {host} 失败：{e}"))?;
                out.lines().map(str::trim).filter(|l| !l.is_empty()) .map(str::to_string).collect() };
            if values.is_empty() {
                return fail(format!("DNS {record} {host} 无记录")); }
            let expect = s(&cfg, "expect_contains");
            if !expect.is_empty() && !values.iter().any(|v| v.contains(&expect)) {
                return fail(format!("DNS {record} {host} = {}，未包含期望 {expect}", values.join(","))); }
            // 变化检测：与上次记录比对（schedule_state 持久化）
            let key = format!("dns:{}:{record}:{host}", ctx.schedule.id);
            let mut state_kv = kv_read(&ctx.state, "schedule_state");
            let prev = state_kv.pointer(&format!("/dns/{}", key.replace('/', "_"))) .cloned().unwrap_or(Value::Null);
            let current = json!(values);
            if let Some(obj) = state_kv.as_object_mut() {
                let dns = obj.entry("dns").or_insert_with(|| json!({})); dns[key.replace('/', "_")] = current.clone(); }
            kv_write(&ctx.state, "schedule_state", state_kv);
            if b(&cfg, "fail_on_change") && !prev.is_null() && prev != current {
                return fail(format!("DNS {record} {host} 已变化：{prev} -> {current}")); }
            done(format!("DNS {record} {host} = {}", values.join(", "))) }
        "notify" | "remind" => {
            let title = { let t = s(&cfg, "title");
                if t.is_empty() { ctx.schedule.name.clone() } else { t } };
            let text = { let t = s(&cfg, "text");
                if t.is_empty() { s(&cfg, "message") } else { t } };
            let level = { let l = s(&cfg, "level");
                if l.is_empty() { "info".into() } else { l } };
            let channels: Vec<String> = cfg.get("channels") .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)) .collect())
                .unwrap_or_else(|| vec!["feed".into(), "toast".into()]);
            send_channels(ctx, &channels, &cfg, &title, &text, &level).await?;
            done(format!("已通知（{}）：{title} {text}", channels.join(","))) }
        "report" => {
            let runs = with_store_state(&ctx.state, |st| st.task_list(None, None, 500).map_err(friendly)) .unwrap_or_default();
            let mine: Vec<&lm_core::TaskRecord> = runs.iter() .filter(|t| t.schedule_id == ctx.schedule.id).collect();
            // S15：Partial/Unknown 不计成功
            let ok = mine.iter().filter(|t| t.status == lm_core::TaskStatus::Completed).count();
            let health = with_store_state(&ctx.state, |st| st.health_list().map_err(friendly)).unwrap_or_default();
            let offline = health.iter().filter(|h| h.status != "online").count();
            let title = { let t = s(&cfg, "title");
                if t.is_empty() { format!("{} 报告", ctx.schedule.name) } else { t } };
            let text = format!("{title}\n任务「{}」历史运行 {} 次，成功 {} 次；\
                连接健康 {} 个，离线 {} 个；生成时间 {}", ctx.schedule.name, mine.len(), ok, health.len(), offline,
                vars.get("now").and_then(|x| x.as_str()).unwrap_or(""));
            let path = s(&cfg, "path");
            if !path.is_empty() {
                let p = crate::settings_backend::expand_home(&path);
                if let Some(parent) = p.parent() {
                    let _ = std::fs::create_dir_all(parent); }
                std::fs::write(&p, &text).map_err(|e| format!("写报告失败：{e}"))?; }
            let _ = ctx.app.emit("schedule-feed", json!({ "title": title, "text": text, "level": "info",
                "schedule_id": ctx.schedule.id, "at": now_secs() })); done(text) }
        "approval" => {
            // S05：只有引擎层批准过的那一步才放行；并行组/未批准
            // 直接到达动作层一律拒绝，不假装「审批已通过」
            if ctx.approved_step_id().as_deref() == Some(s(step, "id").as_str())
                && !s(step, "id").is_empty() {
                done("审批已通过".into())
            } else {
                Err(ActionFailure::pre_dispatch(
                    "审批步未获批准（或位于并行组），未执行"))
            } }
        "condition" => {
            let expr = { let e = s(&cfg, "expr");
                if e.is_empty() { s(&cfg, "expression") } else { e } };
            if expr.is_empty() { return Err("条件步须填 expr".into()); }
            // expr 里的 {{}} 先渲染为字面量再求值，或直接用变量名求值
            let value = if expr.contains("{{") {
                let rendered = sl::render_template(&expr, &v) .map_err(|e| format!("条件渲染失败：{e}"))?;
                sl::eval_expr(&rendered, &v) .unwrap_or_else(|_| json!(rendered)) } else {
                sl::eval_expr(&expr, &v).map_err(|e| format!("条件求值失败：{e}"))? };
            if sl::truthy(&value) { done(format!("条件成立：{expr} = {value}")) } else { fail(format!("条件不成立：{expr} = {value}")) } }
        "loop" => {
            let inner = cfg.get("step").cloned() .or_else(|| cfg.get("inner").cloned())
                .ok_or("循环步须配置内层 step {action,config}")?;
            let items: Vec<Value> = if let Some(arr) = cfg.get("items") .and_then(|x| x.as_array()) { arr.clone() }
                else {
                    let count = u(&cfg, "count", 0).min(100); (0..count).map(|i| json!(i)).collect() };
            if items.len() > 100 { return Err("循环次数上限 100".into()); }
            let mut outputs = Vec::new();
            for (idx, item) in items.iter().enumerate() {
                // S06/S07：每项派发前查取消；内层幂等键逐项派生区分
                if ctx.cancelled() {
                    return Err(ActionFailure::applied(format!(
                        "循环已取消：已完成 {} 项，后续未执行", outputs.len())));
                }
                let mut iv = v.clone(); iv.insert("item".into(), item.clone()); iv.insert("index".into(), json!(idx));
                let mut inner_target = target.clone();
                if let Some(obj) = inner_target.as_object_mut() {
                    obj.insert("_idempotency_key".into(), json!(
                        derive_idempotency_key(&s(target, "_idempotency_key"),
                            &format!("loop:{idx}"))));
                }
                let (out, _) = run_action(ctx.clone(), inner.clone(), inner_target, iv).await
                    .map_err(|e| ActionFailure::new(
                        format!("循环第 {} 项失败：{}", idx + 1, e.message),
                        e.class))?; outputs.push(out); }
            done(format!("循环 {} 项完成\n{}", outputs.len(), trunc(&outputs.join("\n"), 4096))) }
        "subtask" => {
            if ctx.depth >= 5 { return Err("子任务递归深度上限 5".into()); }
            let sub_id = { let i = s(&cfg, "schedule_id");
                if i.is_empty() { s(&cfg, "task_id") } else { i } };
            if sub_id.is_empty() { return Err("子任务须填 schedule_id".into()); }
            if sub_id == ctx.schedule.id { return Err("子任务不能调用自己".into()); }
            let sub = with_store_state(&ctx.state, |st| st.schedule_get_resolved(&sub_id).map_err(friendly))?
                .ok_or_else(|| format!("子任务不存在：{sub_id}"))?;
            if !is_pipeline(&sub) {
                return Err("子任务须为流水线任务（旧格式任务请先升级）".into()); }
            // S14：子任务统一 enabled 检查 + 原子 claim（防重入），
            // 不再 save_task 裸跑；父取消则不派发子任务。
            if !sub.enabled {
                return Err(ActionFailure::pre_dispatch(format!(
                    "子任务「{}」已禁用，未执行", sub.name)));
            }
            if ctx.cancelled() {
                return Err(ActionFailure::cancelled("运行已取消，子任务未派发"));
            }
            let mut sub_task = make_task(&sub, &format!("subtask:{}", ctx.run_id)); sub_task.parent_id = ctx.run_id.clone();
            sub_task.status = lm_core::TaskStatus::Queued;
            let sub_policies = spec_of(&sub).get("policies").cloned().unwrap_or_else(|| json!({}));
            match try_claim_run(&ctx.state, &sub_task,
                s(&sub_policies, "overlap") == "parallel") {
                Ok(lm_core::ScheduleClaim::Claimed) => {}
                Ok(lm_core::ScheduleClaim::ActiveExists(_)) =>
                    return Err(ActionFailure::no_effect(format!(
                        "子任务「{}」已有运行在进行，按防重入未重复执行", sub.name))),
                Err(e) => return Err(ActionFailure::pre_dispatch(format!(
                    "子任务启动占位持久化失败，拒绝启动：{e}"))),
            }
            let sub_id2 = sub_task.id.clone();
            // S14：带祖先持锁进子任务（同锁重入借用、不重复占 permit）
            Box::pin(execute_pipeline_child(ctx.app.clone(), ctx.state.clone(),
                sub_task, sub, format!("subtask:{}", ctx.run_id),
                cfg.get("variables").cloned().unwrap_or_else(|| json!({})),
                ctx.depth + 1, ctx.held_locks())).await;
            let finished = with_store_state(&ctx.state, |st| st.task_get(&sub_id2).map_err(friendly))?.unwrap_or_default_task();
            // S15：只有 Completed 算子任务成功；Partial/Unknown 不标 ok
            if finished.status == lm_core::TaskStatus::Completed {
                done(format!("子任务完成（{}）：{}", finished.status.as_str(), trunc(&finished.log, 2048)))
            } else if finished.status == lm_core::TaskStatus::Paused {
                Err(ActionFailure::applied(format!(
                    "子任务等待审批，父任务终止；批准子任务后请手动重跑（子运行 {sub_id2}）")))
            } else if finished.status == lm_core::TaskStatus::Unknown {
                Err(ActionFailure::unknown(format!(
                    "子任务结果未知，请核对：{}", finished.error)))
            } else {
                fail(format!("子任务{}：{}", finished.status.label(), finished.error)) } }
        "js_script" | "python" => {
            // 真解释器执行（node/python3），隔离环境+变量经 LM_VARS 传入；
            // 解释器缺失如实报错。非沙箱：与本地命令同权限，危险步走预授权门禁。
            let vars_json = Value::Object(v.clone()).to_string();
            let (program, args): (String, Vec<String>) = if action == "js_script" {
                let prog = { let p = s(&cfg, "node_path");
                    if p.is_empty() { "node".into() } else { p } }; (prog, vec!["-e".into(), body.clone()]) } else {
                let prog = { let p = s(&cfg, "python_path");
                    if p.is_empty() {
                        if cfg!(windows) { "python".into() } else { "python3".into() } } else { p } };
                (prog, vec!["-c".into(), body.clone()]) };
            if body.trim().is_empty() { return Err("脚本内容为空".into()); }
            let mut cmd = tokio::process::Command::new(&program);
            cmd.args(&args).env_clear().kill_on_drop(true) .env("LM_VARS", &vars_json);
            for k in ["PATH", "HOME", "LANG", "TMPDIR", "SystemRoot", "windir"] {
                if let Ok(val) = std::env::var(k) { cmd.env(k, val); } }
            let cwd = s(&cfg, "cwd");
            if !cwd.is_empty() { cmd.current_dir(crate::settings_backend::expand_home(&cwd)); }
            let out = cmd.output().await.map_err(|e| format!( "启动 {program} 失败（本机未安装或路径不对）：{e}"))?;
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            let err = String::from_utf8_lossy(&out.stderr).into_owned();
            if !err.trim().is_empty() { text.push_str("\n[stderr]\n"); text.push_str(&err); }
            if out.status.success() {
                let parsed: Value = serde_json::from_str(text.trim()) .unwrap_or(Value::Null);
                Ok((text.clone(), extract_from(step, &text, &parsed, &Default::default()))) } else {
                fail(format!("{program} 退出码 {:?}\n{text}", out.status.code())) } }
        other => fail(format!("未知动作：{other}")), } }) }
