//! 省 token 三招（工具结果层）：
//! 1. 工具输出压缩：超长结果按形状摘要（JSON 行集/日志/长文本），
//!    完整原文存本地结果仓，模型用 `fetch_tool_result` 按需分片取回；
//! 2. 重复去重：同调用同结果、不同调用同内容、历史里重复的长段落
//!    只带引用说明；同调用结果变化时只带行级差异摘要；
//! 3. 结构索引：`list_db_objects`/`db_table_ddl` 的结构结果进索引，
//!    模型用 `schema_index` 一次查询拿紧凑表/列行，不再反复探测。
//!
//! 全部为纯函数/内存结构，不落盘、不依赖 Tauri，可单测。

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::schema_index::SchemaIndex;
use crate::{estimate_tokens_text, AiError, Result, ToolDef};

/// 超过此字符数才压缩（小结果原样，保真优先）。
pub const COMPACT_THRESHOLD_CHARS: usize = 6_000;
/// 错误结果阈值更高：报错原文是决定性信息，多留。
pub const COMPACT_ERROR_THRESHOLD_CHARS: usize = 8_000;
/// 结果仓最多保留条数（超出淘汰最旧）。
const STORE_MAX_ENTRIES: usize = 32;
/// 单条原文入仓上限（防内存膨胀；超出部分截断并标注）。
const STORE_MAX_CHARS: usize = 200_000;
/// fetch_tool_result 单次取回默认/上限字符数。
pub const FETCH_DEFAULT_CHARS: usize = 8_000;
pub const FETCH_MAX_CHARS: usize = 20_000;

pub(crate) fn char_count(s: &str) -> usize {
    s.chars().count()
}

fn take_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn tail_chars(s: &str, n: usize) -> String {
    let total = char_count(s);
    if total <= n {
        return s.to_string();
    }
    s.chars().skip(total - n).collect()
}

/// FNV-1a 内容哈希（去重判定用，不做安全用途）。
pub fn content_hash(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// 完整工具结果的本地仓（单次 run 内有效）：压缩后原文存这里，
/// 模型需要细节时用 fetch_tool_result 按 ref 分片取回。
#[derive(Debug, Default)]
pub struct ResultStore {
    entries: Vec<(String, String, String)>, // (ref_id, tool, text)
    next: usize,
}

impl ResultStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 入仓并返回 ref_id（r1、r2…）。同内容已在仓里则复用旧 ref。
    pub fn put(&mut self, tool: &str, text: &str) -> String {
        let hash = content_hash(text);
        if let Some((id, _, _)) = self
            .entries
            .iter()
            .find(|(_, _, t)| content_hash(t) == hash)
        {
            return id.clone();
        }
        self.next += 1;
        let id = format!("r{}", self.next);
        let stored = if char_count(text) > STORE_MAX_CHARS {
            format!(
                "{}\n（原文超过 {} 字，入仓部分已截断）",
                take_chars(text, STORE_MAX_CHARS),
                STORE_MAX_CHARS
            )
        } else {
            text.to_string()
        };
        self.entries.push((id.clone(), tool.to_string(), stored));
        while self.entries.len() > STORE_MAX_ENTRIES {
            self.entries.remove(0);
        }
        id
    }

    pub fn contains(&self, ref_id: &str) -> bool {
        self.entries.iter().any(|(id, _, _)| id == ref_id)
    }

    /// 分片取回：offset/limit 按字符计，返回带剩余提示的文本。
    pub fn fetch(&self, ref_id: &str, offset: usize, limit: usize) -> Option<String> {
        let (_, tool, text) = self.entries.iter().find(|(id, _, _)| id == ref_id)?;
        let total = char_count(text);
        if offset >= total {
            return Some(format!(
                "结果 {ref_id}（{tool}）共 {total} 字，offset {offset} 已到末尾，无更多内容。"
            ));
        }
        let limit = limit.clamp(1, FETCH_MAX_CHARS);
        let chunk: String = text.chars().skip(offset).take(limit).collect();
        let end = offset + char_count(&chunk);
        let more = if end < total {
            format!(
                "\n（{ref_id} 共 {total} 字，已取 {offset}..{end}，继续取用 offset={end}）"
            )
        } else {
            format!("\n（{ref_id} 共 {total} 字，已取完）")
        };
        Some(format!("{chunk}{more}"))
    }
}

