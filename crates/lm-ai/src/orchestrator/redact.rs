//! 出站脱敏与预览（路线 5.7）：秘密/PII 在离开本机前统一掩掉。
//! data_scope 的证据级裁剪见 diagnosis::evidence_outbound_text；
//! 本模块只负责文本级脱敏、截断与预览标注。

use serde::{Deserialize, Serialize};


#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RedactionHit {
    pub kind: String,
    pub count: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OutboundPreview {
    /// 实际将发给模型/外部的脱敏文本（截断后）。
    pub text: String,
    pub original_bytes: usize,
    pub sent_bytes: usize,
    pub truncated: bool,
    pub redactions: Vec<RedactionHit>,
    /// summary|evidence|full
    pub data_scope: String,
    /// 目的地说明（模型 id 或 rule=不外发）。
    pub destination: String,
}

const OUTBOUND_MAX_BYTES: usize = 32 * 1024;

/// 出站脱敏（全量手写扫描，无 regex 依赖）。覆盖此前可绕过的形态：
/// JSON 引号键值 `{"password":"x"}`、`password = x`（空格分隔）、
/// `Bearer <JWT>`、裸 JWT、`phone:138...`、`ip:port`、AKIA/ASIA、
/// PEM 私钥块、sk-/ghp_/xox/AIza 等令牌前缀、邮箱、手机号（含
/// 3-4-4 分隔）、URL 内嵌账号密码。返回 (脱敏文本, 命中统计)。
/// 秘密引用本身永不进出站文本由调用方保证；本函数是最后一道防线。
pub fn redact_outbound(text: &str) -> (String, Vec<RedactionHit>) {
    let mut hits: Vec<RedactionHit> = Vec::new();
    let mut current = text.to_string();
    for (kind, pass) in [
        ("pem", mask_pem as fn(&str) -> (String, usize)),
        ("bearer_token", mask_bearer),
        ("jwt", mask_jwt),
        ("aws_key", mask_aws_key),
        ("api_token", mask_api_token),
        ("url_userinfo", mask_url_userinfo_all),
        ("email", mask_email_all),
        ("phone", mask_phone_all),
        ("ipv4", mask_ipv4_all),
    ] {
        let (next, n) = pass(&current);
        bump_hit(&mut hits, kind, n);
        current = next;
    }
    // 键值对最后跑：Bearer/JWT 已先掩掉，`authorization: Bearer x`
    // 这里只会再掩掉 Bearer 字样，不会漏掉令牌本体。
    let (next, kv_hits) = mask_kv_secrets(&current);
    for hit in kv_hits {
        bump_hit(&mut hits, &hit.kind, hit.count);
    }
    (next, hits)
}

fn bump_hit(hits: &mut Vec<RedactionHit>, kind: &str, n: usize) {
    if n == 0 {
        return;
    }
    if let Some(h) = hits.iter_mut().find(|h| h.kind == kind) {
        h.count += n;
    } else {
        hits.push(RedactionHit {
            kind: kind.to_string(),
            count: n,
        });
    }
}

/// 把一组不重叠的字节区间替换为 ***。区间均落在 ASCII 字符边界上。
fn apply_spans(text: &str, mut spans: Vec<(usize, usize)>) -> (String, usize) {
    if spans.is_empty() {
        return (text.to_string(), 0);
    }
    spans.sort();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut count = 0usize;
    for (start, end) in spans {
        if start < cursor || end <= start || end > text.len() {
            continue;
        }
        out.push_str(&text[cursor..start]);
        out.push_str("***");
        cursor = end;
        count += 1;
    }
    out.push_str(&text[cursor..]);
    (out, count)
}

fn prev_char(text: &str, byte_idx: usize) -> Option<char> {
    text[..byte_idx].chars().next_back()
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// PEM 私钥块整段掩掉；缺 END 时掩到文本末尾（截断的私钥也不外发）。
fn mask_pem(text: &str) -> (String, usize) {
    let mut spans = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = text[search_from..].find("-----BEGIN") {
        let start = search_from + rel;
        let header_end = match text[start + 10..].find("-----") {
            Some(off) => start + 10 + off + 5,
            None => break,
        };
        if !text[start..header_end].contains("PRIVATE KEY") {
            search_from = header_end;
            continue;
        }
        let end = match text[header_end..].find("-----END") {
            Some(rel_end) => {
                let end_start = header_end + rel_end;
                match text[end_start + 8..].find("-----") {
                    Some(off) => end_start + 8 + off + 5,
                    None => text.len(),
                }
            }
            None => text.len(),
        };
        spans.push((start, end));
        search_from = end;
        if end >= text.len() {
            break;
        }
    }
    apply_spans(text, spans)
}

/// `Bearer <token>` / `Bearer:<token>`：掩令牌本体，保留 Bearer 字样。
fn mask_bearer(text: &str) -> (String, usize) {
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find("bearer") {
        let start = search_from + rel;
        let after = start + 6;
        search_from = after;
        if prev_char(text, start).is_some_and(is_word_char) {
            continue;
        }
        let mut i = after;
        if i < bytes.len() && bytes[i] == b':' {
            i += 1;
        }
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i == after {
            continue; // bearer 后无分隔符，不是令牌形态
        }
        let token_start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric()
                || matches!(bytes[i], b'.' | b'_' | b'-' | b'+' | b'/' | b'=' | b'~'))
        {
            i += 1;
        }
        if i - token_start >= 8 {
            spans.push((token_start, i));
            search_from = i;
        }
    }
    apply_spans(text, spans)
}

