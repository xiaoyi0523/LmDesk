//! SSH 认证方式后端：SSH Agent（russh agent client）、
//! keyboard-interactive / MFA 真流程、凭据（credential）材料模型。
//!
//! - Agent：Unix 走 `SSH_AUTH_SOCK`（或显式 socket 路径）的
//!   AgentClient，逐个身份 `authenticate_publickey_with` 签名；
//!   Windows 走 OpenSSH 命名管道 `\\.\pipe\openssh-ssh-agent`，
//!   连不上再回退 Pageant（cfg(windows) 分支，Linux 不编译该路径）。
//! - MFA：`authenticate_keyboard_interactive_start/respond` 多轮
//!   InfoRequest 循环，按提示文本把密码 / 一次性验证码填入对应
//!   prompt；partial success（第一因子已过）时由连接层继续第二因子。
//! - 凭据：[`SshCredential`] 为可复用的认证材料（用户名/密码/私钥/
//!   口令/MFA 码），命令层按 credentialId 从连接库解析后
//!   `apply_credential` 注入 [`crate::SshParams`]。

use russh::client::{Handle, KeyboardInteractiveAuthResponse};
use russh::keys::agent::client::AgentClient;
use serde::{Deserialize, Serialize};

use crate::{Handler, Result, SshError, SshParams};

/// 认证方式（配置编辑器 authMode 口径）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SshAuthMode {
    /// 自动：私钥 → 密码 →（有 MFA 码时）keyboard-interactive；
    /// 显式给了 agent socket 时也试 Agent。
    #[default]
    Auto,
    Password,
    Key,
    /// MFA/2FA：keyboard-interactive 多轮应答。
    KeyboardInteractive,
    /// 凭据：材料由命令层解析 credentialId 后注入，链路同 Auto。
    Credential,
    Agent,
    /// 不验证：authenticate_none（仅无认证服务器）。
    None,
}

impl SshAuthMode {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Ok(SshAuthMode::Auto),
            "password" | "密码" => Ok(SshAuthMode::Password),
            "key" | "private_key" | "私钥" => Ok(SshAuthMode::Key),
            "mfa" | "2fa" | "keyboard-interactive" | "keyboard_interactive"
            | "键盘交互" => Ok(SshAuthMode::KeyboardInteractive),
            "credential" | "凭据" => Ok(SshAuthMode::Credential),
            "agent" | "ssh_agent" | "ssh agent" => Ok(SshAuthMode::Agent),
            "none" | "不验证" | "无认证" => Ok(SshAuthMode::None),
            "jumpkey" | "跳板机私钥" => Err(SshError::InvalidParams(
                "跳板机私钥认证尚未支持，请改用私钥/Agent/凭据".into(),
            )),
            other => Err(SshError::InvalidParams(format!(
                "SSH 认证方式不合法: {other}（应为 password/key/mfa/credential/agent/none）"
            ))),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            SshAuthMode::Auto => "auto",
            SshAuthMode::Password => "password",
            SshAuthMode::Key => "key",
            SshAuthMode::KeyboardInteractive => "mfa",
            SshAuthMode::Credential => "credential",
            SshAuthMode::Agent => "agent",
            SshAuthMode::None => "none",
        }
    }
}

/// 可复用凭据材料（凭据验证方式）：命令层从连接库中被引用的
/// SSH 连接（credentialId = 连接 id）或 extra.credential 内联对象解析。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SshCredential {
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub private_key_path: Option<String>,
    #[serde(default)]
    pub private_key_pem: Option<String>,
    #[serde(default)]
    pub private_key_passphrase: Option<String>,
    #[serde(default)]
    pub mfa_code: Option<String>,
}

impl SshCredential {
    pub fn is_empty(&self) -> bool {
        self.password.is_none()
            && self.private_key_path.is_none()
            && self.private_key_pem.is_none()
            && self.mfa_code.is_none()
    }

