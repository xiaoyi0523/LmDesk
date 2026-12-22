//! AI Agent 工具执行器（33 工具）：数据库/Redis/Mongo/Docker/SCP/
//! SSH 隧道/服务器指标在本文件，远端 Shell 与远端文件在
//! ai_tools_remote，本机文件/Shell/网络/图表转 lm_ai::LocalTools。
//! 复用现有 MCP 只读工具同款能力（驱动 execute/metadata_tree、
//! 表结构、Redis、Docker 列表/日志、SSH exec、SFTP/FTP 列表、
//! 本机文件读取），并扩展写操作（审批由 lm-ai 循环先行把关）。

use crate::*;

use lm_ai::{ApprovalDecision, ToolExecutor, ToolOutcome};
use std::future::Future;
use std::pin::Pin;

/// 工具结果文本上限（与 MCP 同口径）。
pub(crate) fn ai_cap_text(text: String) -> String {
    const CAP: usize = 100_000;
    if text.chars().count() <= CAP {
        return text;
    }
    let mut capped: String = text.chars().take(CAP).collect();
    capped.push_str("\n（结果过长已截断）");
    capped
}

pub(crate) fn ai_arg_str<'a>(args: &'a serde_json::Value, key: &str) -> &'a str {
    args.get(key).and_then(|v| v.as_str()).unwrap_or("")
}
pub(crate) fn ai_arg_bool(args: &serde_json::Value, key: &str) -> bool {
    args.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}
pub(crate) fn ai_arg_u64(args: &serde_json::Value, key: &str) -> Option<u64> {
    args.get(key).and_then(|v| v.as_u64())
}

/// 全局本机 Shell 注册表（跨 Agent 轮次保留后台会话）。
pub(crate) fn ai_local_shells() -> lm_ai::ShellRegistry {
    static REGISTRY: std::sync::OnceLock<lm_ai::ShellRegistry> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(lm_ai::ShellRegistry::new).clone()
}

pub(crate) struct AiToolExecutor {
    pub(crate) state: AppState,
    /// 本轮开始时的连接快照（不含密码展示，执行时用完整资产）。
    pub(crate) assets: Vec<Asset>,
    pub(crate) row_limit: usize,
    pub(crate) local: lm_ai::LocalTools,
    /// 本轮 @ 引用的资产 id（静默权限仅对引用资产生效，3）
    pub(crate) mentioned_asset_ids: Vec<String>,
}

impl AiToolExecutor {
    pub(crate) fn new(state: AppState, assets: Vec<Asset>, row_limit: usize) -> Self {
        AiToolExecutor {
            state,
            assets,
            row_limit,
            local: lm_ai::LocalTools::new(ai_local_shells()),
            mentioned_asset_ids: Vec::new(),
        }
    }

    pub(crate) fn find_asset(&self, args: &serde_json::Value) -> Result<Asset, String> {
        let id = ai_arg_str(args, "asset_id").trim();
        if id.is_empty() {
            return Err("缺少参数 asset_id（先用 list_assets 查看连接）".to_string());
        }
        self.assets
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or_else(|| format!("连接不存在：{id}（先用 list_assets 查看）"))
    }

    fn list_assets(&self) -> ToolOutcome {
        let list: Vec<serde_json::Value> = self
            .assets
            .iter()
            .map(|a| {
                serde_json::json!({
                    "id": a.id,
                    "name": a.name,
                    "kind": a.kind.as_str(),
                    "host": a.host,
                    "port": a.port,
                    "database": a.database,
                    "readonly": ConnectionParams::from(a).is_readonly(),
                })
            })
            .collect();
        ToolOutcome::ok(
            serde_json::to_string_pretty(&list).unwrap_or_default(),
        )
    }

