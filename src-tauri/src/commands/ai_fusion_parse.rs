//! AI 融合诊断的模型输出解析：容错提取 JSON 并归一字段。
//! 推理模型 reasoning 与正文共用 max_tokens，正文可能为空、
//! 截断或带围栏散文；这里尽量救回，救不回才由调用方重试/兜底。

use super::ai::new_local_id;
use super::ai_fusion::now_ms;
use lm_ai::orchestrator::*;
use serde_json::json;

/// 诊断 JSON 本身就长（summary+facts+hypotheses+recommendations），
/// 推理模型（DeepSeek flash 等）的 reasoning 还与正文共用
/// max_tokens：轻档 1024 实测会被推理吃光、正文为空或 JSON 截断，
/// 表现为「模型未返回 JSON」。诊断调用输出下限抬到 4096，
/// 解析失败再以 8192 + 精简指令重试一次（见 ai_fusion_diagnose）。
pub(crate) const DIAGNOSIS_MIN_OUTPUT_TOKENS: u32 = 4096;
pub(crate) const DIAGNOSIS_RETRY_OUTPUT_TOKENS: u32 = 8192;
pub(crate) const DIAGNOSIS_MIN_TIMEOUT_MS: u64 = 90_000;

/// 去掉 JSON 里字符串外的尾随逗号（`,}` / `,]`），模型常见小毛病。
fn strip_trailing_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut in_str = false;
    let mut escape = false;
    for (i, c) in chars.iter().enumerate() {
        if in_str {
            out.push(*c);
            if escape {
                escape = false;
            } else if *c == '\\' {
                escape = true;
            } else if *c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                out.push(*c);
            }
            ',' => {
                let next = chars[i + 1..].iter().find(|n| !n.is_whitespace());
                if !matches!(next, Some('}') | Some(']')) {
                    out.push(*c);
                }
            }
            _ => out.push(*c),
        }
    }
    out
}

/// 从 `start` 的 `{` 起扫描平衡的 JSON 对象；截断（栈未清空）时
/// 返回修复版：补齐未闭合字符串、去掉尾部逗号/冒号、按栈序补
/// `]`/`}`。返回可尝试解析的候选串（原样 + 去尾随逗号版）。
fn json_object_candidates(text: &str, start: usize) -> Vec<String> {
    let mut stack: Vec<char> = Vec::new();
    let mut in_str = false;
    let mut escape = false;
    let mut end = None;
    for (i, c) in text[start..].char_indices() {
        if in_str {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' | '[' => stack.push(c),
            '}' | ']' => {
                stack.pop();
                if stack.is_empty() {
                    end = Some(start + i + c.len_utf8());
                    break;
                }
            }
            _ => {}
        }
    }
    let raw = match end {
        Some(e) => text[start..e].to_string(),
        None => {
            // 截断修复：正文被 max_tokens 切断时尽量救回已写完的部分
            let mut repaired = text[start..].trim_end().to_string();
            if in_str {
                if repaired.ends_with('\\') {
                    repaired.pop();
                }
                repaired.push('"');
            }
            while repaired.ends_with([',', ':']) {
                repaired.pop();
                repaired = repaired.trim_end().to_string();
            }
            for open in stack.iter().rev() {
                repaired.push(if *open == '{' { '}' } else { ']' });
            }
            repaired
        }
    };
    let cleaned = strip_trailing_commas(&raw);
    if cleaned == raw {
        vec![raw]
    } else {
        vec![raw, cleaned]
    }
}

/// 从模型正文里提取诊断 JSON 对象：容忍代码围栏、前后散文、
/// 散文里先出现的花括号、尾随逗号与截断。优先取带诊断字段的
/// 对象，实在没有才退回第一个能解析的对象。
fn extract_json_object(text: &str) -> Option<serde_json::Value> {
    const KNOWN: [&str; 6] = [
        "summary",
        "facts",
        "hypotheses",
        "recommendations",
        "missing_evidence",
        "severity",
    ];
    let mut first_object = None;
    for (start, c) in text.char_indices() {
        if c != '{' {
            continue;
        }
        for candidate in json_object_candidates(text, start) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&candidate) {
                if value.is_object() {
                    if KNOWN.iter().any(|k| value.get(k).is_some()) {
                        return Some(value);
                    }
                    if first_object.is_none() {
                        first_object = Some(value);
                    }
                }
            }
        }
    }
    first_object
}

/// evidence_ids 容错：数组 / 单个字符串 / 别名字段都收。
fn normalize_evidence_ids(item: &mut serde_json::Value) {
    let Some(obj) = item.as_object_mut() else {
        return;
    };
    let raw = obj
        .remove("evidence_ids")
        .or_else(|| obj.remove("evidence_id"))
        .or_else(|| obj.remove("refs"))
        .or_else(|| obj.remove("sources"));
    let ids: Vec<serde_json::Value> = match raw {
        Some(serde_json::Value::Array(arr)) => arr
            .into_iter()
            .filter_map(|v| match v {
                serde_json::Value::String(s) => Some(serde_json::Value::String(s)),
                serde_json::Value::Number(n) => Some(serde_json::Value::String(n.to_string())),
                _ => None,
            })
            .collect(),
        Some(serde_json::Value::String(s)) => s
            .split([',', '，', ' '])
            .filter(|p| !p.trim().is_empty())
            .map(|p| serde_json::Value::String(p.trim().to_string()))
            .collect(),
        _ => Vec::new(),
    };
    obj.insert("evidence_ids".into(), serde_json::Value::Array(ids));
}

