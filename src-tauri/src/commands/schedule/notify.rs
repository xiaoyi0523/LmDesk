use super::*;

/// 系统通知标题/正文模板：{{task.name}} {{status}} {{error}}
/// {{duration}} {{run.id}}，未知变量原样保留不编造。
pub(crate) fn render_notify_template(tpl: &str, vars: &[(&str, String)]) -> String {
    let mut out = tpl.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("{{{{{k}}}}}"), v);
    }
    out
}
pub(super) fn trunc_pub(text: &str) -> String { lm_core::guard::redact_str(text).chars().take(500).collect() }
pub(crate) async fn send_channels<R: tauri::Runtime>(ctx: &Ctx<R>, channels: &[String], cfg: &Value,
    title: &str, text: &str, level: &str) -> Result<(), String> {
    let mut errors = Vec::new();
    for ch in channels {
        let r = match ch.as_str() { "feed" => {
                let _ = ctx.app.emit("schedule-feed", json!({ "title": title, "text": text, "level": level,
                    "schedule_id": ctx.schedule.id, "run_id": ctx.run_id, "at": now_secs() * 1000 })); Ok(()) }
            "toast" => {
                let _ = ctx.app.emit("schedule-toast", json!({ "title": title, "text": text, "level": level,
                    "schedule_id": ctx.schedule.id, "run_id": ctx.run_id })); Ok(()) }
            "webhook" => {
                // 任务自带地址优先；留空用设置页「Webhook 默认地址」，
                // 再空回退告警面板的全局 webhook_config。
                let url = { let u = s(cfg, "webhook_url");
                    if u.is_empty() { global_setting_str(&ctx.state,
                        "setting:general/Webhook/默认地址") } else { u } };
                if url.is_empty() { webhook_notify(&ctx.state, &json!({ "event": "schedule_notify", "title": title,
                        "text": lm_core::guard::redact_str(text), "level": level, "schedule_id": ctx.schedule.id,
                        "at": now_secs() })).await.map(|_| ()) } else { post_webhook(&url, b(cfg, "allow_private"), &json!({
                        "title": title, "text": lm_core::guard::redact_str(text), "level": level, "at": now_secs() })).await } }
            "system" => {
                // 系统通知参数：policies.notify.system（开关/仅失败/声音/
                // 点击跳转）或 notify 动作 config 的 system_* 扁平字段；
                // 标题/正文模板已在 notify_result 渲染进 system_title/body。
                let sys = cfg.get("system").cloned().unwrap_or_else(|| json!({}));
                let enabled = sys.get("enabled").and_then(|v| v.as_bool())
                    .unwrap_or_else(|| cfg.get("system_enabled")
                        .and_then(|v| v.as_bool()).unwrap_or(true));
                let only_failure = sys.get("only_failure").and_then(|v| v.as_bool())
                    .unwrap_or_else(|| b(cfg, "system_only_failure"));
                let failed = cfg.get("_failed").and_then(|v| v.as_bool())
                    .unwrap_or(level != "info");
                // 全局「禁止系统通知」开关（设置页/顶栏）：后端直发也须
                // 尊重，禁止期间只进应用内；截止时刻过期自动恢复。
                let prohibited = {
                    let on = read_global_setting(&ctx.state,
                        "setting:general/系统通知/禁止系统通知")
                        .map(|v| v.trim() == "true").unwrap_or(false);
                    let until = read_global_setting(&ctx.state,
                        "setting:general/系统通知/禁止截止")
                        .and_then(|v| v.trim().parse::<i64>().ok())
                        .unwrap_or(0);
                    on && (until == 0 || now_secs() * 1000 < until)
                };
                if prohibited || !enabled || (only_failure && !failed) { Ok(()) } else {
                    let sound = sys.get("sound").and_then(|v| v.as_bool())
                        .unwrap_or_else(|| b(cfg, "system_sound"));
                    let jump = sys.get("target").and_then(|v| v.as_str())
                        .unwrap_or_else(|| cfg.get("system_target")
                            .and_then(|v| v.as_str()).unwrap_or("run"));
                    let target = match jump {
                        "schedule" => json!({ "kind": "open-schedule",
                            "taskId": ctx.schedule.id }),
                        "home" => json!({ "kind": "home" }),
                        "none" => Value::Null,
                        _ => json!({ "kind": "open-run",
                            "taskId": ctx.schedule.id, "runId": ctx.run_id }),
                    };
                    let t = s(cfg, "system_title");
                    let bd = s(cfg, "system_body");
                    crate::commands::notify::send_system_notification(&ctx.app,
                        &crate::commands::notify::SystemNotify {
                            title: if t.is_empty() { title } else { &t },
                            body: if bd.is_empty() { text } else { &bd },
                            sound, target })
                } }
            "email" => {
                // 统一配置：设置页全局 SMTP 为底，任务只覆盖收件人；
                // 旧任务自带 host 等字段非空时回退用旧配置，不丢。
                let email = cfg.get("email").cloned().unwrap_or_else(|| json!({}));
                let resolved = resolve_mail_config(&email,
                    &global_mail_config(&ctx.state));
                smtp_send(&resolved, title, text).await }
            other => Err(format!("未知通知渠道：{other}")), };
        if let Err(e) = r { errors.push(format!("{ch}: {e}")); } }
    if errors.is_empty() { Ok(()) } else { Err(errors.join("；")) } }
