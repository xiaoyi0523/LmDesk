//! 主机密钥策略与连接参数。

use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum HostKeyPolicy {
    /// 接受并记录指纹（TOFU 第一步），指纹见连接的 host_key_fingerprint。
    #[default]
    AcceptAndRecord,
    /// 严格模式：指纹必须与期望一致（如 "SHA256:xxxx"）。
    Strict { expected_fingerprint: String },
    /// 一律拒绝。
    RejectAll,
}

pub(crate) fn default_port() -> u16 {
    22
}
pub(crate) fn default_timeout() -> u64 {
    15
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshParams {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub private_key_path: Option<String>,
    #[serde(default)]
    pub private_key_pem: Option<String>,
    /// 私钥口令（加密私钥时需要）。
    #[serde(default)]
    pub private_key_passphrase: Option<String>,
    #[serde(default)]
    pub host_key_policy: HostKeyPolicy,
    #[serde(default = "default_timeout")]
    pub connect_timeout_secs: u64,
    /// SSH 心跳间隔秒（keepalive）；0 = 关闭。设置页「心跳间隔（秒）」真下发到 russh Config。
    #[serde(default = "default_keepalive")]
    pub keepalive_interval_secs: u64,
    /// 认证方式（默认 Auto：私钥→密码→MFA；Agent/MFA/凭据/不验证真接通）。
    #[serde(default)]
    pub auth_mode: SshAuthMode,
    /// SSH Agent socket 路径（Unix）/命名管道（Windows）；空则用
    /// SSH_AUTH_SOCK / OpenSSH 默认管道。
    #[serde(default)]
    pub agent_socket: Option<String>,
    /// MFA 一次性验证码（keyboard-interactive 验证码提示应答）。
    #[serde(default)]
    pub mfa_code: Option<String>,
    /// 转发 Agent：终端/exec 通道请求 auth-agent 转发，服务器开的
    /// agent 通道桥接到本机 Agent socket（agent_socket 或 SSH_AUTH_SOCK）。
    #[serde(default)]
    pub agent_forwarding: bool,
    /// 凭据材料（auth_mode=Credential 时命令层解析注入，也可直接给）。
    #[serde(default)]
    pub credential: Option<SshCredential>,
    /// 跳板机链（ProxyJump）：有序，每跳独立凭据与主机密钥策略，
    /// 逐跳 direct-tcpip 到下一跳，最终连到本机目标。空=直连。
    #[serde(default)]
    pub jump_hosts: Vec<SshParams>,
}

pub(crate) fn default_keepalive() -> u64 {
    30
}

impl SshParams {
    pub fn new(host: impl Into<String>, username: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            port: 22,
            username: username.into(),
            password: None,
            private_key_path: None,
            private_key_pem: None,
            private_key_passphrase: None,
            host_key_policy: HostKeyPolicy::default(),
            connect_timeout_secs: 15,
            keepalive_interval_secs: 30,
            auth_mode: SshAuthMode::Auto,
            agent_socket: None,
            mfa_code: None,
            agent_forwarding: false,
            credential: None,
            jump_hosts: Vec::new(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.host.trim().is_empty() || self.host.contains(char::is_whitespace) {
            return Err(SshError::InvalidParams("host 不能为空且不能含空白".into()));
        }
        if self.port == 0 {
            return Err(SshError::InvalidParams("port 不能为 0".into()));
        }
        if self.username.trim().is_empty() {
            return Err(SshError::InvalidParams("username 不能为空".into()));
        }
        let has_key = self.private_key_path.is_some() || self.private_key_pem.is_some();
        let cred_has_material = self
            .credential
            .as_ref()
            .is_some_and(|c| !c.is_empty());
        match self.auth_mode {
            SshAuthMode::None | SshAuthMode::Agent => {}
            SshAuthMode::Password => {
                if self.password.is_none() {
                    return Err(SshError::InvalidParams(
                        "密码认证方式需要填写密码".into(),
                    ));
                }
            }
            SshAuthMode::Key => {
                if !has_key {
                    return Err(SshError::InvalidParams(
                        "私钥认证方式需要填写私钥路径或 PEM 内容".into(),
                    ));
                }
            }
            SshAuthMode::KeyboardInteractive => {
                if self.password.is_none() && self.mfa_code.is_none() && !has_key {
                    return Err(SshError::InvalidParams(
                        "MFA/键盘交互认证需要填写密码或一次性验证码".into(),
                    ));
                }
            }
            SshAuthMode::Credential => {
                if !cred_has_material
                    && self.password.is_none()
                    && !has_key
                    && self.mfa_code.is_none()
                {
                    return Err(SshError::InvalidParams(
                        "凭据认证方式未解析到凭据材料（检查凭据选择是否有效）".into(),
                    ));
                }
            }
            SshAuthMode::Auto => {
                if self.password.is_none() && !has_key && self.mfa_code.is_none()
                    && self.agent_socket.is_none() && !cred_has_material
                {
                    return Err(SshError::InvalidParams(
                        "至少提供 password / private_key_path / private_key_pem 之一".into(),
                    ));
                }
            }
        }
        if self.private_key_path.is_some() && self.private_key_pem.is_some() {
            return Err(SshError::InvalidParams(
                "private_key_path 与 private_key_pem 不能同时提供".into(),
            ));
        }
        if let Some(p) = &self.private_key_path {
            if !Path::new(p).is_file() {
                return Err(SshError::InvalidParams(format!("私钥文件不存在: {p}")));
            }
        }
        if let Some(pem) = &self.private_key_pem {
            if !pem.contains("PRIVATE KEY") {
                return Err(SshError::InvalidParams("private_key_pem 不是私钥 PEM".into()));
            }
        }
        if self.connect_timeout_secs == 0 {
            return Err(SshError::InvalidParams("connect_timeout_secs 不能为 0".into()));
        }
        // 跳板机链校验：长度上限、循环引用（同 host:port:user 重复）、逐跳校验
        if self.jump_hosts.len() > 8 {
            return Err(SshError::InvalidParams("跳板机链过长（最多 8 跳）".into()));
        }
        {
            let mut seen = std::collections::HashSet::new();
            seen.insert((self.host.clone(), self.port, self.username.clone()));
            for (i, jump) in self.jump_hosts.iter().enumerate() {
                if !jump.jump_hosts.is_empty() {
                    return Err(SshError::InvalidParams(format!(
                        "第 {} 跳跳板机不能再嵌套跳板机链（请把链展平到顶层）", i + 1)));
                }
                jump.validate().map_err(|e| SshError::InvalidParams(
                    format!("第 {} 跳跳板机 {}:{} 参数无效: {e}", i + 1, jump.host, jump.port)))?;
                if !seen.insert((jump.host.clone(), jump.port, jump.username.clone())) {
                    return Err(SshError::InvalidParams(format!(
                        "跳板机链存在循环引用: {}:{}（{}）", jump.host, jump.port, jump.username)));
                }
            }
        }
        if let HostKeyPolicy::Strict { expected_fingerprint } = &self.host_key_policy {
            if expected_fingerprint.trim().is_empty() {
                return Err(SshError::InvalidParams("严格模式指纹不能为空".into()));
            }
        }
        Ok(())
    }
}
