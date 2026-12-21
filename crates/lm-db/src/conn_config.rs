//! 连接高级配置解析：SSH 隧道 / 代理 / SSL 证书 / 参数表 / 连接超时。
//!
//! 配置编辑器把全部字段存进连接 `extra.config`（camelCase 键），驱动
//! 实际消费的映射键（`ssl_mode` / `tls` / `timeout_ms` 等）同步写在
//! `extra` 顶层。本模块是两者的统一读取口径，各驱动连接前调用：
//!
//! - [`ConnectionParams::ensure_transport_resolved`]：启用了 SSH 隧道
//!   或代理、但参数未经应用层（src-tauri）转发解析时直接报错，
//!   驱动绝不静默直连假装隧道/代理已生效。应用层建立本地转发后
//!   把 host/port 改写为 `127.0.0.1:<本地端口>` 并写入
//!   `extra.transport_resolved=true`，驱动据此放行。
//! - [`ConnectionParams::ssl_config`]：SSL 开关/校验模式/证书路径。
//! - [`ConnectionParams::params_table`] + `validated_params`：参数表，
//!   未知参数名明确报错，不静默忽略。
//! - [`ConnectionParams::connect_timeout`]：连接超时（秒）真下发。

use std::time::Duration;

use serde_json::Value;

use crate::{ConnectionParams, DbError, Result};

/// SSL 校验强度（编辑器模式文案与 extra.ssl_mode 的统一归一）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SslVerify {
    /// 未启用 SSL 时的默认档：能加密则加密、不能则明文（MySQL/PG preferred）。
    Preferred,
    /// 必须加密，但不验证服务端证书（Require(不验证证书) / 不校验）。
    RequiredNoVerify,
    /// 必须加密并用 CA 验证证书链，不校验主机名（VerifyCA）。
    VerifyCa,
    /// 必须加密、验证证书链与主机名（VerifyFull / TLS 校验）。
    VerifyFull,
}

/// SSL/TLS 配置（证书路径为本机文件路径）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SslConfig {
    pub enabled: bool,
    pub verify: SslVerify,
    pub ca: Option<String>,
    pub cert: Option<String>,
    pub key: Option<String>,
    pub key_password: Option<String>,
    /// 证书中的主机名（SQL Server 编辑器字段）。
    pub host_name: Option<String>,
}

impl Default for SslVerify {
    fn default() -> Self {
        SslVerify::Preferred
    }
}

impl SslConfig {
    /// 启用 SSL 时校验证书文件存在；路径填了但文件不存在明确报错，
    /// 不让底层驱动以含糊错误或静默降级收场。未启用时不校验
    /// （开关关闭时证书路径为休眠字段）。
    pub fn check_cert_files(&self, label: &str) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        for (what, path) in [
            ("CA 证书", &self.ca),
            ("Client Cert", &self.cert),
            ("Client Key", &self.key),
        ] {
            if let Some(path) = path {
                if !std::path::Path::new(path).is_file() {
                    return Err(DbError::Connection(format!(
                        "{label} {what}文件不存在: {path}（检查 SSL 页证书路径）"
                    )));
                }
            }
        }
        if self.key_password.is_some() && self.key.is_none() && self.cert.is_none() {
            return Err(DbError::Connection(format!(
                "{label} 填了 Client Key Password 但未填 Client Key/Cert 文件"
            )));
        }
        Ok(())
    }

    /// 是否要求主机名校验（经本地转发时目标地址变 127.0.0.1，
    /// 主机名校验必然对不上，调用方应明确报错而非假装）。
    pub fn requires_hostname_verify(&self) -> bool {
        self.enabled && self.verify == SslVerify::VerifyFull
    }
}

/// 代理方式（编辑器代理页）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyMode {
    Http,
    Socks5,
}

/// 代理配置（HTTP CONNECT / SOCKS5，均支持账号密码）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyConfig {
    pub mode: ProxyMode,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    /// 连代理 + 握手超时（编辑器 proxyTimeout，默认 5 秒）。
    pub timeout: Duration,
}