/// 裸 JWT：eyJ 开头三段 base64url。
fn mask_jwt(text: &str) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = text[search_from..].find("eyJ") {
        let start = search_from + rel;
        search_from = start + 3;
        if prev_char(text, start).is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            continue;
        }
        let mut i = start;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b'.'))
        {
            i += 1;
        }
        let mut end = i;
        while end > start && bytes[end - 1] == b'.' {
            end -= 1;
        }
        let parts: Vec<&str> = text[start..end].split('.').collect();
        if parts.len() == 3 && parts.iter().all(|p| p.len() >= 4) {
            spans.push((start, end));
            search_from = end;
        }
    }
    apply_spans(text, spans)
}

/// AWS Access Key ID：AKIA/ASIA + 16 位大写字母数字。
fn mask_aws_key(text: &str) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    for prefix in ["AKIA", "ASIA"] {
        let mut search_from = 0usize;
        while let Some(rel) = text[search_from..].find(prefix) {
            let start = search_from + rel;
            search_from = start + 4;
            let end = start + 20;
            if end > bytes.len() {
                continue;
            }
            if prev_char(text, start).is_some_and(is_word_char) {
                continue;
            }
            if bytes[start + 4..end]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && !bytes.get(end).is_some_and(|b| b.is_ascii_alphanumeric())
            {
                spans.push((start, end));
                search_from = end;
            }
        }
    }
    apply_spans(text, spans)
}

/// 常见 API 令牌前缀：sk-/ghp_/github_pat_/xox*-/AIza/glpat-。
fn mask_api_token(text: &str) -> (String, usize) {
    const PREFIXES: &[(&str, usize)] = &[
        ("sk-", 16),
        ("ghp_", 20),
        ("gho_", 20),
        ("ghu_", 20),
        ("ghs_", 20),
        ("ghr_", 20),
        ("github_pat_", 20),
        ("xoxb-", 10),
        ("xoxp-", 10),
        ("xoxa-", 10),
        ("xoxr-", 10),
        ("xoxs-", 10),
        ("AIza", 20),
        ("glpat-", 16),
    ];
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    for (prefix, min_tail) in PREFIXES {
        let mut search_from = 0usize;
        while let Some(rel) = text[search_from..].find(prefix) {
            let start = search_from + rel;
            search_from = start + prefix.len();
            if prev_char(text, start).is_some_and(is_word_char) {
                continue;
            }
            let mut i = start + prefix.len();
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-'))
            {
                i += 1;
            }
            if i - (start + prefix.len()) >= *min_tail {
                spans.push((start, i));
                search_from = i;
            }
        }
    }
    apply_spans(text, spans)
}

/// URL 内嵌账号密码：scheme://user:pass@host -> scheme://***@host。
fn mask_url_userinfo_all(text: &str) -> (String, usize) {
    let mut spans = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = text[search_from..].find("://") {
        let authority_start = search_from + rel + 3;
        search_from = authority_start;
        let rest = &text[authority_start..];
        let authority_len = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#'))
            .unwrap_or(rest.len());
        let authority = &rest[..authority_len];
        if let Some(at) = authority.rfind('@') {
            if at > 0 {
                spans.push((authority_start, authority_start + at));
                search_from = authority_start + at;
            }
        }
    }
    apply_spans(text, spans)
}

