//! SSH 连接、终端 PTY、SFTP、本地/远程/动态端口转发、批量执行、服务器监控（russh 0.54 + russh-sftp 2）。
//!
//! 主机密钥策略（[`HostKeyPolicy`]）：
//! - `AcceptAndRecord`（默认）：接受任意主机密钥，但把 SHA256 指纹记录到
//!   [`SshConnection::host_key_fingerprint`]，调用方应持久化并在下次连接时改用严格模式比对（TOFU）。
//! - `Strict { expected_fingerprint }`：指纹与期望不一致直接拒绝连接。
//! - `RejectAll`：一律拒绝（仅用于测试/锁定场景）。

pub(crate) use std::collections::HashMap;
pub(crate) use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
pub(crate) use std::path::{Path, PathBuf};
pub(crate) use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
pub(crate) use std::sync::{Arc, Mutex};
pub(crate) use std::time::Duration;

pub(crate) use russh::client::{self, Handle};
pub(crate) use russh::keys::{decode_secret_key, load_secret_key, HashAlg, PrivateKeyWithHashAlg};
pub(crate) use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Disconnect};
pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use tokio::io::{AsyncReadExt, AsyncWriteExt};
pub(crate) use tokio::net::{TcpListener, TcpStream};

/// 认证方式后端：SSH Agent / keyboard-interactive(MFA) / 凭据。
pub mod auth;
pub use auth::{agent_identities, agent_identities_detailed, agent_test_sign, answer_ki_prompts, AgentIdentity, KiPrompt, SshAuthMode, SshCredential};

// 按功能拆分的子模块（单文件 ≤1000 行规范）；公开 API 经此处原样再导出，路径不变。
mod common;
mod hostkey;
mod params;
mod handler;
mod tunnel;
mod connection;
mod sftp;
mod forward;
mod terminal;
mod metrics;

pub use common::*;
pub use hostkey::*;
pub use params::*;
pub(crate) use handler::*;
pub use tunnel::*;
pub use connection::*;
pub use terminal::*;
pub use metrics::*;

#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(dead_code)]
mod mock_ssh;
#[cfg(test)]
mod mock_tests;
