use super::*;

#[derive(Debug, thiserror::Error)]
pub enum DockerError {
    #[error("参数校验失败: {0}")]
    InvalidParams(String),
    #[error("Docker 连接失败: {0}")]
    Connect(String),
    #[error("Docker API 错误: {0}")]
    Api(String),
    #[error("未接通: {0}")]
    Unsupported(String),
    #[error("Compose 执行失败 (exit={code:?}): {stderr}")]
    Compose { code: Option<i32>, stderr: String },
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("SSH 跳板错误: {0}")]
    Ssh(#[from] lm_ssh::SshError),
}

pub type Result<T> = std::result::Result<T, DockerError>;

pub(crate) fn api<T>(r: std::result::Result<T, bollard::errors::Error>) -> Result<T> {
    r.map_err(|e| DockerError::Api(e.to_string()))
}

pub(crate) fn to_json<T: Serialize>(v: T) -> Result<serde_json::Value> {
    serde_json::to_value(v).map_err(|e| DockerError::Api(e.to_string()))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DockerEndpoint {
    UnixSocket { path: String },
    Tcp { addr: String },
    /// Windows 命名管道，如 `\\.\pipe\docker_engine`（npipe:// 前缀可省）。
    NamedPipe { path: String },
    /// ssh://user@host[:port][/socket/path] —— 经 SSH 跳板转发远端 docker.sock；
    /// 凭证取 [`DockerParams::ssh`]（addr 只提供 host/port/user/socket 默认值），
    /// 无凭证时 connect 真实报错。
    Ssh { addr: String },
}

impl Default for DockerEndpoint {
    fn default() -> Self {
        #[cfg(windows)]
        {
            DockerEndpoint::NamedPipe {
                path: r"\\.\pipe\docker_engine".into(),
            }
        }
        #[cfg(not(windows))]
        {
            DockerEndpoint::UnixSocket {
                path: "/var/run/docker.sock".into(),
            }
        }
    }
}

pub(crate) fn default_timeout() -> u64 {
    30
}

pub(crate) fn default_ssh_port() -> u16 {
    22
}
pub(crate) fn default_socket_path() -> String {
    "/var/run/docker.sock".into()
}

/// SSH 跳板配置：先 SSH 到远端主机，再转发其 Docker socket（或 TCP 端口）到本地。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DockerSshParams {
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub private_key_path: Option<String>,
    /// 远端 docker.sock 路径（`remote_host` 未设时用）。
    #[serde(default = "default_socket_path")]
    pub socket_path: String,
    /// 远端 Docker TCP 主机（从 SSH 主机视角，如 "127.0.0.1"）；
    /// 设了则走 direct-tcpip 转发 `remote_host:remote_port`，不走 unix socket。
    #[serde(default)]
    pub remote_host: Option<String>,
    #[serde(default)]
    pub remote_port: Option<u16>,
    /// SSH 主机密钥策略（命令层按信任库注入；默认 RejectAll 防未确认直连）。
    #[serde(default = "default_host_key_policy")]
    pub host_key_policy: lm_ssh::HostKeyPolicy,
}
fn default_host_key_policy() -> lm_ssh::HostKeyPolicy {
    lm_ssh::HostKeyPolicy::RejectAll
}

impl Default for DockerSshParams {
    fn default() -> Self {
        Self {
            host: String::new(), port: 22, username: String::new(),
            password: None, private_key_path: None,
            socket_path: "/var/run/docker.sock".into(),
            remote_host: None, remote_port: None,
            host_key_policy: lm_ssh::HostKeyPolicy::RejectAll,
        }
    }
}

impl DockerSshParams {
    pub fn validate(&self) -> Result<()> {
        if self.host.trim().is_empty() || self.host.contains(char::is_whitespace) {
            return Err(DockerError::InvalidParams("SSH host 无效".into()));
        }
        if self.port == 0 {
            return Err(DockerError::InvalidParams("SSH port 不能为 0".into()));
        }
        if self.username.trim().is_empty() {
            return Err(DockerError::InvalidParams("SSH username 不能为空".into()));
        }
        let has_password = self.password.as_deref().is_some_and(|p| !p.is_empty());
        let has_key = self.private_key_path.as_deref().is_some_and(|p| !p.trim().is_empty());
        if !has_password && !has_key {
            return Err(DockerError::InvalidParams(
                "SSH 跳板至少提供 password 或 private_key_path 之一".into(),
            ));
        }
        match (&self.remote_host, self.remote_port) {
            (Some(h), Some(p)) => {
                if h.trim().is_empty() || h.contains(char::is_whitespace) || p == 0 {
                    return Err(DockerError::InvalidParams("SSH remote_host/remote_port 无效".into()));
                }
            }
            (None, None) => {
                if !self.socket_path.starts_with('/') {
                    return Err(DockerError::InvalidParams(format!(
                        "远端 socket 路径必须是绝对路径: {}",
                        self.socket_path
                    )));
                }
            }
            _ => {
                return Err(DockerError::InvalidParams(
                    "remote_host 与 remote_port 必须同时提供".into(),
                ))
            }
        }
        Ok(())
    }

