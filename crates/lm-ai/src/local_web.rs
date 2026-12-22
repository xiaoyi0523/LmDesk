//! 本机网络工具（webSearch / webfetch，只读）。
//!
//! webSearch 走 DuckDuckGo Lite HTML 结果页解析（无密钥）；
//! 被限流/验证码挡住时如实报错，不编造结果。webfetch 抓网页转
//! 纯文本；云元数据地址（169.254.169.254 等）硬拦截防 SSRF 偷凭证，
//! 其余内网地址放行（运维场景查内网文档是正当用途）。

use std::time::Duration;

use serde_json::{json, Value};

use crate::agent::ToolOutcome;
use crate::local_files::{arg_str, arg_u64};

const FETCH_CAP_BYTES: usize = 2_000_000;
const FETCH_CAP_CHARS: usize = 100_000;

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Mozilla/5.0 (compatible; LmDesk/0.1)")
        .build()
        .map_err(|e| format!("构建 HTTP 客户端失败：{e}"))
}
fn pinned_client(host: &str, addr: std::net::SocketAddr) -> Result<reqwest::Client, String> {
    // 锁定已校验 IP 防 DNS rebinding；SNI/Host 仍按原主机名（5）
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .resolve(host, addr)
        .user_agent("Mozilla/5.0 (compatible; LmDesk/0.1)")
        .build()
        .map_err(|e| format!("构建 HTTP 客户端失败：{e}"))
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(value) = u8::from_str_radix(hex, 16) {
                    out.push(value);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// HTML 实体解码（常用子集）。
pub fn decode_entities(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}

/// HTML 转纯文本：去 script/style/标签，块级标签转换行，折叠空行。
pub fn html_to_text(html: &str) -> String {
    let mut cleaned = String::with_capacity(html.len());
    let lower = html.to_ascii_lowercase();
    let mut rest = html;
    let mut rest_lower = lower.as_str();
    loop {
        let script_at = rest_lower.find("<script");
        let style_at = rest_lower.find("<style");
        let (at, close) = match (script_at, style_at) {
            (Some(a), Some(b)) if a <= b => (a, "</script>"),
            (Some(a), None) => (a, "</script>"),
            (_, Some(b)) => (b, "</style>"),
            (None, None) => break,
        };
        cleaned.push_str(&rest[..at]);
        match rest_lower[at..].find(close) {
            Some(end) => {
                let skip = at + end + close.len();
                rest = &rest[skip..];
                rest_lower = &rest_lower[skip..];
            }
            None => {
                rest = "";
                break;
            }
        }
    }
    cleaned.push_str(rest);

    let mut out = String::new();
    let mut in_tag = false;
    let mut tag = String::new();
    for ch in cleaned.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' => {
                in_tag = false;
                let name = tag
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(
                    name.as_str(),
                    "p" | "div" | "br" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5"
                        | "h6" | "section" | "article" | "header" | "footer" | "table"
                ) {
                    out.push('\n');
                }
            }
            _ => {
                if in_tag {
                    tag.push(ch);
                } else {
                    out.push(ch);
                }
            }
        }
    }
    let decoded = decode_entities(&out);
    let mut lines: Vec<String> = Vec::new();
    for line in decoded.lines() {
        let trimmed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !trimmed.is_empty() {
            lines.push(trimmed);
        }
    }
    lines.join("\n")
}

fn extract_title(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    if let Some(start) = lower.find("<title") {
        if let Some(open_end) = lower[start..].find('>') {
            let from = start + open_end + 1;
            if let Some(end) = lower[from..].find("</title>") {
                return decode_entities(html[from..from + end].trim());
            }
        }
    }
    String::new()
}

/// 解析 DuckDuckGo Lite 结果页：result-link 锚点 + result-snippet。
pub fn parse_ddg_lite(html: &str, count: usize) -> Vec<Value> {
    let mut results = Vec::new();
    let mut rest = html;
    while results.len() < count {
        let Some(at) = rest.find("result-link") else {
            break;
        };
        let segment = &rest[at..];
        // href 在 class 之前或之后都可能，往回找最近的 href=
        let before = &rest[..at];
        let href = before
            .rfind("href=\"")
            .and_then(|h| {
                let tail = &before[h + 6..];
                tail.find('"').map(|end| tail[..end].to_string())
            })
            .or_else(|| {
                segment.find("href=\"").and_then(|h| {
                    let tail = &segment[h + 6..];
                    tail.find('"').map(|end| tail[..end].to_string())
                })
            })
            .unwrap_or_default();
        let title = segment
            .find('>')
            .and_then(|open| {
                let tail = &segment[open + 1..];
                tail.find("</a>").map(|end| {
                    decode_entities(&html_to_text(&tail[..end]))
                })
            })
            .unwrap_or_default();
        // DDG 跳转链接 //duckduckgo.com/l/?uddg=<编码后真实地址>
        let url = if let Some(pos) = href.find("uddg=") {
            let encoded = href[pos + 5..].split('&').next().unwrap_or("");
            percent_decode(encoded)
        } else if href.starts_with("//") {
            format!("https:{href}")
        } else {
            href
        };
        let snippet = segment
            .find("result-snippet")
            .and_then(|s| {
                let tail = &segment[s..];
                tail.find('>').and_then(|open| {
                    let inner = &tail[open + 1..];
                    inner
                        .find("</td>")
                        .or_else(|| inner.find("</div>"))
                        .map(|end| decode_entities(&html_to_text(&inner[..end])))
                })
            })
            .unwrap_or_default();
        if !url.is_empty() && !title.is_empty() {
            results.push(json!({"title": title, "url": url, "snippet": snippet}));
        }
        rest = &segment[segment.len().min(10)..];
        if rest.is_empty() {
            break;
        }
    }
    results
}