    /// 从 JSON 对象解析（extra.credential 内联形态，兼容 camelCase 键）。
    pub fn from_json(value: &serde_json::Value) -> Option<Self> {
        let get = |keys: &[&str]| -> Option<String> {
            keys.iter()
                .find_map(|k| value.get(k).and_then(|v| v.as_str()))
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let cred = SshCredential {
            username: get(&["username", "user"]),
            password: get(&["password"]),
            private_key_path: get(&["private_key_path", "privateKeyPath", "key_path"]),
            private_key_pem: get(&["private_key_pem", "privateKeyPem", "private_key"]),
            private_key_passphrase: get(&[
                "private_key_passphrase",
                "keyPassphrase",
                "passphrase",
            ]),
            mfa_code: get(&["mfa_code", "mfaCode", "otp", "totp"]),
        };
        if cred.is_empty() && cred.username.is_none() {
            None
        } else {
            Some(cred)
        }
    }
}

impl SshParams {
    /// 注入凭据材料：凭据字段覆盖连接自身对应字段（凭据即认证来源），
    /// 用户名仅在连接未填或凭据明确给出时以凭据为准。
    pub fn apply_credential(&mut self, cred: &SshCredential) {
        if let Some(username) = cred
            .username
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            self.username = username.to_string();
        }
        if cred.password.is_some() {
            self.password = cred.password.clone();
        }
        if cred.private_key_path.is_some() || cred.private_key_pem.is_some() {
            self.private_key_path = cred.private_key_path.clone();
            self.private_key_pem = cred.private_key_pem.clone();
        }
        if cred.private_key_passphrase.is_some() {
            self.private_key_passphrase = cred.private_key_passphrase.clone();
        }
        if cred.mfa_code.is_some() {
            self.mfa_code = cred.mfa_code.clone();
        }
    }
}

// ---------------------------------------------------------------------------
// SSH Agent
// ---------------------------------------------------------------------------

type DynAgent =
    AgentClient<Box<dyn russh::keys::agent::client::AgentStream + Send + Unpin + 'static>>;

/// 连接系统 SSH Agent：显式 socket 优先；Unix 缺省读 SSH_AUTH_SOCK；
/// Windows 缺省 OpenSSH 命名管道，连不上回退 Pageant。
pub async fn connect_agent(socket: Option<&str>) -> Result<DynAgent> {
    let socket_owned: Option<String> = socket
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let socket = socket_owned.as_deref();
    #[cfg(unix)]
    {
        let path = match socket {
            Some(path) => path.to_string(),
            None => std::env::var("SSH_AUTH_SOCK").map_err(|_| {
                SshError::Auth(
                    "SSH Agent 未运行：环境变量 SSH_AUTH_SOCK 未设置，请先启动 ssh-agent 并 ssh-add 密钥，或在连接配置里填写 Agent socket 路径"
                        .into(),
                )
            })?,
        };
        let client = AgentClient::connect_uds(&path).await.map_err(|e| {
            SshError::Auth(format!("连接 SSH Agent 失败（{path}）: {e}"))
        })?;
        Ok(client.dynamic())
    }
    #[cfg(windows)]
    {
        // Windows OpenSSH Agent 命名管道；显式 socket 可覆盖。
        // 无显式路径且管道连不上时回退 Pageant（PuTTY）。
        let pipe = socket.unwrap_or(r"\\.\pipe\openssh-ssh-agent");
        match AgentClient::connect_named_pipe(pipe).await {
            Ok(client) => Ok(client.dynamic()),
            Err(e) if socket.is_none() => {
                let _ = e;
                Ok(AgentClient::connect_pageant().await.dynamic())
            }
            Err(e) => Err(SshError::Auth(format!(
                "连接 SSH Agent 命名管道失败（{pipe}）: {e}"
            ))),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = socket;
        Err(SshError::Auth(
            "当前平台不支持 SSH Agent 认证".into(),
        ))
    }
}

/// 列出 Agent 中的身份（算法 + SHA256 指纹），供连接前自检/命令层展示。
pub async fn agent_identities(socket: Option<&str>) -> Result<Vec<String>> {
    let mut agent = connect_agent(socket).await?;
    let identities = agent
        .request_identities()
        .await
        .map_err(|e| SshError::Auth(format!("向 SSH Agent 请求身份失败: {e}")))?;
    Ok(identities
        .iter()
        .map(|key| {
            format!(
                "{} {}",
                key.algorithm(),
                key.fingerprint(russh::keys::HashAlg::Sha256)
            )
        })
        .collect())
}

/// Agent 身份详情（算法/指纹/注释/来源），供 Agent 管理界面展示。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AgentIdentity {
    pub algorithm: String,
    pub fingerprint: String,
    pub comment: String,
    pub source: String,
}

