//! AI Agent 远端工具执行：SSH Shell（前台/后台）、远端文件、SCP、SSH 隧道。
//! 远端命令一律经 shell_quote 拼参数；后台 Shell 用 nohup + 日志文件
//! 实现 bashOutput/killShell（shell_id 以 remote- 开头）。

use crate::commands::ai_tools::{ai_arg_bool, ai_arg_str, ai_arg_u64, ai_cap_text, AiToolExecutor};
use crate::*;

use lm_ai::{AgentEvent, ToolOutcome};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// 远端后台 Shell 登记：shell_id -> (asset_id, pid, 日志路径, 命令, 进程启动时间指纹)。
type RemoteShells = Mutex<HashMap<String, (String, String, String, String, String)>>;

fn remote_shells() -> &'static RemoteShells {
    static REGISTRY: OnceLock<RemoteShells> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 远端后台 Shell 的归属资产（A14 实际目标解析用）。
pub(crate) fn remote_shell_asset(shell_id: &str) -> Option<String> {
    remote_shells()
        .lock()
        .ok()
        .and_then(|guard| guard.get(shell_id).map(|e| e.0.clone()))
}

/// 远端文件变更卡（A10）：带 asset_id/remote/scope，绝不带本机
/// ledger_id，明确不可撤销（无远端账本）。
fn remote_file_changes(asset_id: &str, changes: Vec<serde_json::Value>) -> AgentEvent {
    let changes: Vec<serde_json::Value> = changes
        .into_iter()
        .map(|mut c| {
            if let Some(obj) = c.as_object_mut() {
                obj.insert("asset_id".into(), serde_json::json!(asset_id));
                obj.insert("remote".into(), serde_json::json!(true));
                obj.insert("scope".into(), serde_json::json!("remote"));
                obj.insert("recoverable".into(), serde_json::json!(false));
                obj.remove("ledger_id");
            }
            c
        })
        .collect();
    AgentEvent::FileChanges { changes: serde_json::json!(changes) }
}

fn remote_entry(shell_id: &str)
    -> Result<(String, String, String, String, String), String> {
    remote_shells()
        .lock()
        .ok()
        .and_then(|guard| guard.get(shell_id).cloned())
        .ok_or_else(|| format!("远端 Shell 会话不存在：{shell_id}"))
}

fn temp_local_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "lmdesk-ai-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ))
}

