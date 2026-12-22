//! FTP/FTPS 参数、TLS 模式与证书校验器。

use super::*;

// ---------- FTP ----------

pub(crate) fn default_ftp_port() -> u16 {
    21
}

/// FTP 传输加密方式。`Explicit` 为 FTPS 显式 TLS（RFC 4217）：
/// 明文连上后先发 `AUTH TLS` 升级控制连接，再 `PBSZ 0` + `PROT P`
/// 让数据连接也走 TLS，最后才登录（密码不走明文）。
/// 隐式 FTPS（990 端口直接 TLS）已弃用，不支持。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FtpTlsMode {
    #[default]
    None,
    Explicit,
    /// 隐式 FTPS：连接即 TLS（常用 990），与显式共用证书校验。
    Implicit,
}

/// FTP 数据连接模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FtpMode {
    /// 自动：优先 EPSV/PASV 被动（suppaftp 默认），失败不静默切主动（错误透传）。
    #[default]
    Auto,
    Passive,
    /// 主动 EPRT/PORT：客户端监听，服务器回连。
    Active,
}

impl FtpMode {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "auto" | "自动" => Ok(Self::Auto),
            "passive" | "pasv" | "被动" | "true" => Ok(Self::Passive),
            "active" | "port" | "主动" | "false" => Ok(Self::Active),
            other => Err(TransferError::InvalidParams(format!("FTP 模式无效: {other}（应为 auto/passive/active）"))),
        }
    }
}

/// FTP 代理（控制连接经代理建立；被动数据连接同样经代理，主动模式与代理互斥报错）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FtpProxy {
    /// "socks5" | "http"（HTTP CONNECT）
    pub kind: String,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
}