/// 一次压缩的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct CompactOutcome {
    pub text: String,
    /// 省下的字符数（原文 - 压缩后，压缩后更长则为 0 且回退原文）。
    pub saved_chars: usize,
    pub ref_id: Option<String>,
}

pub fn fetch_hint(ref_id: &str, total: usize) -> String {
    format!(
        "\n（完整结果共 {total} 字已存本地引用 {ref_id}，需要细节时用 fetch_tool_result 工具取回，可带 offset 分片）"
    )
}

/// JSON 行集摘要：数组（对象行/标量）或大对象递归瘦身。
fn compact_json(value: &Value) -> Option<String> {
    match value {
        Value::Array(rows) if rows.len() > 12 => {
            let mut out = String::new();
            if rows.iter().all(|r| r.is_object()) {
                let mut cols: Vec<String> = Vec::new();
                for row in rows.iter().take(50) {
                    if let Some(obj) = row.as_object() {
                        for k in obj.keys() {
                            if !cols.contains(k) {
                                cols.push(k.clone());
                            }
                        }
                    }
                }
                out.push_str(&format!(
                    "共 {} 行，列：{}\n前 8 行：\n",
                    rows.len(),
                    cols.join(", ")
                ));
                for row in rows.iter().take(8) {
                    out.push_str(&shrink_json(row, 0));
                    out.push('\n');
                }
                out.push_str(&format!("…（中间省略 {} 行）\n末 2 行：\n", rows.len() - 10));
                for row in rows.iter().skip(rows.len() - 2) {
                    out.push_str(&shrink_json(row, 0));
                    out.push('\n');
                }
            } else {
                out.push_str(&format!("共 {} 项，前 30 项：\n", rows.len()));
                for row in rows.iter().take(30) {
                    out.push_str(&shrink_json(row, 0));
                    out.push('\n');
                }
                out.push_str(&format!("…（其余 {} 项省略）", rows.len() - 30));
            }
            Some(out)
        }
        Value::Object(_) | Value::Array(_) => Some(shrink_json(value, 0)),
        _ => None,
    }
}

/// 递归瘦身 JSON：长字符串截头、长数组截前 10 项、深度封顶。
fn shrink_json(value: &Value, depth: usize) -> String {
    match value {
        Value::String(s) if char_count(s) > 200 => {
            format!("\"{}…（共 {} 字）\"", take_chars(s, 200), char_count(s))
        }
        Value::Array(items) if items.len() > 10 && depth < 4 => {
            let head: Vec<String> = items
                .iter()
                .take(10)
                .map(|v| shrink_json(v, depth + 1))
                .collect();
            format!(
                "[{} …（共 {} 项，其余省略）]",
                head.join(","),
                items.len()
            )
        }
        Value::Object(map) if depth < 4 => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, v)| format!("\"{k}\":{}", shrink_json(v, depth + 1)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(items) if depth < 4 => {
            let parts: Vec<String> =
                items.iter().map(|v| shrink_json(v, depth + 1)).collect();
            format!("[{}]", parts.join(","))
        }
        other => other.to_string(),
    }
}

fn is_error_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("error")
        || lower.contains("fatal")
        || lower.contains("panic")
        || lower.contains("exception")
        || line.contains("错误")
        || line.contains("异常")
        || line.contains("失败")
}

fn is_warn_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("warn") || line.contains("警告")
}