pub async fn agent_identities_detailed(socket: Option<&str>) -> Result<Vec<AgentIdentity>> {
    let mut agent = connect_agent(socket).await?;
    let identities = agent.request_identities().await
        .map_err(|e| SshError::Auth(format!("向 SSH Agent 请求身份失败: {e}")))?;
    let source = socket.map(|s| s.to_string())
        .or_else(|| std::env::var("SSH_AUTH_SOCK").ok())
        .unwrap_or_else(|| "系统 Agent（命名管道/Pageant）".into());
    Ok(identities.iter().map(|key| AgentIdentity {
        algorithm: key.algorithm().to_string(),
        fingerprint: key.fingerprint(russh::keys::HashAlg::Sha256).to_string(),
        comment: key.comment().to_string(),
        source: source.clone(),
    }).collect())
}

/// 测试签名：让 Agent 对固定挑战签名，验证身份可用（不连服务器）。
pub async fn agent_test_sign(socket: Option<&str>, fingerprint: Option<&str>) -> Result<String> {
    let mut agent = connect_agent(socket).await?;
    let identities = agent.request_identities().await
        .map_err(|e| SshError::Auth(format!("向 SSH Agent 请求身份失败: {e}")))?;
    let key = identities.iter().find(|k| fingerprint
        .map(|f| k.fingerprint(russh::keys::HashAlg::Sha256).to_string() == f)
        .unwrap_or(true))
        .ok_or_else(|| SshError::Auth("SSH Agent 中没有可测试的身份（先 ssh-add）".into()))?
        .clone();
    let challenge = b"lmdesk-agent-test-sign";
    agent.sign_request_signature(&key, None, challenge).await
        .map_err(|e| SshError::Auth(format!("Agent 测试签名失败: {e}")))?;
    Ok(format!("{} {} 签名成功", key.algorithm(),
        key.fingerprint(russh::keys::HashAlg::Sha256)))
}

/// 用 Agent 逐个身份尝试公钥认证。成功返回 Ok(true)；
/// 全部被拒返回 Ok(false) 并在 Err 串里带原因（由调用方决定是否继续其他方式）。
pub(crate) async fn auth_via_agent(
    handle: &mut Handle<Handler>,
    username: String,
    socket: Option<String>,
) -> std::result::Result<bool, String> {
    let socket = socket.as_deref();
    let mut agent = connect_agent(socket).await.map_err(|e| e.to_string())?;
    let identities = agent
        .request_identities()
        .await
        .map_err(|e| format!("向 SSH Agent 请求身份失败: {e}"))?;
    if identities.is_empty() {
        return Err(
            "SSH Agent 中没有身份，请先 ssh-add 私钥后再连接".into(),
        );
    }
    let mut last = String::new();
    for key in identities {
        // RSA 身份需协商签名哈希（rsa-sha2-256/512），其余算法传 None
        let hash = if key.algorithm().is_rsa() {
            handle
                .best_supported_rsa_hash()
                .await
                .map_err(|e| e.to_string())?
                .flatten()
        } else {
            None
        };
        match handle
            .authenticate_publickey_with(username.to_string(), key, hash, &mut agent)
            .await
        {
            Ok(result) if result.success() => return Ok(true),
            Ok(russh::client::AuthResult::Failure {
                partial_success: true,
                ..
            }) => {
                // 第一因子通过，还需第二因子：交回连接层继续
                return Ok(false);
            }
            Ok(_) => last = "Agent 身份被服务器拒绝".into(),
            Err(e) => last = format!("Agent 签名失败: {e}"),
        }
    }
    Err(last)
}

// ---------------------------------------------------------------------------
// keyboard-interactive / MFA
// ---------------------------------------------------------------------------

/// keyboard-interactive 一轮提示（展示/单测用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KiPrompt {
    pub prompt: String,
    pub echo: bool,
}

