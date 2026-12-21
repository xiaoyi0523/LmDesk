//! SSH04 多文件日志追踪、SSH06 终端录制、SSH07 脚本库。
//! 纯逻辑与命令构建；执行由命令层经 SSH 下发，录制文件落本机目录。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::server_admin::shell_quote;
use crate::{RemoteError, Result};

fn invalid(msg: impl Into<String>) -> RemoteError {
    RemoteError::InvalidParams(msg.into())
}

// ---------- SSH04 多文件日志追踪 ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LogLine {
    pub host: String,
    pub file: String,
    pub text: String,
    /// error/warn/info：错误高亮依据。
    pub level: String,
    /// 轮转/断线续读时标记的缺失段说明（非空表示本行前有缺口）。
    #[serde(default)]
    pub gap_before: String,
}

pub fn log_level(text: &str) -> &'static str {
    let upper = text.to_ascii_uppercase();
    if ["ERROR", "FATAL", "PANIC", "EXCEPTION", "CRITICAL"]
        .iter()
        .any(|k| upper.contains(k))
    {
        "error"
    } else if upper.contains("WARN") {
        "warn"
    } else {
        "info"
    }
}

/// 多文件追踪命令：`tail -F`（跟随轮转）+ 每行文件名前缀由 tail 自带 `==> file <==` 头。
/// 首次取尾部 lines 行；续读用 offset 字节数（tail -c +N），文件变小（轮转）时
/// tail -F 自动重开并输出新文件头，解析层据此标记缺失段。
pub fn log_tail_command(files: &[String], lines: u32) -> Result<String> {
    if files.is_empty() || files.len() > 16 {
        return Err(invalid("日志文件需 1-16 个"));
    }
    for f in files {
        if f.trim().is_empty() || f.contains('\n') || f.starts_with('-') {
            return Err(invalid(format!("日志路径无效: {f:?}")));
        }
    }
    let lines = lines.clamp(1, 5000);
    let quoted: Vec<String> = files.iter().map(|f| shell_quote(f)).collect();
    Ok(format!("tail -n {lines} -F -- {} 2>&1", quoted.join(" ")))
}

/// 按字节偏移续读单个文件（断线重连）：先 stat 大小，偏移大于大小说明已轮转，
/// 输出 LM_ROTATED 标记后从头读尾部，避免把新文件内容当续读拼错。
pub fn log_resume_command(file: &str, offset: u64, lines: u32) -> Result<String> {
    if file.trim().is_empty() || file.contains('\n') || file.starts_with('-') {
        return Err(invalid(format!("日志路径无效: {file:?}")));
    }
    let q = shell_quote(file);
    let lines = lines.clamp(1, 5000);
    Ok(format!(
        "size=$(stat -c %s -- {q} 2>/dev/null || echo 0); echo \"LM_SIZE:$size\"; \
if [ \"$size\" -lt {offset} ]; then echo LM_ROTATED; tail -n {lines} -- {q} 2>&1; \
else tail -c +{} -- {q} 2>&1; fi; echo \"LM_END_SIZE:$(stat -c %s -- {q} 2>/dev/null || echo 0)\"",
        offset + 1
    ))
}

/// 解析 tail 多文件输出（`==> path <==` 分段头）为带来源的行。
pub fn parse_log_tail(host: &str, output: &str, default_file: &str) -> Vec<LogLine> {
    let mut out = Vec::new();
    let mut cur = default_file.to_string();
    let mut gap = String::new();
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("==> ").and_then(|r| r.strip_suffix(" <==")) {
            // tail -F 轮转时打印 "tail: 'x' has been replaced..." 后再出文件头
            cur = rest.trim().to_string();
            continue;
        }
        if line.contains("has been replaced") || line.contains("file truncated") {
            gap = "文件已轮转/截断，此前内容可能缺失".into();
            continue;
        }
        if line == "LM_ROTATED" {
            gap = "断线期间文件已轮转，中间段缺失，以下为新文件尾部".into();
            continue;
        }
        if line.starts_with("LM_SIZE:") || line.starts_with("LM_END_SIZE:") {
            continue;
        }
        out.push(LogLine {
            host: host.to_string(),
            file: cur.clone(),
            level: log_level(line).to_string(),
            text: line.to_string(),
            gap_before: std::mem::take(&mut gap),
        });
    }
    out
}

