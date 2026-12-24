//! AI 工具集定义（36 个：原 33 个与参考实现 Agent 工具卡标签同名，
//! 另 3 个场景链建议工具只发意图不执行）与审批分类。
//!
//! 命名对齐参考实现：`list_db_objects` / `db_table_ddl` / `execute_sql` /
//! `redis_command`、`bash` / `bashOutput` / `killShell`、文件
//! `read` / `write` / `edit` / `delete` / `glob` / `grep` / `ls`、
//! `webSearch` / `webfetch`、SCP、SSH 隧道、Docker、`render_chart` 等。
//! 本模块只定义 schema 与风险分类，不执行；执行器在应用层
//! （src-tauri 的 AI 命令）与 [`crate::local`]（本地文件/Shell/网络）。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// 全部 36 个工具名（顺序即给模型的暴露顺序，也是前端工具卡标签集）。
pub const TOOL_NAMES: [&str; 36] = [
    "list_assets",
    "list_db_objects",
    "db_table_ddl",
    "execute_sql",
    "redis_command",
    "mongo_query",
    "bash",
    "bashOutput",
    "killShell",
    "read",
    "write",
    "edit",
    "delete",
    "glob",
    "grep",
    "ls",
    "mkdir",
    "move",
    "copy",
    "webSearch",
    "webfetch",
    "scp_upload",
    "scp_download",
    "ssh_tunnel_start",
    "ssh_tunnel_stop",
    "ssh_tunnel_status",
    "docker_list",
    "docker_logs",
    "docker_action",
    "docker_exec",
    "server_metrics",
    "render_chart",
    "todo_write",
    // 场景链建议工具：只生成结构化建议卡（prefill），不执行任何动作
    "open_designer",
    "create_automation_draft",
    "open_terminal_prefill",
];

/// 一个工具定义（OpenAI `tools[]` 元素形状的来源）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    /// JSON Schema（type:object）。
    pub parameters: Value,
}

impl ToolDef {
    /// 转 OpenAI 兼容 `{"type":"function","function":{...}}`。
    pub fn to_openai(&self) -> Value {
        json!({
            "type": "function",
            "function": {
                "name": self.name,
                "description": self.description,
                "parameters": self.parameters,
            }
        })
    }
}

fn obj(props: Value, required: &[&str]) -> Value {
    // additionalProperties=false 明示严格模式（A15）：模型多传未知参数
    // 执行前会被 validate_tool_args 拒绝，不静默忽略。
    json!({"type": "object", "properties": props, "required": required,
           "additionalProperties": false})
}
fn allow_irreversible() -> Value {
    json!({"type": "boolean", "description": "账本快照超限时确认不可撤销也要写（缺省 false，先不带，报错提示后再带）"})
}
fn s(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}
fn asset_id() -> Value {
    s("连接 id（先用 list_assets 查看；不要编造 id）")
}
fn opt_asset_id(desc: &str) -> Value {
    s(desc)
}

/// 全部工具定义。`enabled` 为 Some 时只保留名单内的（未知名字忽略）。
pub fn tool_definitions(enabled: Option<&[String]>) -> Vec<ToolDef> {
    let all = all_tool_definitions();
    match enabled {
        None => all,
        Some(list) => all
            .into_iter()
            .filter(|t| list.iter().any(|n| n == &t.name))
            .collect(),
    }
}