/// 日志/多行文本摘要：行数与错误/警告计数、重复行折叠（×N）、
/// 错误行优先保留、头尾各留一段。
fn compact_lines(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() < 60 {
        return None;
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for line in &lines {
        *counts.entry(line).or_insert(0) += 1;
    }
    let error_lines: Vec<&str> = lines.iter().copied().filter(|l| is_error_line(l)).collect();
    let warn_count = lines.iter().filter(|l| is_warn_line(l)).count();
    let mut out = format!(
        "共 {} 行（错误 {} 行、警告 {} 行、去重后 {} 种行）\n",
        lines.len(),
        error_lines.len(),
        warn_count,
        counts.len()
    );
    // 错误行去重保留（带重复次数），最多 30 种
    let mut seen: HashSet<&str> = HashSet::new();
    let mut shown = 0usize;
    for line in &error_lines {
        if shown >= 30 {
            break;
        }
        if seen.insert(line) {
            let n = counts[line];
            out.push_str(&take_chars(line, 300));
            if n > 1 {
                out.push_str(&format!("（重复 {n} 次）"));
            }
            out.push('\n');
            shown += 1;
        }
    }
    if error_lines.len() > shown && seen.len() > shown {
        out.push_str("…（其余错误行省略）\n");
    }
    out.push_str("开头 8 行：\n");
    for line in lines.iter().take(8) {
        out.push_str(&take_chars(line, 300));
        out.push('\n');
    }
    out.push_str("末尾 8 行：\n");
    for line in lines.iter().skip(lines.len().saturating_sub(8)) {
        out.push_str(&take_chars(line, 300));
        out.push('\n');
    }
    Some(out)
}

/// 压缩一条工具结果。未超阈值原样返回；超阈值按形状摘要，
/// 原文入仓并在摘要尾部给出 fetch 引用。摘要不比原文短则回退原文。
pub fn compact_tool_result(
    tool: &str,
    content: &str,
    is_error: bool,
    store: &mut ResultStore,
) -> CompactOutcome {
    let total = char_count(content);
    let threshold = if is_error {
        COMPACT_ERROR_THRESHOLD_CHARS
    } else {
        COMPACT_THRESHOLD_CHARS
    };
    if total <= threshold {
        return CompactOutcome {
            text: content.to_string(),
            saved_chars: 0,
            ref_id: None,
        };
    }
    let trimmed = content.trim();
    let summary = serde_json::from_str::<Value>(trimmed)
        .ok()
        .and_then(|v| compact_json(&v))
        .or_else(|| compact_lines(content))
        .unwrap_or_else(|| {
            format!(
                "{}\n…（中间省略 {} 字）\n{}",
                take_chars(content, 2_500),
                total - 4_000,
                tail_chars(content, 1_500)
            )
        });
    let ref_id = store.put(tool, content);
    let text = format!("{summary}{}", fetch_hint(&ref_id, total));
    if char_count(&text) >= total {
        return CompactOutcome {
            text: content.to_string(),
            saved_chars: 0,
            ref_id: None,
        };
    }
    CompactOutcome {
        saved_chars: total - char_count(&text),
        text,
        ref_id: Some(ref_id),
    }
}

/// 同调用结果变化时的行级差异摘要（只带新增行样本）。
pub fn diff_summary(old: &str, new: &str) -> String {
    let old_lines: HashSet<&str> = old.lines().collect();
    let new_lines: HashSet<&str> = new.lines().collect();
    let added: Vec<&str> = new
        .lines()
        .filter(|l| !old_lines.contains(l))
        .collect();
    let removed = old.lines().filter(|l| !new_lines.contains(l)).count();
    let mut out = format!(
        "与上次同调用结果相比有变化：新增 {} 行、消失 {} 行。新增行样本：\n",
        added.len(),
        removed
    );
    for line in added.iter().take(20) {
        out.push_str(&take_chars(line, 300));
        out.push('\n');
    }
    if added.len() > 20 {
        out.push_str(&format!("…（其余 {} 行新增省略）", added.len() - 20));
    }
    out
}

/// 重复去重追踪（单次 run 内）：内容哈希与同调用上一结果。
#[derive(Debug, Default)]
pub struct DedupTracker {
    /// 内容哈希 -> 首次出现的引用说明（如「第 2 步 execute_sql」）。
    seen_content: HashMap<u64, String>,
    /// 调用键（工具+参数）-> 上一结果原文（变化时算差异；只留最近 16 个）。
    last_by_call: Vec<(String, String)>,
}

impl DedupTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记一条已回填模型的结果内容，返回其引用标签。
    pub fn register(&mut self, label: &str, content: &str) {
        self.seen_content
            .entry(content_hash(content))
            .or_insert_with(|| label.to_string());
    }

    /// 内容此前出现过则返回首次引用标签。
    pub fn duplicate_of(&self, content: &str) -> Option<&str> {
        self.seen_content
            .get(&content_hash(content))
            .map(|s| s.as_str())
    }

    /// 取同调用的上一结果并登记本次（返回旧值）。
    pub fn swap_call_result(&mut self, call_key: &str, content: &str) -> Option<String> {
        let old = self
            .last_by_call
            .iter()
            .find(|(k, _)| k == call_key)
            .map(|(_, v)| v.clone());
        self.last_by_call.retain(|(k, _)| k != call_key);
        self.last_by_call
            .push((call_key.to_string(), content.to_string()));
        while self.last_by_call.len() > 16 {
            self.last_by_call.remove(0);
        }
        old
    }
}