fn mask_email_all(text: &str) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    for (idx, b) in bytes.iter().enumerate() {
        if *b != b'@' {
            continue;
        }
        let mut start = idx;
        while start > 0 {
            let c = bytes[start - 1];
            if c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'%' | b'+' | b'-') {
                start -= 1;
            } else {
                break;
            }
        }
        let mut end = idx + 1;
        while end < bytes.len() {
            let c = bytes[end];
            if c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-') {
                end += 1;
            } else {
                break;
            }
        }
        while end > idx + 1 && bytes[end - 1] == b'.' {
            end -= 1;
        }
        if start == idx || end <= idx + 1 {
            continue;
        }
        let domain = &text[idx + 1..end];
        let valid = domain.contains('.')
            && !domain.starts_with('.')
            && !domain.starts_with('-')
            && domain
                .rsplit('.')
                .next()
                .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()));
        if valid {
            spans.push((start, end));
        }
    }
    apply_spans(text, spans)
}

/// 中国大陆手机号：11 位连续，或 3-4-4 以 -/空格分隔。
fn mask_phone_all(text: &str) -> (String, usize) {
    let bytes = text.as_bytes();
    let digit = |i: usize| bytes.get(i).is_some_and(|b| b.is_ascii_digit());
    let mut spans = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let starts = bytes[i] == b'1'
            && bytes.get(i + 1).is_some_and(|b| (b'3'..=b'9').contains(b))
            && !digit(i.wrapping_sub(1));
        if starts {
            // 11 位连续
            if (0..11).all(|k| digit(i + k)) && !digit(i + 11) {
                spans.push((i, i + 11));
                i += 11;
                continue;
            }
            // 3-4-4 分隔
            let sep = bytes.get(i + 3).copied();
            if matches!(sep, Some(b'-') | Some(b' '))
                && bytes.get(i + 8) == sep.as_ref()
                && (0..3).all(|k| digit(i + k))
                && (4..8).all(|k| digit(i + k))
                && (9..13).all(|k| digit(i + k))
                && !digit(i + 13)
            {
                spans.push((i, i + 13));
                i += 13;
                continue;
            }
        }
        i += 1;
    }
    apply_spans(text, spans)
}

/// IPv4 与 IPv4:port 整段掩掉（此前 ip:port 可绕过）。
fn mask_ipv4_all(text: &str) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit()
            || (i > 0 && (bytes[i - 1].is_ascii_digit() || bytes[i - 1] == b'.'))
        {
            i += 1;
            continue;
        }
        let mut pos = i;
        let mut groups = 0usize;
        let mut valid = true;
        while groups < 4 {
            let group_start = pos;
            let mut value: u32 = 0;
            while pos < bytes.len() && bytes[pos].is_ascii_digit() && pos - group_start < 3 {
                value = value * 10 + u32::from(bytes[pos] - b'0');
                pos += 1;
            }
            if pos == group_start || value > 255 {
                valid = false;
                break;
            }
            groups += 1;
            if groups < 4 {
                if bytes.get(pos) == Some(&b'.') {
                    pos += 1;
                } else {
                    valid = false;
                    break;
                }
            }
        }
        // 后跟 .数字 是五段版本号之类，不当 IP 掩
        if valid
            && bytes.get(pos) == Some(&b'.')
            && bytes.get(pos + 1).is_some_and(|b| b.is_ascii_digit())
        {
            valid = false;
        }
        if valid && groups == 4 {
            let mut end = pos;
            // ip:port 一并掩掉
            if bytes.get(end) == Some(&b':')
                && bytes.get(end + 1).is_some_and(|b| b.is_ascii_digit())
            {
                let mut p = end + 1;
                while p < bytes.len() && bytes[p].is_ascii_digit() && p - end <= 5 {
                    p += 1;
                }
                end = p;
            }
            spans.push((i, end));
            i = end;
        } else {
            i += 1;
        }
    }
    apply_spans(text, spans)
}

const SECRET_KEYS: &[&str] = &[
    "password", "passwd", "pwd", "passphrase", "secret", "client_secret",
    "secret_key", "access_key", "private_key", "api_key", "apikey",
    "api-key", "access_token", "refresh_token", "auth_token", "token",
    "authorization", "credential", "credentials", "session_key",
    "session", "cookie", "auth", "密码", "密钥", "令牌", "私钥",
];
const PHONE_KEYS: &[&str] = &["phone", "mobile", "telephone", "tel", "手机号", "电话"];