async fn ftp_read_text(client: &mut lm_transfer::FtpClient, path: &str)
    -> Result<String, String> {
    if let Ok(size) = client.size_of(path).await {
        if size > 8 * 1024 * 1024 {
            return Err(format!("远端文件 {path} 为 {size} 字节，超过读取上限 8MiB"));
        }
    }
    let local = temp_local_path("ftp-read");
    let r = client.download(path, &local).await.map_err(friendly);
    let out = r.and_then(|_| {
        let bytes = std::fs::read(&local).map_err(friendly)?;
        if bytes.contains(&0) {
            Err(format!("远端 {path} 是二进制文件，只读文本"))
        } else { Ok(String::from_utf8_lossy(&bytes).into_owned()) }
    });
    let _ = std::fs::remove_file(&local);
    out
}
async fn ftp_write_text(client: &mut lm_transfer::FtpClient, path: &str,
    content: &str) -> Result<(), String> {
    if content.len() > 8 * 1024 * 1024 {
        return Err("写入内容超过 8MiB 上限".into());
    }
    let local = temp_local_path("ftp-write");
    std::fs::write(&local, content).map_err(friendly)?;
    let r = client.upload(&local, path).await.map_err(friendly).map(|_| ());
    let _ = std::fs::remove_file(&local);
    r
}
fn ftp_sensitive_name(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".env", ".ssh", ".gnupg", ".aws", ".kube", "id_rsa", "id_ed25519",
     "credentials", ".netrc", ".npmrc"].iter().any(|k| lower.contains(k))
}
async fn ftp_file_inner(client: &mut lm_transfer::FtpClient, name: &str,
    asset_id: &str, args: &serde_json::Value) -> Result<ToolOutcome, String> {
    let path = ai_arg_str(args, "path").trim().to_string();
    match name {
        "ls" => {
            let list = client.list(if path.is_empty() { None } else { Some(&path) })
                .await.map_err(friendly)?;
            Ok(ToolOutcome::ok(ai_cap_text(
                serde_json::to_string_pretty(&list).unwrap_or_default())))
        }
        "read" => {
            if path.is_empty() { return Err("read 缺少 path".into()); }
            let text = ftp_read_text(client, &path).await?;
            Ok(ToolOutcome::ok(ai_cap_text(text)))
        }
        "write" => {
            if path.is_empty() { return Err("write 缺少 path".into()); }
            let content = ai_arg_str(args, "content");
            let old = ftp_read_text(client, &path).await.ok();
            ftp_write_text(client, &path, content).await?;
            let mut out = ToolOutcome::ok(format!(
                "已{} FTP 文件 {path}（{} 字节）",
                if old.is_some() { "覆盖写入" } else { "新建" }, content.len()))
                .with_event(remote_file_changes(asset_id, vec![serde_json::json!({
                    "path": path, "action": if old.is_some() { "modified" } else { "created" },
                    "bytes": content.len() })]));
            if let Some(old_text) = old {
                out = out.with_event(AgentEvent::Diff {
                    path: path.clone(),
                    diff: lm_ai::tools::unified_diff(&path, &old_text, content) });
            }
            Ok(out)
        }
        "edit" => {
            let old_text = ai_arg_str(args, "old_text");
            let new_text = ai_arg_str(args, "new_text");
            if path.is_empty() || old_text.is_empty() {
                return Err("edit 缺少 path 或 old_text".into());
            }
            let content = ftp_read_text(client, &path).await?;
            if content.matches(old_text).count() != 1 {
                return Err(format!("old_text 在 FTP {path} 中出现 {} 次，要求唯一匹配",
                    content.matches(old_text).count()));
            }
            let updated = content.replacen(old_text, new_text, 1);
            ftp_write_text(client, &path, &updated).await?;
            Ok(ToolOutcome::ok(format!("已修改 FTP 文件 {path}"))
                .with_event(remote_file_changes(asset_id, vec![serde_json::json!({
                    "path": path, "action": "modified", "bytes": updated.len() })]))
                .with_event(AgentEvent::Diff { path: path.clone(),
                    diff: lm_ai::tools::unified_diff(&path, &content, &updated) }))
        }
        "delete" => {
            if path.is_empty() || matches!(path.as_str(), "/" | "." | "..") {
                return Err(format!("拒绝删除 FTP 路径：{path}"));
            }
            client.remove(&path, ai_arg_bool(args, "is_dir"),
                ai_arg_bool(args, "recursive")).await.map_err(friendly)?;
            Ok(ToolOutcome::ok(format!("已删除 FTP {path}"))
                .with_event(remote_file_changes(asset_id, vec![serde_json::json!({
                    "path": path, "action": "deleted" })])))
        }
        "mkdir" => {
            if path.is_empty() { return Err("mkdir 缺少 path".into()); }
            client.mkdir_p(&path).await.map_err(friendly)?;
            Ok(ToolOutcome::ok(format!("已新建 FTP 目录 {path}"))
                .with_event(remote_file_changes(asset_id, vec![serde_json::json!({
                    "path": path, "action": "created" })])))
        }
        "move" | "copy" => {
            let from = ai_arg_str(args, "from").trim();
            let to = ai_arg_str(args, "to").trim();
            if from.is_empty() || to.is_empty() {
                return Err(format!("{name} 缺少 from/to"));
            }
            if name == "move" {
                client.rename(from, to).await.map_err(friendly)?;
            } else {
                client.copy(from, to, ai_arg_bool(args, "is_dir")).await
                    .map_err(friendly)?;
            }
            Ok(ToolOutcome::ok(format!("已{} FTP {from} → {to}",
                if name == "move" { "移动" } else { "复制" }))
                .with_event(remote_file_changes(asset_id, vec![serde_json::json!({
                    "path": to, "action": "created" })])))
        }
        "glob" | "grep" => {
            let root = if path.is_empty() { ".".to_string() } else { path.clone() };
            let mut files = Vec::new();
            let mut stack = vec![root.clone()];
            while let Some(dir) = stack.pop() {
                if files.len() >= 2000 { break; }
                let entries = client.list_entries(Some(&dir)).await
                    .map_err(friendly)?;
                for entry in entries {
                    let full = format!("{}/{}", dir.trim_end_matches('/'), entry.name);
                    if ftp_sensitive_name(&full) { continue; }
                    if entry.is_dir { stack.push(full); }
                    else { files.push(full); }
                }
            }
            if name == "glob" {
                let pattern = ai_arg_str(args, "pattern").trim();
                if pattern.is_empty() { return Err("glob 缺少 pattern".into()); }
                let hits: Vec<&String> = files.iter()
                    .filter(|f| lm_ai::glob_match(pattern, f)).take(500).collect();
                Ok(ToolOutcome::ok(ai_cap_text(format!(
                    "匹配 {} 个 FTP 文件：\n{}", hits.len(),
                    hits.iter().map(|h| h.as_str()).collect::<Vec<_>>().join("\n")))))
            } else {
                let pattern = ai_arg_str(args, "pattern");
                if pattern.is_empty() { return Err("grep 缺少 pattern".into()); }
                let mut hits = Vec::new();
                for file in files.iter().take(200) {
                    if let Ok(text) = ftp_read_text(client, file).await {
                        for (i, line) in text.lines().enumerate() {
                            if line.contains(pattern) {
                                hits.push(format!("{file}:{}:{line}", i + 1));
                                if hits.len() >= 200 { break; }
                            }
                        }
                    }
                    if hits.len() >= 200 { break; }
                }
                Ok(ToolOutcome::ok(ai_cap_text(format!(
                    "找到 {} 处匹配：\n{}", hits.len(), hits.join("\n")))))
            }
        }
        other => Err(format!("FTP 文件工具不支持：{other}")),
    }
}