impl FtpTlsMode {
    /// 从连接 `extra` 的宽松写法解析：`true`/`"explicit"`/`"ftps"`/`"tls"`
    /// 为显式 TLS，`false`/`"none"`/`"plain"`/缺省为明文，其余返回 Err
    /// （不把拼写错误静默降级成明文）。
    pub fn parse(raw: &str) -> Result<Self> {
        Self::from_extra_value(Some(&serde_json::Value::String(raw.to_string())))
    }
    pub fn from_extra_value(v: Option<&serde_json::Value>) -> Result<Self> {
        match v {
            None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => {
                Ok(Self::None)
            }
            Some(serde_json::Value::Bool(true)) => Ok(Self::Explicit),
            Some(serde_json::Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "" | "none" | "plain" | "false" | "off" => Ok(Self::None),
                "explicit" | "ftps" | "tls" | "auth_tls" | "true" | "on" => Ok(Self::Explicit),
                "implicit" | "implicit_ftps" | "ftps_implicit" => Ok(Self::Implicit),
                other => Err(TransferError::InvalidParams(format!(
                    "FTP tls 模式无效: {other}（应为 explicit/implicit/none）"
                ))),
            },
            Some(other) => Err(TransferError::InvalidParams(format!(
                "FTP tls 模式无效: {other}（应为 explicit/none 或布尔）"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FtpParams {
    pub host: String,
    #[serde(default = "default_ftp_port")]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub password: String,
    /// 显式 FTPS（AUTH TLS）；默认明文，兼容旧连接数据。
    #[serde(default)]
    pub tls_mode: FtpTlsMode,
    /// TLS SNI / 证书校验名；缺省用 `host`。经隧道连 127.0.0.1、
    /// 证书签给域名时填域名。
    #[serde(default)]
    pub tls_server_name: Option<String>,
    /// 额外信任的 CA 证书 PEM 文件（自签 FTPS 服务器把其证书/CA 放这里）。
    /// 与 webpki 公共根证书合并信任；文件读不到/无证书时连接真实报错。
    #[serde(default)]
    pub tls_ca_cert_path: Option<String>,
    /// 跳过证书校验（仅自签且无法提供 CA 时显式开启；默认严格校验）。
    #[serde(default)]
    pub tls_insecure_skip_verify: bool,
    /// 连接超时秒（TCP+欢迎语+登录各阶段）。
    #[serde(default = "default_connect_timeout")]
    pub connect_timeout_secs: u64,
    /// 读/空闲超时秒（列目录、传输中无数据）。
    #[serde(default = "default_io_timeout")]
    pub read_timeout_secs: u64,
    #[serde(default = "default_io_timeout")]
    pub write_timeout_secs: u64,
    #[serde(default)]
    pub mode: FtpMode,
    #[serde(default)]
    pub proxy: Option<FtpProxy>,
    /// 文件名编码："auto"（FEAT UTF8 协商，失败按 UTF-8/GBK 探测）|
    /// "utf-8" | "gbk" | "gb18030" | "big5" 等 encoding_rs 标签。
    #[serde(default = "default_encoding")]
    pub encoding: String,
}

pub(crate) fn default_connect_timeout() -> u64 { 15 }
pub(crate) fn default_io_timeout() -> u64 { 30 }
pub(crate) fn default_encoding() -> String { "auto".into() }

impl Default for FtpParams {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: default_ftp_port(),
            username: String::new(),
            password: String::new(),
            tls_mode: FtpTlsMode::None,
            tls_server_name: None,
            tls_ca_cert_path: None,
            tls_insecure_skip_verify: false,
            connect_timeout_secs: default_connect_timeout(),
            read_timeout_secs: default_io_timeout(),
            write_timeout_secs: default_io_timeout(),
            mode: FtpMode::Auto,
            proxy: None,
            encoding: default_encoding(),
        }
    }
}

impl FtpParams {
    pub fn validate(&self) -> Result<()> {
        if self.host.trim().is_empty() || self.host.contains(char::is_whitespace) {
            return Err(TransferError::InvalidParams("host 无效".into()));
        }
        if self.port == 0 {
            return Err(TransferError::InvalidParams("port 不能为 0".into()));
        }
        if self.username.trim().is_empty() {
            return Err(TransferError::InvalidParams("username 不能为空（匿名用 anonymous）".into()));
        }
        if let Some(name) = &self.tls_server_name {
            if name.trim().is_empty() || name.contains(char::is_whitespace) {
                return Err(TransferError::InvalidParams("tls_server_name 无效".into()));
            }
        }
        if self.tls_mode == FtpTlsMode::None
            && (self.tls_insecure_skip_verify || self.tls_ca_cert_path.is_some())
        {
            return Err(TransferError::InvalidParams(
                "明文 FTP 不能同时设置 TLS 校验选项（tls_mode 应为 explicit/implicit）".into(),
            ));
        }
        if self.connect_timeout_secs == 0 || self.read_timeout_secs == 0 || self.write_timeout_secs == 0 {
            return Err(TransferError::InvalidParams("FTP 超时不能为 0 秒".into()));
        }
        if let Some(proxy) = &self.proxy {
            if !matches!(proxy.kind.as_str(), "socks5" | "http") {
                return Err(TransferError::InvalidParams(format!(
                    "FTP 代理类型无效: {}（应为 socks5/http）", proxy.kind)));
            }
            if proxy.host.trim().is_empty() || proxy.port == 0 {
                return Err(TransferError::InvalidParams("FTP 代理 host/port 无效".into()));
            }
            if self.mode == FtpMode::Active {
                return Err(TransferError::InvalidParams(
                    "FTP 主动模式与代理不能同时使用（主动模式需服务器回连本机）".into()));
            }
        }
        if !self.encoding.eq_ignore_ascii_case("auto")
            && encoding_rs::Encoding::for_label(self.encoding.as_bytes()).is_none() {
            return Err(TransferError::InvalidParams(format!(
                "FTP 编码无效: {}（可用 auto/utf-8/gbk/gb18030/big5）", self.encoding)));
        }
        if self.tls_insecure_skip_verify && self.tls_ca_cert_path.is_some() {
            return Err(TransferError::InvalidParams(
                "tls_insecure_skip_verify 与 tls_ca_cert_path 不能同时设置".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn tls_domain(&self) -> &str {
        self.tls_server_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.host.trim())
    }
}

/// 解析 PEM 文本里的全部 CERTIFICATE 块为 DER（不引额外依赖）。
pub(crate) fn parse_pem_certificates(pem: &str) -> Result<Vec<rustls::pki_types::CertificateDer<'static>>> {
    fn b64_decode(s: &str) -> Option<Vec<u8>> {
        let mut vals = Vec::with_capacity(s.len());
        for c in s.bytes() {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => break,
                b'\n' | b'\r' | b' ' | b'\t' => continue,
                _ => return None,
            };
            vals.push(v);
        }
        let mut out = Vec::with_capacity(vals.len() * 3 / 4);
        for chunk in vals.chunks(4) {
            if chunk.len() < 2 {
                return None;
            }
            let n = chunk.iter().fold(0u32, |acc, &v| (acc << 6) | v as u32)
                << (6 * (4 - chunk.len()));
            out.push((n >> 16) as u8);
            if chunk.len() > 2 {
                out.push((n >> 8) as u8);
            }
            if chunk.len() > 3 {
                out.push(n as u8);
            }
        }
        Some(out)
    }
    let mut certs = Vec::new();
    let mut rest = pem;
    while let Some(begin) = rest.find("-----BEGIN CERTIFICATE-----") {
        let after = &rest[begin + "-----BEGIN CERTIFICATE-----".len()..];
        let Some(end) = after.find("-----END CERTIFICATE-----") else {
            return Err(TransferError::InvalidParams("CA PEM 证书块未闭合".into()));
        };
        let der = b64_decode(&after[..end])
            .filter(|d| !d.is_empty())
            .ok_or_else(|| TransferError::InvalidParams("CA PEM 证书 base64 无效".into()))?;
        certs.push(rustls::pki_types::CertificateDer::from(der));
        rest = &after[end + "-----END CERTIFICATE-----".len()..];
    }
    if certs.is_empty() {
        return Err(TransferError::InvalidParams(
            "CA PEM 里没有 CERTIFICATE 块".into(),
        ));
    }
    Ok(certs)
}

/// 仅在用户显式开启 `tls_insecure_skip_verify` 时使用的校验器：
/// 接受任意证书（自签 FTPS 兜底），签名校验仍走 rustls 默认实现。
#[derive(Debug)]
pub(crate) struct InsecureFtpsVerifier(std::sync::Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for InsecureFtpsVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

pub(crate) fn build_ftps_connector(params: &FtpParams) -> Result<suppaftp::tokio::AsyncRustlsConnector> {
    Ok(suppaftp::tokio::AsyncRustlsConnector::from(build_rustls_connector(params)?))
}

pub(crate) fn build_rustls_connector(params: &FtpParams) -> Result<tokio_rustls::TlsConnector> {
    // 显式 ring provider（与 suppaftp tokio-rustls-ring 一致，避免 aws-lc 构建依赖）
    #[allow(deprecated)]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let builder =
        rustls::ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions()
            .map_err(|e| TransferError::Ftp(format!("FTPS TLS 配置失败: {e}")))?;
    let config = if params.tls_insecure_skip_verify {
        builder
            .dangerous()
            .with_custom_certificate_verifier(std::sync::Arc::new(InsecureFtpsVerifier(provider)))
            .with_no_client_auth()
    } else {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        if let Some(path) = &params.tls_ca_cert_path {
            let pem = std::fs::read_to_string(path).map_err(|e| {
                TransferError::InvalidParams(format!("读取 FTPS CA 证书失败 {path}: {e}"))
            })?;
            for cert in parse_pem_certificates(&pem)? {
                roots.add(cert).map_err(|e| {
                    TransferError::InvalidParams(format!("FTPS CA 证书无效 {path}: {e}"))
                })?;
            }
        }
        builder.with_root_certificates(roots).with_no_client_auth()
    };
    Ok(tokio_rustls::TlsConnector::from(std::sync::Arc::new(config)))
}
