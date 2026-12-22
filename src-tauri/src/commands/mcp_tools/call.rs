use crate::*;

pub(crate) async fn mcp_call_tool<R: tauri::Runtime>(
    name: &str,
    args: &serde_json::Value,
    ctx: &McpContext<R>,
) -> (String, bool) {
    let assets = match &ctx.assets {
        Ok(a) => a,
        Err(e) => return (format!("连接不可用：{e}"), true),
    };
    let find_asset = |args: &serde_json::Value| -> Result<&Asset, String> {
        let id = args
            .get("asset_id")
            .and_then(|v| v.as_str())
            .ok_or("缺少参数 asset_id")?;
        assets
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| format!("连接不存在：{id}（先用 list_assets 查看）"))
    };
    match name {
        "list_assets" => {
            let list: Vec<serde_json::Value> = assets
                .iter()
                .map(|a| {
                    serde_json::json!({
                        "id": a.id,
                        "name": a.name,
                        "kind": a.kind.as_str(),
                        "host": a.host,
                        "port": a.port,
                        "database": a.database,
                    })
                })
                .collect();
            (serde_json::to_string_pretty(&list).unwrap_or_default(), false)
        }
        "db_query" => {
            if !ctx.allow_sql {
                return ("db_query 未启用（MCP 设置里未允许 SQL）".to_string(), true);
            }
            let asset = match find_asset(args) {
                Ok(a) => a.clone(),
                Err(e) => return (e, true),
            };
            let sql = args.get("sql").and_then(|v| v.as_str()).unwrap_or("");
            if let Err(e) = mcp_sql_readonly(sql) {
                return (e, true);
            }
            let driver = match driver_for(asset.kind) {
                Ok(d) => d,
                Err(e) => return (e, true),
            };
            let params = match resolve_db_params(&ctx.state, &asset).await {
                Ok(p) => p,
                Err(e) => return (e, true),
            };
            // 工具执行超时 + 结果按查询行数上限截断
            let executed = tokio::time::timeout(
                std::time::Duration::from_secs(30),
                driver.execute(&params, sql),
            )
            .await;
            match executed {
                Ok(Ok(mut results)) => {
                    let truncated = lm_db::truncate_results(&mut results, ctx.row_limit);
                    let mut text =
                        serde_json::to_string_pretty(&results).unwrap_or_default();
                    if truncated > 0 {
                        text.push_str(&format!(
                            "\n（结果已按单次查询行数上限截断为 {} 行）",
                            ctx.row_limit
                        ));
                    }
                    let text: String = text.chars().take(100_000).collect();
                    (text, false)
                }
                Ok(Err(e)) => (friendly(e), true),
                Err(_) => ("db_query 执行超时（30 秒），已中止等待".to_string(), true),
            }
        }
        "ssh_exec" => {
            if !ctx.allow_terminal {
                return (
                    "ssh_exec 未启用（MCP 设置里未允许终端）".to_string(),
                    true,
                );
            }
            let asset = match find_asset(args) {
                Ok(a) => a.clone(),
                Err(e) => return (e, true),
            };
            let command = args
                .get("command")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if command.is_empty() {
                return ("缺少参数 command".to_string(), true);
            }
            // 危险命令拦截：rm -rf / mkfs / dd 写设备 / 关机等一律拒绝
            if lm_ai::is_dangerous_command(command) {
                return (
                    "ssh_exec 已拦截危险命令（删除/格式化/关机等不可逆操作不经 MCP 执行）"
                        .to_string(),
                    true,
                );
            }
            // 审批/白名单：allowlist 模式命中前缀放行；approval 模式弹窗确认
            if ctx.ssh_mode == "allowlist" {
                if !mcp_command_allowlisted(command, &ctx.command_allowlist) {
                    return ("ssh_exec 命令不在白名单内，已拒绝（可在 MCP 设置里调整白名单或改审批模式）".to_string(), true);
                }
            } else {
                match &ctx.app {
                    Some(app) => {
                        let approved = mcp_request_approval(app,
                            &format!("MCP 客户端{}请求在「{}」执行命令", if ctx.client.is_empty() { "".to_string() } else { format!("（{}）", ctx.client) }, asset.name),
                            command).await;
                        if !approved {
                            return ("ssh_exec 已被用户拒绝或审批超时，未执行".to_string(), true);
                        }
                    }
                    None => return ("ssh_exec 审批模式需要应用窗口确认，当前不可用".to_string(), true),
                }
            }
            let params = match ssh_params_with_settings_state(&ctx.state, &asset) {
                Ok(p) => p,
                Err(e) => return (e, true),
            };
            // 连接 + 执行整体 30 秒超时
            let executed = tokio::time::timeout(std::time::Duration::from_secs(30), async {
                let conn = lm_ssh::SshConnection::connect(&params).await?;
                conn.exec_command(command).await
            })
            .await;
            match executed {
                Ok(Ok(out)) => (
                    serde_json::json!({
                        "stdout": out.stdout,
                        "stderr": out.stderr,
                        "exit_code": out.exit_code,
                    })
                    .to_string(),
                    false,
                ),
                Ok(Err(e)) => (friendly(e), true),
                Err(_) => ("ssh_exec 执行超时（30 秒），已中止等待".to_string(), true),
            }
        }

        "db_schema" | "db_metadata" => {
            if !ctx.allow_sql {
                return (format!("{name} 未启用（MCP 设置里未允许数据读取）"), true);
            }
            let asset = match find_asset(args) {
                Ok(a) => a.clone(),
                Err(e) => return (e, true),
            };
            if name == "db_schema" {
                let schema = args.get("schema").and_then(|v| v.as_str());
                match mcp_db_schema_text(&ctx.state, &asset, schema).await {
                    Ok(text) => (text, false),
                    Err(e) => (e, true),
                }
            } else {
                let driver = match driver_for(asset.kind) {
                    Ok(d) => d,
                    Err(e) => return (e, true),
                };
                let params = match resolve_db_params(&ctx.state, &asset).await {
                Ok(p) => p,
                Err(e) => return (e, true),
            };
                match tokio::time::timeout(
                    std::time::Duration::from_secs(30),
                    driver.metadata_tree(&params),
                )
                .await
                {
                    Ok(Ok(tree)) => (
                        mcp_cap_text(serde_json::to_string_pretty(&tree).unwrap_or_default()),
                        false,
                    ),
                    Ok(Err(e)) => (friendly(e), true),
                    Err(_) => ("读取元数据超时（30 秒），已中止等待".to_string(), true),
                }
            }
        }
        "redis_keys" | "redis_get" => {
            if !ctx.allow_sql {
                return (format!("{name} 未启用（MCP 设置里未允许数据读取）"), true);
            }
            let asset = match find_asset(args) {
                Ok(a) => a.clone(),
                Err(e) => return (e, true),
            };
            if asset.kind != AssetKind::Redis {
                return (
                    format!("连接「{}」不是 Redis 连接（类型 {}）", asset.name, asset.kind.as_str()),
                    true,
                );
            }
            let params = match resolve_db_params(&ctx.state, &asset).await {
                Ok(p) => p,
                Err(e) => return (e, true),
            };
            let driver = lm_driver_redis::RedisDriver;
            if name == "redis_keys" {
                let pattern = args
                    .get("pattern")
                    .and_then(|v| v.as_str())
                    .filter(|t| !t.is_empty())
                    .unwrap_or("*");
                let cursor = args.get("cursor").and_then(|v| v.as_u64()).unwrap_or(0);
                let count = args
                    .get("count")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(100)
                    .clamp(1, 500) as usize;
                match tokio::time::timeout(
                    std::time::Duration::from_secs(30),
                    driver.scan_keys(&params, pattern, cursor, count),
                )
                .await
                {
                    Ok(Ok((next_cursor, keys))) => (
                        serde_json::json!({"cursor": next_cursor, "keys": keys}).to_string(),
                        false,
                    ),
                    Ok(Err(e)) => (friendly(e), true),
                    Err(_) => ("redis_keys 执行超时（30 秒），已中止等待".to_string(), true),
                }
            } else {
                let key = args.get("key").and_then(|v| v.as_str()).unwrap_or("").trim();
                if key.is_empty() {
                    return ("缺少参数 key".to_string(), true);
                }
                let key = key.to_string();
                let read = tokio::time::timeout(std::time::Duration::from_secs(30), async {
                    let kind = driver.key_type(&params, &key).await?;
                    let ttl = driver.ttl(&params, &key).await?;
                    let value: serde_json::Value = match kind.as_str() {
                        "none" => serde_json::Value::Null,
                        "string" => serde_json::json!(driver.get_string(&params, &key).await?),
                        "hash" => {
                            let mut pairs = driver.hash_get_all(&params, &key).await?;
                            pairs.truncate(200);
                            serde_json::json!(pairs)
                        }
                        "list" => serde_json::json!(driver.list_range(&params, &key, 0, 99).await?),
                        "set" => {
                            let mut members = driver.set_members(&params, &key).await?;
                            members.truncate(200);
                            serde_json::json!(members)
                        }
                        "zset" => serde_json::json!(driver.zset_range(&params, &key, 0, 99).await?),
                        "stream" => {
                            serde_json::json!(driver.stream_range(&params, &key, 100).await?)
                        }
                        other => serde_json::json!(format!(
                            "类型 {other} 不展开内容（仅返回类型与 TTL）"
                        )),
                    };
                    Ok::<_, lm_db::DbError>(serde_json::json!({
                        "key": key, "type": kind, "ttl": ttl, "value": value,
                    }))
                })
                .await;
                match read {
                    Ok(Ok(value)) => (mcp_cap_text(value.to_string()), false),
                    Ok(Err(e)) => (friendly(e), true),
                    Err(_) => ("redis_get 执行超时（30 秒），已中止等待".to_string(), true),
                }
            }
        }
        "docker_containers" | "docker_images" | "docker_container_logs" => {
            if !ctx.allow_sql {
                return (format!("{name} 未启用（MCP 设置里未允许数据读取）"), true);
            }
            let asset = match find_asset(args) {
                Ok(a) => a.clone(),
                Err(e) => return (e, true),
            };
            if asset.kind != AssetKind::Docker {
                return (
                    format!("连接「{}」不是 Docker 连接（类型 {}）", asset.name, asset.kind.as_str()),
                    true,
                );
            }
            let container_id = args
                .get("container_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if name == "docker_container_logs" && container_id.is_empty() {
                return ("缺少参数 container_id".to_string(), true);
            }
            let tail = args
                .get("tail")
                .and_then(|v| v.as_u64())
                .unwrap_or(200)
                .clamp(1, 1000)
                .to_string();
            let params = docker_params(&asset);
            let read = tokio::time::timeout(std::time::Duration::from_secs(30), async {
                let client = lm_docker::DockerClient::connect(&params).await?;
                match name {
                    "docker_containers" => client.list_containers(true).await,
                    "docker_images" => client.list_images(true).await,
                    _ => client
                        .container_logs(&container_id, &tail)
                        .await
                        .map(serde_json::Value::String),
                }
            })
            .await;
            match read {
                Ok(Ok(value)) => (
                    mcp_cap_text(match value {
                        serde_json::Value::String(text) => text,
                        other => serde_json::to_string_pretty(&other).unwrap_or_default(),
                    }),
                    false,
                ),
                Ok(Err(e)) => (friendly(e), true),
                Err(_) => (format!("{name} 执行超时（30 秒），已中止等待"), true),
            }
        }
        "mongo_query" | "es_search" => {
            if !ctx.allow_sql {
                return (format!("{name} 未启用（MCP 设置里未允许数据读取）"), true);
            }
            let asset = match find_asset(args) {
                Ok(a) => a.clone(),
                Err(e) => return (e, true),
            };
            let params = match resolve_db_params(&ctx.state, &asset).await {
                Ok(p) => p,
                Err(e) => return (e, true),
            };
            if name == "mongo_query" {
                if asset.kind != AssetKind::Mongo {
                    return (format!("连接「{}」不是 MongoDB 连接（类型 {}）", asset.name, asset.kind.as_str()), true);
                }
                let database = args.get("database").and_then(|v| v.as_str()).map(str::trim).filter(|t| !t.is_empty())
                    .map(str::to_string).or_else(|| asset.database.clone()).unwrap_or_default();
                let collection = args.get("collection").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                if database.is_empty() || collection.is_empty() {
                    return ("mongo_query 缺少 database 或 collection".to_string(), true);
                }
                // 只读：pipeline 含 $out/$merge 一律拒绝
                if let Some(pipeline) = args.get("pipeline").filter(|v| !v.is_null()) {
                    let text = pipeline.to_string();
                    if text.contains("$out") || text.contains("$merge") {
                        return ("mongo_query 只读：含 $out/$merge 的管道已被拒绝".to_string(), true);
                    }
                    let driver = lm_driver_mongo::MongoDriver;
                    match tokio::time::timeout(std::time::Duration::from_secs(30),
                        driver.aggregate_documents(&params, &database, &collection, pipeline.clone())).await {
                        Ok(Ok(page)) => (mcp_cap_text(serde_json::to_string_pretty(&page).unwrap_or_default()), false),
                        Ok(Err(e)) => (friendly(e), true),
                        Err(_) => ("mongo_query 执行超时（30 秒）".to_string(), true),
                    }
                } else {
                    let filter = args.get("filter").cloned().unwrap_or_else(|| serde_json::json!({}));
                    let sort = args.get("sort").cloned().filter(|v| !v.is_null());
                    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(100).clamp(1, 1000) as i64;
                    let driver = lm_driver_mongo::MongoDriver;
                    match tokio::time::timeout(std::time::Duration::from_secs(30),
                        driver.query_documents(&params, &database, &collection, filter, sort, limit)).await {
                        Ok(Ok(page)) => (mcp_cap_text(serde_json::to_string_pretty(&page).unwrap_or_default()), false),
                        Ok(Err(e)) => (friendly(e), true),
                        Err(_) => ("mongo_query 执行超时（30 秒）".to_string(), true),
                    }
                }
            } else {
                if asset.kind != AssetKind::Elasticsearch {
                    return (format!("连接「{}」不是 Elasticsearch 连接（类型 {}）", asset.name, asset.kind.as_str()), true);
                }
                let query = match args.get("query") {
                    Some(q) if q.is_object() => q.clone(),
                    _ => return ("es_search 缺少 query 对象（Query DSL）".to_string(), true),
                };
                let mut params = params;
                if let Some(index) = args.get("index").and_then(|v| v.as_str()).map(str::trim).filter(|t| !t.is_empty()) {
                    params.database = Some(index.to_string());
                }
                let driver = match driver_for(asset.kind) { Ok(d) => d, Err(e) => return (e, true) };
                match tokio::time::timeout(std::time::Duration::from_secs(30),
                    driver.execute(&params, &query.to_string())).await {
                    Ok(Ok(mut results)) => {
                        lm_db::truncate_results(&mut results, ctx.row_limit);
                        (mcp_cap_text(serde_json::to_string_pretty(&results).unwrap_or_default()), false)
                    }
                    Ok(Err(e)) => (friendly(e), true),
                    Err(_) => ("es_search 执行超时（30 秒）".to_string(), true),
                }
            }
        }
        "file_list" => {
            if !ctx.allow_terminal {
                return ("file_list 未启用（MCP 设置里未允许终端与文件）".to_string(), true);
            }
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string);
            let asset_id = args
                .get("asset_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|t| !t.is_empty());
            match asset_id {
                // 本机目录列表
                None => {
                    if let Some(raw) = &path {
                        if mcp_path_is_sensitive(raw) {
                            return ("file_list 已拒绝敏感目录（密钥/凭证类目录不经 MCP 列出）".to_string(), true);
                        }
                    }
                    let dir = path
                        .map(PathBuf::from)
                        .unwrap_or_else(|| {
                            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
                        });
                    match lm_transfer::list_local_dir(&dir) {
                        Ok(entries) => (
                            mcp_cap_text(
                                serde_json::to_string_pretty(&entries).unwrap_or_default(),
                            ),
                            false,
                        ),
                        Err(e) => (friendly(e), true),
                    }
                }
                Some(_) => {
                    let asset = match find_asset(args) {
                        Ok(a) => a.clone(),
                        Err(e) => return (e, true),
                    };
                    match asset.kind {
                        AssetKind::Ssh => {
                            let params = match ssh_params_with_settings_state(&ctx.state, &asset) {
                                Ok(p) => p,
                                Err(e) => return (e, true),
                            };
                            let remote_dir = path.unwrap_or_else(|| ".".to_string());
                            let read = tokio::time::timeout(
                                std::time::Duration::from_secs(30),
                                async {
                                    let conn =
                                        lm_ssh::SshConnection::connect(&params).await?;
                                    conn.sftp_list(&remote_dir).await
                                },
                            )
                            .await;
                            match read {
                                Ok(Ok(entries)) => (
                                    mcp_cap_text(
                                        serde_json::to_string_pretty(&entries)
                                            .unwrap_or_default(),
                                    ),
                                    false,
                                ),
                                Ok(Err(e)) => (friendly(e), true),
                                Err(_) => {
                                    ("file_list 执行超时（30 秒），已中止等待".to_string(), true)
                                }
                            }
                        }
                        AssetKind::Ftp => {
                            let params = match ftp_params(&asset) {
                                Ok(p) => p,
                                Err(e) => return (e, true),
                            };
                            let read = tokio::time::timeout(
                                std::time::Duration::from_secs(30),
                                async {
                                    let mut client =
                                        lm_transfer::FtpClient::connect(&params).await?;
                                    let list = client.list(path.as_deref()).await;
                                    let _ = client.quit().await;
                                    list
                                },
                            )
                            .await;
                            match read {
                                Ok(Ok(list)) => (
                                    mcp_cap_text(
                                        serde_json::to_string_pretty(&list).unwrap_or_default(),
                                    ),
                                    false,
                                ),
                                Ok(Err(e)) => (friendly(e), true),
                                Err(_) => {
                                    ("file_list 执行超时（30 秒），已中止等待".to_string(), true)
                                }
                            }
                        }
                        other => (
                            format!(
                                "file_list 只支持 SSH/FTP 连接或本机目录，连接「{}」类型为 {}",
                                asset.name,
                                other.as_str()
                            ),
                            true,
                        ),
                    }
                }
            }
        }
        "file_read" => {
            if !ctx.allow_terminal {
                return ("file_read 未启用（MCP 设置里未允许终端与文件）".to_string(), true);
            }
            let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
            if path.is_empty() {
                return ("缺少参数 path".to_string(), true);
            }
            match mcp_read_local_file(path) {
                Ok(text) => (text, false),
                Err(e) => (e, true),
            }
        }
        "system_metrics" | "process_list" | "monitor_history" => {
            if !ctx.allow_sql {
                return (format!("{name} 未启用（MCP 设置里未允许数据读取）"), true);
            }
            let asset_id = args
                .get("asset_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|t| !t.is_empty());
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(20)
                .clamp(1, 200) as usize;
            match name {
                "monitor_history" => {
                    let source = args
                        .get("source")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .unwrap_or("local")
                        .to_string();
                    let hours = args
                        .get("hours")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(24)
                        .clamp(1, 720);
                    let max_points = args
                        .get("max_points")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(200)
                        .clamp(1, 1000) as usize;
                    let to_ms = lm_monitor::now_ms();
                    let from_ms = to_ms - hours * 3600 * 1000;
                    match ctx.state.monitor.with_history(|store| {
                        store.query(&source, from_ms, to_ms, max_points)
                    }) {
                        Ok(points) => (
                            mcp_cap_text(
                                serde_json::to_string_pretty(&points).unwrap_or_default(),
                            ),
                            false,
                        ),
                        Err(e) => (e, true),
                    }
                }
                _ => match asset_id {
                    None => {
                        // 本机：采样在阻塞线程做（sysinfo 差分含短暂等待）
                        let monitor = ctx.state.monitor.clone();
                        let include_processes = name == "process_list";
                        let sampled = tokio::task::spawn_blocking(move || {
                            monitor.sample_local(lm_monitor::SampleOptions {
                                include_processes,
                                process_limit: if include_processes { limit } else { 0 },
                                sort: lm_monitor::ProcessSort::Cpu,
                            })
                        })
                        .await;
                        match sampled {
                            Ok(Ok(sample)) => {
                                let value = if include_processes {
                                    serde_json::to_value(&sample.processes)
                                } else {
                                    serde_json::to_value(&sample)
                                };
                                (
                                    mcp_cap_text(
                                        serde_json::to_string_pretty(
                                            &value.unwrap_or_default(),
                                        )
                                        .unwrap_or_default(),
                                    ),
                                    false,
                                )
                            }
                            Ok(Err(e)) => (e, true),
                            Err(e) => (friendly(e), true),
                        }
                    }
                    Some(_) => {
                        let asset = match find_asset(args) {
                            Ok(a) => a.clone(),
                            Err(e) => return (e, true),
                        };
                        if asset.kind != AssetKind::Ssh {
                            return (
                                format!(
                                    "连接「{}」不是 SSH 连接（类型 {}），{name} 远程只支持 SSH",
                                    asset.name,
                                    asset.kind.as_str()
                                ),
                                true,
                            );
                        }
                        match tokio::time::timeout(
                            std::time::Duration::from_secs(15),
                            remote_sample_inner(&ctx.state, &asset),
                        )
                        .await
                        {
                            Ok(Ok(sample)) => {
                                let value = if name == "process_list" {
                                    let mut processes = sample.metrics.processes.clone();
                                    processes.truncate(limit);
                                    serde_json::to_value(&processes)
                                } else {
                                    serde_json::to_value(&sample)
                                };
                                (
                                    mcp_cap_text(
                                        serde_json::to_string_pretty(
                                            &value.unwrap_or_default(),
                                        )
                                        .unwrap_or_default(),
                                    ),
                                    false,
                                )
                            }
                            Ok(Err(e)) => (e, true),
                            Err(_) => (format!("{name} 执行超时（15 秒），已中止等待"), true),
                        }
                    }
                },
            }
        }
        other => (format!("未知工具：{other}"), true),
    }
}
