use super::*;

/// 未解密的原始行。
pub(crate) struct RawRow {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) group: Option<String>,
    pub(crate) host: Option<String>,
    pub(crate) port: Option<i64>,
    pub(crate) username: Option<String>,
    pub(crate) password_enc: Option<String>,
    pub(crate) database: Option<String>,
    pub(crate) extra_enc: String,
    pub(crate) created_at: i64,
    pub(crate) updated_at: i64,
    pub(crate) last_connected_at: Option<i64>,
    pub(crate) deleted_at: Option<i64>,
    pub(crate) favorite: i64,
    pub(crate) tags: String,
}

pub(crate) fn raw_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawRow> {
    Ok(RawRow {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        group: row.get(3)?,
        host: row.get(4)?,
        port: row.get(5)?,
        username: row.get(6)?,
        password_enc: row.get(7)?,
        database: row.get(8)?,
        extra_enc: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        last_connected_at: row.get(12)?,
        deleted_at: row.get(13)?,
        favorite: row.get(14)?,
        tags: row.get(15)?,
    })
}

pub(crate) fn tunnel_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TunnelConfig> {
    Ok(TunnelConfig {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        ssh_asset_id: row.get(3)?,
        bind_host: row.get(4)?,
        bind_port: u16::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
        target_host: row.get(6)?,
        target_port: row
            .get::<_, Option<i64>>(7)?
            .and_then(|p| u16::try_from(p).ok()),
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

pub(crate) fn health_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssetHealth> {
    Ok(AssetHealth {
        asset_id: row.get(0)?,
        status: row.get(1)?,
        latency_ms: row.get(2)?,
        error: row.get(3)?,
        checked_at: row.get(4)?,
        last_success_at: row.get(5)?,
    })
}

pub(crate) fn history_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<QueryHistory> {
    Ok(QueryHistory {
        id: row.get(0)?,
        asset_id: row.get(1)?,
        asset_name: row.get(2)?,
        kind: row.get(3)?,
        sql: row.get(4)?,
        result_json: row.get(5)?,
        duration_ms: row.get(6)?,
        success: row.get::<_, i64>(7)? != 0,
        error: row.get(8)?,
        favorite: row.get::<_, i64>(9)? != 0,
        created_at: row.get(10)?,
    })
}

/// 隧道配置规范化：`kind` 去空白转小写，空 `bind_host` 默认 `127.0.0.1`，
/// 空字符串的 `ssh_asset_id` / `target_host` 归一为 `None`。
pub(crate) fn normalize_tunnel(cfg: &mut TunnelConfig) {
    cfg.kind = cfg.kind.trim().to_ascii_lowercase();
    if cfg.bind_host.trim().is_empty() {
        cfg.bind_host = "127.0.0.1".to_string();
    }
    if cfg.ssh_asset_id.as_deref().is_some_and(|s| s.trim().is_empty()) {
        cfg.ssh_asset_id = None;
    }
    if cfg.target_host.as_deref().is_some_and(|s| s.trim().is_empty()) {
        cfg.target_host = None;
    }
}

/// 隧道配置校验：`kind` 必须是 `local` / `remote` / `dynamic`，
/// `bind_port` 不能为 0，`local` / `remote` 必须有非空 `target_host`
/// 与非 0 `target_port`，`dynamic` 不要求目标。
pub(crate) fn validate_tunnel(cfg: &TunnelConfig) -> Result<()> {
    match cfg.kind.as_str() {
        "local" | "remote" | "dynamic" => {}
        other => {
            return Err(CoreError::Invalid(format!(
                "隧道 kind 不合法: {other}（应为 local / remote / dynamic）"
            )))
        }
    }
    if cfg.bind_port == 0 {
        return Err(CoreError::Invalid("隧道 bind_port 不能为 0".to_string()));
    }
    if cfg.kind != "dynamic" {
        if cfg.target_host.as_deref().is_none_or(|s| s.trim().is_empty()) {
            return Err(CoreError::Invalid(format!(
                "{} 隧道必须填写 target_host",
                cfg.kind
            )));
        }
        match cfg.target_port {
            Some(port) if port != 0 => {}
            _ => {
                return Err(CoreError::Invalid(format!(
                    "{} 隧道必须填写非 0 的 target_port",
                    cfg.kind
                )))
            }
        }
    }
    Ok(())
}

/// C07: 超限时尽量裁到完整 JSON 结构再追加标记，便于历史回放解析。
pub(crate) fn truncate_result_json(result_json: String) -> String {
    if result_json.len() <= QUERY_HISTORY_RESULT_MAX_BYTES {
        return result_json;
    }
    let keep = QUERY_HISTORY_RESULT_MAX_BYTES - QUERY_HISTORY_TRUNCATION_MARKER.len();
    let mut end = keep.min(result_json.len());
    while end > 0 && !result_json.is_char_boundary(end) {
        end -= 1;
    }
    // 优先回退到最后一个完整数组元素 / 对象字段边界（`,` 且括号平衡到可闭合）
    if let Some(cut) = find_json_safe_cut(&result_json[..end]) {
        end = cut;
    }
    let slice = &result_json[..end];
    let mut truncated = slice.to_string();
    // 按开闭栈补齐，使结果可被 JSON.parse
    let mut stack = Vec::<char>::new();
    let mut in_str = false;
    let mut escape = false;
    for ch in slice.chars() {
        if in_str {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' | '[' => stack.push(ch),
            '}' | ']' => {
                stack.pop();
            }
            _ => {}
        }
    }
    while let Some(open) = stack.pop() {
        truncated.push(if open == '{' { '}' } else { ']' });
    }
    truncated.push_str(QUERY_HISTORY_TRUNCATION_MARKER);
    truncated
}

fn find_json_safe_cut(s: &str) -> Option<usize> {
    // 从尾部找 `,` 且不在字符串内，作为「丢掉不完整尾元素」的切点
    let bytes = s.as_bytes();
    let mut in_str = false;
    let mut escape = false;
    let mut last_comma = None;
    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b',' => last_comma = Some(i),
            _ => {}
        }
    }
    last_comma.map(|i| {
        let mut end = i;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        end
    })
}

/// 转义 LIKE 通配符（配合 `ESCAPE '\'` 使用）。
pub(crate) fn escape_like(term: &str) -> String {
    let mut out = String::with_capacity(term.len());
    for ch in term.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