/// 按提示文本决定应答：验证码类提示填 MFA 码，密码类填密码，
/// 用户名类填用户名；无法识别时单提示填 MFA 码（无则密码），
/// 多提示的其余位置填空串，避免把密码误填进验证码框。
pub fn answer_ki_prompts(
    prompts: &[KiPrompt],
    username: &str,
    password: Option<&str>,
    mfa_code: Option<&str>,
) -> Vec<String> {
    prompts
        .iter()
        .map(|p| {
            let text = p.prompt.to_ascii_lowercase();
            let is_code = [
                "otp",
                "one-time",
                "one time",
                "verification code",
                "verify code",
                "token",
                "2fa",
                "mfa",
                "passcode",
                "authenticator",
                "验证码",
                "动态",
                "令牌",
            ]
            .iter()
            .any(|k| text.contains(k));
            let is_password = ["password", "passphrase", "密码", "口令"]
                .iter()
                .any(|k| text.contains(k));
            let is_username = ["username", "login", "用户名", "账号"]
                .iter()
                .any(|k| text.contains(k));
            if is_code {
                mfa_code.or(password).unwrap_or_default().to_string()
            } else if is_password {
                password.or(mfa_code).unwrap_or_default().to_string()
            } else if is_username {
                username.to_string()
            } else if prompts.len() == 1 {
                mfa_code.or(password).unwrap_or_default().to_string()
            } else {
                String::new()
            }
        })
        .collect()
}

/// keyboard-interactive 认证结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KiOutcome {
    Success,
    /// 第一因子通过，服务器要求继续其他方式（第二因子）。
    PartialSuccess,
    Failure,
}