pub(super) async fn post_webhook(url: &str, allow_private: bool, payload: &Value)
    -> Result<(), String> {
    match lm_ai::local_web::fetch_url_risk_resolved(url) { lm_ai::local_web::FetchRisk::Block(reason) => return Err(reason),
        lm_ai::local_web::FetchRisk::Private(_) if !allow_private => {
            return Err("Webhook 为内网地址，需显式 allow_private".into()); }
        _ => {} }
    let client = reqwest::Client::builder() .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none()) .build().map_err(friendly)?;
    let resp = client.post(url).json(payload).send().await.map_err(friendly)?;
    if resp.status().is_success() { Ok(()) }
    else { Err(format!("Webhook HTTP {}", resp.status())) } }
// ---------- 邮件通知统一配置 ----------
// 设置页「邮件通知」为全局 SMTP：非密字段存 setting: 键，密码走
// task_secrets 加密分离存储（secret_put，owner=global/mail_notify），
// 绝不进 setting 明文/前端镜像。任务通知策略勾邮件时默认用全局，
// 只可覆盖收件人；旧任务自带 host/port/from/username/password/
// encryption 非空时按字段回退旧配置（兼容迁移，不丢已配任务）。
pub(crate) fn global_setting_str(state: &AppState, key: &str) -> String {
    read_global_setting(state, key).map(|raw| {
        let raw = raw.trim();
        serde_json::from_str::<Value>(raw).ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| raw.trim_matches('"').to_string())
    }).unwrap_or_default().trim().to_string()
}
pub(super) fn mail_password_ref() -> String {
    lm_core::secret_refs::secret_ref_for("global", "mail_notify", "password")
}
pub(super) fn global_mail_password(state: &AppState) -> String {
    with_store_state(state, |st| st.secret_get_by_ref(&mail_password_ref())
        .map_err(friendly)).ok().flatten()
        .and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}
