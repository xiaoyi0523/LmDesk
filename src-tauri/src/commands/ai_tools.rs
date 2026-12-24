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

/// 工具实际目标（A14）：审批分类与执行复核共用。
#[derive(Debug, Clone)]
pub(crate) struct ActualTarget {
    pub asset_id: Option<String>,
    pub local: bool,
    /// handle 查不到归属（如远端 shell_id 未登记）：归属未知，
    /// blockUnmentioned 时按未引用拦截。
    pub unknown_handle: bool,
}

/// 文件变更卡身份补齐（A10）：远端变更带 asset_id/remote/scope 且
/// 绝不带本机 ledger_id、不可撤销；本机变更带 ledger_id（lm-ai
/// 本机工具未在卡里给账本 id 时，按路径查最新 applied 账本补齐——
/// 精确 id 由账本本身持有，撤销命令按 ledger_id 精确执行）。
fn enrich_file_changes(outcome: &mut ToolOutcome, target: &ActualTarget) {
    let mut ledger_cache: Option<Vec<lm_ai::file_ledger::LedgerEntry>> = None;
    for event in &mut outcome.events {
        let lm_ai::AgentEvent::FileChanges { changes } = event else {
            continue;
        };
        let Some(items) = changes.as_array_mut() else { continue };
        for item in items.iter_mut() {
            let Some(obj) = item.as_object_mut() else { continue };
            let remote = obj.get("remote").and_then(|v| v.as_bool()).unwrap_or(false);
            if remote {
                obj.remove("ledger_id");
                obj.insert("scope".into(), serde_json::json!("remote"));
                obj.insert("recoverable".into(), serde_json::json!(false));
                if !obj.contains_key("asset_id") {
                    if let Some(asset_id) = &target.asset_id {
                        obj.insert("asset_id".into(), serde_json::json!(asset_id));
                    }
                }
                continue;
            }
            obj.entry("scope".to_string())
                .or_insert_with(|| serde_json::json!("local"));
            if !obj.contains_key("asset_id") {
                if let Some(asset_id) = &target.asset_id {
                    obj.insert("asset_id".into(), serde_json::json!(asset_id));
                }
            }
            if obj.contains_key("ledger_id") {
                continue; // 已有确切账本 id（或显式 null=无账本，如 scp 下载）
            }
            let path = obj.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let entries = ledger_cache
                .get_or_insert_with(lm_ai::file_ledger::list_entries);
            // list_entries 已按 created_at 倒序：同路径取最新 applied
            match entries.iter().find(|e| e.path == path && e.state == "applied") {
                Some(entry) => {
                    obj.insert("ledger_id".into(), serde_json::json!(entry.id));
                    obj.insert("recoverable".into(), serde_json::json!(true));
                }
                None => {
                    obj.insert("recoverable".into(), serde_json::json!(false));
                }
            }
        }
    }
}

pub(crate) struct AiToolExecutor {
    pub(crate) state: AppState,
    /// 本轮开始时的连接快照（不含密码展示，执行时用完整资产）。
    pub(crate) assets: Vec<Asset>,
    pub(crate) row_limit: usize,
    pub(crate) local: lm_ai::LocalTools,
    /// 本轮 @ 引用的资产 id（静默权限仅对引用资产生效，3）
    pub(crate) mentioned_asset_ids: Vec<String>,
    /// 原文豁免资产 id（A11）：用户豁免名单 ∩ 本轮 @ 引用，
    /// 只有实际目标命中且结果标注来源的工具结果才可原文回填。
    pub(crate) raw_exempt_asset_ids: Vec<String>,
}

impl AiToolExecutor {
    pub(crate) fn new(state: AppState, assets: Vec<Asset>, row_limit: usize) -> Self {
        AiToolExecutor {
            state,
            assets,
            row_limit,
            local: lm_ai::LocalTools::new(ai_local_shells()),
            mentioned_asset_ids: Vec::new(),
            raw_exempt_asset_ids: Vec::new(),
        }
    }

