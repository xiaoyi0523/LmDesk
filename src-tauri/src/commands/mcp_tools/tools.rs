use crate::*;

pub(crate) fn mcp_tools<R: tauri::Runtime>(ctx: &McpContext<R>) -> Vec<serde_json::Value> {
    let asset_id_prop = serde_json::json!({
        "type": "string", "description": "连接 id（先用 list_assets 查看）"
    });
    let mut tools = vec![serde_json::json!({
        "name": "list_assets",
        "description": "列出 LmDesk 中的连接（id、名称、类型、主机、端口、数据库名，不含密码）",
        "inputSchema": {"type": "object", "properties": {}},
    })];
    if ctx.allow_sql {
        // 数据读取组：SQL 只读查询、表结构、Redis 只读、Docker 只读
        tools.push(serde_json::json!({
            "name": "db_query",
            "description": "对数据库连接执行只读 SQL（仅单条 SELECT/SHOW/DESCRIBE/EXPLAIN 等只读语句，写语句会被拒绝）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset_id": asset_id_prop,
                    "sql": {"type": "string", "description": "只读 SQL"},
                },
                "required": ["asset_id", "sql"],
            },
        }));
        tools.push(serde_json::json!({
            "name": "db_schema",
            "description": "读取数据库连接的表结构（库/表/列/索引/外键），写 SQL 前先看结构",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset_id": asset_id_prop,
                    "schema": {"type": "string", "description": "库/schema 名（可选，缺省用连接的默认库）"},
                },
                "required": ["asset_id"],
            },
        }));
        tools.push(serde_json::json!({
            "name": "db_metadata",
            "description": "读取数据库连接的元数据树（库/表/列层级）",
            "inputSchema": {
                "type": "object",
                "properties": {"asset_id": asset_id_prop},
                "required": ["asset_id"],
            },
        }));
        tools.push(serde_json::json!({
            "name": "redis_keys",
            "description": "扫描 Redis 连接的键（SCAN 分页，只读）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset_id": asset_id_prop,
                    "pattern": {"type": "string", "description": "匹配模式，缺省 *"},
                    "cursor": {"type": "integer", "description": "SCAN 游标，缺省 0，返回 0 表示扫完"},
                    "count": {"type": "integer", "description": "每批数量，缺省 100、上限 500"},
                },
                "required": ["asset_id"],
            },
        }));
        tools.push(serde_json::json!({
            "name": "redis_get",
            "description": "读取 Redis 键的类型、TTL 与内容（string/hash/list/set/zset/stream，只读，各类型截断返回）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset_id": asset_id_prop,
                    "key": {"type": "string", "description": "键名"},
                },
                "required": ["asset_id", "key"],
            },
        }));
        tools.push(serde_json::json!({
            "name": "docker_containers",
            "description": "列出 Docker 连接的容器（状态、镜像、端口，只读）",
            "inputSchema": {
                "type": "object",
                "properties": {"asset_id": asset_id_prop},
                "required": ["asset_id"],
            },
        }));
        tools.push(serde_json::json!({
            "name": "docker_images",
            "description": "列出 Docker 连接的镜像（只读）",
            "inputSchema": {
                "type": "object",
                "properties": {"asset_id": asset_id_prop},
                "required": ["asset_id"],
            },
        }));
        tools.push(serde_json::json!({
            "name": "docker_container_logs",
            "description": "读取 Docker 容器最近日志（只读）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset_id": asset_id_prop,
                    "container_id": {"type": "string", "description": "容器 id 或名称"},
                    "tail": {"type": "integer", "description": "最近行数，缺省 200、上限 1000"},
                },
                "required": ["asset_id", "container_id"],
            },
        }));
        tools.push(serde_json::json!({
            "name": "mongo_query",
            "description": "MongoDB 只读查询：filter 做 find（可带 sort/limit），或 pipeline 做 aggregate（含 $out/$merge 的管道会被拒绝）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset_id": asset_id_prop,
                    "database": {"type": "string", "description": "库名（缺省用连接默认库）"},
                    "collection": {"type": "string", "description": "集合名"},
                    "filter": {"type": "object", "description": "find 过滤条件"},
                    "sort": {"type": "object", "description": "排序"},
                    "limit": {"type": "integer", "description": "条数上限，缺省 100、上限 1000"},
                    "pipeline": {"type": "array", "description": "aggregate 管道（只读阶段）"},
                },
                "required": ["asset_id", "collection"],
            },
        }));
        tools.push(serde_json::json!({
            "name": "es_search",
            "description": "Elasticsearch 只读搜索：传 index 与 Query DSL（JSON 对象），只做 _search 不写索引",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset_id": asset_id_prop,
                    "index": {"type": "string", "description": "索引名（可选，缺省全部）"},
                    "query": {"type": "object", "description": "Query DSL 对象，如 {\"query\":{\"match_all\":{}},\"size\":10}"},
                },
                "required": ["asset_id", "query"],
            },
        }));
        // 资源监控只读组（方案 5.4）：本机/远程指标、进程、历史
        tools.push(serde_json::json!({
            "name": "system_metrics",
            "description": "资源监控指标（只读）：不传 asset_id 为本机（CPU每核/内存/磁盘/网络），传 SSH 连接 id 为远程服务器指标",
            "inputSchema": {
                "type": "object",
                "properties": {"asset_id": {"type": "string", "description": "SSH 连接 id（可选，不传为本机）"}},
            },
        }));
        tools.push(serde_json::json!({
            "name": "process_list",
            "description": "进程列表（只读）：不传 asset_id 为本机 Top 进程，传 SSH 连接 id 为远程 Top 50",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset_id": {"type": "string", "description": "SSH 连接 id（可选，不传为本机）"},
                    "limit": {"type": "integer", "description": "条数上限，缺省 20、上限 200"},
                },
            },
        }));
        tools.push(serde_json::json!({
            "name": "monitor_history",
            "description": "监控历史曲线（只读）：按 source 与时间范围查询落盘采样（降采样），source 缺省 local，远程为连接 id",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {"type": "string", "description": "local 或 SSH 连接 id"},
                    "hours": {"type": "integer", "description": "回溯小时数，缺省 24、上限 720"},
                    "max_points": {"type": "integer", "description": "返回点数上限，缺省 200、上限 1000"},
                },
            },
        }));
    }
    if ctx.allow_terminal {
        // 终端与文件组：SSH 命令（危险拦截）、文件列表/本地文本读取
        tools.push(serde_json::json!({
            "name": "ssh_exec",
            "description": "在 SSH 连接上执行一条命令并返回 stdout/stderr/退出码（危险命令会被拦截）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset_id": asset_id_prop,
                    "command": {"type": "string", "description": "要执行的命令"},
                },
                "required": ["asset_id", "command"],
            },
        }));
        tools.push(serde_json::json!({
            "name": "file_list",
            "description": "列出目录内容（只读）：传 asset_id 时列 SSH(SFTP)/FTP 连接的远程目录，不传则列本机目录",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "asset_id": {"type": "string", "description": "SSH/FTP 连接 id（可选，不传为本机）"},
                    "path": {"type": "string", "description": "目录路径，缺省为远程当前目录/本机用户目录"},
                },
            },
        }));
        tools.push(serde_json::json!({
            "name": "file_read",
            "description": "读取本机文本文件（只读，上限 64KB；密钥/凭证类敏感路径会被拒绝）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "本机文件路径"},
                },
                "required": ["path"],
            },
        }));
    }
    // annotations / outputSchema：只读工具标 readOnlyHint，ssh_exec 标非只读
    for tool in &mut tools {
        let name = tool.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
        let readonly = name != "ssh_exec";
        tool["annotations"] = serde_json::json!({
            "title": name,
            "readOnlyHint": readonly,
            "destructiveHint": false,
            "idempotentHint": readonly,
            "openWorldHint": false,
        });
        tool["outputSchema"] = serde_json::json!({"type": "object"});
    }
    tools
}