pub(crate) fn global_mail_config(state: &AppState) -> Value {
    let g = |name: &str| global_setting_str(state,
        &format!("setting:general/邮件通知/{name}"));
    let port = g("SMTP 端口").parse::<u64>().unwrap_or(0);
    json!({ "host": g("SMTP 服务器"), "port": port,
        "encryption": g("加密方式"), "username": g("账号"),
        "password": global_mail_password(state),
        "from": g("发件人"), "to": g("默认收件人") })
}
/// 全局为底、任务覆盖：收件人恒可覆盖；SMTP 字段（host/port/from/
/// username/password/encryption/tls）仅当任务自带 host 非空时才
/// 覆盖（旧任务回退读取），否则用全局——防旧 emptySpec 默认
/// port=25 之类占位值把全局 465 顶掉。
pub(crate) fn resolve_mail_config(task: &Value, global: &Value) -> Value {
    let mut out = if global.is_object() { global.clone() } else { json!({}) };
    let task_has_host = !s(task, "host").is_empty();
    if let (Some(dst), Some(src)) = (out.as_object_mut(), task.as_object()) {
        for (k, v) in src {
            if k != "to" && !task_has_host { continue; }
            let nonempty = match v {
                Value::String(x) => !x.trim().is_empty(),
                Value::Number(n) => n.as_u64().map(|x| x > 0).unwrap_or(false),
                Value::Bool(b) => *b,
                _ => false,
            };
            if nonempty { dst.insert(k.clone(), v.clone()); }
        }
    }
    out
}
#[tauri::command]
pub(crate) fn mail_notify_status(state: State<AppState>) -> Result<Value, String> {
    let cfg = global_mail_config(state.inner());
    Ok(json!({ "has_password": !s(&cfg, "password").is_empty(),
        "configured": !s(&cfg, "host").is_empty() }))
}
#[tauri::command]
pub(crate) fn mail_notify_password_set(state: State<AppState>,
    password: String) -> Result<(), String> {
    if password.is_empty() { return Err("SMTP 密码不能为空".into()); }
    with_store_state(state.inner(), |st| st.secret_put(
        "global", "mail_notify", "password", &json!(password))
        .map(|_| ()).map_err(friendly))?;
    audit_event(state.inner(), "schedule", "mail_password_set",
        lm_core::AuditResult::Completed, "", "SMTP 密码已加密保存（不回显）");
    Ok(())
}
#[tauri::command]
pub(crate) fn mail_notify_password_clear(state: State<AppState>)
    -> Result<(), String> {
    with_store_state(state.inner(), |st| st.secret_prune_owner(
        "global", "mail_notify", &std::collections::HashSet::new())
        .map(|_| ()).map_err(friendly))?;
    audit_event(state.inner(), "schedule", "mail_password_clear",
        lm_core::AuditResult::Completed, "", "SMTP 密码已清除");
    Ok(())
}
#[tauri::command]
pub(crate) async fn mail_notify_test(state: State<'_, AppState>,
    to: Option<String>) -> Result<String, String> {
    let mut cfg = global_mail_config(state.inner());
    if let Some(t) = to.map(|x| x.trim().to_string()).filter(|x| !x.is_empty()) {
        cfg["to"] = json!(t);
    }
    if s(&cfg, "host").is_empty() {
        return Err("尚未配置 SMTP 服务器，请先在设置页「邮件通知」填写".into());
    }
    smtp_send(&cfg, "LmDesk 测试邮件",
        "这是一封 LmDesk 邮件通知测试邮件，收到说明统一配置已通。").await?;
    audit_event(state.inner(), "schedule", "mail_notify_test",
        lm_core::AuditResult::Completed, "", "测试邮件已发送");
    Ok(format!("测试邮件已发送到 {}", s(&cfg, "to")))
}
/// 加密方式归一：encryption=ssl/starttls/none；旧 tls=true 按端口
/// 推断（587 STARTTLS，其余 SSL 直连）；未配时按端口推断
/// （465 SSL、587 STARTTLS、其余明文）。
pub(crate) fn mail_encryption(cfg: &Value, port: u16) -> &'static str {
    match s(cfg, "encryption").to_ascii_lowercase().as_str() {
        "ssl" | "tls" => "ssl",
        "starttls" => "starttls",
        "none" | "plain" => "none",
        _ if b(cfg, "tls") => if port == 587 { "starttls" } else { "ssl" },
        _ => match port { 465 => "ssl", 587 => "starttls", _ => "none" },
    }
}
pub(super) fn smtp_tls_connector() -> Result<tokio_rustls::TlsConnector, String> {
    #[allow(deprecated)]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("SMTP TLS 配置失败：{e}"))?
        .with_root_certificates(roots).with_no_client_auth();
    Ok(tokio_rustls::TlsConnector::from(std::sync::Arc::new(config)))
}
pub(super) async fn smtp_tls_upgrade(stream: tokio::net::TcpStream, host: &str)
    -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, String> {
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| format!("SMTP 服务器名无效：{host}"))?;
    tokio::time::timeout(std::time::Duration::from_secs(15),
        smtp_tls_connector()?.connect(name, stream)).await
        .map_err(|_| "SMTP TLS 握手超时".to_string())?
        .map_err(|e| format!("SMTP TLS 握手失败：{e}"))
}
/// SMTP 会话（AUTH LOGIN）：greeting 已读时 expect_greeting=false
/// （STARTTLS 升级后服务端不再发 greeting）。
pub(super) async fn smtp_session<S>(stream: S, cfg: &Value, subject: &str, body: &str,
    expect_greeting: bool) -> Result<(), String>