    /// 从连接 `extra` 解析 SSH 跳板配置。约定 `extra.ssh = {host, port?, username,
    /// password?, private_key_path?, socket_path?, remote_host?, remote_port?}`；
    /// 兼容扁平键 `extra.ssh_host/ssh_port/ssh_username/ssh_password/ssh_private_key_path`。
    /// 无 host 时返回 `None`（直连）。空字符串字段按未提供处理。
    pub fn from_extra(extra: &serde_json::Value) -> Option<Self> {
        let obj = extra.get("ssh").filter(|v| v.is_object());
        let get_str = |key: &str, flat: &str| -> Option<String> {
            obj.and_then(|o| o.get(key))
                .or_else(|| extra.get(flat))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let get_u16 = |key: &str, flat: &str| -> Option<u16> {
            obj.and_then(|o| o.get(key))
                .or_else(|| extra.get(flat))
                .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
                .and_then(|v| u16::try_from(v).ok())
                .filter(|v| *v != 0)
        };
        let host = get_str("host", "ssh_host")?;
        Some(Self {
            host,
            port: get_u16("port", "ssh_port").unwrap_or(22),
            username: get_str("username", "ssh_username")
                .or_else(|| get_str("user", "ssh_user"))
                .unwrap_or_default(),
            password: get_str("password", "ssh_password"),
            private_key_path: get_str("private_key_path", "ssh_private_key_path")
                .or_else(|| get_str("key_path", "ssh_key_path")),
            socket_path: get_str("socket_path", "ssh_socket_path")
                .unwrap_or_else(default_socket_path),
            remote_host: get_str("remote_host", "ssh_remote_host"),
            remote_port: get_u16("remote_port", "ssh_remote_port"),
            host_key_policy: default_host_key_policy(),
        })
    }

    pub(crate) fn to_ssh_params(&self, timeout_secs: u64) -> lm_ssh::SshParams {
        let mut p = lm_ssh::SshParams::new(self.host.clone(), self.username.clone());
        p.port = self.port;
        p.password = self.password.clone().filter(|v| !v.is_empty());
        p.private_key_path = self.private_key_path.clone().filter(|v| !v.trim().is_empty());
        p.connect_timeout_secs = timeout_secs.max(1);
        p.host_key_policy = self.host_key_policy.clone();
        p
    }
}

/// 解析 ssh://[user@]host[:port][/socket/path] 为跳板配置骨架（无凭证，
/// 凭证需另行填入 password/private_key_path 后才能通过 validate）。
pub fn parse_ssh_addr(addr: &str) -> Result<DockerSshParams> {
    let rest = addr
        .strip_prefix("ssh://")
        .ok_or_else(|| DockerError::InvalidParams(format!("SSH 地址须以 ssh:// 开头: {addr}")))?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], Some(&rest[i..])),
        None => (rest, None),
    };
    let (username, hostport) = match authority.rsplit_once('@') {
        Some((u, h)) => (u.to_string(), h),
        None => (String::new(), authority),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        // 空 host（如 ssh://u@:2222）也走这里，随后被下面的 host 校验拒绝，
        // 不能落到默认分支把 ":2222" 当主机名
        Some((h, p)) => (
            h.to_string(),
            p.parse::<u16>()
                .map_err(|_| DockerError::InvalidParams(format!("SSH 端口无效: {addr}")))?,
        ),
        None => (hostport.to_string(), 22),
    };
    if host.trim().is_empty() || host.contains(char::is_whitespace) || port == 0 {
        return Err(DockerError::InvalidParams(format!("SSH 地址无效: {addr}")));
    }
    Ok(DockerSshParams {
        host,
        port,
        username,
        password: None,
        private_key_path: None,
        socket_path: path
            .filter(|p| p.len() > 1)
            .map(str::to_string)
            .unwrap_or_else(default_socket_path),
        remote_host: None,
        remote_port: None,
        host_key_policy: default_host_key_policy(),
    })
}