fn all_tool_definitions() -> Vec<ToolDef> {
    let def = |name: &str, description: &str, parameters: Value| ToolDef {
        name: name.to_string(),
        description: description.to_string(),
        parameters,
    };
    vec![
        def("list_assets", "列出 LmDesk 中的全部连接（id、名称、类型、主机、端口、数据库名，不含密码）。调用其他带 asset_id 的工具前先用它确认 id。", obj(json!({}), &[])),
        def("list_db_objects", "列出数据库连接的元数据树（库/schema/表/视图/列层级，只读）。写 SQL 前先看结构，不要臆造表名列名。", obj(json!({
            "asset_id": asset_id(),
            "schema": s("只看某个库/schema（可选，按名称匹配）"),
        }), &["asset_id"])),
        def("db_table_ddl", "读取表的建表 DDL（只读）。table 为空时返回全部表 DDL（结果可能截断）。", obj(json!({
            "asset_id": asset_id(),
            "schema": s("库/schema 名（可选）"),
            "table": s("表名（可选，缺省全部表）"),
        }), &["asset_id"])),
        def("execute_sql", "在数据库连接上执行 SQL。只读语句（SELECT/SHOW/DESCRIBE/EXPLAIN 等）直接执行；写语句（INSERT/UPDATE/DELETE/DDL 等）需用户审批后才执行。结果行数有上限。", obj(json!({
            "asset_id": asset_id(),
            "sql": s("要执行的 SQL，可多条"),
        }), &["asset_id", "sql"])),
        def("redis_command", "在 Redis 连接上执行命令（如 GET key、HGETALL key、SCAN 0）。只读命令直接执行；写命令需用户审批。", obj(json!({
            "asset_id": asset_id(),
            "command": s("Redis 命令，一行一条，可多行"),
        }), &["asset_id", "command"])),
        def("mongo_query", "在 MongoDB 连接上查询集合文档：传 filter 做 find（可带 sort/limit），或传 pipeline 做 aggregate。含 $out/$merge 的管道需用户审批。", obj(json!({
            "asset_id": asset_id(),
            "database": s("数据库名"),
            "collection": s("集合名"),
            "filter": {"type": "object", "description": "find 过滤条件 JSON 对象（可选）"},
            "sort": {"type": "object", "description": "排序 JSON 对象（可选）"},
            "pipeline": {"type": "array", "description": "aggregate 管道 JSON 数组（与 filter 二选一）"},
            "limit": {"type": "integer", "description": "返回上限，缺省 100、上限 1000"},
        }), &["asset_id", "database", "collection"])),
        def("bash", "执行一条 Shell 命令。传 asset_id 时在该 SSH 连接上执行，不传在本机执行。只读命令（ls/df/ps 等无副作用）直接执行；其余命令需用户审批。run_in_background=true 时后台运行并返回 shell_id，用 bashOutput 看输出、killShell 停止。", obj(json!({
            "command": s("要执行的命令"),
            "asset_id": opt_asset_id("SSH 连接 id（可选，不传为本机）"),
            "cwd": s("工作目录（可选，本机或远端路径）"),
            "timeout_secs": {"type": "integer", "description": "前台等待超时秒，缺省 60、上限 600"},
            "run_in_background": {"type": "boolean", "description": "后台运行（长任务用），缺省 false"},
        }), &["command"])),
        def("bashOutput", "读取后台 Shell 的累计输出与运行状态（只读）。", obj(json!({
            "shell_id": s("bash 后台运行返回的 shell_id"),
        }), &["shell_id"])),
        def("killShell", "停止一个后台 Shell（本机或远端）。", obj(json!({
            "shell_id": s("bash 后台运行返回的 shell_id"),
        }), &["shell_id"])),
        def("read", "读取文本文件（只读，上限 256KB，可用 offset/limit 按行分段）。传 asset_id 时读 SSH 远端文件，不传读本机文件。密钥/凭证类敏感路径需用户审批。", obj(json!({
            "path": s("文件路径"),
            "asset_id": opt_asset_id("SSH 连接 id（可选，不传为本机）"),
            "offset": {"type": "integer", "description": "起始行（1 起，可选）"},
            "limit": {"type": "integer", "description": "最多读多少行（可选）"},
        }), &["path"])),
        def("write", "写入文本文件（覆盖或新建，父目录需已存在）。需用户审批。传 asset_id 时写 SSH 远端文件。", obj(json!({
            "path": s("文件路径"),
            "content": s("完整文件内容"),
            "asset_id": opt_asset_id("SSH 连接 id（可选，不传为本机）"),
            "allow_irreversible": allow_irreversible(),
        }), &["path", "content"])),
        def("edit", "把文件中唯一出现的 old_text 替换为 new_text（精确匹配，出现多次或零次会报错）。需用户审批。传 asset_id 时改 SSH 远端文件。", obj(json!({
            "path": s("文件路径"),
            "old_text": s("要被替换的原文（须唯一）"),
            "new_text": s("替换后的文本"),
            "asset_id": opt_asset_id("SSH 连接 id（可选，不传为本机）"),
            "allow_irreversible": allow_irreversible(),
        }), &["path", "old_text", "new_text"])),
        def("delete", "删除文件或目录（目录需 recursive=true 才递归删）。需用户审批。传 asset_id 时删 SSH 远端路径。", obj(json!({
            "path": s("要删除的路径"),
            "recursive": {"type": "boolean", "description": "目录递归删除，缺省 false"},
            "is_dir": {"type": "boolean", "description": "目标是目录（FTP 远端删除时需要，缺省 false）"},
            "delete_target": {"type": "boolean", "description": "路径是符号链接时连目标一起删（缺省 false，只删链接本身）"},
            "allow_irreversible": allow_irreversible(),
            "asset_id": opt_asset_id("SSH 连接 id（可选，不传为本机）"),
        }), &["path"])),
        def("glob", "按通配模式查找文件路径（只读，支持 *、?、** 跨目录）。传 asset_id 时在 SSH 远端查找。", obj(json!({
            "pattern": s("通配模式，如 **/*.rs、src/*.vue"),
            "path": s("起始目录（可选，缺省本机用户目录/远端当前目录）"),
            "asset_id": opt_asset_id("SSH 连接 id（可选，不传为本机）"),
        }), &["pattern"])),
        def("grep", "在文件/目录中按字面子串搜索文本（只读，返回 文件:行号:内容）。传 asset_id 时在 SSH 远端搜索。", obj(json!({
            "pattern": s("要搜索的字面文本（非正则）"),
            "path": s("文件或目录（可选，缺省本机用户目录/远端当前目录）"),
            "case_insensitive": {"type": "boolean", "description": "忽略大小写，缺省 false"},
            "asset_id": opt_asset_id("SSH 连接 id（可选，不传为本机）"),
        }), &["pattern"])),
        def("ls", "列出目录内容（只读）。传 asset_id 时列 SSH 远端目录，不传列本机目录。", obj(json!({
            "path": s("目录路径（可选，缺省本机用户目录/远端当前目录）"),
            "asset_id": opt_asset_id("SSH 连接 id（可选，不传为本机）"),
        }), &[])),
        def("mkdir", "新建目录（含父目录）。需用户审批。传 asset_id 时在 SSH 远端建。", obj(json!({
            "path": s("目录路径"),
            "asset_id": opt_asset_id("SSH 连接 id（可选，不传为本机）"),
            "allow_irreversible": allow_irreversible(),
        }), &["path"])),
        def("move", "移动/重命名文件或目录。需用户审批。传 asset_id 时在 SSH 远端内移动。", obj(json!({
            "from": s("源路径"),
            "to": s("目标路径"),
            "asset_id": opt_asset_id("SSH 连接 id（可选，不传为本机）"),
            "allow_irreversible": allow_irreversible(),
        }), &["from", "to"])),
        def("copy", "复制文件或目录。需用户审批。传 asset_id 时在 SSH 远端内复制。", obj(json!({
            "from": s("源路径"),
            "to": s("目标路径"),
            "is_dir": {"type": "boolean", "description": "源是目录（FTP 远端复制时需要，缺省 false）"},
            "asset_id": opt_asset_id("SSH 连接 id（可选，不传为本机）"),
            "allow_irreversible": allow_irreversible(),
        }), &["from", "to"])),
        def("webSearch", "联网搜索（只读），返回标题、链接与摘要。查最新资料/报错含义时用。", obj(json!({
            "query": s("搜索关键词"),
            "count": {"type": "integer", "description": "返回条数，缺省 8、上限 20"},
        }), &["query"])),
        def("webfetch", "抓取一个网页并返回正文文本（只读，HTML 会去标签，上限约 100KB）。", obj(json!({
            "url": s("http/https 网址"),
        }), &["url"])),
        def("scp_upload", "经 SCP 把本机文件/目录上传到 SSH 连接的远端路径。需用户审批。", obj(json!({
            "asset_id": asset_id(),
            "local_path": s("本机源路径（文件或目录）"),
            "remote_path": s("远端目标路径"),
        }), &["asset_id", "local_path", "remote_path"])),
        def("scp_download", "经 SCP 把 SSH 远端文件/目录下载到本机。需用户审批。recursive=true 时 local_path 为目标目录。", obj(json!({
            "asset_id": asset_id(),
            "remote_path": s("远端源路径"),
            "local_path": s("本机目标路径"),
            "recursive": {"type": "boolean", "description": "下载目录，缺省 false"},
        }), &["asset_id", "remote_path", "local_path"])),
        def("ssh_tunnel_start", "启动一条已配置的 SSH 隧道（本地/远程/动态转发）。需用户审批。先用 ssh_tunnel_status 看隧道配置与状态。", obj(json!({
            "tunnel_id": s("隧道配置 id（ssh_tunnel_status 返回）"),
        }), &["tunnel_id"])),
        def("ssh_tunnel_stop", "停止一条运行中的 SSH 隧道。需用户审批。", obj(json!({
            "tunnel_id": s("隧道配置 id"),
        }), &["tunnel_id"])),
        def("ssh_tunnel_status", "列出全部 SSH 隧道配置与运行状态（只读）。", obj(json!({}), &[])),
        def("docker_list", "列出 Docker 连接的容器/镜像/网络/卷（只读）。", obj(json!({
            "asset_id": asset_id(),
            "kind": {"type": "string", "enum": ["containers", "images", "networks", "volumes"], "description": "列哪类，缺省 containers"},
        }), &["asset_id"])),
        def("docker_logs", "读取 Docker 容器最近日志（只读）。", obj(json!({
            "asset_id": asset_id(),
            "container_id": s("容器 id 或名称"),
            "tail": {"type": "integer", "description": "最近行数，缺省 200、上限 1000"},
        }), &["asset_id", "container_id"])),
        def("docker_action", "对 Docker 容器/镜像执行操作：start/stop/restart/remove/pause/unpause（容器，target 为容器 id），pull/remove_image（镜像，target 为镜像名）。需用户审批。", obj(json!({
            "asset_id": asset_id(),
            "action": {"type": "string", "enum": ["start", "stop", "restart", "remove", "pause", "unpause", "pull", "remove_image"], "description": "操作"},
            "target": s("容器 id/名称或镜像名"),
        }), &["asset_id", "action", "target"])),
        def("docker_exec", "在 Docker 容器内执行一条命令并返回输出。需用户审批。", obj(json!({
            "asset_id": asset_id(),
            "container_id": s("容器 id 或名称"),
            "command": s("容器内执行的命令（经 /bin/sh -c）"),
        }), &["asset_id", "container_id", "command"])),
        def("server_metrics", "采集 SSH 服务器的 CPU/内存/磁盘/网络/进程指标（只读）。", obj(json!({
            "asset_id": asset_id(),
        }), &["asset_id"])),
        def("render_chart", "把数据渲染成图表卡片展示给用户（柱状/折线/饼图）。查到可对比的数据后用它呈现，不要只贴数字。", obj(json!({
            "title": s("图表标题"),
            "chart_type": {"type": "string", "enum": ["bar", "line", "pie"], "description": "图表类型，缺省 bar"},
            "labels": {"type": "array", "items": {"type": "string"}, "description": "类目标签"},
            "series": {"type": "array", "items": {"type": "object", "properties": {
                "name": s("系列名"),
                "data": {"type": "array", "items": {"type": "number"}, "description": "与 labels 等长的数据"},
            }, "required": ["name", "data"], "additionalProperties": false}, "description": "数据系列（至少一个）"},
        }), &["title", "labels", "series"])),
        def("todo_write", "更新本轮任务清单卡片（多步任务先列计划、做完一步勾一步）。", obj(json!({
            "todos": {"type": "array", "items": {"type": "object", "properties": {
                "content": s("任务内容"),
                "status": {"type": "string", "enum": ["pending", "in_progress", "completed"], "description": "状态"},
            }, "required": ["content", "status"], "additionalProperties": false}, "description": "完整任务清单（全量覆盖）"},
        }), &["todos"])),
        def("open_designer", "给用户一张「打开表设计器」建议卡（预填建议索引，如慢查询建索引）。只发建议、不打开不执行，用户点卡才打开设计器核对，应用才落库。", obj(json!({
            "asset_id": asset_id(),
            "schema": s("库/schema 名（可选）"),
            "table": s("表名"),
            "indexes": {"type": "array", "items": {"type": "object", "properties": {
                "name": s("索引名（可选，缺省按表名与列生成）"),
                "columns": {"type": "array", "items": {"type": "string"}, "description": "索引列（按顺序）"},
                "unique": {"type": "boolean", "description": "是否唯一索引"},
            }, "required": ["columns"], "additionalProperties": false}, "description": "建议索引（可选）"},
            "reason": s("为什么建议（给用户看的一句话，可选）"),
        }), &["asset_id", "table"])),
        def("create_automation_draft", "给用户一张「生成自动化草稿」建议卡（定时备份/巡检/清理等）。只生成停用未授权草稿进编辑器确认，不保存不启用不执行；cron 留空由用户填。", obj(json!({
            "name": s("任务名"),
            "asset_id": opt_asset_id("目标连接 id（可选；本机任务留空）"),
            "cron": s("cron 表达式（可选，留空由用户在编辑器填）"),
            "steps": {"type": "array", "items": {"type": "object", "properties": {
                "name": s("步骤名"),
                "action": s("动作 id（如 backup_db/patrol/shell/notify，先看自动化动作注册表语义，不要编造）"),
                "config": {"type": "object", "description": "动作参数（自由对象，如 database/table/command）"},
                "approval": {"type": "boolean", "description": "执行前需审批（清理/删除类必须 true）"},
            }, "required": ["action"], "additionalProperties": false}, "description": "步骤列表"},
            "reason": s("为什么建议（给用户看的一句话，可选）"),
        }), &["name", "steps"])),
        def("open_terminal_prefill", "给用户一张「打开终端排查」建议卡（预填命令只填不回车）。只发建议、不执行命令，用户点卡打开终端核对后自己回车。", obj(json!({
            "asset_id": opt_asset_id("SSH 连接 id（可选；留空为本机终端）"),
            "command": s("预填命令（单行，不要带换行与危险写操作）"),
            "reason": s("为什么建议（给用户看的一句话，可选）"),
        }), &["command"])),
    ]
}