where S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let clean = |x: &str| x.replace(['\r', '\n'], " ").trim().to_string();
    let to_list: Vec<String> = s(cfg, "to").split([',', ';'])
        .map(|x| clean(x)).filter(|x| !x.is_empty()).collect();
    let from = { let f = clean(&s(cfg, "from"));
        if f.is_empty() { "lmdesk@localhost".into() } else { f } };
    let (reader, mut writer) = tokio::io::split(stream);
    let mut lines = tokio::io::BufReader::new(reader).lines();
    async fn expect<R: tokio::io::AsyncBufRead + Unpin>(
        lines: &mut tokio::io::Lines<R>, codes: &[&str]) -> Result<String, String> {
        let mut last; loop {
            let line = tokio::time::timeout(std::time::Duration::from_secs(15),
                lines.next_line()).await
                .map_err(|_| "SMTP 响应超时".to_string())?
                .map_err(friendly)?.ok_or("SMTP 连接被关闭")?; last = line;
            if last.len() >= 4 && last.as_bytes()[3] == b' ' { break; }
            if last.len() < 4 { break; } }
        if codes.iter().any(|c| last.starts_with(c)) { Ok(last) }
        else { Err(format!("SMTP 响应异常：{last}")) } }
    macro_rules! send { ($cmd:expr) => {{
        writer.write_all(format!("{}\r\n", $cmd).as_bytes()).await
            .map_err(friendly)?; }}; }
    if expect_greeting { expect(&mut lines, &["220"]).await?; }
    send!("EHLO lmdesk"); expect(&mut lines, &["250"]).await?;
    let user = s(cfg, "username");
    if !user.is_empty() {
        let enc = |x: &str| b64_encode(x.as_bytes()); send!("AUTH LOGIN");
        expect(&mut lines, &["334"]).await?; send!(enc(&user));
        expect(&mut lines, &["334"]).await?;
        send!(enc(&s(cfg, "password"))); expect(&mut lines, &["235"]).await?; }
    send!(format!("MAIL FROM:<{from}>")); expect(&mut lines, &["250"]).await?;
    for to in &to_list {
        send!(format!("RCPT TO:<{to}>"));
        expect(&mut lines, &["250", "251"]).await?;
    }
    send!("DATA"); expect(&mut lines, &["354"]).await?;
    // 正文点填充：行首 '.' 双写，避免提前结束 DATA
    let stuffed = body.replace('\r', "").split('\n')
        .map(|l| if l.starts_with('.') { format!(".{l}") } else { l.to_string() })
        .collect::<Vec<_>>().join("\r\n");
    send!(format!("From: {from}\r\nTo: {}\r\nSubject: {}\r\n\
        Content-Type: text/plain; charset=utf-8\r\n\r\n{}\r\n.",
        to_list.join(", "), clean(subject), stuffed));
    expect(&mut lines, &["250"]).await?; send!("QUIT"); Ok(())
}
/// SMTP 发送：明文 / SSL 直连 / STARTTLS 三种加密，AUTH LOGIN。
pub(super) async fn smtp_send(cfg: &Value, subject: &str, body: &str) -> Result<(), String> {
    let host = s(cfg, "host");
    if host.is_empty() || s(cfg, "to").is_empty() {
        return Err("邮件渠道未配置：请在设置页「邮件通知」填写 SMTP 服务器与默认收件人（任务可覆盖收件人）".into()); }
    let port = cfg.get("port").and_then(|v| v.as_u64())
        .filter(|p| *p > 0).unwrap_or(25) as u16;
    let encryption = mail_encryption(cfg, port);
    let stream = tokio::time::timeout(std::time::Duration::from_secs(15),
        tokio::net::TcpStream::connect((host.as_str(), port))).await
        .map_err(|_| "SMTP 连接超时".to_string())?
        .map_err(|e| format!("SMTP 连接失败：{e}"))?;
    match encryption {
        "ssl" => {
            let tls = smtp_tls_upgrade(stream, &host).await?;
            smtp_session(tls, cfg, subject, body, true).await
        }
        "starttls" => {
            use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
            let (reader, mut writer) = stream.into_split();
            let mut lines = tokio::io::BufReader::new(reader).lines();
            async fn expect(lines: &mut tokio::io::Lines<
                tokio::io::BufReader<tokio::net::tcp::OwnedReadHalf>>,
                codes: &[&str]) -> Result<(), String> {
                let mut last; loop {
                    let line = tokio::time::timeout(
                        std::time::Duration::from_secs(15), lines.next_line()).await
                        .map_err(|_| "SMTP 响应超时".to_string())?
                        .map_err(friendly)?.ok_or("SMTP 连接被关闭")?; last = line;
                    if last.len() >= 4 && last.as_bytes()[3] == b' ' { break; }
                    if last.len() < 4 { break; } }
                if codes.iter().any(|c| last.starts_with(c)) { Ok(()) }
                else { Err(format!("SMTP 响应异常：{last}")) } }
            expect(&mut lines, &["220"]).await?;
            writer.write_all(b"EHLO lmdesk\r\n").await.map_err(friendly)?;
            expect(&mut lines, &["250"]).await?;
            writer.write_all(b"STARTTLS\r\n").await.map_err(friendly)?;
            expect(&mut lines, &["220"]).await?;
            let reader = lines.into_inner().into_inner();
            let stream = reader.reunite(writer)
                .map_err(|_| "SMTP 连接状态异常".to_string())?;
            let tls = smtp_tls_upgrade(stream, &host).await?;
            smtp_session(tls, cfg, subject, body, false).await
        }
        _ => smtp_session(stream, cfg, subject, body, true).await,
    }
}
pub(crate) async fn notify_result<R: tauri::Runtime>(app: &tauri::AppHandle<R>, state: &AppState,
    schedule: &lm_core::Schedule, spec: &Value, task: &lm_core::TaskRecord) {
    let notify = spec.pointer("/policies/notify").cloned() .unwrap_or_else(|| json!({}));
    let failed = matches!(task.status, lm_core::TaskStatus::Failed
        | lm_core::TaskStatus::Partial);
    let on_success = notify.get("on_success").and_then(|v| v.as_bool()) .unwrap_or(false);
    let on_failure = notify.get("on_failure").and_then(|v| v.as_bool()) .unwrap_or(true);
    if (failed && !on_failure) || (!failed && !on_success) { return; }
    if failed {
        let consecutive = u(&notify, "consecutive", 1).max(1) as usize;
        if consecutive > 1 {
            let runs = schedule_runs_of(state, &schedule.id, 50);
            let streak = runs.iter() .take_while(|r| matches!(r.status,
                    lm_core::TaskStatus::Failed | lm_core::TaskStatus::Partial)) .count();
            if streak < consecutive { return; } }
        let _ = app.emit("task-failed", json!({ "id": task.id, "run_id": task.id,
            "schedule_id": schedule.id, "title": task.title, "error": task.error })); }
    let channels: Vec<String> = notify.get("channels") .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
        .unwrap_or_else(|| vec!["feed".into(), "toast".into()]);
    let ctx = Ctx { app: app.clone(), state: state.clone(), schedule: schedule.clone(), spec: spec.clone(),
        run_id: task.id.clone(), depth: 0 };
    let title = format!("定时任务「{}」{}", schedule.name, task.status.label());
    let text = if failed { trunc_pub(&task.error) }
        else { format!("运行完成，耗时 {} 秒", (task.finished_at - task.started_at).max(0)) };
    let level = if failed {
        if b(spec, "important") { "urgent" } else { "warning" } } else { "info" };
    let mut notify_cfg = notify.clone();
    if let Some(obj) = notify_cfg.as_object_mut() {
        obj.insert("_failed".into(), json!(failed));
        let sys = notify.get("system").cloned().unwrap_or_else(|| json!({}));
        let vars: Vec<(&str, String)> = vec![
            ("task.name", schedule.name.clone()),
            ("status", task.status.label().to_string()),
            ("error", trunc_pub(&task.error)),
            ("duration", format!("{}", (task.finished_at - task.started_at).max(0))),
            ("run.id", task.id.clone()),
        ];
        if let Some(tpl) = sys.get("title_template").and_then(|v| v.as_str())
            .filter(|t| !t.trim().is_empty()) {
            obj.insert("system_title".into(),
                json!(render_notify_template(tpl, &vars)));
        }
        if let Some(tpl) = sys.get("body_template").and_then(|v| v.as_str())
            .filter(|t| !t.trim().is_empty()) {
            obj.insert("system_body".into(),
                json!(render_notify_template(tpl, &vars)));
        }
    }
    if let Err(e) = send_channels(&ctx, &channels, &notify_cfg, &title, &text, level).await {
        audit_event(state, "schedule", "schedule_notify_failed", lm_core::AuditResult::Failed, &task.id, &e); } }

pub(super) fn b64_encode(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(T[(b[0] >> 2) as usize] as char);
        out.push(T[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { T[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(b[2] & 63) as usize] as char } else { '=' });
    }
    out
}
