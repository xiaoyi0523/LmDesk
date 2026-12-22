use crate::*;

/// 资源列表：连接总览恒有；每个连接一条详情，数据库连接另有表结构
/// 资源（仅允许数据读取时列出，与 db_schema 工具同一门控）。
pub(crate) fn mcp_resources<R: tauri::Runtime>(ctx: &McpContext<R>) -> Vec<serde_json::Value> {
    let mut resources = vec![serde_json::json!({
        "uri": "lmdesk://assets",
        "name": "连接列表",
        "description": "LmDesk 全部连接（id、名称、类型、主机、端口、数据库名，不含密码）",
        "mimeType": "application/json",
    })];
    if let Ok(assets) = &ctx.assets {
        for asset in assets {
            resources.push(serde_json::json!({
                "uri": format!("lmdesk://assets/{}", asset.id),
                "name": format!("连接详情：{}", asset.name),
                "description": format!("{} 连接 {}（不含密码）", asset.kind.as_str(), asset.name),
                "mimeType": "application/json",
            }));
            if ctx.allow_sql && driver_for(asset.kind).is_ok() {
                resources.push(serde_json::json!({
                    "uri": format!("lmdesk://assets/{}/schema", asset.id),
                    "name": format!("表结构：{}", asset.name),
                    "description": format!("{} 的库/表/列/索引/外键结构", asset.name),
                    "mimeType": "application/json",
                }));
            }
        }
    }
    resources
}

pub(crate) fn mcp_asset_public(asset: &Asset) -> serde_json::Value {
    serde_json::json!({
        "id": asset.id,
        "name": asset.name,
        "kind": asset.kind.as_str(),
        "host": asset.host,
        "port": asset.port,
        "database": asset.database,
    })
}

/// 读资源：lmdesk://assets、lmdesk://assets/{id}、.../{id}/schema。
/// 表结构与 db_schema 同门控（allow_sql）+ 30 秒超时 + 结果截断。
pub(crate) async fn mcp_read_resource<R: tauri::Runtime>(
    uri: &str,
    ctx: &McpContext<R>,
) -> Result<serde_json::Value, (i64, String)> {
    let assets = ctx
        .assets
        .as_ref()
        .map_err(|e| (-32002, format!("连接不可用：{e}")))?;
    let contents = |text: String| {
        serde_json::json!({"contents": [{
            "uri": uri,
            "mimeType": "application/json",
            "text": mcp_cap_text(text),
        }]})
    };
    if uri == "lmdesk://assets" {
        let list: Vec<serde_json::Value> = assets.iter().map(mcp_asset_public).collect();
        return Ok(contents(
            serde_json::to_string_pretty(&list).unwrap_or_default(),
        ));
    }
    let Some(rest) = uri.strip_prefix("lmdesk://assets/") else {
        return Err((-32002, format!("资源不存在：{uri}")));
    };
    let (asset_id, want_schema) = match rest.strip_suffix("/schema") {
        Some(id) => (id, true),
        None => (rest, false),
    };
    if asset_id.is_empty() || asset_id.contains('/') {
        return Err((-32002, format!("资源不存在：{uri}")));
    }
    let asset = assets
        .iter()
        .find(|a| a.id == asset_id)
        .ok_or_else(|| (-32002, format!("连接不存在：{asset_id}")))?;
    if !want_schema {
        return Ok(contents(
            serde_json::to_string_pretty(&mcp_asset_public(asset)).unwrap_or_default(),
        ));
    }
    if !ctx.allow_sql {
        return Err((
            -32002,
            "表结构资源未启用（MCP 设置里未允许数据读取）".to_string(),
        ));
    }
    let text = mcp_db_schema_text(&ctx.state, asset, None)
        .await
        .map_err(|e| (-32002, e))?;
    Ok(contents(text))
}

/// 内置提示词模板：只产出给客户端模型的指令文本，不直接执行任何操作。
pub(crate) fn mcp_prompts() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "name": "analyze_table",
            "description": "分析一张表的结构与数据分布（先读表结构，再跑只读统计）",
            "arguments": [
                {"name": "asset_id", "description": "数据库连接 id", "required": true},
                {"name": "table", "description": "表名", "required": true},
            ],
        }),
        serde_json::json!({
            "name": "write_readonly_sql",
            "description": "按需求写一条只读 SQL（先看表结构，只用 SELECT）",
            "arguments": [
                {"name": "asset_id", "description": "数据库连接 id", "required": true},
                {"name": "requirement", "description": "查询需求", "required": true},
            ],
        }),
        serde_json::json!({
            "name": "redis_key_inspect",
            "description": "检查一个 Redis 键的类型、TTL 与内容并给出建议",
            "arguments": [
                {"name": "asset_id", "description": "Redis 连接 id", "required": true},
                {"name": "key", "description": "键名", "required": true},
            ],
        }),
        serde_json::json!({
            "name": "docker_container_diagnose",
            "description": "结合容器状态与最近日志排查容器问题",
            "arguments": [
                {"name": "asset_id", "description": "Docker 连接 id", "required": true},
                {"name": "container_id", "description": "容器 id 或名称", "required": true},
            ],
        }),
    ]
}

pub(crate) fn mcp_get_prompt(name: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let arg = |key: &str| -> Result<String, String> {
        args.get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("缺少必填参数 {key}"))
    };
    let (description, text) = match name {
        "analyze_table" => {
            let (asset_id, table) = (arg("asset_id")?, arg("table")?);
            (
                "分析表结构与数据分布",
                format!(
                    "请分析 LmDesk 连接 {asset_id} 中表 {table}：先用 db_schema 工具（或读资源 lmdesk://assets/{asset_id}/schema）看清列、索引与外键，再用 db_query 跑只读统计（行数、关键列的空值率与分布），最后用中文总结表用途、数据质量问题与优化建议。不要执行任何写语句。"
                ),
            )
        }
        "write_readonly_sql" => {
            let (asset_id, requirement) = (arg("asset_id")?, arg("requirement")?);
            (
                "按需求写只读 SQL",
                format!(
                    "请为 LmDesk 连接 {asset_id} 写一条只读 SQL，需求：{requirement}。先用 db_schema 确认表与列名，只用单条 SELECT（可带 WITH/JOIN/聚合），给结果加合理的 LIMIT，并用中文简要说明查询逻辑。写好后可用 db_query 验证能跑通。"
                ),
            )
        }
        "redis_key_inspect" => {
            let (asset_id, key) = (arg("asset_id")?, arg("key")?);
            (
                "检查 Redis 键",
                format!(
                    "请检查 LmDesk Redis 连接 {asset_id} 的键 {key}：用 redis_get 看类型、TTL 与内容，必要时用 redis_keys 看同前缀键的数量与命名规律，用中文总结这个键的用途、过期策略是否合理、有无大键或无 TTL 风险。不要修改或删除任何键。"
                ),
            )
        }
        "docker_container_diagnose" => {
            let (asset_id, container_id) = (arg("asset_id")?, arg("container_id")?);
            (
                "排查 Docker 容器问题",
                format!(
                    "请排查 LmDesk Docker 连接 {asset_id} 的容器 {container_id}：先用 docker_containers 看状态与端口，再用 docker_container_logs 看最近日志，结合报错用中文给出根因判断与修复步骤。只做只读排查，不要启停或删除容器。"
                ),
            )
        }
        other => return Err(format!("未知提示词：{other}")),
    };
    Ok(serde_json::json!({
        "description": description,
        "messages": [{
            "role": "user",
            "content": {"type": "text", "text": text},
        }],
    }))
}