/// 跨主机/文件过滤 + 关键词前后文：命中行保留 context 行上下文（去重保序）。
pub fn filter_log_lines(
    lines: &[LogLine],
    keyword: &str,
    only_errors: bool,
    context: usize,
) -> Vec<LogLine> {
    let kw = keyword.trim().to_ascii_lowercase();
    if kw.is_empty() && !only_errors {
        return lines.to_vec();
    }
    let hit: Vec<bool> = lines
        .iter()
        .map(|l| {
            (!only_errors || l.level == "error")
                && (kw.is_empty() || l.text.to_ascii_lowercase().contains(&kw))
        })
        .collect();
    let mut keep = vec![false; lines.len()];
    for (i, h) in hit.iter().enumerate() {
        if *h {
            let lo = i.saturating_sub(context);
            let hi = (i + context + 1).min(lines.len());
            for k in keep.iter_mut().take(hi).skip(lo) {
                *k = true;
            }
        }
    }
    lines
        .iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(l, _)| l.clone())
        .collect()
}

// ---------- SSH06 终端录制（asciicast v2） ----------

/// 敏感输入保护：录制落盘前脱敏常见密钥形态（password=/token/Bearer/私钥头）。
pub fn redact_sensitive(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for token in text.split_inclusive(|c: char| c.is_whitespace()) {
        let lower = token.to_ascii_lowercase();
        let sensitive_key = ["password=", "passwd=", "token=", "secret=", "api_key=", "apikey="]
            .iter()
            .any(|k| lower.contains(k));
        if sensitive_key {
            if let Some(eq) = token.find('=') {
                out.push_str(&token[..=eq]);
                out.push_str("***");
                if token.ends_with(|c: char| c.is_whitespace()) {
                    out.push(token.chars().last().unwrap());
                }
                continue;
            }
        }
        out.push_str(token);
    }
    // Bearer xxx 与私钥块
    let out = out.replace("BEGIN OPENSSH PRIVATE KEY", "BEGIN *** PRIVATE KEY");
    let mut result = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(pos) = rest.to_ascii_lowercase().find("bearer ") {
        result.push_str(&rest[..pos + 7]);
        let after = &rest[pos + 7..];
        let end = after.find(char::is_whitespace).unwrap_or(after.len());
        result.push_str("***");
        rest = &after[end..];
    }
    result.push_str(rest);
    result
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecordingMeta {
    pub id: String,
    pub title: String,
    pub started_at: i64,
    pub cols: u32,
    pub rows: u32,
    pub events: usize,
    pub bytes: u64,
}

/// 录制器：事件 (相对秒, "o"/"i", 数据)；输入事件默认不记录（敏感保护），
/// 显式开启才记且仍脱敏。导出 asciicast v2（.cast），可被 asciinema 回放。
pub struct TerminalRecorder {
    pub title: String,
    pub cols: u32,
    pub rows: u32,
    pub record_input: bool,
    started: std::time::Instant,
    started_at: i64,
    events: Vec<(f64, String, String)>,
}

impl TerminalRecorder {
    pub fn new(title: &str, cols: u32, rows: u32, record_input: bool) -> Self {
        Self {
            title: title.to_string(),
            cols: cols.max(1),
            rows: rows.max(1),
            record_input,
            started: std::time::Instant::now(),
            started_at: chrono::Utc::now().timestamp(),
            events: Vec::new(),
        }
    }

    pub fn record_output(&mut self, data: &str) {
        self.events.push((
            self.started.elapsed().as_secs_f64(),
            "o".into(),
            redact_sensitive(data),
        ));
    }

    pub fn record_input(&mut self, data: &str) {
        if !self.record_input {
            return; // 默认不录输入，防密码落盘
        }
        self.events.push((
            self.started.elapsed().as_secs_f64(),
            "i".into(),
            redact_sensitive(data),
        ));
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    pub fn to_asciicast(&self) -> String {
        let header = serde_json::json!({
            "version": 2, "width": self.cols, "height": self.rows,
            "timestamp": self.started_at, "title": self.title,
            "env": {"TERM": "xterm-256color"},
        });
        let mut out = header.to_string();
        out.push('\n');
        for (t, kind, data) in &self.events {
            out.push_str(&serde_json::json!([t, kind, data]).to_string());
            out.push('\n');
        }
        out
    }

    /// 保存到目录（文件名含时间戳与标题清洗），返回路径。
    pub fn save(&self, dir: &Path) -> Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let safe: String = self
            .title
            .chars()
            .map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
            .collect();
        let path = dir.join(format!("{}-{}.cast", self.started_at, safe.trim_matches('_')));
        std::fs::write(&path, self.to_asciicast())?;
        Ok(path)
    }
}

/// 解析 .cast 并搜索关键词，返回 (相对秒, 行文本)。
pub fn search_recording(cast_text: &str, keyword: &str) -> Vec<(f64, String)> {
    let kw = keyword.trim().to_ascii_lowercase();
    let mut out = Vec::new();
    for line in cast_text.lines().skip(1) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let (Some(t), Some(data)) = (v[0].as_f64(), v[2].as_str()) else { continue };
        if kw.is_empty() || data.to_ascii_lowercase().contains(&kw) {
            out.push((t, data.to_string()));
        }
    }
    out
}