pub async fn web_search(args: &Value) -> Result<ToolOutcome, String> {
    let query = arg_str(args, "query").trim();
    if query.is_empty() {
        return Err("webSearch 缺少 query".to_string());
    }
    let count = arg_u64(args, "count").unwrap_or(8).clamp(1, 20) as usize;
    let url = format!(
        "https://lite.duckduckgo.com/lite/?q={}",
        percent_encode(query)
    );
    let resp = http_client()?
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("联网搜索请求失败：{e}"))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| format!("读取搜索结果失败：{e}"))?;
    if !status.is_success() {
        return Err(format!(
            "联网搜索被拒绝（HTTP {}），可能被限流，稍后再试或换关键词",
            status.as_u16()
        ));
    }
    let results = parse_ddg_lite(&body, count);
    if results.is_empty() {
        return Err(
            "联网搜索没有返回结果（可能被验证码/限流拦截，或关键词无结果），请换关键词重试"
                .to_string(),
        );
    }
    Ok(ToolOutcome::ok(
        serde_json::to_string_pretty(&json!({"query": query, "results": results}))
            .unwrap_or_default(),
    ))
}


#[derive(Debug, Clone, PartialEq)]
pub enum FetchRisk { Public, Private(String), Block(String) }

/// IP 写法归一化：十进制/八进制/十六进制整数、点分各段进制（5）。
pub fn parse_ip_loose(host: &str) -> Option<std::net::IpAddr> {
    let h = host.trim().trim_matches(['[', ']']);
    if let Ok(ip) = h.parse::<std::net::IpAddr>() { return Some(ip); }
    let parse_num = |t: &str| -> Option<u64> {
        if let Some(x) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            u64::from_str_radix(x, 16).ok()
        } else if t.len() > 1 && t.starts_with('0') && t.bytes().all(|b| b.is_ascii_digit()) {
            u64::from_str_radix(t, 8).ok()
        } else { t.parse::<u64>().ok() }
    };
    if !h.contains('.') {
        let n = parse_num(h)?;
        if n <= u64::from(u32::MAX) {
            return Some(std::net::IpAddr::V4(std::net::Ipv4Addr::from(n as u32)));
        }
        return None;
    }
    let parts: Vec<&str> = h.split('.').collect();
    if parts.len() == 4 && parts.iter().all(|p| parse_num(p).map(|n| n <= 255).unwrap_or(false)) {
        let b: Vec<u8> = parts.iter().map(|p| parse_num(p).unwrap() as u8).collect();
        return Some(std::net::IpAddr::V4(std::net::Ipv4Addr::new(b[0], b[1], b[2], b[3])));
    }
    None
}
pub fn ip_is_private(ip: &std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_loopback()
            || v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast()
            || v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1]), // CGNAT
        std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified()
            || (v6.segments()[0] & 0xfe00) == 0xfc00      // ULA
            || (v6.segments()[0] & 0xffc0) == 0xfe80,     // link-local
    }
}
fn is_metadata_host(host: &str, ip: Option<std::net::IpAddr>) -> bool {
    matches!(host, "metadata.google.internal" | "metadata")
        || ip.map(|i| matches!(i.to_string().as_str(),
            "169.254.169.254" | "169.254.170.2" | "100.100.100.200")).unwrap_or(false)
}
struct ParsedUrl { scheme: String, host: String, port: u16, path: String }
fn parse_url(url: &str) -> Result<ParsedUrl, String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")
        .ok_or_else(|| "webfetch 只支持 http/https 网址".to_string())?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("webfetch 只支持 http/https 网址".into());
    }
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.contains('@') {
        return Err("webfetch 拒绝带 userinfo 的网址（防混淆目标主机）".into());
    }
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let (h, tail) = stripped.split_once(']')
            .ok_or_else(|| "网址主机无效".to_string())?;
        (h.to_string(), tail.strip_prefix(':').and_then(|p| p.parse().ok())
            .unwrap_or(if scheme == "https" { 443 } else { 80 }))
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        if p.bytes().all(|b| b.is_ascii_digit()) && !p.is_empty() {
            (h.to_string(), p.parse().map_err(|_| "网址端口无效".to_string())?)
        } else { (authority.to_string(), if scheme == "https" { 443 } else { 80 }) }
    } else { (authority.to_string(), if scheme == "https" { 443 } else { 80 }) };
    if host.is_empty() { return Err("网址缺少主机".into()); }
    Ok(ParsedUrl { scheme, host: host.to_ascii_lowercase(), port,
        path: if path.is_empty() { "/".into() } else { path.into() } })
}
/// 静态风险判定（分类器用）：字面 IP/元数据/userinfo。
pub fn fetch_url_risk(url: &str) -> FetchRisk {
    let parsed = match parse_url(url) { Ok(p) => p, Err(e) => return FetchRisk::Block(e) };
    let ip = parse_ip_loose(&parsed.host);
    if is_metadata_host(&parsed.host, ip) {
        return FetchRisk::Block("webfetch 已拦截云元数据地址".into());
    }
    if parsed.host == "localhost" || parsed.host.ends_with(".local") {
        return FetchRisk::Private(format!("{} 为本机/局域网主机", parsed.host));
    }
    match ip {
        Some(ip) if ip_is_private(&ip) =>
            FetchRisk::Private(format!("{ip} 为私网/环回/链路本地网段")),
        _ => FetchRisk::Public,
    }
}
/// 分类阶段同步解析主机名（5）：解析到私网转审批，元数据硬拦。
/// 解析失败按 Public 处理，执行阶段 resolve_checked 仍会拦截。
pub fn fetch_url_risk_resolved(url: &str) -> FetchRisk {
    let risk = fetch_url_risk(url);
    if risk != FetchRisk::Public { return risk; }
    let parsed = match parse_url(url) { Ok(p) => p, Err(e) => return FetchRisk::Block(e) };
    use std::net::ToSocketAddrs;
    let addrs: Vec<std::net::SocketAddr> =
        match (parsed.host.as_str(), parsed.port).to_socket_addrs() {
            Ok(iter) => iter.collect(),
            Err(_) => return FetchRisk::Public,
        };
    for addr in &addrs {
        if is_metadata_host(&parsed.host, Some(addr.ip())) {
            return FetchRisk::Block("webfetch 已拦截云元数据地址".into());
        }
        if ip_is_private(&addr.ip()) {
            return FetchRisk::Private(format!(
                "{} 解析到内网地址 {}", parsed.host, addr.ip()));
        }
    }
    FetchRisk::Public
}
fn check_fetch_url(url: &str) -> Result<(), String> {
    match fetch_url_risk(url) {
        FetchRisk::Block(r) => Err(r),
        _ => Ok(()),
    }
}
/// 解析并校验全部 A/AAAA；返回锁定地址。allow_private=审批已批准单次放行。
async fn resolve_checked(parsed: &ParsedUrl, allow_private: bool)
    -> Result<std::net::SocketAddr, String> {
    if let Some(ip) = parse_ip_loose(&parsed.host) {
        if is_metadata_host(&parsed.host, Some(ip)) {
            return Err("webfetch 已拦截云元数据地址".into());
        }
        if ip_is_private(&ip) && !allow_private {
            return Err(format!("webfetch 目标 {ip} 为内网地址，需用户审批后单次放行"));
        }
        return Ok(std::net::SocketAddr::new(ip, parsed.port));
    }
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host(
        (parsed.host.as_str(), parsed.port)).await
        .map_err(|e| format!("域名解析失败 {}：{e}", parsed.host))?.collect();
    if addrs.is_empty() { return Err(format!("域名无解析结果：{}", parsed.host)); }
    for addr in &addrs {
        if is_metadata_host(&parsed.host, Some(addr.ip())) {
            return Err("webfetch 已拦截云元数据地址".into());
        }
        if ip_is_private(&addr.ip()) && !allow_private {
            return Err(format!("webfetch 域名 {} 解析到内网地址 {}，需用户审批后单次放行",
                parsed.host, addr.ip()));
        }
    }
    Ok(addrs[0])
}

