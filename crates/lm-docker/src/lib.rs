#![allow(deprecated)] // bollard 0.19 旧 options 结构体已弃用但仍可用，后续迁 query_parameters builder
//! Docker 容器/镜像/网络/卷/Exec（bollard 0.19）与 Compose 启停（docker compose CLI 子进程）。
//!
//! 连接方式 [`DockerParams`]：
//! - `UnixSocket`：本机 unix socket（默认 /var/run/docker.sock），socket 不存在时连接真实报错。
//! - `Tcp`：tcp://host:2375 明文 HTTP；2376 / https / 显式 TLS 配置走
//!   bollard `connect_with_ssl` 双向 TLS（CA/客户端证书/私钥真消费）。
//! - `NamedPipe`：Windows 命名管道（默认 `\\.\pipe\docker_engine`），
//!   cfg(windows) 真连接，非 Windows 明确报错。
//! - SSH 跳板（[`DockerParams::ssh`]，或 `Ssh` endpoint 的 ssh://user@host[:port]）：
//!   用 lm-ssh（russh）连远端主机，本地随机端口经 direct-streamlocal 通道转发到
//!   远端 docker.sock（默认 /var/run/docker.sock，需 sshd AllowStreamLocalForwarding，
//!   OpenSSH 默认开），或经 direct-tcpip 转发到远端 Docker TCP 端口；bollard 再连
//!   本地转发端口。隧道随 [`DockerClient`] 存活，drop 时停止转发。
//!   （bollard 自带 ssh feature 依赖外部 openssh 命令，故不用。）
//!
//! 连接约定：`extra.ssh = {host, port, username, password?, private_key_path?,
//! socket_path?, remote_host?, remote_port?}`，见 [`DockerSshParams::from_extra`] 与
//! [`DockerParams::from_asset_parts`]。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bollard::container::{
    ListContainersOptions, LogOutput, LogsOptions, RemoveContainerOptions, RenameContainerOptions,
    RestartContainerOptions, StatsOptions, StopContainerOptions,
};
use bollard::exec::{CreateExecOptions, ResizeExecOptions, StartExecOptions, StartExecResults};
use bollard::image::{
    CommitContainerOptions, CreateImageOptions, ImportImageOptions, ListImagesOptions,
    PruneImagesOptions, PushImageOptions, RemoveImageOptions, TagImageOptions,
};
use bollard::{Docker, API_DEFAULT_VERSION};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncWrite, AsyncWriteExt};

mod params;
pub use params::*;
mod container_params;
pub use container_params::*;
mod client;
pub use client::*;
mod exec;
pub use exec::*;
mod compose;
pub use compose::*;
mod proxy;
pub use proxy::{dial_via_proxy, start_proxy_forward};
mod progress;
pub use progress::*;
mod advanced;
pub use advanced::*;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod cov_tests;

/// 测试间串行化进程级 PATH 修改：cov_tests 往 PATH 前置假 docker CLI，
/// tests 则把 PATH 隔离到空目录模拟无 docker CLI；不共用一把锁时两边
/// 并行会互相污染（假 docker 让“无 CLI”用例假成功 / 空 PATH 让假
/// docker 用例找不到命令）。
#[cfg(test)]
pub(crate) static PATH_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