/// Docker TCP TLS（2376）证书配置：双向 TLS 三件套。
/// bollard `connect_with_ssl` 要求 CA + 客户端证书 + 私钥齐全
/// （与 docker --tlsverify 口径一致）；缺件在 validate 明确报错，
/// 绝不静默降级明文。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DockerTlsParams {
    #[serde(default)]
    pub ca_cert: Option<String>,
    #[serde(default)]
    pub client_cert: Option<String>,
    #[serde(default)]
    pub client_key: Option<String>,
    /// 是否校验服务端证书（false 对应 docker --tls 不校验；
    /// bollard 仍用 CA 建根证书池，verify=false 时 CA 可缺省用系统根）。
    #[serde(default = "default_true")]
    pub verify: bool,
}

impl DockerTlsParams {
    pub fn validate(&self) -> Result<()> {
        let check = |path: &Option<String>, what: &str, marker: &str| -> Result<()> {
            match path.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
                Some(path) => {
                    let content = std::fs::read_to_string(path).map_err(|e| {
                        DockerError::InvalidParams(format!(
                            "Docker TLS {what} 读取失败 {path}: {e}"
                        ))
                    })?;
                    if !content.contains(marker) {
                        return Err(DockerError::InvalidParams(format!(
                            "Docker TLS {what} 不是 PEM 格式（缺少 {marker}）: {path}"
                        )));
                    }
                    Ok(())
                }
                None => Err(DockerError::InvalidParams(format!(
                    "Docker TLS（2376）缺少{what}，请在连接配置中填写证书路径或设置 DOCKER_CERT_PATH"
                ))),
            }
        };
        if self.verify {
            check(&self.ca_cert, "CA 证书", "BEGIN CERTIFICATE")?;
        } else if self.ca_cert.is_some() {
            check(&self.ca_cert, "CA 证书", "BEGIN CERTIFICATE")?;
        }
        check(&self.client_cert, "客户端证书", "BEGIN CERTIFICATE")?;
        // 私钥 PEM 头有 PRIVATE KEY / RSA PRIVATE KEY / EC PRIVATE KEY 等
        check(&self.client_key, "客户端私钥", "PRIVATE KEY")?;
        Ok(())
    }

    /// 从连接 extra 解析 TLS 配置。来源优先级：
    /// `extra.tls{ca,cert,key,verify,cert_path}` >
    /// `extra.docker_tls_*` 扁平键 > `extra.config` 的
    /// sslEnabled/sslCa/sslCert/sslKey/sslMode >
    /// 证书目录（extra.tls.cert_path / DOCKER_CERT_PATH / ~/.docker）
    /// 下的 ca.pem/cert.pem/key.pem。
    /// `force` 为 true（端口 2376 或 https 主机）时即使无任何配置也
    /// 返回 Some（空三件套），validate 时明确报错而非明文降级。
    pub fn from_extra(extra: &serde_json::Value, force: bool) -> Option<Self> {
        let tls_obj = extra.get("tls").filter(|v| v.is_object());
        let config = extra.get("config");
        let get_str = |obj_keys: &[&str], flat: &str, cfg_key: &str| -> Option<String> {
            obj_keys
                .iter()
                .find_map(|k| tls_obj.and_then(|o| o.get(k)))
                .or_else(|| extra.get(flat))
                .or_else(|| config.and_then(|c| c.get(cfg_key)))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let enabled = force
            || tls_obj.is_some()
            || extra.get("docker_tls").and_then(|v| v.as_bool()) == Some(true)
            || extra.get("tls_enabled").and_then(|v| v.as_bool()) == Some(true)
            || config.and_then(|c| c.get("sslEnabled")).and_then(|v| v.as_bool()) == Some(true)
            || std::env::var_os("DOCKER_TLS_VERIFY").is_some();
        if !enabled {
            return None;
        }
        let cert_dir = get_str(&["cert_path", "certPath"], "docker_cert_path", "")
            .or_else(|| std::env::var("DOCKER_CERT_PATH").ok())
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|home| format!("{home}/.docker"))
            });
        let in_dir = |name: &str| -> Option<String> {
            let dir = cert_dir.as_deref()?;
            let path = format!("{}/{}", dir.trim_end_matches('/'), name);
            Path::new(&path).is_file().then_some(path)
        };
        let verify = tls_obj
            .and_then(|o| o.get("verify"))
            .and_then(|v| v.as_bool())
            .or_else(|| extra.get("docker_tls_verify").and_then(|v| v.as_bool()))
            .or_else(|| {
                config
                    .and_then(|c| c.get("sslMode"))
                    .and_then(|v| v.as_str())
                    .map(|mode| !matches!(mode, "不校验" | "no_verify" | "Require(不验证证书)"))
            })
            .unwrap_or(true);
        Some(DockerTlsParams {
            ca_cert: get_str(&["ca", "ca_cert", "caCert"], "docker_tls_ca", "sslCa")
                .or_else(|| in_dir("ca.pem")),
            client_cert: get_str(
                &["cert", "client_cert", "clientCert"],
                "docker_tls_cert",
                "sslCert",
            )
            .or_else(|| in_dir("cert.pem")),
            client_key: get_str(&["key", "client_key", "clientKey"], "docker_tls_key", "sslKey")
                .or_else(|| in_dir("key.pem")),
            verify,
        })
    }
}