/// 调用键：工具名 + 规范化参数 JSON（键序无关，serde_json Map 默认有序）。
pub fn call_key(tool: &str, args: &Value) -> String {
    format!("{tool}:{args}")
}

/// 历史消息预处理：压缩超长 tool 结果、去重重复 tool 内容、
/// 去重 user/system 里重复出现的长段落（表结构等上下文每轮重带）。
/// 返回省下的字符数。messages 为 OpenAI JSON 形态。
pub fn compact_history(messages: &mut [Value], store: &mut ResultStore) -> usize {
    let mut saved = 0usize;
    let mut seen_tool: HashMap<u64, String> = HashMap::new();
    let mut seen_paragraphs: HashSet<u64> = HashSet::new();
    for m in messages.iter_mut() {
        let role = m
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let Some(content) = m
            .get("content")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
        else {
            continue;
        };
        if role == "tool" {
            let hash = content_hash(&content);
            if let Some(first) = seen_tool.get(&hash) {
                let note = format!("（与历史中{first}的工具结果完全相同，未重复携带）");
                saved += char_count(&content).saturating_sub(char_count(&note));
                m["content"] = Value::String(note);
                continue;
            }
            let outcome = compact_tool_result("history", &content, false, store);
            seen_tool.insert(hash, "先前".to_string());
            if outcome.saved_chars > 0 {
                saved += outcome.saved_chars;
                m["content"] = Value::String(outcome.text);
            }
        } else if role == "user" || role == "system" {
            // 长段落去重：>=500 字的段落第二次出现只留一句引用
            let paragraphs: Vec<&str> = content.split("\n\n").collect();
            if paragraphs.len() < 2 {
                continue;
            }
            let mut changed = false;
            let rebuilt: Vec<String> = paragraphs
                .iter()
                .map(|p| {
                    if char_count(p) >= 500 {
                        let hash = content_hash(p);
                        if seen_paragraphs.contains(&hash) {
                            changed = true;
                            saved += char_count(p);
                            return "（同上文已注入内容，未重复携带）".to_string();
                        }
                        seen_paragraphs.insert(hash);
                    }
                    p.to_string()
                })
                .collect();
            if changed {
                m["content"] = Value::String(rebuilt.join("\n\n"));
            }
        }
    }
    saved
}


/// 省 token 三招的单次 run 状态：结果仓 + 去重追踪 + 结构索引 + 节省统计。
#[derive(Debug, Default)]
pub struct CompactState {
    pub store: ResultStore,
    dedup: DedupTracker,
    pub index: SchemaIndex,
    pub saved_chars: usize,
}

impl CompactState {
    pub fn new() -> Self {
        Self::default()
    }

    /// 工具结果回填前处理：结构索引替换全量探测 -> 重复去重 ->
    /// 同调用差异 -> 形状压缩。返回处理后文本，节省量累进 saved_chars。
    pub fn process(
        &mut self,
        tool: &str,
        args: &Value,
        step: usize,
        content: &str,
        is_error: bool,
    ) -> String {
        let mut processed = content.to_string();
        if !is_error {
            let asset_arg = args.get("asset_id").and_then(|v| v.as_str()).unwrap_or("");
            let schema_arg = args.get("schema").and_then(|v| v.as_str()).unwrap_or("");
            if tool == "list_db_objects" && !asset_arg.is_empty() {
                let added = self
                    .index
                    .ingest_metadata_tree(asset_arg, schema_arg, &processed);
                if added > 0 {
                    let summary = format!(
                        "{}\n（结构已进索引，后续用 schema_index 带 query 查表/列，不要重复全量探测）",
                        self.index.query(asset_arg, "")
                    );
                    if char_count(&summary) < char_count(&processed) {
                        self.saved_chars += char_count(&processed) - char_count(&summary);
                        processed = summary;
                    }
                }
            } else if tool == "db_table_ddl" && !asset_arg.is_empty() {
                let added = self.index.ingest_ddl(asset_arg, schema_arg, &processed);
                let table_arg = args.get("table").and_then(|v| v.as_str()).unwrap_or("");
                if added > 0 && table_arg.trim().is_empty() {
                    let summary = format!(
                        "{}\n（全部表 DDL 已进结构索引；需要某表完整 DDL 时用 db_table_ddl 带 table 单表取，或 schema_index 查紧凑结构）",
                        self.index.query(asset_arg, "")
                    );
                    if char_count(&summary) < char_count(&processed) {
                        self.saved_chars += char_count(&processed) - char_count(&summary);
                        processed = summary;
                    }
                }
            }
        }
        let original_chars = char_count(&processed);
        let key = call_key(tool, args);
        let previous = self.dedup.swap_call_result(&key, &processed);
        if original_chars > 500 {
            if let Some(first) = self.dedup.duplicate_of(&processed).map(|s| s.to_string()) {
                let note =
                    format!("（与{first}的结果完全相同，未重复携带；需要细节时参考上文）");
                self.saved_chars += original_chars.saturating_sub(char_count(&note));
                return note;
            }
            if let Some(old) = previous.filter(|old| old != &processed) {
                let ref_id = self.store.put(tool, &processed);
                let text = format!(
                    "{}{}",
                    diff_summary(&old, &processed),
                    fetch_hint(&ref_id, original_chars)
                );
                if char_count(&text) < original_chars {
                    self.saved_chars += original_chars - char_count(&text);
                    return text;
                }
            }
        }
        self.dedup
            .register(&format!("第 {step} 步 {tool}"), &processed);
        let outcome = compact_tool_result(tool, &processed, is_error, &mut self.store);
        self.saved_chars += outcome.saved_chars;
        outcome.text
    }
}

