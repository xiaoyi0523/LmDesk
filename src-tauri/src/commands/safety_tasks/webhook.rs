use super::*;


// ---------- Webhook（22：持久化配置/HMAC/重试/脱敏/SSRF） ----------
pub(super) fn hmac_sha256_hex(secret: &str, body: &str) -> String {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .expect("hmac key any length");
    mac.update(body.as_bytes());
    mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
}
pub(crate) async fn webhook_notify(state: &AppState, payload: &serde_json::Value)
    -> Result<serde_json::Value, String> {
    let config = with_store_state(state, |s| s.guard_state_get("webhook_config")
        .map_err(friendly))?;
    let Some(config) = config else {
        return Ok(serde_json::json!({ "skipped": true, "reason": "未配置 Webhook" }));
    };
    let cfg = config.value;
    if cfg.get("url").and_then(|v| v.as_str()).unwrap_or("").trim().is_empty() {
        return Ok(serde_json::json!({ "skipped": true, "reason": "Webhook 地址为空" }));
    }
    webhook_send_inner(state, &cfg, payload).await
}
pub(super) async fn webhook_send_inner(state: &AppState, cfg: &serde_json::Value,
    payload: &serde_json::Value) -> Result<serde_json::Value, String> {
    let url = cfg.get("url").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let allow_private = cfg.get("allow_private").and_then(|v| v.as_bool())
        .unwrap_or(false);
    match lm_ai::local_web::fetch_url_risk(&url) {
        lm_ai::local_web::FetchRisk::Block(reason) => return Err(reason),
        lm_ai::local_web::FetchRisk::Private(_) if !allow_private => {
            return Err("Webhook 地址为内网，需在配置中显式允许内网后发送".into());
        }
        _ => {}
    }
    let secret = cfg.get("secret").and_then(|v| v.as_str()).unwrap_or("");
    let body = lm_core::guard::redact_str(&payload.to_string());
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build().map_err(friendly)?;
    let mut last_err = String::new();
    for attempt in 1..=3u32 {
        let mut req = client.post(&url)
            .header("content-type", "application/json")
            .body(body.clone());
        if !secret.is_empty() {
            req = req.header("x-lmdesk-signature",
                format!("sha256={}", hmac_sha256_hex(secret, &body)));
        }
        if let Some(headers) = cfg.get("headers").and_then(|v| v.as_object()) {
            for (k, v) in headers {
                if let Some(v) = v.as_str() { req = req.header(k, v); }
            }
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                audit_event(state, "alert", "webhook_send",
                    lm_core::AuditResult::Completed, &url,
                    &format!("Webhook 发送成功（第 {attempt} 次尝试）"));
                return Ok(serde_json::json!({ "ok": true, "attempts": attempt,
                    "status": resp.status().as_u16() }));
            }
            Ok(resp) => last_err = format!("HTTP {}", resp.status()),
            Err(e) => last_err = friendly(e),
        }
        if attempt < 3 {
            tokio::time::sleep(std::time::Duration::from_secs(
                u64::from(attempt) * 2)).await;
        }
    }
    audit_event(state, "alert", "webhook_send",
        lm_core::AuditResult::Failed, &url,
        &format!("Webhook 发送失败（重试 3 次）：{last_err}"));
    Err(format!("Webhook 发送失败（已重试 3 次）：{last_err}"))
}
