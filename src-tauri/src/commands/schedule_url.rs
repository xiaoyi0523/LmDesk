//! URL 动作（从 schedule 拆出，单文件 ≤1000 行）：SSRF 校验、
//! 重定向逐跳复检、断言、R10 失败分类与幂等键头。
//! S18：跨源重定向去认证头、query 百分号编码、响应体限大小。
use crate::*;
use lm_core::schedule_logic as sl;
use serde_json::{json, Value};
use std::collections::HashMap as StdHashMap;

/// RFC3986 unreserved 之外一律百分号编码（空格 %20，不用 +）。
pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}
/// 把 query 对象编码拼接（键值都编码，值非字符串用 JSON 文本）。
pub(crate) fn append_query(url: &str, query: &serde_json::Map<String, Value>) -> String {
    if query.is_empty() { return url.to_string(); }
    let pairs: Vec<String> = query.iter().map(|(k, val)| format!(
        "{}={}", percent_encode(k),
        percent_encode(val.as_str().unwrap_or(&val.to_string())))).collect();
    format!("{}{}{}", url, if url.contains('?') { "&" } else { "?" }, pairs.join("&"))
}
/// origin = scheme://host:port（默认端口归一），解析失败 None。
pub(crate) fn origin_of(url: &str) -> Option<String> {
    let u = reqwest::Url::parse(url).ok()?;
    let host = u.host_str()?;
    let port = u.port_or_known_default()?;
    Some(format!("{}://{}:{}", u.scheme(), host.to_lowercase(), port))
}
/// 跨源重定向必须剥离的敏感头（认证/cookie/API key）。
pub(crate) fn is_sensitive_header(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(),
        "authorization" | "cookie" | "proxy-authorization"
        | "x-api-key" | "api-key" | "x-auth-token" | "idempotency-key")
}
/// 相对/绝对重定向解析（用 Url::join，不手工拼路径）。
pub(crate) fn resolve_redirect(current: &str, location: &str) -> Option<String> {
    reqwest::Url::parse(current).ok()?.join(location).ok()
        .map(|u| u.to_string())
}