/// 键值对脱敏：认 `key=value`、`key: value`、`key = value`、
/// JSON `"key":"value"` / `'key': 'value'`、中文键 `密码：x`。
/// 键后紧跟字母/下划线（如 token_count）不算命中，避免误伤指标名。
fn mask_kv_secrets(text: &str) -> (String, Vec<RedactionHit>) {
    let lower = text.to_ascii_lowercase();
    let mut spans: Vec<(usize, usize, &'static str)> = Vec::new();
    for (keys, kind) in [(SECRET_KEYS, "secret"), (PHONE_KEYS, "phone")] {
        for key in keys {
            let haystack: &str = if key.is_ascii() { &lower } else { text };
            let mut search_from = 0usize;
            while let Some(rel) = haystack[search_from..].find(key) {
                let start = search_from + rel;
                let after_key = start + key.len();
                search_from = after_key;
                if prev_char(text, start).is_some_and(is_word_char) {
                    continue;
                }
                if let Some((value_start, value_end)) = kv_value_span(text, key, after_key) {
                    let value = &text[value_start..value_end];
                    if value.is_empty() || value == "***" {
                        continue;
                    }
                    if kind == "phone"
                        && value.chars().filter(|c| c.is_ascii_digit()).count() < 7
                    {
                        continue;
                    }
                    spans.push((value_start, value_end, kind));
                    search_from = value_end;
                }
            }
        }
    }
    spans.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut kept: Vec<(usize, usize)> = Vec::new();
    let mut hits: Vec<RedactionHit> = Vec::new();
    let mut cursor = 0usize;
    for (start, end, kind) in spans {
        if start < cursor {
            continue;
        }
        cursor = end;
        kept.push((start, end));
        bump_hit(&mut hits, kind, 1);
    }
    let (out, _) = apply_spans(text, kept);
    (out, hits)
}

/// 从键结束处解析分隔符与值区间；值可带引号（掩引号内内容）。
fn kv_value_span(text: &str, key: &str, after_key: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut i = after_key;
    // 键的闭合引号（JSON "password"）
    if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
        i += 1;
    } else if text[i..].chars().next().is_some_and(is_word_char) {
        return None; // token_count / password_policy 等更长标识符
    }
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    // 分隔符 = 或 :（含全角 ：，UTF-8 三字节）
    if i < bytes.len() && (bytes[i] == b'=' || bytes[i] == b':') {
        i += 1;
    } else if text[i..].starts_with('：') {
        i += '：'.len_utf8();
    } else {
        return None;
    }
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    if bytes[i] == b'"' || bytes[i] == b'\'' {
        let quote = bytes[i];
        let value_start = i + 1;
        let mut j = value_start;
        while j < bytes.len() && bytes[j] != quote && bytes[j] != b'\n' {
            j += 1;
        }
        return Some((value_start, j));
    }
    if bytes[i] == b'{' || bytes[i] == b'[' {
        return None; // 复合值不整段掩，内部键值会各自命中
    }
    let value_start = i;
    // 密码类值可能含空格（passphrase），无引号时掩到行尾，宁可多掩
    // 同行后续文本也不漏后半截密码；结构化分隔符处停下保住 JSON 形态。
    let to_line_end = matches!(key, "password" | "passwd" | "passphrase" | "密码");
    let mut j = i;
    while j < bytes.len() {
        let c = text[j..].chars().next()?;
        if c == '\n' || matches!(c, ',' | ';' | '}' | ']' | '。' | '，' | '；') {
            break;
        }
        if !to_line_end && (c.is_whitespace() || matches!(c, ')' | '）')) {
            break;
        }
        j += c.len_utf8();
    }
    let mut end = j;
    while end > value_start && text[..end].chars().next_back().is_some_and(|c| c.is_whitespace()) {
        end -= text[..end].chars().next_back().unwrap().len_utf8();
    }
    Some((value_start, end))
}

/// 生成出站预览：对「已按 data_scope 裁剪好」的文本做脱敏 + 字节
/// 上限截断（按字符边界），前端发送前展示。证据文本的 scope 裁剪
/// 由 diagnosis::evidence_outbound_text 负责，本函数如实标注 scope。
pub fn outbound_preview(text: &str, data_scope: &str, destination: &str) -> OutboundPreview {
    let (redacted, redactions) = redact_outbound(text);
    let mut sent = redacted;
    let mut truncated = false;
    if sent.len() > OUTBOUND_MAX_BYTES {
        let mut cut = OUTBOUND_MAX_BYTES;
        while cut > 0 && !sent.is_char_boundary(cut) {
            cut -= 1;
        }
        sent.truncate(cut);
        sent.push_str("\n…（已截断）");
        truncated = true;
    }
    OutboundPreview {
        sent_bytes: sent.len(),
        text: sent,
        original_bytes: text.len(),
        truncated,
        redactions,
        data_scope: data_scope.to_string(),
        destination: destination.to_string(),
    }
}