fn non_empty(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn as_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

fn as_bool(v: Option<&Value>) -> Option<bool> {
    match v {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::String(s)) => match s.trim() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

impl ConnectionParams {
    /// 编辑器配置对象 `extra.config`（无则 Null）。
    pub fn config(&self) -> &Value {
        self.extra.get("config").unwrap_or(&Value::Null)
    }

    fn config_str(&self, key: &str) -> Option<String> {
        non_empty(self.config().get(key))
    }

    /// 连接超时：`extra.timeout_ms` > `extra.config.timeout`（秒）>
    /// `extra.connect_timeout_ms`，都没有用驱动默认值。
    /// 填 0 或负数视为未填（用默认值），上限夹到 600 秒防误填卡死。
    pub fn connect_timeout(&self, default_secs: u64) -> Duration {
        let ms = as_f64(self.extra.get("timeout_ms"))
            .filter(|v| *v > 0.0)
            .or_else(|| {
                as_f64(self.config().get("timeout"))
                    .filter(|v| *v > 0.0)
                    .map(|secs| secs * 1000.0)
            })
            .or_else(|| as_f64(self.extra.get("connect_timeout_ms")).filter(|v| *v > 0.0));
        match ms {
            Some(ms) => Duration::from_millis((ms as u64).clamp(100, 600_000)),
            None => Duration::from_secs(default_secs.max(1)),
        }
    }

    /// SSH 隧道：`config.sshTunnelEnabled=true` 时返回所选 SSH 连接 id；
    /// 启用了却没选连接明确报错。未启用返回 None（所选 id 为休眠字段）。
    pub fn ssh_tunnel_id(&self) -> Result<Option<String>> {
        let enabled = as_bool(self.config().get("sshTunnelEnabled")) == Some(true)
            || as_bool(self.extra.get("ssh_tunnel_enabled")) == Some(true);
        if !enabled {
            return Ok(None);
        }
        match self
            .config_str("sshTunnel")
            .or_else(|| non_empty(self.extra.get("ssh_tunnel_id")))
        {
            Some(id) => Ok(Some(id)),
            None => Err(DbError::Connection(
                "已启用 SSH 隧道但未选择 SSH 连接（高级页「SSH隧道」请选择一个已有 SSH 连接）"
                    .to_string(),
            )),
        }
    }

    /// 代理配置：`config.proxyMode` 为 HTTP/SOCKS5 时解析并校验；
    /// 关闭/未填返回 None。主机/端口不合法明确报错。
    pub fn proxy_config(&self) -> Result<Option<ProxyConfig>> {
        // 程序化入口 extra.proxy {mode,host,port,username,password,timeout_secs}
        if let Some(proxy) = self.extra.get("proxy").filter(|v| v.is_object()) {
            let mode = match non_empty(proxy.get("mode")).as_deref() {
                Some("http") | Some("HTTP") => ProxyMode::Http,
                Some("socks5") | Some("SOCKS5") => ProxyMode::Socks5,
                Some(other) => {
                    return Err(DbError::Connection(format!(
                        "代理方式不合法: {other}（应为 http / socks5）"
                    )))
                }
                None => return Ok(None),
            };
            let host = non_empty(proxy.get("host"))
                .ok_or_else(|| DbError::Connection("已启用代理但未填代理主机".to_string()))?;
            let port = as_f64(proxy.get("port"))
                .filter(|p| (1.0..=65535.0).contains(p))
                .ok_or_else(|| DbError::Connection("代理端口不合法（应为 1-65535）".to_string()))?
                as u16;
            let timeout_secs = as_f64(proxy.get("timeout_secs"))
                .filter(|v| *v > 0.0)
                .unwrap_or(5.0);
            return Ok(Some(ProxyConfig {
                mode,
                host,
                port,
                username: non_empty(proxy.get("username")),
                password: non_empty(proxy.get("password")),
                timeout: Duration::from_millis(((timeout_secs * 1000.0) as u64).clamp(100, 600_000)),
            }));
        }
        let mode = match self.config_str("proxyMode").as_deref() {
            None | Some("关闭") | Some("off") | Some("none") => return Ok(None),
            Some("HTTP") | Some("http") => ProxyMode::Http,
            Some("SOCKS5") | Some("socks5") => ProxyMode::Socks5,
            Some(other) => {
                return Err(DbError::Connection(format!(
                    "代理方式不合法: {other}（应为 关闭 / HTTP / SOCKS5）"
                )))
            }
        };
        let host = self
            .config_str("proxyHost")
            .ok_or_else(|| DbError::Connection("已启用代理但未填代理主机".to_string()))?;
        let port = as_f64(self.config().get("proxyPort"))
            .filter(|p| (1.0..=65535.0).contains(p))
            .ok_or_else(|| DbError::Connection("代理端口不合法（应为 1-65535）".to_string()))?
            as u16;
        let timeout_secs = as_f64(self.config().get("proxyTimeout"))
            .filter(|v| *v > 0.0)
            .unwrap_or(5.0);
        Ok(Some(ProxyConfig {
            mode,
            host,
            port,
            username: self.config_str("proxyUser"),
            password: non_empty(self.config().get("proxyPassword")),
            timeout: Duration::from_millis(((timeout_secs * 1000.0) as u64).clamp(100, 600_000)),
        }))
    }

    /// 是否需要应用层转发（SSH 隧道或代理任一启用）。
    pub fn transport_needed(&self) -> Result<bool> {
        Ok(self.ssh_tunnel_id()?.is_some() || self.proxy_config()?.is_some())
    }

    /// 应用层是否已建立转发并改写 host/port（extra.transport_resolved）。
    pub fn transport_resolved(&self) -> bool {
        as_bool(self.extra.get("transport_resolved")) == Some(true)
    }

    /// 驱动连接前守卫：启用隧道/代理但未经应用层转发解析时报错，
    /// 绝不静默直连。`label` 为驱动中文名。
    pub fn ensure_transport_resolved(&self, label: &str) -> Result<()> {
        self.ensure_not_expired(label)?;
        if self.transport_needed()? && !self.transport_resolved() {
            return Err(DbError::Unsupported(format!(
                "{label}连接已启用 SSH 隧道/代理，但未经应用层转发解析，驱动拒绝直连假装生效；请经 LmDesk 界面连接（自动建隧道/代理转发）"
            )));
        }
        Ok(())
    }

    /// SSL 配置。`tls_tab` 为 true 时编辑器是 TLS 页（校验/不校验），
    /// 旧配置里残留的默认模式文案 Require 按「校验」理解（该页
    /// 选项里没有 Require，界面默认显示校验）；SSL 页则按
    /// Require(不验证证书) 理解。编辑器保存时同步写
    /// `extra.ssl_verify_mode` 归一键，优先于文案推断。
    pub fn ssl_config(&self, tls_tab: bool) -> SslConfig {
        let cfg = self.config();
        let enabled = as_bool(cfg.get("sslEnabled"))
            .or_else(|| as_bool(self.extra.get("tls")))
            .or_else(|| {
                self.extra_str("ssl_mode").map(|m| {
                    matches!(
                        m,
                        "required" | "require" | "verify_ca" | "verify_identity" | "verify-full"
                    )
                })
            })
            .or_else(|| self.extra_str("scheme").map(|s| s == "https"))
            .unwrap_or(false);
        let verify = match self.extra_str("ssl_verify_mode") {
            Some("require") | Some("no_verify") => SslVerify::RequiredNoVerify,
            Some("verify_ca") => SslVerify::VerifyCa,
            Some("verify_full") | Some("verify") => SslVerify::VerifyFull,
            Some("preferred") => SslVerify::Preferred,
            _ => match self.config_str("sslMode").as_deref() {
                Some("VerifyCA") => SslVerify::VerifyCa,
                Some("VerifyFull") | Some("校验") => SslVerify::VerifyFull,
                Some("不校验") => SslVerify::RequiredNoVerify,
                Some(m) if m.starts_with("Require") => {
                    if tls_tab {
                        SslVerify::VerifyFull
                    } else {
                        SslVerify::RequiredNoVerify
                    }
                }
                _ => match self.extra_str("ssl_mode") {
                    Some("verify_ca") => SslVerify::VerifyCa,
                    Some("verify_identity") | Some("verify-full") => SslVerify::VerifyFull,
                    Some("required") | Some("require") => SslVerify::RequiredNoVerify,
                    _ if as_bool(self.extra.get("ssl_verify")) == Some(false) => {
                        SslVerify::RequiredNoVerify
                    }
                    _ if enabled => {
                        if tls_tab {
                            SslVerify::VerifyFull
                        } else {
                            SslVerify::RequiredNoVerify
                        }
                    }
                    _ => SslVerify::Preferred,
                },
            },
        };
        SslConfig {
            enabled,
            verify: if enabled { verify } else { SslVerify::Preferred },
            ca: self.config_str("sslCa").or_else(|| non_empty(self.extra.get("ssl_ca"))),
            cert: self
                .config_str("sslCert")
                .or_else(|| non_empty(self.extra.get("ssl_cert"))),
            key: self
                .config_str("sslKey")
                .or_else(|| non_empty(self.extra.get("ssl_key"))),
            key_password: non_empty(cfg.get("sslKeyPassword"))
                .or_else(|| non_empty(self.extra.get("ssl_key_password"))),
            host_name: self.config_str("sslHostName"),
        }
    }

    /// 高级页编码字段（config.encoding，空/自动返回 None）。
    pub fn config_encoding(&self) -> Option<String> {
        self.config_str("encoding").filter(|e| e != "自动")
    }

    /// 高级页到期时间（config.expireAt，格式 YYYY-MM-DD 或
    /// YYYY-MM-DD HH:MM[:SS]，本地时间按 UTC 近似比较——到期
    /// 判断差一个时区不影响「已过期」语义）：已过期明确报错，
    /// 格式不合法也报错，不静默当永不过期。空 = 永不过期。
    pub fn ensure_not_expired(&self, label: &str) -> Result<()> {
        let Some(text) = self.config_str("expireAt") else {
            return Ok(());
        };
        let parse = |t: &str| -> Option<i64> {
            let (date, time) = match t.split_once([' ', 'T']) {
                Some((d, tm)) => (d, tm),
                None => (t, "23:59:59"),
            };
            let mut d = date.split('-');
            let (y, m, day): (i64, i64, i64) = (
                d.next()?.parse().ok()?,
                d.next()?.parse().ok()?,
                d.next()?.parse().ok()?,
            );
            if d.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&day) {
                return None;
            }
            let mut tm = time.split(':');
            let (hh, mm, ss): (i64, i64, i64) = (
                tm.next()?.parse().ok()?,
                tm.next().unwrap_or("0").parse().ok()?,
                tm.next().unwrap_or("0").parse().ok()?,
            );
            // days-from-civil（Howard Hinnant 算法）
            let y_adj = if m <= 2 { y - 1 } else { y };
            let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
            let yoe = y_adj - era * 400;
            let mp = (m + 9) % 12;
            let doy = (153 * mp + 2) / 5 + day - 1;
            let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
            let days = era * 146097 + doe - 719468;
            Some(days * 86400 + hh * 3600 + mm * 60 + ss)
        };
        let deadline = parse(&text).ok_or_else(|| {
            DbError::Connection(format!(
                "{label}连接到期时间格式不合法: {text}（应为 YYYY-MM-DD 或 YYYY-MM-DD HH:MM，留空表示永不过期）"
            ))
        })?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if now > deadline {
            return Err(DbError::Connection(format!(
                "{label}连接已到期（到期时间 {text}），请在高级页修改或清空到期时间后重试"
            )));
        }
        Ok(())
    }

    /// 参数表：`config.params` 的 [{name, value}] 行（空名行忽略，
    /// 值统一转字符串），或程序化 `extra.params` 对象。
    pub fn params_table(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        if let Some(rows) = self.config().get("params").and_then(Value::as_array) {
            for row in rows {
                if let Some(name) = non_empty(row.get("name")) {
                    let value = match row.get("value") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Null) | None => String::new(),
                        Some(v) => v.to_string(),
                    };
                    out.push((name, value));
                }
            }
        }
        if let Some(map) = self.extra.get("params").and_then(Value::as_object) {
            for (name, value) in map {
                let value = match value {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    v => v.to_string(),
                };
                out.push((name.clone(), value));
            }
        }
        out
    }

    /// 参数表校验：只接受驱动声明支持的参数名，未知参数明确报错
    /// （列出不支持的名字与支持清单），不静默忽略。
    pub fn validated_params(
        &self,
        label: &str,
        allowed: &[&str],
    ) -> Result<Vec<(String, String)>> {
        let params = self.params_table();
        let unknown: Vec<&str> = params
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| !allowed.iter().any(|a| a.eq_ignore_ascii_case(name)))
            .collect();
        if !unknown.is_empty() {
            return Err(DbError::Unsupported(format!(
                "{label}参数表含不支持的参数: {}（支持: {}）；请删除或改名，驱动不会静默忽略",
                unknown.join(", "),
                if allowed.is_empty() {
                    "无".to_string()
                } else {
                    allowed.join(", ")
                }
            )));
        }
        Ok(params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn params(extra: Value) -> ConnectionParams {
        ConnectionParams {
            host: Some("db.example.com".into()),
            extra,
            ..Default::default()
        }
    }

    #[test]
    fn timeout_precedence_and_clamp() {
        let p = params(json!({"config": {"timeout": 7}}));
        assert_eq!(p.connect_timeout(5), Duration::from_secs(7));
        let p = params(json!({"timeout_ms": 2500, "config": {"timeout": 7}}));
        assert_eq!(p.connect_timeout(5), Duration::from_millis(2500));
        let p = params(json!({"config": {"timeout": 0}}));
        assert_eq!(p.connect_timeout(5), Duration::from_secs(5));
        let p = params(json!({"config": {"timeout": "3"}}));
        assert_eq!(p.connect_timeout(5), Duration::from_secs(3));
        let p = params(json!({}));
        assert_eq!(p.connect_timeout(9), Duration::from_secs(9));
    }

    #[test]
    fn ssh_tunnel_enabled_requires_selection() {
        let p = params(json!({"config": {"sshTunnelEnabled": true, "sshTunnel": ""}}));
        assert!(p.ssh_tunnel_id().is_err());
        let p = params(json!({"config": {"sshTunnelEnabled": true, "sshTunnel": "ssh-1"}}));
        assert_eq!(p.ssh_tunnel_id().unwrap().as_deref(), Some("ssh-1"));
        // 未启用时所选 id 是休眠字段
        let p = params(json!({"config": {"sshTunnelEnabled": false, "sshTunnel": "ssh-1"}}));
        assert_eq!(p.ssh_tunnel_id().unwrap(), None);
    }

    #[test]
    fn proxy_parse_and_validation() {
        let p = params(json!({"config": {"proxyMode": "关闭", "proxyHost": "127.0.0.1", "proxyPort": 7890}}));
        assert_eq!(p.proxy_config().unwrap(), None);
        let p = params(json!({"config": {"proxyMode": "SOCKS5", "proxyHost": "127.0.0.1", "proxyPort": 1080, "proxyUser": "u", "proxyPassword": "pw", "proxyTimeout": 3}}));
        let proxy = p.proxy_config().unwrap().unwrap();
        assert_eq!(proxy.mode, ProxyMode::Socks5);
        assert_eq!(proxy.port, 1080);
        assert_eq!(proxy.username.as_deref(), Some("u"));
        assert_eq!(proxy.timeout, Duration::from_secs(3));
        let p = params(json!({"config": {"proxyMode": "HTTP", "proxyHost": "", "proxyPort": 8080}}));
        assert!(p.proxy_config().is_err());
        let p = params(json!({"config": {"proxyMode": "HTTP", "proxyHost": "h", "proxyPort": 70000}}));
        assert!(p.proxy_config().is_err());
    }

    #[test]
    fn transport_guard_blocks_unresolved() {
        let p = params(json!({"config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}}));
        assert!(p.ensure_transport_resolved("Redis").is_err());
        let p = params(json!({"transport_resolved": true, "config": {"proxyMode": "HTTP", "proxyHost": "127.0.0.1", "proxyPort": 8080}}));
        assert!(p.ensure_transport_resolved("Redis").is_ok());
        let p = params(json!({}));
        assert!(p.ensure_transport_resolved("Redis").is_ok());
    }

    #[test]
    fn ssl_modes_and_cert_check() {
        let p = params(json!({"config": {"sslEnabled": true, "sslMode": "VerifyCA", "sslCa": "/no/such/ca.pem"}}));
        let ssl = p.ssl_config(false);
        assert!(ssl.enabled);
        assert_eq!(ssl.verify, SslVerify::VerifyCa);
        assert!(ssl.check_cert_files("MySQL").is_err());
        // 未启用时证书路径休眠，不校验
        let p = params(json!({"config": {"sslEnabled": false, "sslCa": "/no/such/ca.pem"}}));
        assert!(p.ssl_config(false).check_cert_files("MySQL").is_ok());
        // TLS 页旧配置 Require 按校验理解，SSL 页按不验证理解
        let p = params(json!({"config": {"sslEnabled": true, "sslMode": "Require(不验证证书)"}}));
        assert_eq!(p.ssl_config(true).verify, SslVerify::VerifyFull);
        assert_eq!(p.ssl_config(false).verify, SslVerify::RequiredNoVerify);
        // 归一键优先
        let p = params(json!({"ssl_verify_mode": "no_verify", "config": {"sslEnabled": true, "sslMode": "校验"}}));
        assert_eq!(p.ssl_config(true).verify, SslVerify::RequiredNoVerify);
    }

    #[test]
    fn params_table_and_unknown_rejected() {
        let p = params(json!({"config": {"params": [
            {"name": "search_path", "value": "app"},
            {"name": "", "value": "x"},
            {"name": "statement_timeout", "value": 5000}
        ]}}));
        assert_eq!(
            p.params_table(),
            vec![
                ("search_path".to_string(), "app".to_string()),
                ("statement_timeout".to_string(), "5000".to_string()),
            ]
        );
        assert!(p.validated_params("PostgreSQL", &["search_path"]).is_err());
        assert!(p
            .validated_params("PostgreSQL", &["search_path", "statement_timeout"])
            .is_ok());
    }
}
