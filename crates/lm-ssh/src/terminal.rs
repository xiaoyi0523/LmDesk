//! PTY 终端会话、exec 通道与批量执行。

use super::*;

/// PTY 终端会话：write 发输入，read 读输出（None 表示会话结束），resize 同步窗口大小。
/// writer() 可克隆出独立写句柄，供命令层在读循环任务外写输入/resize。
pub struct TerminalSession {
    pub(crate) read_half: ChannelReadHalf,
    pub(crate) write_half: Arc<ChannelWriteHalf<client::Msg>>,
}

#[derive(Clone)]
pub struct TerminalWriter {
    pub(crate) write_half: Arc<ChannelWriteHalf<client::Msg>>,
}

impl TerminalWriter {
    pub async fn write(&self, data: &[u8]) -> Result<()> {
        self.write_half.data(data).await.map_err(|e| SshError::Channel(e.to_string()))
    }
    pub async fn resize(&self, cols: u32, rows: u32) -> Result<()> {
        if cols == 0 || rows == 0 {
            return Err(SshError::InvalidParams("cols/rows 不能为 0".into()));
        }
        self.write_half.window_change(cols, rows, 0, 0).await.map_err(|e| SshError::Channel(e.to_string()))
    }
    pub async fn close(&self) -> Result<()> {
        self.write_half.eof().await.map_err(|e| SshError::Channel(e.to_string()))?;
        self.write_half.close().await.map_err(|e| SshError::Channel(e.to_string()))
    }
}

impl TerminalSession {
    pub fn writer(&self) -> TerminalWriter {
        TerminalWriter { write_half: Arc::clone(&self.write_half) }
    }
    pub async fn write(&self, data: &[u8]) -> Result<()> {
        self.writer().write(data).await
    }
    pub async fn read(&mut self) -> Result<Option<Vec<u8>>> {
        while let Some(msg) = self.read_half.wait().await {
            match msg {
                ChannelMsg::Data { data } => return Ok(Some(data.to_vec())),
                ChannelMsg::ExtendedData { data, .. } => return Ok(Some(data.to_vec())),
                ChannelMsg::Eof | ChannelMsg::Close => return Ok(None),
                ChannelMsg::ExitStatus { .. } => return Ok(None),
                _ => continue,
            }
        }
        Ok(None)
    }
    pub async fn resize(&self, cols: u32, rows: u32) -> Result<()> {
        self.writer().resize(cols, rows).await
    }
    pub async fn close(&self) -> Result<()> {
        self.writer().close().await
    }
}

/// exec 双向通道：write 发 stdin，read 读 stdout（stderr 单独缓冲在 stderr_buf）。
pub struct ExecChannel {
    pub(crate) channel: Channel<client::Msg>,
}

impl ExecChannel {
    pub async fn write(&self, data: &[u8]) -> Result<()> {
        self.channel
            .data(data)
            .await
            .map_err(|e| SshError::Channel(e.to_string()))
    }
    /// 读一块 stdout；stderr 块以 Err(Channel) 形式返回其文本以便上层感知协议错误。
    /// 通道结束返回 Ok(None)。
    pub async fn read(&mut self) -> Result<Option<Vec<u8>>> {
        while let Some(msg) = self.channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => return Ok(Some(data.to_vec())),
                ChannelMsg::ExtendedData { data, ext: 1 } => {
                    return Err(SshError::Channel(
                        String::from_utf8_lossy(&data).into_owned(),
                    ))
                }
                ChannelMsg::Eof | ChannelMsg::Close => return Ok(None),
                _ => continue,
            }
        }
        Ok(None)
    }
    pub async fn eof(&self) -> Result<()> {
        self.channel
            .eof()
            .await
            .map_err(|e| SshError::Channel(e.to_string()))
    }
    /// 直接关闭通道（取消传输时中止远端 scp 进程）。
    pub async fn close(&self) -> Result<()> {
        self.channel
            .close()
            .await
            .map_err(|e| SshError::Channel(e.to_string()))
    }
}

/// 批量执行：对多台主机并发执行同一命令，逐台返回结果（单台失败不影响其他）。
pub async fn batch_exec(
    hosts: Vec<SshParams>,
    command: &str,
) -> Vec<(String, Result<ExecOutput>)> {
    let mut tasks = Vec::with_capacity(hosts.len());
    for params in hosts {
        let cmd = command.to_string();
        let label = format!("{}@{}:{}", params.username, params.host, params.port);
        tasks.push(tokio::spawn(async move {
            let result = async {
                let conn = SshConnection::connect(&params).await?;
                let out = conn.exec_command(&cmd).await;
                let _ = conn.disconnect().await;
                out
            }
            .await;
            (label, result)
        }));
    }
    let mut results = Vec::with_capacity(tasks.len());
    for t in tasks {
        match t.await {
            Ok(v) => results.push(v),
            Err(e) => results.push(("<task>".into(), Err(SshError::Channel(e.to_string())))),
        }
    }
    results
}