/// Docker 代理：daemon 代理（连接 TCP/TLS daemon 时经代理转发）与
/// registry 代理（拉取/推送/构建时传给 compose/构建环境）分开配置。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DockerProxy {
    /// socks5 / http（空=不用）。
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    /// 绕过列表（逗号分隔，支持 *.example.com 与精确主机/IP）。
    #[serde(default)]
    pub no_proxy: String,
}

impl DockerProxy {
    pub fn enabled(&self) -> bool {
        !self.kind.trim().is_empty() && !self.host.trim().is_empty() && self.port != 0
    }
    pub fn validate(&self) -> Result<()> {
        if self.kind.trim().is_empty() {
            return Ok(());
        }
        if !matches!(self.kind.trim().to_ascii_lowercase().as_str(), "socks5" | "http") {
            return Err(DockerError::InvalidParams(format!("Docker 代理类型无效: {}", self.kind)));
        }
        if self.host.trim().is_empty() || self.host.contains(char::is_whitespace) || self.port == 0 {
            return Err(DockerError::InvalidParams("Docker 代理 host/port 无效".into()));
        }
        Ok(())
    }
    /// 目标主机是否绕过代理。
    pub fn bypasses(&self, target_host: &str) -> bool {
        let target = target_host.trim().to_ascii_lowercase();
        self.no_proxy.split(',').map(|v| v.trim().to_ascii_lowercase()).any(|rule| {
            if rule.is_empty() { return false; }
            if let Some(suffix) = rule.strip_prefix("*.").or_else(|| rule.strip_prefix('.')) {
                target == suffix || target.ends_with(&format!(".{suffix}"))
            } else {
                target == rule
            }
        })
    }
    /// 从连接 extra 解析代理（config.proxyMode/proxyHost/... 与扁平键）。
    pub fn from_extra(extra: &serde_json::Value) -> Option<Self> {
        let config = extra.get("config");
        let get = |cfg: &str, flat: &str| -> Option<String> {
            config.and_then(|c| c.get(cfg))
                .or_else(|| extra.get(flat))
                .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())))
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let mode = get("proxyMode", "proxy_mode").unwrap_or_default();
        let kind = match mode.to_ascii_lowercase().as_str() {
            "socks5" => "socks5",
            "http" | "https" => "http",
            _ => return None,
        };
        Some(Self {
            kind: kind.into(),
            host: get("proxyHost", "proxy_host").unwrap_or_default(),
            port: get("proxyPort", "proxy_port").and_then(|v| v.parse().ok()).unwrap_or(0),
            username: get("proxyUser", "proxy_user"),
            password: get("proxyPassword", "proxy_password"),
            no_proxy: get("proxyNoProxy", "no_proxy").unwrap_or_default(),
        })
    }
    /// registry 代理环境变量（compose/build 子进程用）。
    pub fn env_vars(&self) -> Vec<(String, String)> {
        if !self.enabled() {
            return Vec::new();
        }
        let auth = match (&self.username, &self.password) {
            (Some(u), Some(p)) => format!("{u}:{p}@"),
            (Some(u), None) => format!("{u}@"),
            _ => String::new(),
        };
        let url = format!("{}://{}{}:{}", self.kind.trim().to_ascii_lowercase(), auth, self.host, self.port);
        vec![
            ("HTTP_PROXY".into(), url.clone()),
            ("HTTPS_PROXY".into(), url),
            ("NO_PROXY".into(), self.no_proxy.clone()),
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DockerParams {
    #[serde(default)]
    pub endpoint: DockerEndpoint,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    /// SSH 跳板；设了则优先于 endpoint（endpoint 仅作 socket/TCP 目标提示，
    /// 见 [`DockerParams::from_asset_parts`] 的连接约定）。
    #[serde(default)]
    pub ssh: Option<DockerSshParams>,
    /// TCP TLS（2376）证书配置；设了则 endpoint 须为 Tcp 且走 HTTPS。
    #[serde(default)]
    pub tls: Option<DockerTlsParams>,
    /// daemon 连接代理（TCP/TLS 直连时经代理转发；Unix/命名管道/SSH 不适用）。
    #[serde(default)]
    pub proxy: Option<DockerProxy>,
    /// registry 代理（拉取/构建环境变量；daemon 拉取实际走 daemon 自身代理配置）。
    #[serde(default)]
    pub registry_proxy: Option<DockerProxy>,
}

impl Default for DockerParams {
    fn default() -> Self {
        Self {
            endpoint: DockerEndpoint::default(),
            timeout_secs: 30,
            ssh: None,
            tls: None,
            proxy: None,
            registry_proxy: None,
        }
    }
}

impl DockerParams {
    pub fn validate(&self) -> Result<()> {
        match &self.endpoint {
            DockerEndpoint::UnixSocket { path } => {
                if path.trim().is_empty() {
                    return Err(DockerError::InvalidParams("socket 路径不能为空".into()));
                }
            }
            DockerEndpoint::Tcp { addr } | DockerEndpoint::Ssh { addr } => {
                if addr.trim().is_empty() || addr.contains(char::is_whitespace) {
                    return Err(DockerError::InvalidParams("addr 无效".into()));
                }
            }
            DockerEndpoint::NamedPipe { path } => {
                if path.trim().is_empty() {
                    return Err(DockerError::InvalidParams("命名管道路径不能为空".into()));
                }
            }
        }
        if let Some(tls) = &self.tls {
            if !matches!(self.endpoint, DockerEndpoint::Tcp { .. }) || self.ssh.is_some() {
                return Err(DockerError::InvalidParams(
                    "Docker TLS 仅适用于 TCP 直连（Unix socket/命名管道/SSH 跳板不走 TLS）".into(),
                ));
            }
            tls.validate()?;
        }
        if self.timeout_secs == 0 {
            return Err(DockerError::InvalidParams("timeout_secs 不能为 0".into()));
        }
        if let Some(ssh) = &self.ssh {
            ssh.validate()?;
        }
        if let Some(proxy) = &self.proxy {
            proxy.validate()?;
            if proxy.enabled() && !matches!(self.endpoint, DockerEndpoint::Tcp { .. }) {
                return Err(DockerError::InvalidParams(
                    "Docker 代理仅适用于 TCP/TLS 直连（Unix socket/命名管道/SSH 跳板不走代理）".into()));
            }
        }
        if let Some(proxy) = &self.registry_proxy {
            proxy.validate()?;
        }
        Ok(())
    }

    /// 由连接字段构建连接参数（命令层统一入口）：
    /// - `extra.ssh` 有 host → SSH 跳板。此时连接 host 以 `/` 开头视为远端
    ///   socket 路径（extra 未显式给 socket_path 时）；host 为普通主机名且
    ///   extra 未给 socket_path/remote_* 时，视为远端 Docker TCP `host:port`。
    /// - 无 SSH：host 以 `/` 开头 → 本机 UnixSocket；host 非空 → Tcp `host:port`
    ///   （port 默认 2375）；host 为空 → 默认本机 socket。
    pub fn from_asset_parts(host: Option<&str>, port: Option<u16>, extra: &serde_json::Value) -> Self {
        let mut params = Self::default();
        let host = host.map(str::trim).filter(|h| !h.is_empty());
        if let Some(mut ssh) = DockerSshParams::from_extra(extra) {
            let extra_obj = extra.get("ssh");
            let explicit_socket = extra_obj
                .and_then(|o| o.get("socket_path"))
                .and_then(|v| v.as_str())
                .is_some_and(|v| !v.trim().is_empty())
                || extra.get("ssh_socket_path").and_then(|v| v.as_str()).is_some_and(|v| !v.trim().is_empty());
            match host {
                Some(h) if h.starts_with('/') => {
                    if !explicit_socket && ssh.remote_host.is_none() {
                        ssh.socket_path = h.to_string();
                    }
                }
                Some(h) => {
                    if !explicit_socket && ssh.remote_host.is_none() {
                        ssh.remote_host = Some(h.to_string());
                        ssh.remote_port = Some(port.unwrap_or(2375));
                    }
                }
                None => {}
            }
            params.ssh = Some(ssh);
            return params;
        }
        let config = extra.get("config");
        let cfg_str = |key: &str| -> Option<String> {
            config
                .and_then(|c| c.get(key))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let protocol = cfg_str("protocol").unwrap_or_default();
        // Windows 命名管道：host 为 npipe:// 或 \\.\pipe\ 路径，
        // 或配置协议选了命名管道（路径取 socketPath，缺省 docker_engine）
        let named_pipe_path = host
            .and_then(|h| {
                h.strip_prefix("npipe://")
                    .map(str::to_string)
                    .or_else(|| {
                        (h.starts_with("\\\\.\\pipe\\") || h.starts_with("//./pipe/"))
                            .then(|| h.to_string())
                    })
            })
            .or_else(|| {
                matches!(
                    protocol.as_str(),
                    "Named Pipe" | "Windows 命名管道" | "命名管道" | "npipe"
                )
                .then(|| {
                    cfg_str("socketPath")
                        .unwrap_or_else(|| "\\\\.\\pipe\\docker_engine".to_string())
                })
            });
        if let Some(path) = named_pipe_path {
            params.endpoint = DockerEndpoint::NamedPipe { path };
            return params;
        }
        if let Some(host) = host {
            if host.starts_with('/') {
                params.endpoint = DockerEndpoint::UnixSocket {
                    path: host.to_string(),
                };
                return params;
            }
            if let Some(rest) = host.strip_prefix("ssh://") {
                params.endpoint = DockerEndpoint::Ssh {
                    addr: format!("ssh://{rest}"),
                };
                return params;
            }
            // TCP：剥 https:// 前缀并强制 TLS；端口 2376 同样强制 TLS
            let (bare_host, https) = match host.strip_prefix("https://") {
                Some(rest) => (rest.trim_end_matches('/'), true),
                None => (
                    host.strip_prefix("tcp://")
                        .or_else(|| host.strip_prefix("http://"))
                        .unwrap_or(host)
                        .trim_end_matches('/'),
                    false,
                ),
            };
            // host 自带端口（host:2376）时以自带为准
            let (addr, effective_port) =
                match bare_host.rsplit_once(':').and_then(|(h, p)| {
                    p.parse::<u16>().ok().map(|port| (h.to_string(), port))
                }) {
                    Some((h, p)) if !h.is_empty() => (format!("{h}:{p}"), p),
                    _ => {
                        let p = port.unwrap_or(if https { 2376 } else { 2375 });
                        (format!("{bare_host}:{p}"), p)
                    }
                };
            params.endpoint = DockerEndpoint::Tcp { addr };
            params.tls = DockerTlsParams::from_extra(extra, https || effective_port == 2376);
            params.proxy = DockerProxy::from_extra(extra);
            params.registry_proxy = params.proxy.clone();
            return params;
        }
        // 无 host：配置协议为 TCP 时用 config 里的 host/port 兜底，
        // 否则默认本机 Unix socket（Windows 上默认命名管道）
        if protocol == "TCP" {
            if let Some(host) = cfg_str("host") {
                return Self::from_asset_parts(Some(&host), port, extra);
            }
        }
        #[cfg(windows)]
        {
            params.endpoint = DockerEndpoint::NamedPipe {
                path: "\\\\.\\pipe\\docker_engine".to_string(),
            };
        }
        params
    }

    /// 实际使用的跳板配置：`ssh` 字段优先；否则 endpoint 为 Ssh 时解析 addr，
    /// 并从 `ssh` 字段借凭证（此处 ssh 已为 None，故只剩 addr 骨架，
    /// 无凭证会在 validate 时真实报错）。
    pub(crate) fn effective_ssh(&self) -> Result<Option<DockerSshParams>> {
        if let Some(ssh) = &self.ssh {
            return Ok(Some(ssh.clone()));
        }
        match &self.endpoint {
            DockerEndpoint::Ssh { addr } => Ok(Some(parse_ssh_addr(addr)?)),
            _ => Ok(None),
        }
    }
}

/// SSH 隧道保活句柄：drop 时停止本地转发（SSH 连接随之释放）。
pub(crate) struct SshTunnel {
    pub(crate) _conn: Arc<lm_ssh::SshConnection>,
    pub(crate) forward: tokio::task::JoinHandle<()>,
}

impl Drop for SshTunnel {
    fn drop(&mut self) {
        self.forward.abort();
    }
}