pub(crate) async fn url_action<R: tauri::Runtime>(_ctx: &Ctx<R>, step: &Value, target: &Value, cfg: &Value)
    -> ActionOut {
    let url = { let u1 = s(cfg, "url");
        if u1.is_empty() { s(target, "host") } else { u1 } };
    if url.is_empty() { return Err(ActionFailure::pre_dispatch("执行 URL 须填 url")); }
    let mut method = { let m = s(cfg, "method");
        if m.is_empty() { "GET".into() } else { m.to_uppercase() } };
    let allow_private = b(cfg, "allow_private");
    let max_redirects = u(cfg, "max_redirects", 5).min(20) as usize;
    // S18 响应体上限：默认 1MiB，可配 1KiB..16MiB，流式读取超限即停
    let max_body = u(cfg, "max_response_bytes", 1024 * 1024)
        .clamp(1024, 16 * 1024 * 1024) as usize;
    let timeout = std::time::Duration::from_secs( u(cfg, "timeout_secs", 30).clamp(1, 600));
    let client = reqwest::Client::builder().timeout(timeout) .redirect(reqwest::redirect::Policy::none())
        .build().map_err(|e| ActionFailure::pre_dispatch(friendly(e)))?;
    let mut current = url.clone();
    if let Some(q) = cfg.get("query").and_then(|x| x.as_object()) {
        current = append_query(&current, q);
    }
    let first_origin = origin_of(&current);
    let mut send_body = true;
    let mut redirects = 0usize; loop {
        // SSRF：每跳都校验（含 DNS 解析结果），内网默认拦截
        match lm_ai::local_web::fetch_url_risk_resolved(&current) {
            lm_ai::local_web::FetchRisk::Block(reason) =>
                return Err(ActionFailure::no_effect(reason)),
            lm_ai::local_web::FetchRisk::Private(reason) if !allow_private => {
                return Err(ActionFailure::no_effect(format!("URL 为内网地址已拦截（{reason}），\
                    需显式勾选 allow_private"))); }
            _ => {} }
        // S18：与首跳不同源则剥离全部认证类头（含幂等键）
        let cross_origin = origin_of(&current) != first_origin;
        let mut req = client.request( reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|_| ActionFailure::pre_dispatch(format!("HTTP 方法无效：{method}")))?, &current);
        // 幂等键显式开启才带，同一步重试复用同一键供服务端去重
        let idem_header = { let h = s(cfg, "idempotency_key_header");
            if !h.is_empty() { h } else if b(cfg, "send_idempotency_key") {
                "Idempotency-Key".into() } else { String::new() } };
        let idem_key = s(target, "_idempotency_key");
        if !cross_origin && !idem_header.is_empty() && !idem_key.is_empty() {
            req = req.header(idem_header, idem_key); }
        if let Some(headers) = cfg.get("headers").and_then(|x| x.as_object()) {
            for (k, val) in headers {
                if cross_origin && is_sensitive_header(k) { continue; }
                if let Some(val) = val.as_str() { req = req.header(k, val); } } }
        if !cross_origin {
            if let Some(token) = cfg.get("bearer_token").and_then(|x| x.as_str()) .filter(|t| !t.is_empty()) {
                req = req.header("authorization", format!("Bearer {token}")); }
            if let (Some(user), Some(pass)) = ( cfg.get("basic_user").and_then(|x| x.as_str()),
                cfg.get("basic_password").and_then(|x| x.as_str())) { req = req.basic_auth(user, Some(pass)); }
        }
        if send_body {
            if let Some(body) = cfg.get("body") {
                if let Some(text) = body.as_str() {
                    if !text.is_empty() { req = req.body(text.to_string()); } } else {
                    req = req.header("content-type", "application/json") .body(body.to_string()); } }
        }
        // 建连失败没送达可重试；已发出后断开/超时是否生效未知
        let mut resp = req.send().await.map_err(|e| {
            let connect = e.is_connect();
            let msg = format!("URL 请求失败：{}", friendly(e));
            if connect { ActionFailure::pre_dispatch(msg) }
            else { ActionFailure::unknown(msg) } })?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            if let Some(loc) = resp.headers().get("location") .and_then(|h| h.to_str().ok()) {
                let loc = loc.to_string();
                redirects += 1;
                if redirects > max_redirects {
                    return Err(ActionFailure::unknown(
                        format!("重定向超过上限 {max_redirects} 次"))); }
                current = resolve_redirect(&current, &loc)
                    .ok_or_else(|| ActionFailure::unknown(
                        format!("重定向地址无效：{loc}")))?;
                // 303 语义：改 GET 且不带 body
                if status == 303 { method = "GET".into(); send_body = false; }
                continue; } }
        let mut headers = StdHashMap::new();
        for (k, val) in resp.headers() {
            if let Ok(val) = val.to_str() { headers.insert(k.as_str().to_ascii_lowercase(), val.to_string()); } }
        // S18：流式限读，超上限立即停（不全量进内存）
        if let Some(len) = resp.content_length() {
            if len > max_body as u64 {
                let msg = format!("响应体 {len} 字节超过上限 {max_body}，已停止读取");
                return Err(if matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS") {
                    ActionFailure::no_effect(msg)
                } else { ActionFailure::unknown(msg) });
            }
        }
        let mut buf: Vec<u8> = Vec::new();
        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    if buf.len() + chunk.len() > max_body {
                        let msg = format!("响应体超过上限 {max_body} 字节，已停止读取");
                        return Err(if matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS") {
                            ActionFailure::no_effect(msg)
                        } else { ActionFailure::unknown(msg) });
                    }
                    buf.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(e) => return Err(ActionFailure::unknown(friendly(e))),
            }
        }
        let text = String::from_utf8_lossy(&buf).into_owned();
        let fails = sl::url_assertions(cfg, status, &text);
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let out = format!("{method} {url} -> {status}（重定向 {redirects} 次）\n{}", trunc(&text, 4096));
        if !fails.is_empty() {
            let msg = format!("URL 断言失败：{}\n{out}", fails.join("；"));
            // 4xx 明确拒绝未生效；5xx/断言不符可能已生效
            return Err(if (400..500).contains(&status) {
                ActionFailure::no_effect(msg)
            } else { ActionFailure::unknown(msg) }); }
        return Ok((out, extract_from(step, &text, &parsed, &headers))); } }