    async fn list_db_objects(&self, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let asset = self.find_asset(args)?;
        let driver = driver_for(asset.kind)?;
        let params = resolve_db_params(&self.state, &asset).await?;
        let tree = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            driver.metadata_tree(&params),
        )
        .await
        .map_err(|_| "读取元数据超时（30 秒）".to_string())?
        .map_err(friendly)?;
        let schema = ai_arg_str(args, "schema").trim();
        let filtered: Vec<&TreeNode> = if schema.is_empty() {
            tree.iter().collect()
        } else {
            tree.iter()
                .filter(|node| node.name == schema || node.name.starts_with(schema))
                .collect()
        };
        if !schema.is_empty() && filtered.is_empty() {
            return Err(format!(
                "连接「{}」下找不到库/schema「{schema}」（不带 schema 调用可看全部）",
                asset.name
            ));
        }
        Ok(ToolOutcome::ok(ai_cap_text(
            serde_json::to_string_pretty(&filtered).unwrap_or_default(),
        )))
    }

    async fn db_table_ddl(&self, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let asset = self.find_asset(args)?;
        let driver = driver_for(asset.kind)?;
        let params = resolve_db_params(&self.state, &asset).await?;
        let schema = ai_arg_str(args, "schema").trim();
        let table = ai_arg_str(args, "table").trim();
        let mut writer: Vec<u8> = Vec::new();
        let tables = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            lm_db::transfer::export_ddl(
                driver.as_ref(),
                &params,
                if schema.is_empty() { None } else { Some(schema) },
                if table.is_empty() { None } else { Some(table) },
                &mut writer,
            ),
        )
        .await
        .map_err(|_| "读取 DDL 超时（60 秒）".to_string())?
        .map_err(friendly)?;
        let ddl = String::from_utf8_lossy(&writer).into_owned();
        Ok(ToolOutcome::ok(ai_cap_text(format!(
            "共 {tables} 张表 DDL：\n{ddl}"
        ))))
    }

    async fn execute_sql(&self, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let asset = self.find_asset(args)?;
        match asset.kind {
            AssetKind::Redis => {
                return Err("Redis 连接请用 redis_command 工具".to_string());
            }
            AssetKind::Mongo => {
                return Err("MongoDB 连接请用 mongo_query 工具".to_string());
            }
            _ => {}
        }
        let sql = ai_arg_str(args, "sql").trim();
        if sql.is_empty() {
            return Err("execute_sql 缺少 sql".to_string());
        }
        let driver = driver_for(asset.kind)?;
        let params = resolve_db_params(&self.state, &asset).await?;
        let results = tokio::time::timeout(
            std::time::Duration::from_secs(120),
            driver.execute_limited(&params, sql, self.row_limit),
        )
        .await
        .map_err(|_| "execute_sql 执行超时（120 秒），已中止等待".to_string())?
        .map_err(friendly)?;
        let truncated = results.iter().filter(|r| r.truncated).count();
        let mut text = serde_json::to_string_pretty(&results).unwrap_or_default();
        if truncated > 0 {
            text.push_str(&format!(
                "\n（结果已按单次查询行数上限截断为 {} 行）",
                self.row_limit
            ));
        }
        Ok(ToolOutcome::ok(ai_cap_text(text)))
    }

    async fn redis_command(&self, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let asset = self.find_asset(args)?;
        if asset.kind != AssetKind::Redis {
            return Err(format!(
                "连接「{}」不是 Redis 连接（类型 {}）",
                asset.name,
                asset.kind.as_str()
            ));
        }
        let command = ai_arg_str(args, "command").trim();
        if command.is_empty() {
            return Err("redis_command 缺少 command".to_string());
        }
        let params = resolve_db_params(&self.state, &asset).await?;
        let driver = lm_driver_redis::RedisDriver;
        let results = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            driver.execute_limited(&params, command, self.row_limit),
        )
        .await
        .map_err(|_| "redis_command 执行超时（60 秒）".to_string())?
        .map_err(friendly)?;
        Ok(ToolOutcome::ok(ai_cap_text(
            serde_json::to_string_pretty(&results).unwrap_or_default(),
        )))
    }

    async fn mongo_query(&self, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let asset = self.find_asset(args)?;
        if asset.kind != AssetKind::Mongo {
            return Err(format!(
                "连接「{}」不是 MongoDB 连接（类型 {}）",
                asset.name,
                asset.kind.as_str()
            ));
        }
        let database = {
            let raw = ai_arg_str(args, "database").trim();
            if raw.is_empty() {
                asset.database.clone().unwrap_or_default()
            } else {
                raw.to_string()
            }
        };
        if database.is_empty() {
            return Err("mongo_query 缺少 database（连接也未设默认库）".to_string());
        }
        let collection = ai_arg_str(args, "collection").trim();
        if collection.is_empty() {
            return Err("mongo_query 缺少 collection".to_string());
        }
        let params = resolve_db_params(&self.state, &asset).await?;
        let driver = lm_driver_mongo::MongoDriver;
        let page = if let Some(pipeline) = args.get("pipeline").filter(|v| !v.is_null()) {
            tokio::time::timeout(
                std::time::Duration::from_secs(60),
                driver.aggregate_documents(&params, &database, collection, pipeline.clone()),
            )
            .await
        } else {
            let filter = args
                .get("filter")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            let sort = args.get("sort").cloned().filter(|v| !v.is_null());
            let limit = ai_arg_u64(args, "limit").unwrap_or(100).clamp(1, 1000) as i64;
            tokio::time::timeout(
                std::time::Duration::from_secs(60),
                driver.query_documents(&params, &database, collection, filter, sort, limit),
            )
            .await
        }
        .map_err(|_| "mongo_query 执行超时（60 秒）".to_string())?
        .map_err(friendly)?;
        Ok(ToolOutcome::ok(ai_cap_text(
            serde_json::to_string_pretty(&page).unwrap_or_default(),
        )))
    }

    async fn docker_client(
        &self,
        asset: &Asset,
    ) -> Result<lm_docker::DockerClient, String> {
        if asset.kind != AssetKind::Docker {
            return Err(format!(
                "连接「{}」不是 Docker 连接（类型 {}）",
                asset.name,
                asset.kind.as_str()
            ));
        }
        tokio::time::timeout(
            std::time::Duration::from_secs(30),
            lm_docker::DockerClient::connect(&docker_params(asset)),
        )
        .await
        .map_err(|_| "连接 Docker 超时（30 秒）".to_string())?
        .map_err(friendly)
    }

    async fn docker_list(&self, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let asset = self.find_asset(args)?;
        let client = self.docker_client(&asset).await?;
        let kind = ai_arg_str(args, "kind").trim();
        let value = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            match kind {
                "" | "containers" => client.list_containers(true).await,
                "images" => client.list_images(true).await,
                "networks" => client.list_networks().await,
                "volumes" => client.list_volumes().await,
                other => {
                    return Err(lm_docker::DockerError::InvalidParams(format!(
                        "docker_list 不支持 kind={other}（containers/images/networks/volumes）"
                    )))
                }
            }
        })
        .await
        .map_err(|_| "docker_list 执行超时（30 秒）".to_string())?
        .map_err(friendly)?;
        Ok(ToolOutcome::ok(ai_cap_text(
            serde_json::to_string_pretty(&value).unwrap_or_default(),
        )))
    }

    async fn docker_logs(&self, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let asset = self.find_asset(args)?;
        let container = ai_arg_str(args, "container_id").trim();
        if container.is_empty() {
            return Err("docker_logs 缺少 container_id".to_string());
        }
        let tail = ai_arg_u64(args, "tail").unwrap_or(200).clamp(1, 1000).to_string();
        let client = self.docker_client(&asset).await?;
        let logs = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            client.container_logs(container, &tail),
        )
        .await
        .map_err(|_| "docker_logs 执行超时（30 秒）".to_string())?
        .map_err(friendly)?;
        Ok(ToolOutcome::ok(ai_cap_text(logs)))
    }

    async fn docker_action(&self, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let asset = self.find_asset(args)?;
        let action = ai_arg_str(args, "action").trim();
        let target = ai_arg_str(args, "target").trim();
        if target.is_empty() {
            return Err("docker_action 缺少 target".to_string());
        }
        let client = self.docker_client(&asset).await?;
        let result = tokio::time::timeout(std::time::Duration::from_secs(180), async {
            match action {
                "start" => client.start_container(target).await.map(|_| serde_json::json!({"ok": true})),
                "stop" => client.stop_container(target, 10).await.map(|_| serde_json::json!({"ok": true})),
                "restart" => client.restart_container(target, 10).await.map(|_| serde_json::json!({"ok": true})),
                "remove" => client.remove_container(target, false, false).await.map(|_| serde_json::json!({"ok": true})),
                "pause" => client.pause_container(target).await.map(|_| serde_json::json!({"ok": true})),
                "unpause" => client.unpause_container(target).await.map(|_| serde_json::json!({"ok": true})),
                "pull" => client.pull_image(target).await,
                "remove_image" => client.remove_image(target, false).await,
                other => Err(lm_docker::DockerError::InvalidParams(format!(
                    "docker_action 不支持 action={other}"
                ))),
            }
        })
        .await
        .map_err(|_| "docker_action 执行超时（180 秒）".to_string())?
        .map_err(friendly)?;
        Ok(ToolOutcome::ok(ai_cap_text(format!(
            "Docker {action} {target} 已完成：{}",
            serde_json::to_string(&result).unwrap_or_default()
        ))))
    }

    async fn docker_exec(&self, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let asset = self.find_asset(args)?;
        let container = ai_arg_str(args, "container_id").trim();
        let command = ai_arg_str(args, "command").trim();
        if container.is_empty() || command.is_empty() {
            return Err("docker_exec 缺少 container_id 或 command".to_string());
        }
        let client = self.docker_client(&asset).await?;
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(120),
            client.exec(
                container,
                vec!["/bin/sh".to_string(), "-c".to_string(), command.to_string()],
            ),
        )
        .await
        .map_err(|_| "docker_exec 执行超时（120 秒）".to_string())?
        .map_err(friendly)?;
        Ok(ToolOutcome::ok(ai_cap_text(if output.trim().is_empty() {
            "（无输出）".to_string()
        } else {
            output
        })))
    }

    async fn server_metrics(&self, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let asset = self.find_asset(args)?;
        if asset.kind != AssetKind::Ssh {
            return Err(format!(
                "连接「{}」不是 SSH 连接（类型 {}），server_metrics 需要 SSH 连接",
                asset.name,
                asset.kind.as_str()
            ));
        }
        let conn = ssh_conn_state(&self.state, &asset).await?;
        let metrics = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            conn.collect_metrics(),
        )
        .await
        .map_err(|_| "采集服务器指标超时（30 秒）".to_string())?
        .map_err(friendly)?;
        Ok(ToolOutcome::ok(ai_cap_text(
            serde_json::to_string_pretty(&metrics).unwrap_or_default(),
        )))
    }

    async fn dispatch(&self, name: &str, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let has_asset = !ai_arg_str(args, "asset_id").trim().is_empty();
        match name {
            "list_assets" => Ok(self.list_assets()),
            "list_db_objects" => self.list_db_objects(args).await,
            "db_table_ddl" => self.db_table_ddl(args).await,
            "execute_sql" => self.execute_sql(args).await,
            "redis_command" => self.redis_command(args).await,
            "mongo_query" => self.mongo_query(args).await,
            "docker_list" => self.docker_list(args).await,
            "docker_logs" => self.docker_logs(args).await,
            "docker_action" => self.docker_action(args).await,
            "docker_exec" => self.docker_exec(args).await,
            "server_metrics" => self.server_metrics(args).await,
            "scp_upload" => self.scp_upload(args).await,
            "scp_download" => self.scp_download(args).await,
            "ssh_tunnel_start" => self.tunnel_start(args).await,
            "ssh_tunnel_stop" => self.tunnel_stop(args),
            "ssh_tunnel_status" => self.tunnel_status(),
            // Shell：带 asset_id 走远端，否则本机；bashOutput/killShell 按 shell_id 前缀分发
            "bash" if has_asset => self.remote_bash(args).await,
            "bashOutput" if ai_arg_str(args, "shell_id").starts_with("remote-") => {
                self.remote_bash_output(args).await
            }
            "killShell" if ai_arg_str(args, "shell_id").starts_with("remote-") => {
                self.remote_kill_shell(args).await
            }
            // 文件：带 asset_id 走远端（SSH/FTP），否则本机
            "read" | "write" | "edit" | "delete" | "glob" | "grep" | "ls" | "mkdir"
            | "move" | "copy"
                if has_asset =>
            {
                self.remote_file(name, args).await
            }
            _ if lm_ai::LocalTools::handles(name) => self.local.execute(name, args).await,
            other => Err(format!("未知工具：{other}")),
        }
    }
}