pub async fn web_fetch(args: &Value) -> Result<ToolOutcome, String> {
    web_fetch_approved(args, false).await
}
/// allow_private 只能由审批通过的执行路径传入（模型参数里的同名字段不采信，
/// 见 agent 层剥离 __ 前缀参数）。
pub async fn web_fetch_approved(args: &Value, allow_private: bool)
    -> Result<ToolOutcome, String> {
    let mut url = arg_str(args, "url").trim().to_string();
    if url.is_empty() { return Err("webfetch 缺少 url".to_string()); }
    let mut resp = None;
    for hop in 0..=5 {
        let parsed = parse_url(&url)?;
        let addr = resolve_checked(&parsed, allow_private).await?;
        let client = if parse_ip_loose(&parsed.host).is_some() {
            http_client()?
        } else { pinned_client(&parsed.host, addr)? };
        let r = client.get(&url).send().await
            .map_err(|e| format!("抓取 {url} 失败：{e}"))?;
        if r.status().is_redirection() {
            if hop == 5 { return Err("webfetch 重定向超过 5 跳".into()); }
            let loc = r.headers().get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            if loc.is_empty() { return Err("重定向缺少 Location".into()); }
            url = if loc.starts_with("http://") || loc.starts_with("https://") { loc }
                else if let Some(rest) = loc.strip_prefix("//") {
                    format!("{}://{rest}", parsed.scheme)
                } else if loc.starts_with('/') {
                    format!("{}://{}:{}{loc}", parsed.scheme, parsed.host, parsed.port)
                } else {
                    format!("{}://{}:{}/{}", parsed.scheme, parsed.host, parsed.port, loc)
                };
            // 逐跳重新校验在下一轮 resolve_checked 完成（含内网审批）
            continue;
        }
        resp = Some(r);
        break;
    }
    let mut resp = resp.ok_or("webfetch 无响应")?;
    let status = resp.status();
    let content_type = resp.headers().get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    if !content_type.is_empty()
        && !(content_type.contains("text") || content_type.contains("html")
            || content_type.contains("json") || content_type.contains("xml")) {
        return Err(format!("webfetch 不抓取该内容类型：{content_type}"));
    }
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await
        .map_err(|e| format!("读取 {url} 失败：{e}"))? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() >= FETCH_CAP_BYTES { break; }
    }
    if !status.is_success() {
        return Err(format!("抓取 {url} 返回 HTTP {}", status.as_u16()));
    }
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (title, mut text) = if content_type.contains("html") || raw.trim_start().starts_with('<') {
        (extract_title(&raw), html_to_text(&raw))
    } else { (String::new(), raw) };
    let mut note = String::new();
    if text.chars().count() > FETCH_CAP_CHARS {
        text = text.chars().take(FETCH_CAP_CHARS).collect();
        note = "\n（正文过长已截断）".to_string();
    }
    let head = if title.is_empty() { format!("URL: {url}\n\n") }
        else { format!("标题: {title}\nURL: {url}\n\n") };
    Ok(ToolOutcome::ok(format!("{head}{text}{note}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_to_text_and_ddg_parse() {
        let html = "<html><head><title>测试 &amp; 标题</title><style>.x{}</style></head>\
                    <body><script>alert(1)</script><h1>大标题</h1><p>第一段</p><p>第二段 &lt;tag&gt;</p></body></html>";
        let text = html_to_text(html);
        assert!(text.contains("大标题"), "{text}");
        assert!(text.contains("第一段"), "{text}");
        assert!(text.contains("第二段 <tag>"), "{text}");
        assert!(!text.contains("alert"), "{text}");
        assert_eq!(extract_title(html), "测试 & 标题");

        let ddg = r#"<table>
          <tr><td><a rel="nofollow" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fa&amp;rut=x" class='result-link'>示例 &amp; 页面</a></td></tr>
          <tr><td class='result-snippet'>这是摘要 <b>加粗</b> 部分</td></tr>
          <tr><td><a href="https://example.org/b" class='result-link'>第二条</a></td></tr>
          <tr><td class='result-snippet'>第二条摘要</td></tr>
        </table>"#;
        let results = parse_ddg_lite(ddg, 8);
        assert_eq!(results.len(), 2, "{results:?}");
        assert_eq!(results[0]["url"], "https://example.com/a");
        assert_eq!(results[0]["title"], "示例 & 页面");
        assert!(results[0]["snippet"].as_str().unwrap().contains("这是摘要"));
        assert_eq!(results[1]["url"], "https://example.org/b");

        assert!(check_fetch_url("https://example.com").is_ok());
        assert!(check_fetch_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(check_fetch_url("file:///etc/passwd").is_err());
        assert_eq!(percent_encode("a b中文"), "a%20b%E4%B8%AD%E6%96%87");
    }

    #[tokio::test]
    async fn webfetch_local_server() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let body = "<html><head><title>本地页</title></head><body><h1>标题</h1><p>正文内容</p></body></html>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            }
        });
        assert!(web_fetch(&json!({"url": format!("http://{addr}/page")})).await.is_err(), "内网未审批应拦");
        let out = web_fetch_approved(&json!({"url": format!("http://{addr}/page")}), true)
            .await
            .unwrap();
        assert!(out.content.contains("本地页"), "{}", out.content);
        assert!(out.content.contains("正文内容"), "{}", out.content);
    }
}