/// 省 token 内部工具定义（循环层自理，不经应用层执行器）：
/// fetch_tool_result 取回压缩前的完整结果分片；
/// schema_index 查结构索引（未探测时自动探测一次建索引）。
pub fn internal_tool_defs() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "fetch_tool_result".to_string(),
            description: "取回被压缩工具结果的完整原文分片。压缩摘要尾部会给出引用 id（如 r1）；offset 为起始字符位置，limit 为本次取回字符数（默认 8000、上限 20000）。只在摘要不够用时调用。".to_string(),
            parameters: json!({"type":"object","properties":{
                "ref_id":{"type":"string","description":"压缩摘要给出的引用 id"},
                "offset":{"type":"integer","description":"起始字符位置（可选，默认 0）"},
                "limit":{"type":"integer","description":"取回字符数（可选，默认 8000）"}
            },"required":["ref_id"],"additionalProperties":false}),
        },
        ToolDef {
            name: "schema_index".to_string(),
            description: "查连接的结构索引（紧凑表/列行）。query 为空列全部表名；带 query 按表名/列名匹配返回结构。未探测过的连接会自动探测一次建索引。查结构优先用它，不要反复 list_db_objects/db_table_ddl 全量探测。".to_string(),
            parameters: json!({"type":"object","properties":{
                "asset_id":{"type":"string","description":"连接 id（先用 list_assets 查看）"},
                "query":{"type":"string","description":"表名或列名关键词（可选）"},
                "schema":{"type":"string","description":"库/schema 名（可选）"}
            },"required":["asset_id"],"additionalProperties":false}),
        },
    ]
}

