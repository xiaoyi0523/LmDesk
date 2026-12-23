//! FTP / FTPS 显式 TLS（suppaftp 8, tokio 运行时，AUTH TLS + PBSZ 0 + PROT P，
//! 数据连接同样加密）、SCP（复用 lm-ssh 的 exec 通道实现经典 scp 协议）、传输队列。

pub(crate) use std::collections::VecDeque;
pub(crate) use std::path::{Path, PathBuf};
pub(crate) use std::sync::Arc;

pub(crate) use lm_ssh::{ExecChannel, SshConnection, SshParams};
pub use lm_ssh::{DirTransferStats, TransferCancel};
pub(crate) use serde::{Deserialize, Serialize};
// 用 rustls 流类型承载明文与 FTPS 两种连接：into_secure 前是明文 Tcp，
// AUTH TLS 后控制/数据连接切到 TLS（suppaftp 以流类型区分）。
pub(crate) use suppaftp::tokio::AsyncRustlsFtpStream;
pub(crate) use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

// 按功能拆分的子模块（单文件 ≤1000 行规范）；公开 API 经此处原样再导出，路径不变。
mod common;
mod ftp_params;
mod ftp_client;
mod ftp_raw;
mod ftp_list;
mod local_fs;
mod archive;
mod scp;
mod queue;
mod durable;
mod resumable;
mod sync_plan;

pub use common::*;
pub use ftp_params::*;
pub use ftp_client::*;
pub use ftp_list::*;
pub use local_fs::*;
pub use archive::*;
pub use scp::*;
pub use queue::*;
pub use durable::{canonical_target_key, BandwidthLimiter};
pub use resumable::*;
pub use sync_plan::*;

#[cfg(test)]
mod tests;