/// 跑完整 keyboard-interactive 流程：多轮 InfoRequest 应答，
/// 上限 10 轮防服务器无限索要。
pub(crate) async fn auth_keyboard_interactive(
    handle: &mut Handle<Handler>,
    username: String,
    password: Option<String>,
    mfa_code: Option<String>,
) -> std::result::Result<KiOutcome, String> {
    let mut response = handle
        .authenticate_keyboard_interactive_start(username.clone(), None::<String>)
        .await
        .map_err(|e| format!("keyboard-interactive 启动失败: {e}"))?;
    for _round in 0..10 {
        match response {
            KeyboardInteractiveAuthResponse::Success => return Ok(KiOutcome::Success),
            KeyboardInteractiveAuthResponse::Failure {
                partial_success, ..
            } => {
                return Ok(if partial_success {
                    KiOutcome::PartialSuccess
                } else {
                    KiOutcome::Failure
                });
            }
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                let ki_prompts: Vec<KiPrompt> = prompts
                    .iter()
                    .map(|p| KiPrompt {
                        prompt: p.prompt.clone(),
                        echo: p.echo,
                    })
                    .collect();
                let answers = answer_ki_prompts(
                    &ki_prompts,
                    &username,
                    password.as_deref(),
                    mfa_code.as_deref(),
                );
                response = handle
                    .authenticate_keyboard_interactive_respond(answers)
                    .await
                    .map_err(|e| format!("keyboard-interactive 应答失败: {e}"))?;
            }
        }
    }
    Err("keyboard-interactive 轮次超过 10 轮仍未完成".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_mode_parse() {
        assert_eq!(SshAuthMode::parse("agent").unwrap(), SshAuthMode::Agent);
        assert_eq!(
            SshAuthMode::parse("mfa").unwrap(),
            SshAuthMode::KeyboardInteractive
        );
        assert_eq!(
            SshAuthMode::parse("credential").unwrap(),
            SshAuthMode::Credential
        );
        assert_eq!(SshAuthMode::parse("none").unwrap(), SshAuthMode::None);
        assert!(SshAuthMode::parse("jumpkey").is_err());
        assert!(SshAuthMode::parse("bogus").is_err());
    }

    #[test]
    fn credential_from_json_and_apply() {
        let cred = SshCredential::from_json(&serde_json::json!({
            "username": "ops",
            "privateKeyPath": "/home/u/.ssh/id_ed25519",
            "mfaCode": "123456"
        }))
        .unwrap();
        let mut params = SshParams::new("host", "root");
        params.password = Some("old".into());
        params.apply_credential(&cred);
        assert_eq!(params.username, "ops");
        assert_eq!(
            params.private_key_path.as_deref(),
            Some("/home/u/.ssh/id_ed25519")
        );
        assert_eq!(params.mfa_code.as_deref(), Some("123456"));
        // 凭据未给密码时保留连接自身密码
        assert_eq!(params.password.as_deref(), Some("old"));
        assert!(SshCredential::from_json(&serde_json::json!({})).is_none());
    }

    #[test]
    fn ki_prompt_answering() {
        let prompts = vec![
            KiPrompt {
                prompt: "Password: ".into(),
                echo: false,
            },
            KiPrompt {
                prompt: "Verification code: ".into(),
                echo: false,
            },
        ];
        assert_eq!(
            answer_ki_prompts(&prompts, "root", Some("pw"), Some("654321")),
            vec!["pw", "654321"]
        );
        // 中文提示 + 单提示
        let prompts = vec![KiPrompt {
            prompt: "请输入动态验证码: ".into(),
            echo: false,
        }];
        assert_eq!(
            answer_ki_prompts(&prompts, "root", Some("pw"), Some("111222")),
            vec!["111222"]
        );
        let prompts = vec![KiPrompt {
            prompt: "Response: ".into(),
            echo: false,
        }];
        assert_eq!(
            answer_ki_prompts(&prompts, "root", Some("pw"), None),
            vec!["pw"]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn agent_identities_via_mock_agent() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // 模拟 ssh-agent：读 REQUEST_IDENTITIES(11)，回 IDENTITIES_ANSWER(12)
        // 带一把 ed25519 公钥（keyblob = string "ssh-ed25519" + string 32B）
        let dir = std::env::temp_dir().join(format!("lm-ssh-agent-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("agent.sock");
        let _ = std::fs::remove_file(&sock);
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut len_buf = [0u8; 4];
            stream.read_exact(&mut len_buf).await.unwrap();
            let len = u32::from_be_bytes(len_buf) as usize;
            let mut body = vec![0u8; len];
            stream.read_exact(&mut body).await.unwrap();
            assert_eq!(body[0], 11, "应为 REQUEST_IDENTITIES");
            let mut keyblob = Vec::new();
            keyblob.extend_from_slice(&11u32.to_be_bytes());
            keyblob.extend_from_slice(b"ssh-ed25519");
            keyblob.extend_from_slice(&32u32.to_be_bytes());
            keyblob.extend_from_slice(&[7u8; 32]);
            let mut resp = vec![12u8];
            resp.extend_from_slice(&1u32.to_be_bytes());
            resp.extend_from_slice(&(keyblob.len() as u32).to_be_bytes());
            resp.extend_from_slice(&keyblob);
            resp.extend_from_slice(&4u32.to_be_bytes());
            resp.extend_from_slice(b"test");
            let mut frame = (resp.len() as u32).to_be_bytes().to_vec();
            frame.extend_from_slice(&resp);
            stream.write_all(&frame).await.unwrap();
        });
        let identities = agent_identities(Some(sock.to_str().unwrap()))
            .await
            .unwrap();
        server.await.unwrap();
        assert_eq!(identities.len(), 1);
        assert!(identities[0].contains("ssh-ed25519"), "{}", identities[0]);
        assert!(identities[0].contains("SHA256:"), "{}", identities[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn agent_missing_socket_is_auth_error() {
        let err = agent_identities(Some("/nonexistent/lm-agent.sock"))
            .await
            .unwrap_err();
        assert!(matches!(err, SshError::Auth(_)), "{err}");
    }
}

/// Agent 认证的 Send 包装：russh `authenticate_publickey_with` 的
/// Signer future 不保证 Send，直接 await 会让整个 connect future
/// 变为非 Send（批量执行 tokio::spawn 需要 Send）。故把 Handle
/// 移交 spawn_blocking + current_thread runtime 跑完再送回。
pub(crate) async fn auth_via_agent_blocking(
    mut handle: Handle<Handler>,
    username: String,
    socket: Option<String>,
) -> std::result::Result<(Handle<Handler>, std::result::Result<bool, String>), String> {
    let joined = tokio::task::spawn_blocking(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("创建 Agent 认证运行时失败: {e}"))?;
        let result = runtime.block_on(auth_via_agent(&mut handle, username, socket));
        Ok::<_, String>((handle, result))
    })
    .await
    .map_err(|e| format!("Agent 认证任务异常: {e}"))??;
    let (handle, result) = joined;
    // 普通认证失败也送回 Handle，连接层可继续其他方式；
    // 只有任务/运行时级失败（上方 ?）才丢 Handle。
    Ok((handle, result))
}