/// 列表字段容错：条目是纯字符串、文本字段用别名、单对象而非
/// 数组时都归一成结构体数组，免得一条格式偏差整表被丢弃
/// （旧版 from_value 失败即整表清空，清洗后零事实降级）。
fn normalize_items(
    value: &serde_json::Value,
    text_key: &str,
    text_aliases: &[&str],
) -> serde_json::Value {
    let items: Vec<serde_json::Value> = match value {
        serde_json::Value::Array(arr) => arr.clone(),
        serde_json::Value::Object(_) | serde_json::Value::String(_) => vec![value.clone()],
        _ => Vec::new(),
    };
    let normalized = items
        .into_iter()
        .map(|item| {
            let mut item = match item {
                serde_json::Value::String(s) => json!({ text_key: s }),
                other => other,
            };
            if let Some(obj) = item.as_object_mut() {
                if !obj.contains_key(text_key) {
                    for alias in text_aliases {
                        if let Some(v) = obj.remove(*alias) {
                            obj.insert(text_key.to_string(), v);
                            break;
                        }
                    }
                }
            }
            normalize_evidence_ids(&mut item);
            item
        })
        .collect();
    serde_json::Value::Array(normalized)
}

fn normalize_missing(value: &serde_json::Value) -> Vec<String> {
    let items: Vec<serde_json::Value> = match value {
        serde_json::Value::Array(arr) => arr.clone(),
        serde_json::Value::String(_) => vec![value.clone()],
        _ => Vec::new(),
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            serde_json::Value::String(s) => Some(s),
            serde_json::Value::Object(obj) => ["text", "title", "description", "item"]
                .iter()
                .find_map(|k| obj.get(*k).and_then(|v| v.as_str()).map(str::to_string)),
            _ => None,
        })
        .collect()
}

fn normalize_severity(value: &serde_json::Value) -> RiskLevel {
    let raw = match value {
        serde_json::Value::String(s) => s.trim().to_ascii_lowercase(),
        serde_json::Value::Number(n) => n.to_string(),
        _ => return RiskLevel::Low,
    };
    if raw.contains("critical") || raw.contains("严重") || raw.contains("危急") || raw == "4" {
        RiskLevel::Critical
    } else if raw.contains("high") || raw.contains("高") || raw == "3" {
        RiskLevel::High
    } else if raw.contains("medium") || raw.contains("moderate") || raw.contains("中") || raw == "2"
    {
        RiskLevel::Medium
    } else {
        RiskLevel::parse(&raw)
    }
}

pub(crate) fn parse_model_diagnosis(
    text: &str,
    ctx: &ContextEnvelope,
    evidence: &[Evidence],
    collected_missing: &[String],
    model_id: &str,
) -> Result<Diagnosis, String> {
    if text.trim().is_empty() {
        return Err("模型正文为空（推理可能占满输出上限）".to_string());
    }
    let value = extract_json_object(text).ok_or("模型未返回 JSON")?;
    let facts: Vec<Fact> =
        serde_json::from_value(normalize_items(&value["facts"], "text", &["fact", "content", "description"]))
            .unwrap_or_default();
    let mut hypotheses: Vec<Hypothesis> = serde_json::from_value(normalize_items(
        &value["hypotheses"],
        "text",
        &["hypothesis", "content", "description"],
    ))
    .unwrap_or_default();
    // verification 别名在归一后补（normalize_items 只处理主文本字段）
    if let Some(arr) = value["hypotheses"].as_array() {
        for (hyp, raw) in hypotheses.iter_mut().zip(arr.iter()) {
            if hyp.verification.trim().is_empty() {
                hyp.verification = ["verify", "check", "validation"]
                    .iter()
                    .find_map(|k| raw.get(k).and_then(|v| v.as_str()))
                    .unwrap_or("")
                    .to_string();
            }
        }
    }
    let mut recommendations: Vec<Recommendation> = serde_json::from_value(normalize_items(
        &value["recommendations"],
        "title",
        &["name", "action", "text"],
    ))
    .unwrap_or_default();
    if let Some(arr) = value["recommendations"].as_array() {
        for (rec, raw) in recommendations.iter_mut().zip(arr.iter()) {
            if rec.rationale.trim().is_empty() {
                rec.rationale = ["reason", "detail", "description"]
                    .iter()
                    .find_map(|k| raw.get(k).and_then(|v| v.as_str()))
                    .unwrap_or("")
                    .to_string();
            }
            if let Some(risk) = raw.get("risk") {
                rec.risk = normalize_severity(risk);
            }
        }
    }
    for (i, rec) in recommendations.iter_mut().enumerate() {
        if rec.id.trim().is_empty() {
            rec.id = format!("rec-model-{}", i + 1);
        }
    }
    let summary = ["summary", "conclusion", "overview", "diagnosis"]
        .iter()
        .find_map(|k| value[*k].as_str())
        .unwrap_or("")
        .to_string();
    let diag = Diagnosis {
        id: new_local_id("diag"),
        context_id: ctx.context_id.clone(),
        summary,
        facts,
        hypotheses,
        recommendations,
        missing_evidence: normalize_missing(&value["missing_evidence"]),
        severity: normalize_severity(&value["severity"]),
        generated_by: "model".to_string(),
        model_id: model_id.to_string(),
        created_at_ms: now_ms(),
    };
    // 清洗：假设编造引用剥离、事实只许 usable 证据、无引用建议丢弃、
    // missing 与采集层合并防隐瞒、零事实纯 summary 判不可用降级规则
    let (diag, _report) = clean_model_diagnosis(diag, evidence, collected_missing)?;
    Ok(diag)
}

