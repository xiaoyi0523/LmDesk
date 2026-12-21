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

fn check_fetch_url(url: &str) -> Result<(), String> {
    let lower = url.trim().to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err("webfetch 只支持 http/https 网址".to_string());
    }
    // 云元数据端点硬拦截（SSRF 偷实例凭证）
    let host = lower
        .split("://")
        .nth(1)
        .unwrap_or("")
        .split(['/', ':', '?', '#'])
        .next()
        .unwrap_or("")
        .trim_matches(['[', ']']);
    if matches!(
        host,
        "169.254.169.254" | "169.254.170.2" | "metadata.google.internal" | "metadata"
            | "100.100.100.200"
    ) {
        return Err("webfetch 已拦截云元数据地址".to_string());
    }
    Ok(())
}

pub async fn web_fetch(args: &Value) -> Result<ToolOutcome, String> {
    let url = arg_str(args, "url").trim();
    if url.is_empty() {
        return Err("webfetch 缺少 url".to_string());
    }
    check_fetch_url(url)?;
    let mut resp = http_client()?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("抓取 {url} 失败：{e}"))?;
    let status = resp.status();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取 {url} 失败：{e}"))?
    {
        bytes.extend_from_slice(&chunk);
        if bytes.len() >= FETCH_CAP_BYTES {
            break;
        }
    }
    if !status.is_success() {
        return Err(format!(
            "抓取 {url} 返回 HTTP {}",
            status.as_u16()
        ));
    }
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (title, mut text) = if content_type.contains("html") || raw.trim_start().starts_with('<') {
        (extract_title(&raw), html_to_text(&raw))
    } else {
        (String::new(), raw)
    };
    let mut note = String::new();
    if text.chars().count() > FETCH_CAP_CHARS {
        text = text.chars().take(FETCH_CAP_CHARS).collect();
        note = "\n（正文过长已截断）".to_string();
    }
    let head = if title.is_empty() {
        format!("URL: {url}\n\n")
    } else {
        format!("标题: {title}\nURL: {url}\n\n")
    };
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
        let out = web_fetch(&json!({"url": format!("http://{addr}/page")}))
            .await
            .unwrap();
        assert!(out.content.contains("本地页"), "{}", out.content);
        assert!(out.content.contains("正文内容"), "{}", out.content);
    }
}