/// ssh_exec 命令白名单判定：命中前缀且无 shell 元字符才放行。
pub(crate) fn mcp_command_allowlisted(command: &str, allowlist: &[String]) -> bool {
    let cmd = command.trim();
    if cmd.chars().any(|c| matches!(c, ';' | '|' | '&' | '$' | '>' | '<' | '`' | '\n' | '\r')) {
        return false;
    }
    allowlist.iter().map(|p| p.trim()).filter(|p| !p.is_empty()).any(|prefix| {
        cmd == prefix || cmd.strip_prefix(prefix).map(|rest| rest.starts_with(' ')).unwrap_or(false)
    })
}

/// 工具结果文本封顶（防大结果撑爆客户端上下文）。
pub(crate) fn mcp_cap_text(text: String) -> String {
    const CAP: usize = 100_000;
    if text.chars().count() <= CAP {
        return text;
    }
    let mut capped: String = text.chars().take(CAP).collect();
    capped.push_str("\n（结果过长已截断）");
    capped
}

/// db_schema 工具与表结构资源共用：拉结构并序列化（30 秒超时）。
pub(crate) async fn mcp_db_schema_text(state: &AppState, asset: &Asset, schema: Option<&str>) -> Result<String, String> {
    let driver = driver_for(asset.kind)?;
    let params = resolve_db_params(state, asset).await?;
    // schema 回退只对 MySQL 成立（与 db_sync_compare_schema 同口径）
    let schema_owned;
    let schema = match schema {
        Some(s) if !s.trim().is_empty() => Some(s),
        _ if asset.kind == AssetKind::Mysql => {
            schema_owned = asset.database.clone();
            schema_owned.as_deref()
        }
        _ => None,
    };
    let fetched = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        lm_db::sync::fetch_schema(driver.as_ref(), &params, asset.kind.as_str(), schema),
    )
    .await;
    match fetched {
        Ok(Ok(info)) => Ok(mcp_cap_text(
            serde_json::to_string_pretty(&info).unwrap_or_default(),
        )),
        Ok(Err(e)) => Err(friendly(e)),
        Err(_) => Err("读取表结构超时（30 秒），已中止等待".to_string()),
    }
}

