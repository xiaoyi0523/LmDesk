use super::*;

/// 交互式 exec 会话：`write` 发 stdin，`read` 读输出（`None` 表示会话结束），
/// `resize` 同步 TTY 窗口大小。[`ExecSession::writer`] 可克隆出独立写句柄，
/// 供命令层在读循环任务之外写输入/resize（与 lm-ssh `TerminalSession` 同风格）。
pub struct ExecSession {
    pub(crate) exec_id: String,
    pub(crate) output: Pin<
        Box<dyn futures_util::Stream<Item = std::result::Result<LogOutput, bollard::errors::Error>> + Send>,
    >,
    pub(crate) writer: ExecWriter,
}

/// [`ExecSession`] 的可克隆写句柄（多克隆共享同一 stdin，写入串行化）。
#[derive(Clone)]
pub struct ExecWriter {
    pub(crate) docker: Docker,
    pub(crate) exec_id: String,
    pub(crate) input: Arc<tokio::sync::Mutex<Pin<Box<dyn AsyncWrite + Send>>>>,
}

impl ExecWriter {
    pub async fn write(&self, data: &[u8]) -> Result<()> {
        let mut input = self.input.lock().await;
        input.write_all(data).await?;
        input.flush().await?;
        Ok(())
    }

    /// 调整 TTY 尺寸（仅 tty 会话有意义；非 tty 时 daemon 可能报错，原样返回）。
    pub async fn resize(&self, cols: u32, rows: u32) -> Result<()> {
        if cols == 0 || rows == 0 || cols > u32::from(u16::MAX) || rows > u32::from(u16::MAX) {
            return Err(DockerError::InvalidParams(format!(
                "cols/rows 无效: {cols}x{rows}"
            )));
        }
        api(self
            .docker
            .resize_exec(
                &self.exec_id,
                ResizeExecOptions { height: rows as u16, width: cols as u16 },
            )
            .await)
    }

    /// 关闭 stdin（半关闭）：进程读到 EOF 后通常自行退出，输出仍可继续 `read` 到结束。
    pub async fn close(&self) -> Result<()> {
        let mut input = self.input.lock().await;
        input.shutdown().await?;
        Ok(())
    }
}

impl ExecSession {
    pub fn exec_id(&self) -> &str {
        &self.exec_id
    }

    pub fn writer(&self) -> ExecWriter {
        self.writer.clone()
    }

    pub async fn write(&self, data: &[u8]) -> Result<()> {
        self.writer.write(data).await
    }

    /// 读一块输出（stdout/stderr 合并）；`Ok(None)` 表示 exec 已结束。
    pub async fn read(&mut self) -> Result<Option<Vec<u8>>> {
        while let Some(item) = self.output.next().await {
            let message = match api(item)? {
                LogOutput::StdOut { message }
                | LogOutput::StdErr { message }
                | LogOutput::Console { message }
                | LogOutput::StdIn { message } => message,
            };
            if !message.is_empty() {
                return Ok(Some(message.to_vec()));
            }
        }
        Ok(None)
    }

    pub async fn resize(&self, cols: u32, rows: u32) -> Result<()> {
        self.writer.resize(cols, rows).await
    }

    pub async fn close(&self) -> Result<()> {
        self.writer.close().await
    }
}

pub(crate) fn check_id(id: &str) -> Result<()> {
    if id.trim().is_empty() {
        return Err(DockerError::InvalidParams("容器/镜像 id 不能为空".into()));
    }
    Ok(())
}

/// Docker 网络/卷名校验（daemon 规则 `[a-zA-Z0-9][a-zA-Z0-9_.-]+`，纯函数）。
/// 网络 id（hex）同样满足该规则，故 remove_network 也可共用。
pub fn check_resource_name(name: &str, kind: &str) -> Result<()> {
    let mut chars = name.chars();
    let valid = name.len() >= 2
        && chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if !valid {
        return Err(DockerError::InvalidParams(format!(
            "{kind}名称无效: {name:?}（须以字母/数字开头，仅含字母、数字、_ . -，至少 2 字符）"
        )));
    }
    Ok(())
}