/// 保留期限清理：删除目录中早于 retention_days 的 .cast，返回删除数。
pub fn cleanup_recordings(dir: &Path, retention_days: u32) -> Result<usize> {
    if retention_days == 0 {
        return Err(invalid("保留天数不能为 0（如需全删请手动清理）"));
    }
    let cutoff = std::time::SystemTime::now()
        - std::time::Duration::from_secs(retention_days as u64 * 86400);
    let mut removed = 0;
    if !dir.exists() {
        return Ok(0);
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "cast") {
            if let Ok(meta) = entry.metadata() {
                if meta.modified().map(|m| m < cutoff).unwrap_or(false) {
                    std::fs::remove_file(&path)?;
                    removed += 1;
                }
            }
        }
    }
    Ok(removed)
}

pub fn list_recordings(dir: &Path) -> Result<Vec<RecordingMeta>> {
    let mut out = Vec::new();
    if !dir.exists() {
        return Ok(out);
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "cast") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut lines = text.lines();
        let header: serde_json::Value = lines
            .next()
            .and_then(|l| serde_json::from_str(l).ok())
            .unwrap_or(serde_json::Value::Null);
        out.push(RecordingMeta {
            id: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            title: header["title"].as_str().unwrap_or("").to_string(),
            started_at: header["timestamp"].as_i64().unwrap_or(0),
            cols: header["width"].as_u64().unwrap_or(0) as u32,
            rows: header["height"].as_u64().unwrap_or(0) as u32,
            events: lines.count(),
            bytes: entry.metadata().map(|m| m.len()).unwrap_or(0),
        });
    }
    out.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    Ok(out)
}

// ---------- SSH07 脚本库 ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ScriptParam {
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub default: String,
    #[serde(default)]
    pub required: bool,
    /// 敏感参数（密码等）：预览与历史中脱敏。
    #[serde(default)]
    pub secret: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ScriptEntry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub content: String,
    /// 版本号：每次保存内容变化 +1，旧版进 history。
    pub version: u32,
    #[serde(default)]
    pub params: Vec<ScriptParam>,
    #[serde(default)]
    pub history: Vec<ScriptVersion>,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ScriptVersion {
    pub version: u32,
    pub content: String,
    pub saved_at: i64,
}

/// 脚本库（JSON 文件持久化）：分类、版本、参数。
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ScriptLibrary {
    pub scripts: Vec<ScriptEntry>,
}