/// MCP db_query 的只读校验：单条、只读开头、无写关键字、无危险模式。
pub(crate) fn mcp_sql_readonly(sql: &str) -> Result<(), String> {
    let statements = lm_db::split_sql_statements(sql);
    if statements.len() != 1 {
        return Err("db_query 只允许单条只读 SQL".to_string());
    }
    if !lm_db::is_read_query(sql) || lm_db::is_write_statement(sql) || lm_ai::is_dangerous_sql(sql) {
        return Err("db_query 只允许只读语句（SELECT/SHOW/DESCRIBE/EXPLAIN），写语句已被拒绝".to_string());
    }
    // WITH ... DELETE 这类数据修改 CTE：is_read_query 放行 with，
    // 这里再扫一遍写关键字兜底（按单词边界匹配，避免误伤列名子串）。
    let lower = sql.to_lowercase();
    for keyword in [
        "insert", "update", "delete", "drop", "alter", "truncate", "create",
        "grant", "revoke", "merge", "replace", "vacuum", "attach", "pragma",
        "call", "exec", "copy",
    ] {
        let hit = lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| word == keyword);
        if hit {
            return Err(format!(
                "db_query 只允许只读语句，检测到写关键字 {keyword}，已被拒绝"
            ));
        }
    }
    Ok(())
}

/// MCP file_read：只读本机文本，上限 64KB；密钥/凭证类敏感路径拒绝
/// （.ssh/.gnupg/.lmdesk/.aws 目录、.env、*.pem/*.key/id_rsa* 等）。
pub(crate) fn mcp_read_local_file(path: &str) -> Result<String, String> {
    // 原路径与规范化真实路径都查敏感名单，防符号链接绕过
    if mcp_path_is_sensitive(path) {
        return Err("file_read 已拒绝敏感路径（密钥/凭证类文件不经 MCP 读取）".to_string());
    }
    let canonical = std::fs::canonicalize(path).map_err(friendly)?;
    let canonical_text = canonical.to_string_lossy().into_owned();
    if mcp_path_is_sensitive(&canonical_text) {
        return Err("file_read 已拒绝敏感路径（密钥/凭证类文件不经 MCP 读取）".to_string());
    }
    let meta = std::fs::metadata(&canonical).map_err(friendly)?;
    if !meta.is_file() {
        return Err("路径不是文件（列目录请用 file_list）".to_string());
    }
    if meta.len() > 64 * 1024 {
        return Err("文件超过 64KB，file_read 不读取（请缩小范围或分段查看）".to_string());
    }
    let bytes = std::fs::read(&canonical).map_err(friendly)?;
    String::from_utf8(bytes).map_err(|_| "文件不是 UTF-8 文本，file_read 不读取".to_string())
}

pub(crate) fn mcp_path_is_sensitive(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or("");
    let sensitive_dir = ["/.ssh/", "/.gnupg/", "/.lmdesk/", "/.aws/", "/.kube/"]
        .iter()
        .any(|seg| lower.contains(seg) || lower.ends_with(seg.trim_end_matches('/')));
    let sensitive_file = file_name == ".env"
        || file_name.starts_with(".env.")
        || file_name.starts_with("id_rsa")
        || file_name.starts_with("id_ed25519")
        || file_name.contains("credential")
        || file_name.contains("secret")
        || [".pem", ".key", ".p12", ".pfx"]
            .iter()
            .any(|ext| file_name.ends_with(ext));
    sensitive_dir || sensitive_file
}