impl ToolExecutor for AiToolExecutor {
    fn execute<'a>(
        &'a self,
        name: &'a str,
        args: &'a serde_json::Value,
    ) -> Pin<Box<dyn Future<Output = Result<ToolOutcome, String>> + Send + 'a>> {
        Box::pin(async move { self.dispatch(name, args).await })
    }

    /// 后端统一审批裁决（2/3/4/33）：硬敏感 > forbidLocal/未引用拦截 >
    /// 只读连接 > always 细粒度规则 > 静默权限 > 弹窗审批。
    /// 前端静默/always 只是展示，裁决与审计都在后端，直接 invoke /
    /// CLI / MCP 旁路同样走这里（executor 是唯一工具入口）。
    fn approval(&self, name: &str, args: &serde_json::Value) -> ApprovalDecision {
        let decision = lm_ai::classify_tool(name, args);
        if matches!(decision, ApprovalDecision::Block(_)) {
            return decision;
        }
        let asset_id = ai_arg_str(args, "asset_id").trim().to_string();
        let asset = self.assets.iter()
            .find(|a| lm_core::safety::normalize_id(&a.id)
                == lm_core::safety::normalize_id(&asset_id))
            .cloned();
        let silent = self.guard_json("ai_silent_perms");
        let flag = |key: &str, default: bool| silent.get(key)
            .and_then(|v| v.as_bool()).unwrap_or(default);
        let mentioned = !asset_id.is_empty() && self.mentioned_asset_ids.iter()
            .any(|id| lm_core::safety::normalize_id(id)
                == lm_core::safety::normalize_id(&asset_id));
        let category = tool_category(name, args, &asset_id);
        // forbidLocal 全通道（3）：本机文件/Shell/联网/隧道/传输本机侧
        if flag("forbidLocal", false) && category.local {
            audit_event(&self.state, "ai", "ai_block_forbid_local",
                lm_core::AuditResult::Cancelled, name,
                &format!("禁止本地执行已拦截 {name}"));
            return ApprovalDecision::Block(format!(
                "已开启「禁止本地执行」，{name} 被拦截（本机文件/命令/联网/隧道/下载均禁止）"));
        }
        if flag("blockUnmentioned", false) && !asset_id.is_empty() && !mentioned {
            audit_event(&self.state, "ai", "ai_block_unmentioned",
                lm_core::AuditResult::Cancelled, name,
                &format!("未 @ 引用资产 {asset_id} 的 {name} 被拦截"));
            return ApprovalDecision::Block(
                "该连接未被 @ 引用，已按「拦截未引用资产」拒绝".into());
        }
        // 只读连接写拦截（即使分类 Direct 的写类也拦，4 解耦）
        if category.write {
            if let Some(asset) = &asset {
                if ConnectionParams::from(asset).is_readonly() {
                    return ApprovalDecision::Block(format!(
                        "连接「{}」已开启只读模式，写操作被拦截（如需写入请先在连接配置中关闭只读模式）",
                        asset.name));
                }
            }
        }
        // 敏感硬规则：永不静默/always（3）
        let hard = category.hard_sensitive
            || asset.as_ref().map(|a| category.write
                && lm_core::safety::env_of_extra(&a.extra).needs_protection()
                && category.production_sensitive).unwrap_or(false);
        if matches!(decision, ApprovalDecision::Direct) && !category.needs_approval {
            return decision;
        }
        let reason = match &decision {
            ApprovalDecision::Approve(r) => r.clone(),
            _ => category.reason.clone(),
        };
        if !hard {
            if let Some(rule) = self.match_always_rule(name, args, &asset_id) {
                audit_event(&self.state, "ai", "ai_always_allow",
                    lm_core::AuditResult::Completed, name,
                    &format!("always 规则「{}」放行 {name}", rule));
                return ApprovalDecision::Direct;
            }
            if mentioned && self.silent_allows(&category, &flag) {
                audit_event(&self.state, "ai", "ai_silent_allow",
                    lm_core::AuditResult::Completed, name,
                    &format!("静默权限放行 {name}（资产 {asset_id}）"));
                return ApprovalDecision::Direct;
            }
        }
        ApprovalDecision::Approve(reason)
    }
}