    /// 统一解析工具实际目标（A14）：handle 类工具（bashOutput/
    /// killShell/隧道）按登记表查归属资产，而不是只看 args.asset_id，
    /// 使 forbidLocal/blockUnmentioned/只读判定覆盖真实目标。
    pub(crate) fn resolve_actual_target(
        &self,
        name: &str,
        args: &serde_json::Value,
    ) -> ActualTarget {
        let arg_asset = ai_arg_str(args, "asset_id").trim().to_string();
        let arg_asset = (!arg_asset.is_empty()).then_some(arg_asset);
        match name {
            "bashOutput" | "killShell" => {
                let shell_id = ai_arg_str(args, "shell_id").trim();
                if shell_id.starts_with("remote-") {
                    match crate::commands::ai_tools_remote::remote_shell_asset(shell_id) {
                        Some(asset_id) => ActualTarget {
                            asset_id: Some(asset_id),
                            local: false,
                            unknown_handle: false,
                        },
                        None => ActualTarget {
                            asset_id: None,
                            local: false,
                            unknown_handle: true,
                        },
                    }
                } else {
                    // 本机 shell_id 或外部 pid 都是本机目标
                    ActualTarget { asset_id: None, local: true, unknown_handle: false }
                }
            }
            "ssh_tunnel_start" | "ssh_tunnel_stop" => {
                let tunnel_id = ai_arg_str(args, "tunnel_id").trim().to_string();
                let asset_id = with_store_state(&self.state, |s| {
                    Ok(s.tunnel_list()
                        .map_err(friendly)?
                        .into_iter()
                        .find(|c| c.id == tunnel_id)
                        .and_then(|c| c.ssh_asset_id))
                })
                .ok()
                .flatten();
                ActualTarget { asset_id, local: true, unknown_handle: false }
            }
            "ssh_tunnel_status" => {
                ActualTarget { asset_id: None, local: true, unknown_handle: false }
            }
            "scp_upload" | "scp_download" => ActualTarget {
                asset_id: arg_asset,
                local: true,
                unknown_handle: false,
            },
            "bash" | "read" | "write" | "edit" | "delete" | "glob" | "grep"
            | "ls" | "mkdir" | "move" | "copy" => ActualTarget {
                local: arg_asset.is_none(),
                asset_id: arg_asset,
                unknown_handle: false,
            },
            "list_db_objects" | "db_table_ddl" | "execute_sql" | "redis_command"
            | "mongo_query" | "docker_list" | "docker_logs" | "docker_action"
            | "docker_exec" | "server_metrics" => ActualTarget {
                asset_id: arg_asset,
                local: false,
                unknown_handle: false,
            },
            "webfetch" | "webSearch" => {
                ActualTarget { asset_id: None, local: true, unknown_handle: false }
            }
            // list_assets/render_chart/todo_write 等无单一数据来源
            _ => ActualTarget { asset_id: None, local: false, unknown_handle: false },
        }
    }