/// 工具参数 schema 校验（A15，轻量自写、不引新依赖）：按工具定义的
/// `parameters` 做 required / 类型 / enum / additionalProperties /
/// 数组 items / 嵌套对象校验。不合规返回中文说明（回填模型修正），
/// 调用方不得执行。容忍项（防误伤合法调用）：可选字段传 null 视为
/// 未传；integer 接受 100.0 这类整数值浮点；无 properties 的自由
/// 对象（如 mongo filter）不限制键。未知键一律拒绝（schema 已明示
/// additionalProperties=false；内部 `__` 标记由调用方先剥离）。
pub fn validate_tool_args(def: &ToolDef, args: &Value) -> Result<(), String> {
    validate_schema(&def.parameters, args, "参数", 0)
        .map_err(|e| format!("工具 {} 参数不合规，未执行：{e}。请按工具 schema 修正后重试", def.name))
}

fn json_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn validate_schema(schema: &Value, value: &Value, path: &str, depth: usize) -> Result<(), String> {
    if depth > 32 {
        return Err(format!("{path} 嵌套过深"));
    }
    if let Some(allowed) = schema.get("enum").and_then(|v| v.as_array()) {
        // 空串视为未传（执行器有缺省处理），不误伤；其余必须命中枚举
        if value.as_str() != Some("") && !allowed.iter().any(|a| a == value) {
            let list: Vec<String> = allowed.iter().map(|a| a.to_string()).collect();
            return Err(format!("{path} 必须是 {} 之一，实际 {}", list.join("/"), value));
        }
    }
    let Some(kind) = schema.get("type").and_then(|v| v.as_str()) else {
        return Ok(());
    };
    let type_ok = match kind {
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" => value
            .as_i64()
            .is_some()
            || value.as_u64().is_some()
            || value.as_f64().is_some_and(|f| f.is_finite() && f.fract() == 0.0),
        "number" => value.is_number(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "null" => value.is_null(),
        _ => true,
    };
    if !type_ok {
        return Err(format!(
            "{path} 应为 {kind}，实际 {}",
            json_type_name(value)
        ));
    }
    match kind {
        "object" => {
            let obj = value.as_object().unwrap();
            let props = schema.get("properties").and_then(|v| v.as_object());
            let required: Vec<&str> = schema
                .get("required")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|r| r.as_str()).collect())
                .unwrap_or_default();
            for key in &required {
                match obj.get(*key) {
                    None | Some(Value::Null) => {
                        return Err(format!("缺少必填{path} {key}"));
                    }
                    _ => {}
                }
            }
            if let Some(props) = props {
                if !props.is_empty() {
                    for (key, val) in obj {
                        match props.get(key) {
                            Some(sub) => {
                                // 可选字段 null = 未传，不误伤
                                if val.is_null() && !required.contains(&key.as_str()) {
                                    continue;
                                }
                                validate_schema(sub, val, &format!("{path} {key}"), depth + 1)?;
                            }
                            None => {
                                if schema.get("additionalProperties")
                                    != Some(&Value::Bool(true))
                                {
                                    return Err(format!(
                                        "未知{path} {key}（additionalProperties=false，不接受 schema 外参数）"
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        "array" => {
            let arr = value.as_array().unwrap();
            if let Some(min) = schema.get("minItems").and_then(|v| v.as_u64()) {
                if (arr.len() as u64) < min {
                    return Err(format!("{path} 至少 {min} 项，实际 {} 项", arr.len()));
                }
            }
            if let Some(max) = schema.get("maxItems").and_then(|v| v.as_u64()) {
                if (arr.len() as u64) > max {
                    return Err(format!("{path} 至多 {max} 项，实际 {} 项", arr.len()));
                }
            }
            if let Some(items) = schema.get("items") {
                for (i, item) in arr.iter().enumerate() {
                    validate_schema(items, item, &format!("{path}[{i}]"), depth + 1)?;
                }
            }
        }
        "string" => {
            let text = value.as_str().unwrap();
            if let Some(min) = schema.get("minLength").and_then(|v| v.as_u64()) {
                if (text.chars().count() as u64) < min {
                    return Err(format!("{path} 长度至少 {min}"));
                }
            }
            if let Some(max) = schema.get("maxLength").and_then(|v| v.as_u64()) {
                if (text.chars().count() as u64) > max {
                    return Err(format!("{path} 长度至多 {max}"));
                }
            }
        }
        "integer" | "number" => {
            if let Some(n) = value.as_f64() {
                if let Some(min) = schema.get("minimum").and_then(|v| v.as_f64()) {
                    if n < min {
                        return Err(format!("{path} 应 ≥ {min}，实际 {n}"));
                    }
                }
                if let Some(max) = schema.get("maximum").and_then(|v| v.as_f64()) {
                    if n > max {
                        return Err(format!("{path} 应 ≤ {max}，实际 {n}"));
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// 审批判定：只读直接执行；危险操作等用户确认；明确禁止的直接拦截。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalDecision {
    /// 只读/无副作用，直接执行。
    Direct,
    /// 需用户审批，附中文原因（展示在审批卡上）。
    Approve(String),
    /// 直接拦截（不给审批机会），附原因。
    Block(String),
}

fn arg_str<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

/// 路径是否命中密钥/凭证类敏感位置（与 MCP file_read 同口径）。
pub fn path_is_sensitive(path: &str) -> bool {
    // 符号链接解析后判定（4）：链接指向 .env/密钥同样敏感
    let expanded = crate::local_files::expand_home(path);
    if let Ok(canon) = std::fs::canonicalize(&expanded) {
        if canon != expanded && path_is_sensitive_raw(&canon.display().to_string()) {
            return true;
        }
    }
    path_is_sensitive_raw(path)
}
fn path_is_sensitive_raw(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or("");
    let sensitive_dir = ["/.ssh/", "/.gnupg/", "/.lmdesk/", "/.aws/", "/.kube/",
        "/.azure/", "/.config/gcloud/", "/.docker/", "/library/keychains/",
        "/appdata/roaming/mozilla/", "/appdata/local/google/chrome/user data/",
        "/.config/google-chrome/", "/.mozilla/"]
        .iter()
        .any(|seg| lower.contains(seg) || lower.ends_with(seg.trim_end_matches('/')));
    let sensitive_file = file_name == ".env"
        || [".netrc", ".npmrc", ".pypirc", ".git-credentials", "shadow", "gshadow",
            "sudoers", ".dockercfg", "credentials", "passwd.bak"]
            .contains(&file_name)
        || lower.ends_with("/etc/shadow") || lower.ends_with("/etc/gshadow")
        || lower.ends_with("/etc/sudoers")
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

/// SQL 是否为写语句（lm-ai 自带轻量判定，不依赖 lm-db：
/// 首关键字 + WITH/EXPLAIN 内的写关键字 + SELECT INTO）。
pub fn sql_is_write(sql: &str) -> bool {
    for stmt in sql.split(';') {
        let cleaned = strip_sql_noise(stmt).to_ascii_lowercase();
        let words: Vec<&str> = cleaned
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .filter(|w| !w.is_empty())
            .collect();
        let Some(first) = words.first() else { continue };
        // 危险函数/锁/外写一律写判定（4），解析不出首词 fail-closed
        if words.iter().any(|w| matches!(*w,
            "load_extension" | "attach" | "detach" | "vacuum" | "reindex"))
            || cleaned.contains("for update") || cleaned.contains("for share")
            || cleaned.contains("copy ") && (cleaned.contains(" to ") || cleaned.contains(" from "))
            || cleaned.contains("into outfile") || cleaned.contains("into dumpfile")
            || cleaned.contains("load_file") || cleaned.contains("xp_cmdshell") {
            return true;
        }
        let write = match *first {
            "select" | "table" | "values" => words.iter().any(|w| *w == "into"),
            "show" | "describe" | "desc" | "use" => false,
            "explain" | "with" => words.iter().any(|w| {
                matches!(
                    *w,
                    "insert" | "update" | "delete" | "merge" | "replace" | "create"
                        | "drop" | "into"
                )
            }),
            "pragma" => cleaned.contains('=') || words.iter().any(|w| matches!(*w,
                "writable_schema" | "journal_mode" | "user_version" | "application_id")),
            _ => true,
        };
        if write {
            return true;
        }
    }
    false
}

fn strip_sql_noise(sql: &str) -> String {
    // 去字符串字面量与注释，避免字面量里的关键字误判（与 prompts 同思路的简版）
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();
        if ch == '-' && next == Some('-') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if ch == '/' && next == Some('*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            out.push(' ');
        } else if ch == '\'' || ch == '"' || ch == '`' {
            let quote = ch;
            i += 1;
            while i < chars.len() {
                if chars[i] == quote {
                    if chars.get(i + 1) == Some(&quote) {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            out.push_str(" '' ");
        } else {
            out.push(ch);
            i += 1;
        }
    }
    out
}

/// Redis 只读命令白名单（与 lm-db 只读模式同口径）。
const REDIS_READONLY: &[&str] = &[
    "GET", "MGET", "GETRANGE", "STRLEN", "TYPE", "TTL", "PTTL", "EXISTS", "KEYS", "SCAN",
    "HGET", "HMGET", "HGETALL", "HKEYS", "HVALS", "HLEN", "HEXISTS", "HSCAN", "HSTRLEN",
    "LRANGE", "LLEN", "LINDEX", "SMEMBERS", "SCARD", "SISMEMBER", "SSCAN", "SRANDMEMBER",
    "ZRANGE", "ZREVRANGE", "ZCARD", "ZSCORE", "ZSCAN", "ZCOUNT", "XRANGE", "XREVRANGE",
    "XLEN", "JSON.GET", "JSON.TYPE", "PING", "ECHO", "TIME", "DBSIZE",
    "BITCOUNT", "GETBIT", "PFCOUNT", "GEOPOS", "GEODIST", "SORT_RO",
];

/// Redis 命令文本（可多行）是否含写命令。
pub fn redis_is_write(command: &str) -> bool {
    command.lines().any(|line| {
        let mut parts = line.trim().split_whitespace();
        let first = parts.next().unwrap_or("").to_ascii_uppercase();
        if first.is_empty() { return false; }
        // 子命令逐项审查（4）：MEMORY/OBJECT/CLIENT/CONFIG/DEBUG 等管理类不只读
        if matches!(first.as_str(), "MEMORY"|"OBJECT"|"CLIENT"|"CONFIG"|"DEBUG"|"INFO"
            |"KEYS"|"SLOWLOG"|"LATENCY"|"ACL"|"COMMAND"|"MODULE"|"FUNCTION"|"SCRIPT") {
            return true;
        }
        if first == "SORT" { return true; } // SORT 可 STORE 写
        !REDIS_READONLY.contains(&first.as_str())
    })
}

/// 只读 Shell 命令首词白名单（无副作用的查看类命令）。
const BASH_READONLY_HEADS: &[&str] = &[
    "ls", "cat", "head", "tail", "df", "du", "free", "ps", "ss", "netstat", "whoami",
    "pwd", "echo", "id", "uname", "uptime", "date", "hostname", "which", "wc", "stat",
    "file", "grep", "egrep", "fgrep", "journalctl", "dmesg", "lsblk", "ip", "ping",
    "dig", "nslookup", "top", "vmstat", "iostat", "lsof",
    "readlink", "realpath", "basename", "dirname", "sort", "uniq", "cut", "awk", "sed",
    "find", "tree", "md5sum", "sha256sum", "cksum", "getent", "groups", "last", "w",
    "who", "mount", "lsmod", "sysctl", "timedatectl", "hostnamectl", "loginctl",
];

/// Shell 命令是否可免审批直接执行：单条、无管道/重定向/命令替换/
/// 串联、首词在只读白名单、不碰敏感路径、无写型参数（find -delete、
/// sed -i、awk 写文件、sysctl -w、journalctl --vacuum 等）。
/// Windows cmd/PowerShell 分类（11）：危险/写命令不只读，未知 fail-closed。
pub fn windows_command_is_readonly(command: &str) -> bool {
    let c = command.trim().to_ascii_lowercase();
    if c.is_empty() || c.contains(['>', '|', '&', ';', '`']) || c.contains("$(") {
        return false;
    }
    let head = c.split_whitespace().next().unwrap_or("");
    matches!(head, "dir"|"type"|"echo"|"whoami"|"hostname"|"ipconfig"|"systeminfo"
        |"tasklist"|"ver"|"where"|"get-childitem"|"get-content"|"get-process"
        |"get-service"|"get-date"|"pwd"|"ls"|"cat")
        && ![".env","id_rsa","credential","secret",".pem","shadow"].iter().any(|p| c.contains(p))
}
pub fn bash_is_readonly(command: &str) -> bool {
    #[cfg(windows)]
    { return windows_command_is_readonly(command); }
    #[cfg(not(windows))]
    {
    let c = command.trim();
    if c.is_empty() {
        return false;
    }
    // shell 元字符一律走审批（管道本身可能只读，但组合面太大）
    if c.contains([';', '|', '>', '<', '`', '\n', '\r'])
        || c.contains("$(")
        || c.contains("&&")
        || c.contains("||")
        || c.contains("&")
    {
        return false;
    }
    let lower = c.to_ascii_lowercase();
    if [
        ".ssh", ".gnupg", ".aws", ".kube", ".lmdesk", ".env", "id_rsa", "id_ed25519",
        "credential", "secret", ".pem", "shadow", "sudoers",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return false;
    }
    let mut parts = c.split_whitespace();
    let head = parts.next().unwrap_or("");
    let head = head.rsplit('/').next().unwrap_or(head);
    if head == "sudo" || head == "su" || head == "doas" {
        return false;
    }
    // systemctl / service / docker 只放行查看子命令
    let sub = c.split_whitespace().nth(1).unwrap_or("");
    match head {
        "systemctl" => {
            return matches!(
                sub,
                "status" | "is-active" | "is-enabled" | "list-units" | "list-timers"
                    | "show" | "cat"
            );
        }
        "service" => return sub == "status" || c.split_whitespace().nth(2) == Some("status"),
        "docker" => {
            return matches!(
                sub,
                "ps" | "images" | "logs" | "inspect" | "stats" | "version" | "info"
                    | "network" | "volume"
            ) && !c.contains(" rm")
                && !c.contains(" prune");
        }
        _ => {}
    }
    if !BASH_READONLY_HEADS.contains(&head) {
        return false;
    }
    // 白名单命令的写型参数
    let write_flags: &[&str] = match head {
        "find" => &["-delete", "-exec", "-execdir", "-ok", "-okdir", "-fprint", "-fprintf"],
        "sed" => &["-i", "--in-place"],
        "awk" => &[">", "system("],
        "sysctl" => &["-w", "--write", "-p"],
        "journalctl" => &["--vacuum", "--rotate", "--flush", "--sync"],
        "ip" => &["add", "del", "set", "flush"],
        "mount" => &["-o", "--bind"],
        "top" => &["-b"], // top 交互会挂住，-b 批处理才放行（无 -b 不放行在下面处理）
        _ => &[],
    };
    if head == "top" && !c.split_whitespace().any(|p| p == "-b" || p.starts_with("-bn")) {
        return false;
    }
    if head == "mount" && c.split_whitespace().count() > 1 {
        return false;
    }
    !write_flags.iter().any(|f| c.contains(f))
    }
}

/// 按工具名 + 参数判定审批（应用层执行器可在此基础上叠加
/// 连接只读模式等上下文判定，见 ToolExecutor::approval）。
pub fn classify_tool(name: &str, args: &Value) -> ApprovalDecision {
    use ApprovalDecision::*;
    match name {
        // 纯只读 / 无副作用
        "list_assets" | "list_db_objects" | "db_table_ddl" | "bashOutput"
        | "glob" | "ls" | "webSearch" | "ssh_tunnel_status" | "docker_list"
        | "docker_logs" | "server_metrics" | "render_chart" | "todo_write"
        // 场景链建议工具只发意图卡（prefill），无副作用
        | "open_designer" | "create_automation_draft"
        | "open_terminal_prefill" => Direct,
        "killShell" => {
            // 杀自己会话低风险、外部 PID 高风险（4），均需审批
            if args.get("pid").is_some() {
                Approve("终止外部进程（killShell 带 pid），可能误杀其他程序".into())
            } else {
                Approve("停止后台 Shell 会话".into())
            }
        }
        "webfetch" => {
            match crate::local_web::fetch_url_risk(arg_str(args, "url")) {
                crate::local_web::FetchRisk::Block(r) => Block(r),
                crate::local_web::FetchRisk::Private(r) =>
                    Approve(format!("webfetch 访问内网地址（{r}），批准后单次放行")),
                crate::local_web::FetchRisk::Public => Direct,
            }
        }
        "grep" => {
            let path = arg_str(args, "path");
            if path.trim().is_empty() {
                // 空路径限定当前工作区（执行层），不扫家目录；仍审批明示范围
                Approve("grep 未指定路径，将限定在当前工作目录搜索".into())
            } else if path_is_sensitive(path) {
                Approve(format!("grep 目标是敏感路径 {path}，可能读到密钥/凭证内容"))
            } else {
                Direct
            }
        }
        "read" => {
            let path = arg_str(args, "path");
            if path_is_sensitive(path) {
                Approve(format!("读取敏感文件 {path}（密钥/凭证类），内容会发给模型"))
            } else {
                Direct
            }
        }
        "execute_sql" => {
            let sql = arg_str(args, "sql");
            if sql_is_write(sql) {
                let danger = if crate::is_dangerous_sql(sql) {
                    "（含 DROP/TRUNCATE/无 WHERE 更新删除等危险语句）"
                } else {
                    ""
                };
                Approve(format!("执行写 SQL{danger}，会改动数据库"))
            } else {
                Direct
            }
        }
        "redis_command" => {
            if redis_is_write(arg_str(args, "command")) {
                Approve("执行 Redis 写命令，会改动数据".to_string())
            } else {
                Direct
            }
        }
        "mongo_query" => {
            let text = args.to_string();
            if text.contains("\"$out\"") || text.contains("\"$merge\"") {
                Approve("MongoDB 聚合含 $out/$merge 写出阶段，会写入集合".to_string())
            } else {
                Direct
            }
        }
        "bash" => {
            let command = arg_str(args, "command");
            if bash_is_readonly(command) {
                Direct
            } else {
                let danger = if crate::is_dangerous_command(command) {
                    "（含删除/格式化/关机等危险操作）"
                } else {
                    ""
                };
                let where_ = if arg_str(args, "asset_id").is_empty() {
                    "本机"
                } else {
                    "远端服务器"
                };
                Approve(format!("在{where_}执行终端命令{danger}"))
            }
        }
        "write" => Approve(format!("写入文件 {}（覆盖或新建）", arg_str(args, "path"))),
        "edit" => Approve(format!("修改文件 {}", arg_str(args, "path"))),
        "delete" => Approve(format!("删除 {}", arg_str(args, "path"))),
        "mkdir" => Approve(format!("新建目录 {}", arg_str(args, "path"))),
        "move" => Approve(format!(
            "移动 {} → {}",
            arg_str(args, "from"),
            arg_str(args, "to")
        )),
        "copy" => Approve(format!(
            "复制 {} → {}",
            arg_str(args, "from"),
            arg_str(args, "to")
        )),
        "scp_upload" => Approve(format!(
            "SCP 上传 {} → 远端 {}",
            arg_str(args, "local_path"),
            arg_str(args, "remote_path")
        )),
        "scp_download" => Approve(format!(
            "SCP 下载远端 {} → {}",
            arg_str(args, "remote_path"),
            arg_str(args, "local_path")
        )),
        "ssh_tunnel_start" => Approve("启动 SSH 隧道（会监听本地/远端端口）".to_string()),
        "ssh_tunnel_stop" => Approve("停止 SSH 隧道".to_string()),
        "docker_action" => Approve(format!(
            "Docker 操作 {} {}",
            arg_str(args, "action"),
            arg_str(args, "target")
        )),
        "docker_exec" => Approve(format!(
            "在容器 {} 内执行命令",
            arg_str(args, "container_id")
        )),
        other => Block(format!("未知工具：{other}")),
    }
}

/// 校验 render_chart 参数并归一化为卡片数据（前端图表卡直接消费）。
pub fn validate_chart(args: &Value) -> Result<Value, String> {
    let title = arg_str(args, "title").trim();
    if title.is_empty() {
        return Err("render_chart 缺少 title".to_string());
    }
    let chart_type = match arg_str(args, "chart_type") {
        "" | "bar" => "bar",
        "line" => "line",
        "pie" => "pie",
        other => return Err(format!("render_chart 不支持的 chart_type：{other}")),
    };
    let labels: Vec<String> = args
        .get("labels")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|v| match v {
                    Value::String(t) => t.clone(),
                    other => other.to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    if labels.is_empty() {
        return Err("render_chart 缺少 labels".to_string());
    }
    let series_in = args
        .get("series")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
        .ok_or("render_chart 缺少 series")?;
    let mut series = Vec::new();
    for item in series_in {
        let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("系列");
        let data: Vec<f64> = item
            .get("data")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_f64()).collect())
            .unwrap_or_default();
        if data.len() != labels.len() {
            return Err(format!(
                "render_chart 系列「{name}」数据个数 {} 与 labels 个数 {} 不一致",
                data.len(),
                labels.len()
            ));
        }
        series.push(json!({"name": name, "data": data}));
    }
    if chart_type == "pie" && series.len() > 1 {
        series.truncate(1);
    }
    Ok(json!({
        "title": title,
        "chart_type": chart_type,
        "labels": labels,
        "series": series,
    }))
}

/// 生成简易 unified diff（edit/write 卡片用）：按行 LCS，行数过大时
/// 只给增删统计，避免 O(n²) 爆掉。
pub fn unified_diff(path: &str, old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut out = format!("--- a/{path}\n+++ b/{path}\n");
    if old_lines.len() * new_lines.len() > 200_000 {
        out.push_str(&format!(
            "@@ 文件较大（{} 行 → {} 行），diff 省略 @@\n",
            old_lines.len(),
            new_lines.len()
        ));
        return out;
    }
    // LCS DP
    let (n, m) = (old_lines.len(), new_lines.len());
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if old_lines[i] == new_lines[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut body = String::new();
    let mut changed = 0usize;
    while i < n && j < m {
        if old_lines[i] == new_lines[j] {
            body.push_str(&format!(" {}\n", old_lines[i]));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            body.push_str(&format!("-{}\n", old_lines[i]));
            i += 1;
            changed += 1;
        } else {
            body.push_str(&format!("+{}\n", new_lines[j]));
            j += 1;
            changed += 1;
        }
    }
    while i < n {
        body.push_str(&format!("-{}\n", old_lines[i]));
        i += 1;
        changed += 1;
    }
    while j < m {
        body.push_str(&format!("+{}\n", new_lines[j]));
        j += 1;
        changed += 1;
    }
    if changed == 0 {
        out.push_str("（内容无变化）\n");
        return out;
    }
    // 上下文裁剪：只保留变更行前后 3 行，中间省略
    let lines: Vec<&str> = body.lines().collect();
    let keep: Vec<bool> = (0..lines.len())
        .map(|idx| {
            lines[idx].starts_with(['-', '+'])
                || (idx.saturating_sub(3)..=(idx + 3).min(lines.len() - 1))
                    .any(|k| lines[k].starts_with(['-', '+']))
        })
        .collect();
    let mut skipped = 0usize;
    for (idx, line) in lines.iter().enumerate() {
        if keep[idx] {
            if skipped > 0 {
                out.push_str(&format!("@@ 省略 {skipped} 行未变更 @@\n"));
                skipped = 0;
            }
            out.push_str(line);
            out.push('\n');
        } else {
            skipped += 1;
        }
    }
    if skipped > 0 {
        out.push_str(&format!("@@ 省略 {skipped} 行未变更 @@\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thirty_three_tools_unique_and_schemas_valid() {
        let defs = tool_definitions(None);
        assert_eq!(defs.len(), 36);
        assert_eq!(TOOL_NAMES.len(), 36);
        let mut names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, TOOL_NAMES.to_vec());
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 36, "工具名不能重复");
        for d in &defs {
            assert!(!d.description.is_empty(), "{}", d.name);
            assert_eq!(d.parameters["type"], "object", "{}", d.name);
            let openai = d.to_openai();
            assert_eq!(openai["type"], "function");
            assert_eq!(openai["function"]["name"], d.name);
        }
        // 子集过滤
        let subset = tool_definitions(Some(&["bash".into(), "不存在".into()]));
        assert_eq!(subset.len(), 1);
        assert_eq!(subset[0].name, "bash");
    }

    #[test]
    fn classify_readonly_vs_dangerous() {
        use ApprovalDecision::*;
        let direct = |name: &str, args: Value| {
            assert_eq!(classify_tool(name, &args), Direct, "{name} {args}");
        };
        let approve = |name: &str, args: Value| {
            assert!(
                matches!(classify_tool(name, &args), Approve(_)),
                "{name} {args} 应审批"
            );
        };
        direct("execute_sql", json!({"sql": "SELECT * FROM t WHERE x='drop table y'"}));
        direct("execute_sql", json!({"sql": "WITH c AS (SELECT 1) SELECT * FROM c"}));
        approve("execute_sql", json!({"sql": "UPDATE t SET a=1"}));
        approve("execute_sql", json!({"sql": "SELECT 1; DROP TABLE t"}));
        approve("execute_sql", json!({"sql": "WITH c AS (DELETE FROM t RETURNING *) SELECT * FROM c"}));
        direct("redis_command", json!({"command": "GET k\nHGETALL h"}));
        approve("redis_command", json!({"command": "SET k v"}));
        approve("redis_command", json!({"command": "GET k\nFLUSHALL"}));
        direct("bash", json!({"command": "ls -la /var/log"}));
        direct("bash", json!({"command": "df -h"}));
        direct("bash", json!({"command": "systemctl status nginx"}));
        approve("bash", json!({"command": "ls -la | grep x"}));
        approve("bash", json!({"command": "cat ~/.ssh/id_rsa"}));
        approve("bash", json!({"command": "rm -rf /tmp/x"}));
        approve("bash", json!({"command": "sudo ls"}));
        approve("bash", json!({"command": "find /tmp -name '*.log' -delete"}));
        approve("bash", json!({"command": "sed -i 's/a/b/' f.txt"}));
        direct("read", json!({"path": "/tmp/a.txt"}));
        approve("read", json!({"path": "/home/u/.ssh/id_rsa"}));
        approve("write", json!({"path": "/tmp/a.txt", "content": "x"}));
        approve("delete", json!({"path": "/tmp/a.txt"}));
        direct("mongo_query", json!({"filter": {"a": 1}}));
        approve("mongo_query", json!({"pipeline": [{"$out": "x"}]}));
        direct("render_chart", json!({}));
        assert!(matches!(classify_tool("nope", &json!({})), Block(_)));
    }

    #[test]
    fn chart_validation_and_diff() {
        let ok = validate_chart(&json!({
            "title": "销量", "chart_type": "bar",
            "labels": ["一月", "二月"],
            "series": [{"name": "订单", "data": [3, 5]}],
        }))
        .unwrap();
        assert_eq!(ok["chart_type"], "bar");
        assert!(validate_chart(&json!({"title": "x", "labels": ["a"], "series": [{"name": "s", "data": [1, 2]}]})).is_err());
        assert!(validate_chart(&json!({"title": "", "labels": ["a"], "series": [{"name": "s", "data": [1]}]})).is_err());

        let diff = unified_diff("a.txt", "one\ntwo\nthree\n", "one\nTWO\nthree\nfour\n");
        assert!(diff.contains("-two"), "{diff}");
        assert!(diff.contains("+TWO"), "{diff}");
        assert!(diff.contains("+four"), "{diff}");
        assert!(unified_diff("a.txt", "same\n", "same\n").contains("无变化"));
    }
}