impl ScriptLibrary {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        serde_json::from_str(&text).map_err(|e| invalid(format!("脚本库文件损坏: {e}")))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// 新增或更新：内容变化时旧版入 history、version+1（保留最近 20 版）。
    pub fn upsert(&mut self, mut entry: ScriptEntry) -> Result<ScriptEntry> {
        if entry.name.trim().is_empty() || entry.content.trim().is_empty() {
            return Err(invalid("脚本名称与内容不能为空"));
        }
        for p in &entry.params {
            if p.name.is_empty()
                || !p.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                || p.name.chars().next().is_some_and(|c| c.is_ascii_digit())
            {
                return Err(invalid(format!("参数名无效（字母/数字/下划线且不以数字开头）: {}", p.name)));
            }
        }
        let now = chrono::Utc::now().timestamp();
        if entry.id.is_empty() {
            entry.id = format!("script-{now}-{}", self.scripts.len() + 1);
        }
        if let Some(existing) = self.scripts.iter_mut().find(|s| s.id == entry.id) {
            if existing.content != entry.content {
                existing.history.push(ScriptVersion {
                    version: existing.version,
                    content: existing.content.clone(),
                    saved_at: existing.updated_at,
                });
                if existing.history.len() > 20 {
                    existing.history.drain(..existing.history.len() - 20);
                }
                existing.version += 1;
            }
            existing.name = entry.name;
            existing.category = entry.category;
            existing.content = entry.content;
            existing.params = entry.params;
            existing.updated_at = now;
            return Ok(existing.clone());
        }
        entry.version = 1;
        entry.updated_at = now;
        self.scripts.push(entry.clone());
        Ok(entry)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.scripts.len();
        self.scripts.retain(|s| s.id != id);
        self.scripts.len() != before
    }

    pub fn categories(&self) -> Vec<String> {
        let mut cats: Vec<String> = self.scripts.iter().map(|s| s.category.clone()).collect();
        cats.sort();
        cats.dedup();
        cats
    }
}

/// 渲染脚本参数：`{{name}}` 占位替换（shell 转义后注入，防参数注入命令）。
/// 缺必填参数报错；未声明占位原样保留并在返回中提示。
pub fn render_script(
    entry: &ScriptEntry,
    values: &BTreeMap<String, String>,
) -> Result<(String, Vec<String>)> {
    let mut rendered = entry.content.clone();
    for p in &entry.params {
        let value = values
            .get(&p.name)
            .cloned()
            .unwrap_or_else(|| p.default.clone());
        if p.required && value.trim().is_empty() {
            return Err(invalid(format!("缺少必填参数: {}", if p.label.is_empty() { &p.name } else { &p.label })));
        }
        rendered = rendered.replace(&format!("{{{{{}}}}}", p.name), &shell_quote(&value));
    }
    let mut warnings = Vec::new();
    let mut rest = rendered.as_str();
    while let Some(start) = rest.find("{{") {
        if let Some(end) = rest[start..].find("}}") {
            warnings.push(format!("未声明的占位符 {} 未替换", &rest[start..start + end + 2]));
            rest = &rest[start + end + 2..];
        } else {
            break;
        }
    }
    Ok((rendered, warnings))
}