impl AiToolExecutor {
    async fn ssh_asset_conn(
        &self,
        args: &serde_json::Value,
    ) -> Result<(Asset, Arc<lm_ssh::SshConnection>), String> {
        let asset = self.find_asset(args)?;
        if asset.kind != AssetKind::Ssh {
            return Err(format!(
                "连接「{}」不是 SSH 连接（类型 {}）",
                asset.name,
                asset.kind.as_str()
            ));
        }
        let conn = ssh_conn_state(&self.state, &asset).await?;
        Ok((asset, conn))
    }

    /// 远端执行一条已拼好的命令（超时秒），返回 ExecOutput。
    async fn remote_exec(
        &self,
        conn: &Arc<lm_ssh::SshConnection>,
        command: &str,
        timeout_secs: u64,
    ) -> Result<lm_ssh::ExecOutput, String> {
        tokio::time::timeout(
            std::time::Duration::from_secs(timeout_secs.max(1)),
            conn.exec_command(command),
        )
        .await
        .map_err(|_| format!("远端命令执行超时（{timeout_secs} 秒），已中止等待"))?
        .map_err(friendly)
    }

    pub(crate) async fn remote_bash(
        &self,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let command = ai_arg_str(args, "command").trim();
        if command.is_empty() {
            return Err("bash 缺少 command".to_string());
        }
        let (asset, conn) = self.ssh_asset_conn(args).await?;
        let cwd = ai_arg_str(args, "cwd").trim();
        let prefix = if cwd.is_empty() {
            String::new()
        } else {
            format!("cd -- {} && ", shell_quote(cwd))
        };
        if ai_arg_bool(args, "run_in_background") {
            let shell_id = format!(
                "remote-{}-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0),
                std::process::id()
            );
            let rand: String = (0..16).map(|_| {
                let n = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos()).unwrap_or(0);
                char::from_digit(((n >> 8) % 16) as u32, 16).unwrap_or('0')
            }).collect();
            let log = format!("/tmp/.lmdesk-{shell_id}-{rand}.log");
            let script = format!(
                "{prefix}umask 077; setsid sh -c {} > {} 2>&1 < /dev/null & echo $!; sleep 0.2; ps -o lstart= -p $! 2>/dev/null || cat /proc/$!/stat 2>/dev/null | cut -d' ' -f22",
                shell_quote(command),
                shell_quote(&log)
            );
            let out = self.remote_exec(&conn, &script, 30).await?;
            let mut lines = out.stdout.trim().lines();
            let pid = lines.next().unwrap_or("").trim().to_string();
            let started = lines.next().unwrap_or("").trim().to_string();
            if pid.is_empty() || pid.parse::<u64>().is_err() {
                return Err(format!(
                    "远端后台启动失败：{}{}",
                    out.stdout.trim(),
                    out.stderr.trim()
                ));
            }
            if let Ok(mut guard) = remote_shells().lock() {
                guard.insert(
                    shell_id.clone(),
                    (asset.id.clone(), pid, log, command.to_string(), started),
                );
            }
            return Ok(ToolOutcome::ok(format!(
                "已在远端「{}」后台启动，shell_id={shell_id}。用 bashOutput 查看输出，killShell 停止。",
                asset.name
            ))
            .with_card(serde_json::json!({
                "shell_id": shell_id, "command": command, "background": true, "remote": true,
            })));
        }
        let timeout = ai_arg_u64(args, "timeout_secs").unwrap_or(60).clamp(1, 600);
        let out = self
            .remote_exec(&conn, &format!("{prefix}{command}"), timeout)
            .await?;
        let mut text = out.stdout;
        if !out.stderr.trim().is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&format!("[stderr]\n{}", out.stderr));
        }
        if text.trim().is_empty() {
            text = "（无输出）\n".to_string();
        }
        let card = serde_json::json!({
            "command": command, "exit_code": out.exit_code, "remote": true,
        });
        if out.exit_code == Some(0) {
            Ok(ToolOutcome::ok(ai_cap_text(text)).with_card(card))
        } else {
            text.push_str(&format!(
                "\n（退出码 {}）",
                out.exit_code
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "未知".into())
            ));
            Ok(ToolOutcome::error(ai_cap_text(text)).with_card(card))
        }
    }

    pub(crate) async fn remote_bash_output(
        &self,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let shell_id = ai_arg_str(args, "shell_id").trim();
        let (asset_id, pid, log, command, _started) = remote_entry(shell_id)?;
        let asset = self
            .assets
            .iter()
            .find(|a| a.id == asset_id)
            .cloned()
            .ok_or_else(|| format!("远端 Shell 所属连接不存在：{asset_id}"))?;
        let conn = ssh_conn_state(&self.state, &asset).await?;
        let script = format!(
            "tail -c 100000 {} 2>/dev/null; echo __LM_DESK_STATE__; if kill -0 {} 2>/dev/null; then echo running; else echo stopped; fi",
            shell_quote(&log),
            shell_quote(&pid)
        );
        let out = self.remote_exec(&conn, &script, 30).await?;
        let (output, state) = match out.stdout.rsplit_once("__LM_DESK_STATE__") {
            Some((body, tail)) => (body.trim_end().to_string(), tail.trim().to_string()),
            None => (out.stdout.clone(), "unknown".to_string()),
        };
        let running = state == "running";
        Ok(ToolOutcome::ok(format!(
            "命令: {command}\n状态: {}\n输出:\n{}",
            if running { "运行中" } else { "已结束" },
            if output.trim().is_empty() {
                "（暂无输出）"
            } else {
                &output
            }
        ))
        .with_card(serde_json::json!({
            "shell_id": shell_id, "running": running, "remote": true,
        })))
    }

    pub(crate) async fn remote_kill_shell(
        &self,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let shell_id = ai_arg_str(args, "shell_id").trim();
        let (asset_id, pid, _log, _command, started) = remote_entry(shell_id)?;
        let asset = self
            .assets
            .iter()
            .find(|a| a.id == asset_id)
            .cloned()
            .ok_or_else(|| format!("远端 Shell 所属连接不存在：{asset_id}"))?;
        let conn = ssh_conn_state(&self.state, &asset).await?;
        let script = format!(
            "kill -TERM -- -{pid} 2>/dev/null; kill -TERM {pid} 2>/dev/null; sleep 1; kill -KILL -- -{pid} 2>/dev/null; kill -KILL {pid} 2>/dev/null; echo done",
            pid = shell_quote(&pid)
        );
        self.remote_exec(&conn, &script, 30).await?;
        Ok(ToolOutcome::ok(format!("已停止远端 Shell {shell_id}")))
    }


    /// 远端文件工具分发（SSH 走 SFTP/exec，FTP 全文件操作）。
    pub(crate) async fn remote_file(
        &self,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let asset = self.find_asset(args)?;
        if asset.kind == AssetKind::Ftp {
            return self.ftp_file(name, &asset, args).await;
        }
        if asset.kind != AssetKind::Ssh {
            return Err(format!(
                "连接「{}」类型 {} 不支持远端文件工具（需 SSH/FTP 连接）",
                asset.name,
                asset.kind.as_str()
            ));
        }
        let conn = ssh_conn_state(&self.state, &asset).await?;
        match name {
            "ls" => {
                let path = ai_arg_str(args, "path").trim();
                let dir = if path.is_empty() { "." } else { path };
                let entries = tokio::time::timeout(
                    std::time::Duration::from_secs(30),
                    conn.sftp_list(dir),
                )
                .await
                .map_err(|_| "远端列目录超时（30 秒）".to_string())?
                .map_err(friendly)?;
                Ok(ToolOutcome::ok(ai_cap_text(
                    serde_json::to_string_pretty(&serde_json::json!({
                        "path": dir, "entries": entries,
                    }))
                    .unwrap_or_default(),
                )))
            }
            "read" => self.remote_read(&conn, args).await,
            "write" => self.remote_write(&conn, &asset.id, args).await,
            "edit" => self.remote_edit(&conn, &asset.id, args).await,
            "delete" => {
                let path = ai_arg_str(args, "path").trim();
                if path.is_empty() || matches!(path, "/" | "." | ".." | "~") {
                    return Err(format!("拒绝删除远端路径：{path}"));
                }
                tokio::time::timeout(
                    std::time::Duration::from_secs(60),
                    conn.sftp_remove(path),
                )
                .await
                .map_err(|_| "远端删除超时（60 秒）".to_string())?
                .map_err(friendly)?;
                Ok(ToolOutcome::ok(format!("已删除远端 {path}")).with_event(
                    remote_file_changes(&asset.id, vec![serde_json::json!(
                        {"path": path, "action": "deleted"})]),
                ))
            }
            "mkdir" => {
                let path = ai_arg_str(args, "path").trim();
                if path.is_empty() {
                    return Err("mkdir 缺少 path".to_string());
                }
                let out = self
                    .remote_exec(&conn, &format!("mkdir -p -- {}", shell_quote(path)), 30)
                    .await?;
                if out.exit_code != Some(0) {
                    return Err(format!("远端新建目录失败：{}", out.stderr.trim()));
                }
                Ok(ToolOutcome::ok(format!("已新建远端目录 {path}")).with_event(
                    remote_file_changes(&asset.id, vec![serde_json::json!(
                        {"path": path, "action": "created"})]),
                ))
            }
            "move" | "copy" => {
                let from = ai_arg_str(args, "from").trim();
                let to = ai_arg_str(args, "to").trim();
                if from.is_empty() || to.is_empty() {
                    return Err(format!("{name} 缺少 from/to"));
                }
                // 目标已存在不覆盖
                let check = self
                    .remote_exec(
                        &conn,
                        &format!("test -e {} && echo exists || echo absent", shell_quote(to)),
                        30,
                    )
                    .await?;
                if check.stdout.trim() == "exists" {
                    return Err(format!("远端目标已存在：{to}（不覆盖）"));
                }
                let verb = if name == "move" { "mv --" } else { "cp -a --" };
                let out = self
                    .remote_exec(
                        &conn,
                        &format!("{verb} {} {}", shell_quote(from), shell_quote(to)),
                        120,
                    )
                    .await?;
                if out.exit_code != Some(0) {
                    return Err(format!("远端{name}失败：{}", out.stderr.trim()));
                }
                Ok(ToolOutcome::ok(format!(
                    "已{}远端 {from} → {to}",
                    if name == "move" { "移动" } else { "复制" }
                ))
                .with_event(remote_file_changes(&asset.id, vec![serde_json::json!(
                    {"path": to, "action": "created"})])))
            }
            "glob" => self.remote_glob(&conn, args).await,
            "grep" => self.remote_grep(&conn, args).await,
            other => Err(format!("远端文件工具不支持：{other}")),
        }
    }


    /// FTP 文件工具全集（10）：read/write/edit/delete/mkdir/move/copy/
    /// glob/grep/ls，读取上限 8MiB，grep 排除敏感文件。
    async fn ftp_file(&self, name: &str, asset: &Asset,
        args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let params = ftp_params(asset)?;
        let name_owned = name.to_string();
        let asset_id_owned = asset.id.clone();
        let args_owned = args.clone();
        tokio::time::timeout(std::time::Duration::from_secs(120), async move {
            let mut client = lm_transfer::FtpClient::connect(&params).await
                .map_err(friendly)?;
            let result = ftp_file_inner(&mut client, &name_owned, &asset_id_owned, &args_owned).await;
            let _ = client.quit().await;
            result
        }).await.map_err(|_| "FTP 操作超时（120 秒）".to_string())?
    }

    /// 下载远端文件到本机临时文件并读为文本（read/edit/write 取旧内容共用）。
    async fn remote_download_text(
        &self,
        conn: &Arc<lm_ssh::SshConnection>,
        remote_path: &str,
    ) -> Result<String, String> {
        if let Ok(stat) = conn.sftp_stat(remote_path).await {
            if stat.size.unwrap_or(0) > 8 * 1024 * 1024 {
                return Err(format!(
                    "远端文件 {remote_path} 为 {} 字节，超过读取上限 8MiB",
                    stat.size.unwrap_or(0)));
            }
        }
        let local = temp_local_path("read");
        let downloaded = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            conn.sftp_download(remote_path, &local),
        )
        .await;
        let result = match downloaded {
            Ok(Ok(_)) => {
                let bytes = std::fs::read(&local).map_err(friendly)?;
                if bytes.contains(&0) {
                    Err(format!("远端 {remote_path} 是二进制文件，只读文本"))
                } else {
                    Ok(String::from_utf8_lossy(&bytes).into_owned())
                }
            }
            Ok(Err(e)) => Err(friendly(e)),
            Err(_) => Err("远端读取超时（60 秒）".to_string()),
        };
        let _ = std::fs::remove_file(&local);
        result
    }

    async fn remote_read(
        &self,
        conn: &Arc<lm_ssh::SshConnection>,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let path = ai_arg_str(args, "path").trim();
        if path.is_empty() {
            return Err("read 缺少 path".to_string());
        }
        let text = self.remote_download_text(conn, path).await?;
        let offset = ai_arg_u64(args, "offset").unwrap_or(1).max(1) as usize;
        let limit = ai_arg_u64(args, "limit").map(|v| v as usize);
        let lines: Vec<&str> = text.lines().collect();
        let total = lines.len();
        let start = (offset - 1).min(total);
        let end = match limit {
            Some(n) => (start + n).min(total),
            None => total,
        };
        let body: String = lines[start..end]
            .iter()
            .enumerate()
            .map(|(i, line)| format!("{}\t{line}", start + i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        Ok(ToolOutcome::ok(ai_cap_text(format!(
            "{body}\n（远端 {path}，共 {total} 行）"
        ))))
    }

    async fn remote_upload_text(
        &self,
        conn: &Arc<lm_ssh::SshConnection>,
        remote_path: &str,
        content: &str,
    ) -> Result<(), String> {
        let local = temp_local_path("write");
        std::fs::write(&local, content).map_err(friendly)?;
        let uploaded = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            conn.sftp_upload(&local, remote_path),
        )
        .await;
        let _ = std::fs::remove_file(&local);
        match uploaded {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(friendly(e)),
            Err(_) => Err("远端写入超时（60 秒）".to_string()),
        }
    }

    async fn remote_write(
        &self,
        conn: &Arc<lm_ssh::SshConnection>,
        asset_id: &str,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let path = ai_arg_str(args, "path").trim();
        if path.is_empty() {
            return Err("write 缺少 path".to_string());
        }
        let content = ai_arg_str(args, "content");
        let old = self.remote_download_text(conn, path).await.ok();
        self.remote_upload_text(conn, path, content).await?;
        let action = if old.is_some() { "modified" } else { "created" };
        let mut outcome = ToolOutcome::ok(format!(
            "已{}远端 {path}（{} 字节）",
            if action == "created" { "新建" } else { "覆盖写入" },
            content.len()
        ))
        .with_event(remote_file_changes(asset_id, vec![serde_json::json!({
            "path": path, "action": action, "bytes": content.len(),
        })]));
        if let Some(old_text) = old {
            if old_text.len() <= 256_000 && content.len() <= 256_000 {
                outcome = outcome.with_event(AgentEvent::Diff {
                    path: path.to_string(),
                    diff: lm_ai::tools::unified_diff(path, &old_text, content),
                });
            }
        }
        Ok(outcome)
    }

    async fn remote_edit(
        &self,
        conn: &Arc<lm_ssh::SshConnection>,
        asset_id: &str,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let path = ai_arg_str(args, "path").trim();
        let old_text = ai_arg_str(args, "old_text");
        let new_text = ai_arg_str(args, "new_text");
        if path.is_empty() || old_text.is_empty() {
            return Err("edit 缺少 path 或 old_text".to_string());
        }
        let content = self.remote_download_text(conn, path).await?;
        let count = content.matches(old_text).count();
        if count != 1 {
            return Err(format!(
                "old_text 在远端 {path} 中出现 {count} 次，edit 要求唯一匹配"
            ));
        }
        let updated = content.replacen(old_text, new_text, 1);
        self.remote_upload_text(conn, path, &updated).await?;
        Ok(ToolOutcome::ok(format!("已修改远端 {path}"))
            .with_event(remote_file_changes(asset_id, vec![serde_json::json!({
                "path": path, "action": "modified", "bytes": updated.len(),
            })]))
            .with_event(AgentEvent::Diff {
                path: path.to_string(),
                diff: lm_ai::tools::unified_diff(path, &content, &updated),
            }))
    }

    async fn remote_glob(
        &self,
        conn: &Arc<lm_ssh::SshConnection>,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let pattern = ai_arg_str(args, "pattern").trim();
        if pattern.is_empty() {
            return Err("glob 缺少 pattern".to_string());
        }
        let root_raw = ai_arg_str(args, "path").trim();
        let root = if root_raw.is_empty() { "." } else { root_raw };
        let script = format!(
            "find {} \\( -name .git -o -name .ssh -o -name .gnupg -o -name .aws -o -name .kube \\) -prune -o -type f -print 2>/dev/null | head -n 20000",
            shell_quote(root)
        );
        let out = self.remote_exec(conn, &script, 60).await?;
        let mut hits: Vec<String> = Vec::new();
        for line in out.stdout.lines() {
            let rel = line
                .strip_prefix(root)
                .unwrap_or(line)
                .trim_start_matches('/')
                .trim_start_matches("./");
            if lm_ai::glob_match(pattern, rel) || lm_ai::glob_match(pattern, line) {
                hits.push(line.to_string());
                if hits.len() >= 500 {
                    break;
                }
            }
        }
        hits.sort();
        Ok(ToolOutcome::ok(ai_cap_text(format!(
            "匹配 {} 个远端文件：\n{}",
            hits.len(),
            hits.join("\n")
        ))))
    }

    async fn remote_grep(
        &self,
        conn: &Arc<lm_ssh::SshConnection>,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let pattern = ai_arg_str(args, "pattern");
        if pattern.is_empty() {
            return Err("grep 缺少 pattern".to_string());
        }
        let path_raw = ai_arg_str(args, "path").trim();
        let path = if path_raw.is_empty() { "." } else { path_raw };
        let insensitive = if ai_arg_bool(args, "case_insensitive") {
            "i"
        } else {
            ""
        };
        // -F 字面匹配与本机 grep 口径一致；排除敏感目录/文件
        let script = format!(
            "grep -rnI{insensitive}F --exclude-dir=.git --exclude-dir=.ssh --exclude-dir=.gnupg --exclude-dir=.aws --exclude-dir=.kube --exclude='.env*' --exclude='id_rsa*' --exclude='id_ed25519*' --exclude='credentials*' --exclude='.netrc' --exclude='.npmrc' --exclude='*.pem' --exclude='*.key' -- {} {} 2>/dev/null | head -n 200; true",
            shell_quote(pattern),
            shell_quote(path)
        );
        let out = self.remote_exec(conn, &script, 60).await?;
        let count = out.stdout.lines().count();
        Ok(ToolOutcome::ok(ai_cap_text(format!(
            "找到 {count} 处匹配：\n{}",
            out.stdout.trim_end()
        ))))
    }

    pub(crate) async fn scp_upload(
        &self,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let local_path = ai_arg_str(args, "local_path").trim();
        let remote_path = ai_arg_str(args, "remote_path").trim();
        if local_path.is_empty() || remote_path.is_empty() {
            return Err("scp_upload 缺少 local_path 或 remote_path".to_string());
        }
        let (asset, conn) = self.ssh_asset_conn(args).await?;
        let client = lm_transfer::ScpClient::from_arc_connection(conn);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(600),
            client.upload_cancellable(
                std::path::Path::new(&lm_ai_expand_home(local_path)),
                remote_path,
                None,
                |_, _| {},
            ),
        )
        .await
        .map_err(|_| "SCP 上传超时（600 秒）".to_string())?
        .map_err(friendly)?;
        Ok(ToolOutcome::ok(format!(
            "SCP 上传完成：{local_path} → 「{}」{remote_path}（{} 个文件，{} 字节）",
            asset.name, result.files, result.bytes
        ))
        .with_event(remote_file_changes(&asset.id, vec![serde_json::json!({
            "path": remote_path, "action": "created", "bytes": result.bytes,
        })])))
    }

    pub(crate) async fn scp_download(
        &self,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let remote_path = ai_arg_str(args, "remote_path").trim();
        let local_path = ai_arg_str(args, "local_path").trim();
        if remote_path.is_empty() || local_path.is_empty() {
            return Err("scp_download 缺少 remote_path 或 local_path".to_string());
        }
        let (asset, conn) = self.ssh_asset_conn(args).await?;
        let client = lm_transfer::ScpClient::from_arc_connection(conn);
        let local = lm_ai_expand_home(local_path);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(600),
            client.download_cancellable(
                remote_path,
                std::path::Path::new(&local),
                ai_arg_bool(args, "recursive"),
                None,
                |_, _| {},
            ),
        )
        .await
        .map_err(|_| "SCP 下载超时（600 秒）".to_string())?
        .map_err(friendly)?;
        Ok(ToolOutcome::ok(format!(
            "SCP 下载完成：「{}」{remote_path} → {local_path}（{} 个文件，{} 字节）",
            asset.name, result.files, result.bytes
        ))
        .with_event(AgentEvent::FileChanges {
            changes: serde_json::json!([{
                "path": local, "action": "created", "bytes": result.bytes,
                "asset_id": asset.id, "scope": "local",
                "ledger_id": null, "recoverable": false,
            }]),
        }))
    }

    fn tunnel_status_value(&self, config: &lm_core::TunnelConfig) -> serde_json::Value {
        let (running, local_addr, stats) = match self.state.tunnels.lock() {
            Ok(guard) => match guard.get(&config.id) {
                Some(handle) => (
                    true,
                    handle.local_addr().map(|a| a.to_string()),
                    serde_json::to_value(handle.stats()).unwrap_or_default(),
                ),
                None => (false, None, serde_json::json!({})),
            },
            Err(_) => (false, None, serde_json::json!({})),
        };
        serde_json::json!({
            "id": config.id,
            "name": config.name,
            "kind": config.kind,
            "ssh_asset_id": config.ssh_asset_id,
            "bind_host": config.bind_host,
            "bind_port": config.bind_port,
            "target_host": config.target_host,
            "target_port": config.target_port,
            "running": running,
            "local_addr": local_addr,
            "stats": stats,
        })
    }

    pub(crate) fn tunnel_status(&self) -> Result<ToolOutcome, String> {
        let configs = with_store_state(&self.state, |s| s.tunnel_list().map_err(friendly))?;
        let list: Vec<serde_json::Value> = configs
            .iter()
            .map(|c| self.tunnel_status_value(c))
            .collect();
        Ok(ToolOutcome::ok(
            serde_json::to_string_pretty(&list).unwrap_or_default(),
        ))
    }

    pub(crate) async fn tunnel_start(
        &self,
        args: &serde_json::Value,
    ) -> Result<ToolOutcome, String> {
        let id = ai_arg_str(args, "tunnel_id").trim();
        if id.is_empty() {
            return Err("ssh_tunnel_start 缺少 tunnel_id（先用 ssh_tunnel_status 查看）".to_string());
        }
        let (config, ssh_asset) = with_store_state(&self.state, |s| {
            let config = s
                .tunnel_list()
                .map_err(friendly)?
                .into_iter()
                .find(|c| c.id == id)
                .ok_or_else(|| format!("隧道配置不存在：{id}"))?;
            let ssh_id = config
                .ssh_asset_id
                .clone()
                .ok_or_else(|| "隧道未绑定 SSH 连接，请先在隧道管理里绑定".to_string())?;
            let asset = s
                .get(&ssh_id)
                .map_err(friendly)?
                .ok_or_else(|| "隧道绑定的 SSH 连接不存在".to_string())?;
            Ok((config, asset))
        })?;
        let already = self
            .state
            .tunnels
            .lock()
            .map(|g| g.contains_key(id))
            .unwrap_or(false);
        if !already {
            let conn = ssh_conn_state(&self.state, &ssh_asset).await?;
            let bind = format!("{}:{}", config.bind_host, config.bind_port);
            let handle = match config.kind.as_str() {
                "local" => {
                    conn.start_local_tunnel(
                        &bind,
                        config.target_host.as_deref().unwrap_or_default(),
                        config.target_port.unwrap_or(0),
                    )
                    .await
                }
                "dynamic" => conn.start_dynamic_tunnel(&bind).await,
                "remote" => {
                    conn.start_remote_tunnel(
                        &config.bind_host,
                        config.bind_port,
                        config.target_host.as_deref().unwrap_or_default(),
                        config.target_port.unwrap_or(0),
                    )
                    .await
                }
                other => return Err(format!("未知隧道类型：{other}")),
            }
            .map_err(friendly)?;
            self.state
                .tunnels
                .lock()
                .map_err(friendly)?
                .insert(id.to_string(), handle);
        }
        let status = self.tunnel_status_value(&config);
        Ok(ToolOutcome::ok(format!(
            "SSH 隧道「{}」{}，本地地址 {}",
            config.name,
            if already { "已在运行" } else { "已启动" },
            status["local_addr"].as_str().unwrap_or("未知")
        ))
        .with_card(status.clone())
        .with_event(AgentEvent::SshTunnel { tunnel: status }))
    }

    pub(crate) fn tunnel_stop(&self, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let id = ai_arg_str(args, "tunnel_id").trim();
        if id.is_empty() {
            return Err("ssh_tunnel_stop 缺少 tunnel_id".to_string());
        }
        let config = with_store_state(&self.state, |s| {
            s.tunnel_list()
                .map_err(friendly)?
                .into_iter()
                .find(|c| c.id == id)
                .ok_or_else(|| format!("隧道配置不存在：{id}"))
        })?;
        let stopped = match self.state.tunnels.lock() {
            Ok(mut guard) => match guard.remove(id) {
                Some(handle) => {
                    handle.stop();
                    true
                }
                None => false,
            },
            Err(e) => return Err(friendly(e)),
        };
        let status = self.tunnel_status_value(&config);
        Ok(ToolOutcome::ok(format!(
            "SSH 隧道「{}」{}",
            config.name,
            if stopped { "已停止" } else { "本来就没在运行" }
        ))
        .with_card(status.clone())
        .with_event(AgentEvent::SshTunnel { tunnel: status }))
    }
}

/// 本机路径展开 ~（与 lm-ai 本机文件工具同口径）。
fn lm_ai_expand_home(path: &str) -> String {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    if path == "~" {
        return home;
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return format!("{home}/{rest}");
    }
    path.to_string()
}