/// 工具类别（3/4）：读写/命令/SQL/本机/硬敏感，裁决与静默共用口径。
pub(crate) struct ToolCategory {
    pub write: bool,
    pub local: bool,
    pub hard_sensitive: bool,
    pub production_sensitive: bool,
    pub needs_approval: bool,
    pub kind: &'static str, // read|write|sql_read|sql_write|command
    pub reason: String,
}
pub(crate) fn tool_category(name: &str, args: &serde_json::Value, asset_id: &str)
    -> ToolCategory {
    let has_asset = !asset_id.trim().is_empty();
    let path = ai_arg_str(args, "path");
    let sensitive_path = (!path.is_empty() && lm_ai::tools::path_is_sensitive(path))
        || ["from", "to", "local_path"].iter().any(|k| {
            let p = ai_arg_str(args, k);
            !p.is_empty() && lm_ai::tools::path_is_sensitive(p)
        });
    let base = |kind, write, local| ToolCategory {
        write, local, hard_sensitive: sensitive_path,
        production_sensitive: write, needs_approval: write || kind == "command",
        kind, reason: format!("{name} 需要审批"),
    };
    match name {
        "read" | "grep" | "ls" | "glob" => {
            let mut c = base("read", false, !has_asset);
            c.needs_approval = sensitive_path;
            c.reason = format!("访问敏感路径 {path}");
            c
        }
        "write" | "edit" | "delete" | "mkdir" | "move" | "copy" =>
            base("write", true, !has_asset),
        // scp_download 写本机（3）：归写 + 本机，不是只读
        "scp_download" => base("write", true, true),
        "scp_upload" => base("write", true, true),
        "execute_sql" => {
            let sql = ai_arg_str(args, "sql");
            if lm_ai::tools::sql_is_write(sql) {
                let mut c = base("sql_write", true, false);
                c.hard_sensitive = lm_ai::is_dangerous_sql(sql);
                c
            } else { base("sql_read", false, false) }
        }
        "redis_command" => {
            if lm_ai::tools::redis_is_write(ai_arg_str(args, "command")) {
                base("sql_write", true, false)
            } else { base("sql_read", false, false) }
        }
        "mongo_query" => {
            let text = args.to_string();
            let write = text.contains("\"$out\"") || text.contains("\"$merge\"");
            base(if write { "sql_write" } else { "sql_read" }, write, false)
        }
        "bash" | "docker_exec" | "docker_action" => {
            let mut c = base("command", true, !has_asset);
            let cmd = ai_arg_str(args, "command");
            c.hard_sensitive = lm_ai::is_dangerous_command(cmd);
            c
        }
        "killShell" => {
            let mut c = base("command", true, !has_asset);
            c.hard_sensitive = args.get("pid").is_some();
            c
        }
        "webfetch" | "webSearch" => {
            let mut c = base("read", false, true);
            c.hard_sensitive = matches!(
                lm_ai::local_web::fetch_url_risk_resolved(ai_arg_str(args, "url")),
                lm_ai::local_web::FetchRisk::Private(_));
            c.needs_approval = c.hard_sensitive;
            c
        }
        "ssh_tunnel_start" | "ssh_tunnel_stop" => base("command", true, true),
        _ => base("read", false, false),
    }
}