    /// 执行前复核（A14）：重新读 store，资产已被删除、只读标记变化
    /// （写类）、或目标身份（类型/主机/端口/库）变化（写/命令类）时
    /// 拦截，不拿 run 开始时的快照继续执行。store 未解锁时无法复核，
    /// 按快照继续（run 开始时已解锁加载快照）。
    fn recheck_actual_target(
        &self,
        name: &str,
        args: &serde_json::Value,
        target: &ActualTarget,
    ) -> Result<(), String> {
        let Some(asset_id) = target.asset_id.as_deref() else {
            return Ok(());
        };
        let Some(snapshot) = self.assets.iter().find(|a| {
            lm_core::safety::normalize_id(&a.id)
                == lm_core::safety::normalize_id(asset_id)
        }) else {
            return Ok(()); // 快照里没有：执行层 find_asset 会明确报错
        };
        let fresh = match with_store_state(&self.state, |s| {
            s.get(asset_id).map_err(friendly)
        }) {
            Ok(v) => v,
            Err(_) => return Ok(()),
        };
        let Some(fresh) = fresh else {
            return Err(format!(
                "连接「{}」已被删除，{name} 已拦截（执行前复核）",
                snapshot.name
            ));
        };
        let category = tool_category(name, args, asset_id);
        if category.write
            && ConnectionParams::from(&fresh).is_readonly()
                != ConnectionParams::from(snapshot).is_readonly()
        {
            return Err(format!(
                "连接「{}」只读标记已变化（现为{}），{name} 已拦截，请重新确认后再执行",
                snapshot.name,
                if ConnectionParams::from(&fresh).is_readonly() {
                    "只读"
                } else {
                    "可写"
                }
            ));
        }
        if (category.write || category.kind == "command")
            && (fresh.kind != snapshot.kind
                || fresh.host != snapshot.host
                || fresh.port != snapshot.port
                || fresh.database != snapshot.database)
        {
            return Err(format!(
                "连接「{}」目标配置已变化（类型/主机/端口/库），{name} 已拦截，请重新确认后再执行",
                snapshot.name
            ));
        }
        Ok(())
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

    /// 场景链建议工具：校验目标连接存在，返回 suggestion 卡；
    /// 草稿强制停用未授权，命令剥换行只预填。绝不执行任何动作。
    fn suggestion_tool(&self, name: &str, args: &serde_json::Value)
        -> Result<ToolOutcome, String> {
        let asset_id = ai_arg_str(args, "asset_id").trim().to_string();
        let asset = if asset_id.is_empty() { None } else {
            Some(self.find_asset(args)?)
        };
        let reason = ai_arg_str(args, "reason").trim().to_string();
        let suggestion = match name {
            "open_designer" => {
                let table = ai_arg_str(args, "table").trim();
                if table.is_empty() { return Err("缺少参数 table".into()); }
                serde_json::json!({ "kind": "designer",
                    "asset_id": asset_id,
                    "asset_name": asset.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
                    "schema": ai_arg_str(args, "schema"),
                    "table": table,
                    "indexes": args.get("indexes").cloned()
                        .unwrap_or_else(|| serde_json::json!([])),
                    "reason": reason })
            }
            "create_automation_draft" => {
                let steps = args.get("steps").and_then(|v| v.as_array())
                    .cloned().unwrap_or_default();
                if steps.is_empty() { return Err("草稿缺少 steps".into()); }
                let targets = match &asset {
                    Some(a) => serde_json::json!([{ "type": "database",
                        "asset_id": a.id, "label": a.name,
                        "host": a.host, "port": a.port }]),
                    None => serde_json::json!([{ "type": "local",
                        "asset_id": "", "label": "本机" }]),
                };
                serde_json::json!({ "kind": "automation",
                    "asset_id": asset_id,
                    "asset_name": asset.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
                    "reason": reason,
                    "draft": {
                        "name": ai_arg_str(args, "name"),
                        "enabled": false, "authorized": false,
                        "targets": targets,
                        "steps": steps.iter().enumerate().map(|(i, st)| {
                            serde_json::json!({
                                "id": format!("s{}", i + 1),
                                "name": st.get("name").and_then(|v| v.as_str())
                                    .unwrap_or("步骤"),
                                "action": st.get("action").and_then(|v| v.as_str())
                                    .unwrap_or(""),
                                "config": st.get("config").cloned()
                                    .unwrap_or_else(|| serde_json::json!({})),
                                "timeout_secs": 600,
                                "approval": st.get("approval")
                                    .and_then(|v| v.as_bool()).unwrap_or(false),
                            })
                        }).collect::<Vec<_>>(),
                        "schedule": { "cron": ai_arg_str(args, "cron") },
                    } })
            }
            _ => {
                let command = ai_arg_str(args, "command")
                    .replace(['\r', '\n'], " ");
                if command.trim().is_empty() {
                    return Err("缺少参数 command".into());
                }
                serde_json::json!({ "kind": "terminal",
                    "asset_id": asset_id,
                    "asset_name": asset.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
                    "command": command.trim(), "reason": reason })
            }
        };
        Ok(ToolOutcome::ok(
            "已生成建议卡（只预填，未执行）：用户点卡后才会打开对应页面核对，             自动化草稿为停用未授权状态。不要声称已打开/已创建/已执行。")
            .with_card(serde_json::json!({ "suggestion": suggestion })))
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

    /// 工具执行入口（A10/A11/A14）：执行前复核实际目标，执行后给
    /// 结果标注数据来源资产（原文豁免逐结果判定）并给文件变更卡
    /// 补齐身份字段（远端带 asset_id/remote 且无本机 ledger_id，
    /// 本机带 ledger_id）。
    async fn dispatch(&self, name: &str, args: &serde_json::Value) -> Result<ToolOutcome, String> {
        let target = self.resolve_actual_target(name, args);
        self.recheck_actual_target(name, args, &target)?;
        let mut outcome = self.dispatch_inner(name, args).await?;
        // A11：来源标注。混合来源（scp 双侧/隧道本机绑定）不申请豁免；
        // 本机工具/无来源结果默认脱敏（不标注）。
        if let Some(asset_id) = &target.asset_id {
            let mixed = matches!(
                name,
                "scp_upload" | "scp_download" | "ssh_tunnel_start" | "ssh_tunnel_stop"
            );
            let allowed = !mixed
                && self.raw_exempt_asset_ids.iter().any(|id| {
                    lm_core::safety::normalize_id(id)
                        == lm_core::safety::normalize_id(asset_id)
                });
            outcome = outcome.with_source_asset(asset_id.clone(), allowed);
        }
        enrich_file_changes(&mut outcome, &target);
        Ok(outcome)
    }

    async fn dispatch_inner(&self, name: &str, args: &serde_json::Value) -> Result<ToolOutcome, String> {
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
            // 场景链建议工具：只回结构化建议卡，不执行（用户点卡才预填）
            "open_designer" | "create_automation_draft"
            | "open_terminal_prefill" => self.suggestion_tool(name, args),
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

    /// 后端统一审批裁决（2/3/4/33 + A14）：先统一解析实际目标
    /// （handle 查归属），再做硬敏感 > forbidLocal/未引用拦截 >
    /// 只读连接 > always 细粒度规则 > 静默权限 > 弹窗审批。
    /// SQL/Shell 只读为文本判定（非数据库/OS 级隔离）：从严复核，
    /// 审批文案明示「文本判定」。
    fn approval(&self, name: &str, args: &serde_json::Value) -> ApprovalDecision {
        let decision = lm_ai::classify_tool(name, args);
        if matches!(decision, ApprovalDecision::Block(_)) {
            return decision;
        }
        // A14：实际目标（bashOutput/killShell/隧道按 handle 查归属）
        let target = self.resolve_actual_target(name, args);
        let asset_id = target.asset_id.clone().unwrap_or_default();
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
        let mut category = tool_category(name, args, &asset_id);
        category.local = target.local;
        // A14 从严文本判定：剥注释、逐语句/组合符复核，分类说只读
        // 但文本复核像写操作时升级为写+审批
        let text_note = match name {
            "execute_sql" => {
                if lm_core::ai_policy::sql_text_is_write(ai_arg_str(args, "sql")) {
                    category.write = true;
                    category.kind = "sql_write";
                    category.needs_approval = true;
                }
                Some("SQL 只读/写为文本判定，非数据库级隔离")
            }
            "bash" | "docker_exec" => {
                if lm_core::ai_policy::shell_text_is_write(ai_arg_str(args, "command")) {
                    category.write = true;
                    category.needs_approval = true;
                }
                Some("命令只读/写为文本判定，非 OS 级隔离")
            }
            "redis_command" => Some("Redis 命令读写为文本判定，非服务端级隔离"),
            _ => None,
        };
        // forbidLocal 全通道（3）：按实际目标判本机
        if flag("forbidLocal", false) && target.local {
            audit_event(&self.state, "ai", "ai_block_forbid_local",
                lm_core::AuditResult::Cancelled, name,
                &format!("禁止本地执行已拦截 {name}"));
            return ApprovalDecision::Block(format!(
                "已开启「禁止本地执行」，{name} 被拦截（本机文件/命令/联网/隧道/下载均禁止）"));
        }
        if flag("blockUnmentioned", false)
            && (target.unknown_handle || (!asset_id.is_empty() && !mentioned))
        {
            audit_event(&self.state, "ai", "ai_block_unmentioned",
                lm_core::AuditResult::Cancelled, name,
                &format!("未 @ 引用资产 {asset_id} 的 {name} 被拦截"));
            return ApprovalDecision::Block(if target.unknown_handle {
                "无法确认该句柄归属的连接，已按「拦截未引用资产」拒绝".into()
            } else {
                "该连接未被 @ 引用，已按「拦截未引用资产」拒绝".into()
            });
        }
        // 只读连接写拦截（按实际目标资产，即使分类 Direct 的写类也拦）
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
        let mut reason = match &decision {
            ApprovalDecision::Approve(r) => r.clone(),
            _ => category.reason.clone(),
        };
        if let Some(note) = text_note {
            if !reason.contains("文本判定") {
                reason = format!("{reason}（{note}）");
            }
        }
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
        // A14：bashOutput 只读但归属由 handle 决定（local 由实际目标覆盖）
        "bashOutput" => {
            let mut c = base("read", false, !has_asset);
            c.needs_approval = false;
            c
        }
        "ssh_tunnel_status" => {
            let mut c = base("read", false, true);
            c.needs_approval = false;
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
    /// always 规则匹配（A12）：完整参数绑定/旧规则收紧逻辑在
    /// lm_core::ai_policy（可单测）。asset_id 为实际目标资产：
    /// handle 类工具的规则按归属资产匹配，args 里补齐后交给策略层。
    fn match_always_rule(&self, name: &str, args: &serde_json::Value,
        asset_id: &str) -> Option<String> {
        let rules = self.guard_json("ai_always_allow");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64).unwrap_or(0);
        let mut effective = args.clone();
        if !asset_id.trim().is_empty() {
            if let Some(obj) = effective.as_object_mut() {
                obj.insert("asset_id".into(), serde_json::json!(asset_id));
            }
        }
        for rule in rules.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
            if lm_core::ai_policy::always_rule_matches(rule, name, &effective, now) {
                return Some(rule.get("id").and_then(|v| v.as_str())
                    .unwrap_or(name).to_string());
            }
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

    /// 审计 R14 落点：3 个场景链建议工具只发 suggestion 卡，不执行；
    /// 自动化草稿强制停用未授权，终端命令剥换行只预填。
    #[test]
    fn suggestion_tools_only_prefill_never_execute() {
        let executor = executor_with(vec![asset("db1", AssetKind::Mysql, false)]);
        // open_designer -> designer 卡，带目标连接与建议索引
        let out = executor.suggestion_tool("open_designer", &serde_json::json!({
            "asset_id": "db1", "schema": "app", "table": "orders",
            "indexes": [{"name": "idx_o_user", "columns": ["user_id"]}],
            "reason": "慢查询",
        })).unwrap();
        assert!(!out.is_error);
        let sug = &out.card.as_ref().unwrap()["suggestion"];
        assert_eq!(sug["kind"], "designer");
        assert_eq!(sug["asset_id"], "db1");
        assert_eq!(sug["table"], "orders");
        assert_eq!(sug["indexes"][0]["name"], "idx_o_user");
        assert!(out.content.contains("未执行"), "{}", out.content);
        // create_automation_draft -> 草稿恒停用未授权，哪怕参数想启用
        let out = executor.suggestion_tool("create_automation_draft", &serde_json::json!({
            "name": "巡检", "asset_id": "db1", "cron": "0 3 * * *",
            "enabled": true, "authorized": true,
            "steps": [{"name": "备份", "action": "backup_db",
                       "config": {"database": "app"}, "approval": true}],
        })).unwrap();
        let sug = &out.card.as_ref().unwrap()["suggestion"];
        assert_eq!(sug["kind"], "automation");
        assert_eq!(sug["draft"]["enabled"], false);
        assert_eq!(sug["draft"]["authorized"], false);
        assert_eq!(sug["draft"]["steps"][0]["action"], "backup_db");
        assert_eq!(sug["draft"]["steps"][0]["approval"], true);
        assert_eq!(sug["draft"]["targets"][0]["asset_id"], "db1");
        // open_terminal_prefill -> 命令剥换行只预填（防粘贴即执行多行）
        let out = executor.suggestion_tool("open_terminal_prefill", &serde_json::json!({
            "command": "df -h\nrm -rf /tmp/x",
        })).unwrap();
        let sug = &out.card.as_ref().unwrap()["suggestion"];
        assert_eq!(sug["kind"], "terminal");
        assert_eq!(sug["command"], "df -h rm -rf /tmp/x");
        assert!(!sug["command"].as_str().unwrap().contains('\n'));
        // 缺必填 / 未知连接如实报错，不构造假卡
        assert!(executor.suggestion_tool("open_designer",
            &serde_json::json!({"asset_id": "db1"})).is_err());
        assert!(executor.suggestion_tool("create_automation_draft",
            &serde_json::json!({"name": "x", "steps": []})).is_err());
        assert!(executor.suggestion_tool("open_terminal_prefill",
            &serde_json::json!({"command": "  "})).is_err());
        assert!(executor.suggestion_tool("open_designer", &serde_json::json!({
            "asset_id": "nope", "table": "orders",
        })).is_err(), "未知连接不得生成建议卡");
    }

    fn executor_with_store(assets: Vec<Asset>) -> (AiToolExecutor, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "lm-ai-policy-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = AssetStore::open(&dir.join("assets.db"), "test-master-pw").unwrap();
        let state = AppState::new();
        *state.store.lock().unwrap() = Some(store);
        (AiToolExecutor::new(state, assets, 1000), dir)
    }

    fn set_guard(executor: &AiToolExecutor, key: &str, value: serde_json::Value) {
        with_store_state(&executor.state, |s| {
            s.guard_state_set(key, value, None).map_err(friendly)
        })
        .unwrap();
    }

    #[test]
    fn approval_actual_target_handle_and_local() {
        let (mut executor, dir) = executor_with_store(vec![
            asset("s1", AssetKind::Ssh, false),
        ]);
        set_guard(&executor, "ai_silent_perms", serde_json::json!({
            "forbidLocal": true, "blockUnmentioned": true,
        }));
        // 本机 bashOutput：forbidLocal 按实际目标拦截
        assert!(matches!(
            executor.approval("bashOutput", &serde_json::json!({"shell_id": "local-1"})),
            ApprovalDecision::Block(_)
        ));
        // 未登记的远端 shell handle：归属未知，blockUnmentioned 拦截
        assert!(matches!(
            executor.approval("bashOutput", &serde_json::json!({"shell_id": "remote-ghost"})),
            ApprovalDecision::Block(_)
        ));
        assert!(matches!(
            executor.approval("killShell", &serde_json::json!({"shell_id": "remote-ghost"})),
            ApprovalDecision::Block(_)
        ));
        // 未引用资产的只读 SQL 也被 blockUnmentioned 拦截（实际目标）
        assert!(matches!(
            executor.approval("execute_sql",
                &serde_json::json!({"asset_id": "s1", "sql": "SELECT 1"})),
            ApprovalDecision::Block(_)
        ));
        // 引用后只读 SQL 直行；写 SQL 文本判定升级审批且文案明示
        executor.mentioned_asset_ids = vec!["s1".into()];
        assert_eq!(
            executor.approval("execute_sql",
                &serde_json::json!({"asset_id": "s1", "sql": "SELECT 1"})),
            ApprovalDecision::Direct
        );
        match executor.approval("execute_sql",
            &serde_json::json!({"asset_id": "s1",
                "sql": "SELECT 1; DELETE FROM t"})) {
            ApprovalDecision::Approve(reason) => {
                assert!(reason.contains("文本判定"), "{reason}");
            }
            other => panic!("多语句写 SQL 应审批，实际 {other:?}"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn always_rule_full_scope_matching() {
        let mut docker = asset("d1", AssetKind::Docker, false);
        // 未标记环境写操作属硬敏感、always 永不生效（既有口径），标测试环境
        docker.extra = serde_json::json!({"config": {"env": "test"}});
        let (executor, dir) = executor_with_store(vec![docker]);
        let scope = lm_core::ai_policy::canonical_scope(&serde_json::json!({
            "asset_id": "d1", "action": "restart", "target": "web",
        }));
        set_guard(&executor, "ai_always_allow", serde_json::json!([
            {"id": "r1", "tool": "docker_action", "scope": scope,
             "expires_at": 9999999999i64},
            // 旧空 scope 规则不再通配
            {"id": "r2", "tool": "docker_action", "asset_id": "d1"},
        ]));
        assert_eq!(
            executor.approval("docker_action", &serde_json::json!({
                "asset_id": "d1", "action": "restart", "target": "web"})),
            ApprovalDecision::Direct
        );
        // target 变了不放行（旧规则也不通配）
        assert!(matches!(
            executor.approval("docker_action", &serde_json::json!({
                "asset_id": "d1", "action": "restart", "target": "db"})),
            ApprovalDecision::Approve(_)
        ));
        assert!(matches!(
            executor.approval("docker_action", &serde_json::json!({
                "asset_id": "d1", "action": "remove", "target": "web"})),
            ApprovalDecision::Approve(_)
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn dispatch_annotates_source_asset() {
        let dir = std::env::temp_dir().join(format!(
            "lm-ai-source-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut sqlite = asset("sql1", AssetKind::Sqlite, false);
        sqlite.database = Some(dir.join("app.db").display().to_string());
        let mut executor = executor_with(vec![sqlite]);
        // 未豁免：有来源但不申请原文
        let out = executor.dispatch("execute_sql", &serde_json::json!({
            "asset_id": "sql1", "sql": "SELECT 1 AS one",
        })).await.unwrap();
        assert_eq!(out.source_asset_id.as_deref(), Some("sql1"));
        assert!(!out.raw_exempt_allowed);
        // 豁免命中实际目标才申请原文
        executor.raw_exempt_asset_ids = vec!["sql1".into()];
        let out = executor.dispatch("execute_sql", &serde_json::json!({
            "asset_id": "sql1", "sql": "SELECT 1 AS one",
        })).await.unwrap();
        assert!(out.raw_exempt_allowed);
        // 本机工具无来源、默认脱敏
        let out = executor.dispatch("ls", &serde_json::json!({"path": "/tmp"}))
            .await.unwrap();
        assert_eq!(out.source_asset_id, None);
        assert!(!out.raw_exempt_allowed);
        // list_assets 混合来源不标注
        let out = executor.dispatch("list_assets", &serde_json::json!({}))
            .await.unwrap();
        assert_eq!(out.source_asset_id, None);
        std::fs::remove_dir_all(&dir).ok();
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