/// 估算一条 OpenAI JSON 消息的 token：文本按 estimate_tokens_text，
/// 图片分段按固定 1200/张（不按 base64 长度算），tool_calls 与
/// reasoning_content 一并计入（A06，与首轮预算同口径）。
fn estimate_json_message_tokens(m: &Value) -> u64 {
    let mut total = 4u64;
    match m.get("content") {
        Some(Value::String(text)) => total += estimate_tokens_text(text),
        Some(Value::Array(parts)) => {
            for part in parts {
                match part.get("type").and_then(|v| v.as_str()) {
                    Some("image_url") => total += 1200,
                    _ => {
                        if let Some(text) = part.get("text").and_then(|v| v.as_str()) {
                            total += estimate_tokens_text(text);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    if let Some(calls) = m.get("tool_calls") {
        total += estimate_tokens_text(&calls.to_string());
    }
    if let Some(reasoning) = m.get("reasoning_content").and_then(|v| v.as_str()) {
        total += estimate_tokens_text(reasoning);
    }
    total
}

fn estimate_json_messages_tokens(messages: &[Value]) -> u64 {
    messages.iter().map(estimate_json_message_tokens).sum()
}

const HISTORY_OMITTED_NOTE: &str = "（历史消息过长，已省略较早的工具轮次；本轮目标与最近结果保留）";

/// 工具轮历史截断（A06 真上限）：按输入 token 预算（窗口−输出预留
/// −schema）截断，不再固定字符数。保留 system、本轮目标（goal，
/// 首轮最后一条 user）与最近轮次；assistant tool_calls 与其 tool
/// 结果按原子组整组丢弃、不拆散配对。先摘要化超长 tool 结果，
/// 再丢最旧原子组，最后压 tool/reasoning 文本；仍超预算返回明确
/// 错误、不发送超限请求。
pub(crate) fn truncate_history(
    messages: &mut Vec<Value>,
    budget_tokens: u64,
    goal: Option<&Value>,
) -> Result<()> {
    if estimate_json_messages_tokens(messages) <= budget_tokens {
        return Ok(());
    }
    // 1) 工具结果摘要化：超长 tool 内容先截到约 2000 字
    for m in messages.iter_mut() {
        if m.get("role").and_then(|v| v.as_str()) == Some("tool") {
            if let Some(c) = m.get("content").and_then(|v| v.as_str()) {
                if c.chars().count() > 2000 {
                    let head: String = c.chars().take(2000).collect();
                    m["content"] = json!(format!("{head}\n（历史工具结果已摘要截断）"));
                }
            }
        }
    }
    if estimate_json_messages_tokens(messages) <= budget_tokens {
        return Ok(());
    }
    // 2) 按原子组丢最旧的未保护组（保护：system、本轮目标、最后一组）
    let is_protected = |m: &Value| {
        m.get("role").and_then(|v| v.as_str()) == Some("system")
            || goal.is_some_and(|g| g == m)
    };
    let mut dropped_any = false;
    loop {
        if estimate_json_messages_tokens(messages) <= budget_tokens {
            break;
        }
        // 划分原子组：assistant(tool_calls) + 紧随的 tool 结果为一组
        let mut groups: Vec<(usize, usize)> = Vec::new(); // [start, end)
        let mut i = 0;
        while i < messages.len() {
            let mut end = i + 1;
            if messages[i].get("tool_calls").is_some() {
                while end < messages.len()
                    && messages[end].get("role").and_then(|v| v.as_str()) == Some("tool")
                {
                    end += 1;
                }
            }
            groups.push((i, end));
            i = end;
        }
        // 最旧的、未保护、且不是最后一组的组
        let victim = groups.iter().take(groups.len().saturating_sub(1)).find(|(a, b)| {
            !messages[*a..*b].iter().any(&is_protected)
                && messages[*a].get("content").and_then(|v| v.as_str())
                    != Some(HISTORY_OMITTED_NOTE)
        });
        match victim {
            Some(&(a, b)) => {
                messages.drain(a..b);
                dropped_any = true;
            }
            None => break,
        }
    }
    if dropped_any
        && !messages
            .iter()
            .any(|m| m.get("content").and_then(|v| v.as_str()) == Some(HISTORY_OMITTED_NOTE))
    {
        // 省略说明插在 system/目标之后（计入预算，下面统一兜底）
        let pos = messages
            .iter()
            .rposition(|m| is_protected(m))
            .map(|i| i + 1)
            .unwrap_or(0);
        messages.insert(
            pos,
            json!({"role": "system", "content": HISTORY_OMITTED_NOTE}),
        );
    }
    // 3) 仍超：逐级压 tool 结果与 reasoning 文本（不动 system/目标）
    for cap_chars in [1000usize, 500, 200, 50] {
        if estimate_json_messages_tokens(messages) <= budget_tokens {
            return Ok(());
        }
        for m in messages.iter_mut() {
            if is_protected(m) {
                continue;
            }
            if m.get("role").and_then(|v| v.as_str()) == Some("tool") {
                if let Some(c) = m.get("content").and_then(|v| v.as_str()) {
                    if c.chars().count() > cap_chars {
                        let head: String = c.chars().take(cap_chars).collect();
                        m["content"] = json!(format!("{head}\n（历史工具结果已摘要截断）"));
                    }
                }
            }
            if let Some(r) = m.get("reasoning_content").and_then(|v| v.as_str()) {
                if r.chars().count() > cap_chars {
                    let head: String = r.chars().take(cap_chars).collect();
                    m["reasoning_content"] = json!(head);
                }
            }
        }
    }
    let estimated = estimate_json_messages_tokens(messages);
    if estimated > budget_tokens {
        return Err(AiError::Invalid(format!(
            "输入超过上下文预算：保留系统提示、本轮目标与最近工具结果后仍约 {estimated} token，预算 {budget_tokens}。请调大上下文窗口、减小 max_tokens，或拆小任务"
        )));
    }
    Ok(())
}
#[cfg(test)]
mod tests;
