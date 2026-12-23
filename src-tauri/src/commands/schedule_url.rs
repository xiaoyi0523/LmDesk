//! URL 动作（从 schedule 拆出，单文件 ≤1000 行）：SSRF 校验、
//! 重定向逐跳复检、断言、R10 失败分类与幂等键头。
use crate::*;
use lm_core::schedule_logic as sl;
use serde_json::{json, Value};
use std::collections::HashMap as StdHashMap;

pub(crate) async fn url_action<R: tauri::Runtime>(_ctx: &Ctx<R>, step: &Value, target: &Value, cfg: &Value)
    -> ActionOut {
    let url = { let u1 = s(cfg, "url");
        if u1.is_empty() { s(target, "host") } else { u1 } };
    if url.is_empty() { return Err(ActionFailure::pre_dispatch("执行 URL 须填 url")); }
    let method = { let m = s(cfg, "method");
        if m.is_empty() { "GET".into() } else { m.to_uppercase() } };
    let allow_private = b(cfg, "allow_private");
    let max_redirects = u(cfg, "max_redirects", 5).min(20) as usize;
    let timeout = std::time::Duration::from_secs( u(cfg, "timeout_secs", 30).clamp(1, 600));
    let client = reqwest::Client::builder().timeout(timeout) .redirect(reqwest::redirect::Policy::none())
        .build().map_err(|e| ActionFailure::pre_dispatch(friendly(e)))?;
    let mut current = url.clone();
    // query 参数拼接
    if let Some(q) = cfg.get("query").and_then(|x| x.as_object()) {
        let pairs: Vec<String> = q.iter().map(|(k, val)| format!( "{}={}", k, val.as_str().map(str::to_string)
                .unwrap_or_else(|| val.to_string()))).collect();
        if !pairs.is_empty() { current.push(if current.contains('?') { '&' } else { '?' });
            current.push_str(&pairs.join("&")); } }
    let mut redirects = 0usize; loop {
        // SSRF：每跳都校验（含 DNS 解析结果），内网默认拦截
        match lm_ai::local_web::fetch_url_risk_resolved(&current) {
            lm_ai::local_web::FetchRisk::Block(reason) =>
                return Err(ActionFailure::no_effect(reason)),
            lm_ai::local_web::FetchRisk::Private(reason) if !allow_private => {
                return Err(ActionFailure::no_effect(format!("URL 为内网地址已拦截（{reason}），\
                    需显式勾选 allow_private"))); }
            _ => {} }
        let mut req = client.request( reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|_| ActionFailure::pre_dispatch(format!("HTTP 方法无效：{method}")))?, &current);
        // 幂等键显式开启才带，同一步重试复用同一键供服务端去重
        let idem_header = { let h = s(cfg, "idempotency_key_header");
            if !h.is_empty() { h } else if b(cfg, "send_idempotency_key") {
                "Idempotency-Key".into() } else { String::new() } };
        let idem_key = s(target, "_idempotency_key");
        if !idem_header.is_empty() && !idem_key.is_empty() {
            req = req.header(idem_header, idem_key); }
        if let Some(headers) = cfg.get("headers").and_then(|x| x.as_object()) {
            for (k, val) in headers {
                if let Some(val) = val.as_str() { req = req.header(k, val); } } }
        if let Some(token) = cfg.get("bearer_token").and_then(|x| x.as_str()) .filter(|t| !t.is_empty()) {
            req = req.header("authorization", format!("Bearer {token}")); }
        if let (Some(user), Some(pass)) = ( cfg.get("basic_user").and_then(|x| x.as_str()),
            cfg.get("basic_password").and_then(|x| x.as_str())) { req = req.basic_auth(user, Some(pass)); }
        if let Some(body) = cfg.get("body") {
            if let Some(text) = body.as_str() {
                if !text.is_empty() { req = req.body(text.to_string()); } } else {
                req = req.header("content-type", "application/json") .body(body.to_string()); } }
        // 建连失败没送达可重试；已发出后断开/超时是否生效未知
        let resp = req.send().await.map_err(|e| {
            let connect = e.is_connect();
            let msg = format!("URL 请求失败：{}", friendly(e));
            if connect { ActionFailure::pre_dispatch(msg) }
            else { ActionFailure::unknown(msg) } })?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            if let Some(loc) = resp.headers().get("location") .and_then(|h| h.to_str().ok()) { redirects += 1;
                if redirects > max_redirects {
                    return Err(ActionFailure::unknown(
                        format!("重定向超过上限 {max_redirects} 次"))); }
                current = if loc.starts_with("http") { loc.to_string() }
                    else {
                        let base = current.split('/').take(3) .collect::<Vec<_>>().join("/");
                        format!("{base}{}", if loc.starts_with('/') { loc.to_string() } else { format!("/{loc}") }) };
                continue; } }
        let mut headers = StdHashMap::new();
        for (k, val) in resp.headers() {
            if let Ok(val) = val.to_str() { headers.insert(k.as_str().to_ascii_lowercase(), val.to_string()); } }
        let text = resp.text().await
            .map_err(|e| ActionFailure::unknown(friendly(e)))?;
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