/// 任意原始文本的 scope 预览（预览命令用）：summary 只保留标题级
/// （首个非空行），evidence/full 原样进入脱敏截断；未知 scope 按
/// 最严的 summary 处理并如实标注。证据列表的 scope 裁剪走
/// diagnosis::evidence_outbound_text + outbound_preview，不经此函数。
pub fn scoped_outbound_preview(
    text: &str,
    data_scope: &str,
    destination: &str,
) -> OutboundPreview {
    match data_scope {
        "evidence" | "full" => outbound_preview(text, data_scope, destination),
        _ => {
            let title_line = text
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("");
            let mut preview = outbound_preview(title_line, "summary", destination);
            preview.original_bytes = text.len();
            preview
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked(text: &str, needle: &str) {
        let (redacted, hits) = redact_outbound(text);
        assert!(!redacted.contains(needle), "{text} -> {redacted}");
        assert!(!hits.is_empty(), "{text} 应有脱敏命中");
    }

    #[test]
    fn redaction_bypass_forms() {
        // JSON 引号键值
        masked(r#"{"password":"hunter2","user":"root"}"#, "hunter2");
        masked(r#"{'api_key': 'abc123secret'}"#, "abc123secret");
        // 空格分隔
        masked("password = hunter2", "hunter2");
        masked("password: hunter2 rest", "hunter2");
        masked("密码：hunter2", "hunter2");
        // passphrase 含空格掩到行尾
        masked("password = my secret phrase\nnext line", "secret phrase");
        // Bearer JWT 与裸 JWT
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        masked(&format!("Authorization: Bearer {jwt}"), jwt);
        masked(&format!("token is {jwt} ok"), jwt);
        masked(&format!("Bearer:{jwt}"), jwt);
        // phone:138...
        masked("phone:13800138000", "13800138000");
        masked("联系电话 138-0013-8000 请回拨", "138-0013-8000");
        // ip:port
        masked("connect 192.168.1.10:3306 failed", "192.168.1.10");
        masked("connect 192.168.1.10:3306 failed", ":3306");
        // AKIA / ASIA
        masked("aws key AKIAIOSFODNN7EXAMPLE end", "AKIAIOSFODNN7EXAMPLE");
        masked("ASIAIOSFODNN7EXAMPLE", "ASIAIOSFODNN7EXAMPLE");
        // PEM 私钥块
        masked(
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEAsecret\n-----END RSA PRIVATE KEY-----\nafter",
            "MIIEowIBAAKCAQEAsecret",
        );
        masked("-----BEGIN PRIVATE KEY-----\ntruncatedsecret", "truncatedsecret");
        // 令牌前缀与 URL userinfo、邮箱
        masked("key sk-1234567890abcdefghij end", "sk-1234567890abcdefghij");
        masked("mysql://root:s3cret@db.internal:3306/app", "s3cret");
        masked("mail admin@example.com please", "admin@example.com");
    }

    #[test]
    fn redaction_keeps_benign_text() {
        // 指标名不误伤：token_count / password_policy 不是键值对秘密
        let (redacted, _) = redact_outbound("token_count=42 password_policy=strong version 1.2.3");
        assert!(redacted.contains("token_count=42"), "{redacted}");
        assert!(redacted.contains("password_policy=strong"), "{redacted}");
        assert!(redacted.contains("1.2.3"), "{redacted}");
        // 五段版本号不当 IP
        let (redacted, _) = redact_outbound("build 1.2.3.4.5 ok");
        assert!(redacted.contains("1.2.3.4.5"), "{redacted}");
        // 公钥证书不掩（非私钥）
        let (redacted, _) = redact_outbound("-----BEGIN CERTIFICATE-----\nMIIBpublic\n-----END CERTIFICATE-----");
        assert!(redacted.contains("MIIBpublic"), "{redacted}");
    }

    #[test]
    fn scoped_preview_summary_title_only() {
        let text = "标题行 password=hunter2\n详情行 secret=abc\n第三行";
        let preview = scoped_outbound_preview(text, "summary", "m1");
        assert_eq!(preview.data_scope, "summary");
        assert!(preview.text.contains("标题行"), "{}", preview.text);
        assert!(!preview.text.contains("详情行"), "{}", preview.text);
        assert!(!preview.text.contains("hunter2"), "{}", preview.text);
        let preview = scoped_outbound_preview(text, "evidence", "m1");
        assert!(preview.text.contains("详情行"), "{}", preview.text);
        assert!(!preview.text.contains("abc"), "{}", preview.text);
        // 未知 scope 按 summary
        let preview = scoped_outbound_preview(text, "whatever", "m1");
        assert_eq!(preview.data_scope, "summary");
        assert!(!preview.text.contains("详情行"), "{}", preview.text);
    }
}