/// 目标预览（执行前展示）：主机清单 + 渲染后脚本（敏感参数脱敏）。
pub fn script_preview(
    entry: &ScriptEntry,
    values: &BTreeMap<String, String>,
    targets: &[String],
) -> Result<serde_json::Value> {
    if targets.is_empty() {
        return Err(invalid("未选择执行目标主机"));
    }
    let (rendered, warnings) = render_script(entry, values)?;
    let mut preview = rendered.clone();
    for p in &entry.params {
        if p.secret {
            if let Some(v) = values.get(&p.name).filter(|v| !v.is_empty()) {
                preview = preview.replace(&shell_quote(v), "'***'");
            }
        }
    }
    Ok(serde_json::json!({
        "script": entry.name, "version": entry.version, "category": entry.category,
        "targets": targets, "rendered_preview": preview, "warnings": warnings,
    }))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BatchRunResult {
    pub host: String,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    /// skipped：因失败停止策略未执行。
    pub status: String,
}

/// 分批执行计划：按 batch_size 切分；stop_on_failure 时某批出现失败后后续批次跳过。
/// 实际执行由命令层逐批调用并回填结果，本函数只做切分与跳过判定（可单测）。
pub fn batch_plan(targets: &[String], batch_size: usize) -> Vec<Vec<String>> {
    let size = batch_size.max(1);
    targets.chunks(size).map(|c| c.to_vec()).collect()
}

pub fn should_stop_batch(results: &[BatchRunResult], stop_on_failure: bool) -> bool {
    stop_on_failure
        && results
            .iter()
            .any(|r| r.status == "failed" || r.exit_code.is_some_and(|c| c != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_parse_filter_context_gap() {
        let out = "==> /var/log/app.log <==\nINFO start\nERROR boom\nINFO after\ntail: '/var/log/app.log' has been replaced;  following end of new file\n==> /var/log/app.log <==\nINFO new";
        let lines = parse_log_tail("web1", out, "");
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[1].level, "error");
        assert_eq!(lines[1].file, "/var/log/app.log");
        assert!(!lines[3].gap_before.is_empty());
        let filtered = filter_log_lines(&lines, "boom", false, 1);
        assert_eq!(filtered.len(), 3);
        let errors = filter_log_lines(&lines, "", true, 0);
        assert_eq!(errors.len(), 1);
        assert!(log_tail_command(&["/var/log/a.log".into()], 100).unwrap().contains("tail -n 100 -F"));
        assert!(log_tail_command(&["-rf".into()], 10).is_err());
        let resume = log_resume_command("/var/log/a.log", 5000, 100).unwrap();
        assert!(resume.contains("LM_ROTATED") && resume.contains("tail -c +5001"));
    }

    #[test]
    fn recording_redacts_and_searches() {
        assert_eq!(redact_sensitive("login password=hunter2 ok"), "login password=*** ok");
        assert!(redact_sensitive("Authorization: Bearer abc123").contains("Bearer ***"));
        let mut rec = TerminalRecorder::new("web1 部署", 80, 24, false);
        rec.record_input("secret-password\n");
        rec.record_output("hello token=xyz\nworld\n");
        assert_eq!(rec.event_count(), 1); // 输入默认不录
        let cast = rec.to_asciicast();
        assert!(cast.contains("\"version\":2"));
        assert!(!cast.contains("xyz"));
        let hits = search_recording(&cast, "world");
        assert_eq!(hits.len(), 1);
        let dir = std::env::temp_dir().join(format!("lm-rec-test-{}", std::process::id()));
        let path = rec.save(&dir).unwrap();
        assert!(path.exists());
        let list = list_recordings(&dir).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(cleanup_recordings(&dir, 3650).unwrap(), 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn script_library_versions_params_batch() {
        let mut lib = ScriptLibrary::default();
        let entry = lib
            .upsert(ScriptEntry {
                name: "重启服务".into(),
                category: "运维".into(),
                content: "systemctl restart {{svc}}".into(),
                params: vec![ScriptParam {
                    name: "svc".into(),
                    required: true,
                    ..Default::default()
                }],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(entry.version, 1);
        let mut updated = entry.clone();
        updated.content = "systemctl restart {{svc}} && systemctl status {{svc}}".into();
        let entry2 = lib.upsert(updated).unwrap();
        assert_eq!(entry2.version, 2);
        assert_eq!(entry2.history.len(), 1);
        assert_eq!(lib.categories(), vec!["运维"]);
        let mut values = BTreeMap::new();
        values.insert("svc".to_string(), "nginx; rm -rf /".to_string());
        let (rendered, _) = render_script(&entry2, &values).unwrap();
        assert!(rendered.contains("'nginx; rm -rf /'")); // 参数被转义，不能注入
        assert!(render_script(&entry2, &BTreeMap::new()).is_err()); // 缺必填
        let preview = script_preview(&entry2, &values, &["web1".into()]).unwrap();
        assert_eq!(preview["targets"][0], "web1");
        let plan = batch_plan(&["a".into(), "b".into(), "c".into()], 2);
        assert_eq!(plan.len(), 2);
        let failed = vec![BatchRunResult {
            host: "a".into(),
            exit_code: Some(1),
            status: "failed".into(),
            ..Default::default()
        }];
        assert!(should_stop_batch(&failed, true));
        assert!(!should_stop_batch(&failed, false));
    }
}