impl AiToolExecutor {
    pub(crate) fn guard_json(&self, key: &str) -> serde_json::Value {
        with_store_state(&self.state, |s| s.guard_state_get(key).map_err(friendly))
            .ok().flatten().map(|g| g.value)
            .unwrap_or(serde_json::json!({}))
    }
    fn silent_allows(&self, category: &ToolCategory,
        flag: &dyn Fn(&str, bool) -> bool) -> bool {
        match category.kind {
            "read" => flag("silentRead", true),
            "write" => flag("silentWrite", false),
            "sql_read" => flag("silentSqlReadonly", true),
            "command" => flag("silentCommand", false),
            _ => false, // sql_write 永不静默
        }
    }
    /// always 细粒度规则匹配（2）：工具+资产+路径前缀+命令前缀+过期。
    fn match_always_rule(&self, name: &str, args: &serde_json::Value,
        asset_id: &str) -> Option<String> {
        let rules = self.guard_json("ai_always_allow");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64).unwrap_or(0);
        for rule in rules.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
            if rule.get("tool").and_then(|v| v.as_str()) != Some(name) { continue; }
            if let Some(exp) = rule.get("expires_at").and_then(|v| v.as_i64()) {
                if exp > 0 && now >= exp { continue; }
            }
            let rule_asset = rule.get("asset_id").and_then(|v| v.as_str())
                .unwrap_or("").trim();
            if !rule_asset.is_empty()
                && lm_core::safety::normalize_id(rule_asset)
                    != lm_core::safety::normalize_id(asset_id) { continue; }
            if let Some(prefix) = rule.get("path_prefix").and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty()) {
                let paths = ["path", "from", "to", "local_path", "remote_path"]
                    .iter().map(|k| ai_arg_str(args, k))
                    .filter(|p| !p.is_empty()).collect::<Vec<_>>();
                if paths.is_empty() || !paths.iter().all(|p| p.starts_with(prefix)) {
                    continue;
                }
            }
            if let Some(prefix) = rule.get("command_prefix").and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty()) {
                let cmd = [ai_arg_str(args, "command"), ai_arg_str(args, "sql")]
                    .iter().find(|c| !c.trim().is_empty())
                    .map(|c| c.trim().to_string()).unwrap_or_default();
                if !cmd.starts_with(prefix.trim()) { continue; }
            }
            return Some(rule.get("id").and_then(|v| v.as_str())
                .unwrap_or(name).to_string());
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn executor_with(assets: Vec<Asset>) -> AiToolExecutor {
        AiToolExecutor::new(AppState::new(), assets, 1000)
    }

    fn asset(id: &str, kind: AssetKind, readonly: bool) -> Asset {
        let mut asset = Asset::new(format!("连接{id}"), kind);
        asset.id = id.to_string();
        if readonly {
            asset.extra = serde_json::json!({"config": {"readonly": true}});
        }
        asset
    }

    #[test]
    fn approval_readonly_asset_blocks_writes() {
        let executor = executor_with(vec![
            asset("db1", AssetKind::Mysql, true),
            asset("db2", AssetKind::Mysql, false),
        ]);
        // 只读 SQL 直行（即使只读连接）
        assert_eq!(
            executor.approval("execute_sql", &serde_json::json!({"asset_id": "db1", "sql": "SELECT 1"})),
            ApprovalDecision::Direct
        );
        // 写 SQL + 只读连接拦截
        assert!(matches!(
            executor.approval("execute_sql", &serde_json::json!({"asset_id": "db1", "sql": "DELETE FROM t WHERE id=1"})),
            ApprovalDecision::Block(_)
        ));
        // 写 SQL + 普通连接审批
        assert!(matches!(
            executor.approval("execute_sql", &serde_json::json!({"asset_id": "db2", "sql": "DELETE FROM t WHERE id=1"})),
            ApprovalDecision::Approve(_)
        ));
        // 本机写文件审批（无 asset_id 不受只读影响）
        assert!(matches!(
            executor.approval("write", &serde_json::json!({"path": "/tmp/a", "content": "x"})),
            ApprovalDecision::Approve(_)
        ));
    }

    #[tokio::test]
    async fn dispatch_list_assets_and_unknown_and_kind_guards() {
        let executor = executor_with(vec![asset("r1", AssetKind::Redis, false)]);
        let out = executor.dispatch("list_assets", &serde_json::json!({})).await.unwrap();
        assert!(out.content.contains("\"r1\""), "{}", out.content);
        assert!(!out.content.contains("password"), "list_assets 不得含密码字段");
        assert!(executor.dispatch("nope", &serde_json::json!({})).await.is_err());
        // Redis 连接用 execute_sql 被引导到 redis_command（不真连）
        let err = executor
            .dispatch("execute_sql", &serde_json::json!({"asset_id": "r1", "sql": "SELECT 1"}))
            .await
            .unwrap_err();
        assert!(err.contains("redis_command"), "{err}");
        // 不存在的连接
        assert!(executor
            .dispatch("list_db_objects", &serde_json::json!({"asset_id": "missing"}))
            .await
            .is_err());
        // 本机 ls 真跑
        let out = executor
            .dispatch("ls", &serde_json::json!({"path": "/tmp"}))
            .await
            .unwrap();
        assert!(out.content.contains("entries"), "{}", out.content);
    }

    #[tokio::test]
    async fn sqlite_db_tools_real_database() {
        let dir = std::env::temp_dir().join(format!(
            "lm-ai-sqlite-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut asset = asset("sql1", AssetKind::Sqlite, false);
        asset.database = Some(dir.join("app.db").display().to_string());
        let executor = executor_with(vec![asset]);

        let out = executor
            .dispatch("execute_sql", &serde_json::json!({
                "asset_id": "sql1",
                "sql": "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT); INSERT INTO users VALUES (1, 'alpha'); SELECT id, name FROM users",
            }))
            .await
            .unwrap();
        assert!(out.content.contains("alpha"), "{}", out.content);

        let out = executor
            .dispatch("list_db_objects", &serde_json::json!({"asset_id": "sql1"}))
            .await
            .unwrap();
        assert!(out.content.contains("users"), "{}", out.content);

        let out = executor
            .dispatch("db_table_ddl", &serde_json::json!({"asset_id": "sql1", "table": "users"}))
            .await
            .unwrap();
        assert!(
            out.content.to_ascii_uppercase().contains("CREATE TABLE"),
            "{}",
            out.content
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn unreachable_remote_tools_error_not_fake_success() {
        let mut redis = asset("r1", AssetKind::Redis, false);
        redis.host = Some("127.0.0.1".into());
        redis.port = Some(1);
        let mut docker = asset("d1", AssetKind::Docker, false);
        docker.host = Some("127.0.0.1".into());
        docker.port = Some(1);
        let mut ssh = asset("s1", AssetKind::Ssh, false);
        ssh.host = Some("127.0.0.1".into());
        ssh.port = Some(1);
        ssh.username = Some("nobody".into());
        let executor = executor_with(vec![redis, docker, ssh]);

        for (name, args) in [
            ("redis_command", serde_json::json!({"asset_id": "r1", "command": "PING"})),
            ("docker_list", serde_json::json!({"asset_id": "d1"})),
            ("docker_logs", serde_json::json!({"asset_id": "d1", "container_id": "x"})),
            ("docker_action", serde_json::json!({"asset_id": "d1", "action": "start", "target": "x"})),
            ("docker_exec", serde_json::json!({"asset_id": "d1", "container_id": "x", "command": "id"})),
            ("bash", serde_json::json!({"asset_id": "s1", "command": "id"})),
            ("server_metrics", serde_json::json!({"asset_id": "s1"})),
            ("ls", serde_json::json!({"asset_id": "s1", "path": "/tmp"})),
            ("scp_upload", serde_json::json!({"asset_id": "s1", "local_path": "/tmp/x", "remote_path": "/tmp/y"})),
            ("scp_download", serde_json::json!({"asset_id": "s1", "remote_path": "/tmp/y", "local_path": "/tmp/x"})),
            // mongo 连接种类不符先行报错（不真连，避免长超时）
            ("mongo_query", serde_json::json!({"asset_id": "r1", "database": "d", "collection": "c"})),
        ] {
            let result = executor.dispatch(name, &args).await;
            assert!(result.is_err(), "{name} 不可达应报错，实际 {result:?}");
        }
    }

    #[tokio::test]
    async fn tunnel_status_and_stop_with_store() {
        let dir = std::env::temp_dir().join(format!(
            "lm-ai-tunnel-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = AssetStore::open(&dir.join("assets.db"), "test-master-pw").unwrap();
        let config = store
            .tunnel_create(lm_core::TunnelConfig {
                name: "测试隧道".into(),
                kind: "local".into(),
                bind_host: "127.0.0.1".into(),
                bind_port: 18080,
                target_host: Some("127.0.0.1".into()),
                target_port: Some(3306),
                ..Default::default()
            })
            .unwrap();
        let state = AppState::new();
        *state.store.lock().unwrap() = Some(store);
        let executor = AiToolExecutor::new(state, vec![], 1000);

        let out = executor
            .dispatch("ssh_tunnel_status", &serde_json::json!({}))
            .await
            .unwrap();
        assert!(out.content.contains("测试隧道"), "{}", out.content);
        assert!(out.content.contains("\"running\": false"), "{}", out.content);

        let out = executor
            .dispatch("ssh_tunnel_stop", &serde_json::json!({"tunnel_id": config.id}))
            .await
            .unwrap();
        assert!(out.content.contains("没在运行"), "{}", out.content);
        assert!(matches!(
            out.events[0],
            lm_ai::AgentEvent::SshTunnel { .. }
        ));
        // 未绑定 SSH 的隧道启动明确报错
        assert!(executor
            .dispatch("ssh_tunnel_start", &serde_json::json!({"tunnel_id": config.id}))
            .await
            .is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 极简 Docker mock daemon（HTTP）：容器列表/日志/启动。
    async fn spawn_mock_docker() -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16384];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]).to_string();
                    let first = request.lines().next().unwrap_or("");
                    let (status, body) = if first.contains("/containers/json") {
                        (200, r#"[{"Id":"abc123","Names":["/web"],"Image":"nginx:latest","State":"running","Status":"Up"}]"#.to_string())
                    } else if first.contains("/logs") {
                        (200, "mock log line\n".to_string())
                    } else if first.contains("/start") {
                        (204, String::new())
                    } else if first.contains("/_ping") {
                        (200, "OK".to_string())
                    } else {
                        (404, r#"{"message":"not found"}"#.to_string())
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nApi-Version: 1.44\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn docker_tools_mock_daemon() {
        let port = spawn_mock_docker().await;
        let mut docker = asset("d1", AssetKind::Docker, false);
        docker.host = Some("127.0.0.1".into());
        docker.port = Some(port);
        let executor = executor_with(vec![docker]);

        let out = executor
            .dispatch("docker_list", &serde_json::json!({"asset_id": "d1", "kind": "containers"}))
            .await
            .unwrap();
        assert!(out.content.contains("nginx"), "{}", out.content);

        let out = executor
            .dispatch("docker_logs", &serde_json::json!({"asset_id": "d1", "container_id": "abc123"}))
            .await
            .unwrap();
        assert!(out.content.contains("mock log line"), "{}", out.content);

        let out = executor
            .dispatch("docker_action", &serde_json::json!({"asset_id": "d1", "action": "start", "target": "abc123"}))
            .await
            .unwrap();
        assert!(out.content.contains("已完成"), "{}", out.content);
    }

    /// 极简 Redis mock（RESP）：PING/SET/GET/CLIENT/SELECT。
    async fn spawn_mock_redis() -> u16 {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else { break };
                tokio::spawn(async move {
                    let (read_half, mut write_half) = tokio::io::split(socket);
                    let mut reader = BufReader::new(read_half);
                    let mut store: std::collections::HashMap<String, String> = Default::default();
                    loop {
                        // 读 RESP 数组头 *N
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        let Some(count) = line.strip_prefix('*').and_then(|v| v.parse::<usize>().ok()) else {
                            return;
                        };
                        let mut args: Vec<String> = Vec::new();
                        for _ in 0..count {
                            let mut len_line = String::new();
                            if reader.read_line(&mut len_line).await.unwrap_or(0) == 0 {
                                return;
                            }
                            let len: usize = len_line.trim().trim_start_matches('$').parse().unwrap_or(0);
                            let mut buf = vec![0u8; len + 2];
                            if reader.read_exact(&mut buf).await.is_err() {
                                return;
                            }
                            args.push(String::from_utf8_lossy(&buf[..len]).into_owned());
                        }
                        let cmd = args.first().map(|s| s.to_ascii_uppercase()).unwrap_or_default();
                        let reply = match cmd.as_str() {
                            "PING" => "+PONG\r\n".to_string(),
                            "CLIENT" | "SELECT" | "RESET" | "AUTH" => "+OK\r\n".to_string(),
                            "SET" => {
                                store.insert(args.get(1).cloned().unwrap_or_default(), args.get(2).cloned().unwrap_or_default());
                                "+OK\r\n".to_string()
                            }
                            "GET" => match store.get(args.get(1).map(|s| s.as_str()).unwrap_or("")) {
                                Some(v) => format!("${}\r\n{v}\r\n", v.len()),
                                None => "$-1\r\n".to_string(),
                            },
                            _ => "-ERR unknown command\r\n".to_string(),
                        };
                        if write_half.write_all(reply.as_bytes()).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn redis_command_mock_server() {
        let port = spawn_mock_redis().await;
        let mut redis = asset("r1", AssetKind::Redis, false);
        redis.host = Some("127.0.0.1".into());
        redis.port = Some(port);
        let executor = executor_with(vec![redis]);

        let out = executor
            .dispatch("redis_command", &serde_json::json!({"asset_id": "r1", "command": "SET greeting hello\nGET greeting"}))
            .await
            .unwrap();
        assert!(out.content.contains("hello"), "{}", out.content);
        let out = executor
            .dispatch("redis_command", &serde_json::json!({"asset_id": "r1", "command": "PING"}))
            .await
            .unwrap();
        assert!(out.content.contains("PONG"), "{}", out.content);
    }

    /// 真模型联调（默认忽略）：密钥只从环境变量 LM_AI_TEST_KEY 读，
    /// 不落盘不打印。用法：
    /// LM_AI_TEST_KEY=... cargo test -p lmdesk-app live_deepseek_tool_loop -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_deepseek_tool_loop_sqlite() {
        let key = std::env::var("LM_AI_TEST_KEY").expect("缺 LM_AI_TEST_KEY 环境变量");
        let base = std::env::var("LM_AI_TEST_BASE")
            .unwrap_or_else(|_| "https://api.deepseek.com".to_string());
        let model = std::env::var("LM_AI_TEST_MODEL")
            .unwrap_or_else(|_| "deepseek-flash".to_string());

        let dir = std::env::temp_dir().join(format!(
            "lm-ai-live-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut asset = asset("live-sqlite", AssetKind::Sqlite, false);
        asset.name = "联调 SQLite".to_string();
        asset.database = Some(dir.join("live.db").display().to_string());
        let executor = executor_with(vec![asset]);

        // 播种测试库
        executor
            .dispatch("execute_sql", &serde_json::json!({
                "asset_id": "live-sqlite",
                "sql": "CREATE TABLE orders (id INTEGER PRIMARY KEY, city TEXT, amount REAL); \
                        INSERT INTO orders VALUES (1,'武汉',120.5),(2,'武汉',80.0),(3,'长沙',200.0),(4,'长沙',50.5);",
            }))
            .await
            .unwrap();

        let config = ModelConfig {
            base_url: base,
            api_key: key,
            model,
            temperature: Some(0.2),
            stream: true,
            ..Default::default()
        };
        let messages = vec![
            ChatMessage::system("你是 LmDesk 智能助手，可以调用工具查数据库。"),
            ChatMessage::user(
                "请依次用工具完成：1) list_assets 确认连接；2) list_db_objects 看有哪些表；\
                 3) db_table_ddl 看 orders 表结构；4) execute_sql 按城市统计订单数和总金额；\
                 5) render_chart 把各城市总金额画成柱状图。最后用一句话汇报结果。",
            ),
        ];
        let started = std::time::Instant::now();
        let mut tool_starts: Vec<String> = Vec::new();
        let outcome = lm_ai::run_agent(
            &lm_ai::AiClient::new(),
            &config,
            &messages,
            &executor,
            &lm_ai::StaticApprover(true),
            &lm_ai::AgentOptions::default(),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
            |event| {
                if let lm_ai::AgentEvent::ToolStart { name, .. } = &event {
                    tool_starts.push(name.clone());
                }
            },
        )
        .await
        .expect("真模型工具循环应成功");
        println!(
            "[live 工具循环] 耗时={}ms steps={} tool_calls={} executed={} stopped={} usage={:?} 工具顺序={:?} 回复={:?}",
            started.elapsed().as_millis(),
            outcome.steps,
            outcome.tool_calls,
            outcome.executed_tool_calls,
            outcome.stopped_reason,
            outcome.usage,
            tool_starts,
            outcome.content.chars().take(300).collect::<String>()
        );
        for expected in ["list_db_objects", "db_table_ddl", "execute_sql"] {
            assert!(
                tool_starts.iter().any(|n| n == expected),
                "模型应调用 {expected}，实际 {tool_starts:?}"
            );
        }
        assert_eq!(outcome.stopped_reason, "stop");
        std::fs::remove_dir_all(&dir).ok();
    }
}
