//! Telnet / 串口长连接会话：持续输出事件、登录态保持、自动登录、
//! 会话日志（脱敏+轮转）。命令层以回调接收数据并 emit 到前端。

use super::*;
use std::io::Write as _;
use std::sync::{Arc, Mutex};

pub type DataCallback = Arc<dyn Fn(Vec<u8>) + Send + Sync>;
pub type CloseCallback = Arc<dyn Fn(String) + Send + Sync>;

// ---------- 自动登录 ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoLoginStep {
    /// 等待输出中出现该子串（大小写不敏感）。
    pub expect: String,
    /// 匹配后发送（自动补行尾由会话决定）。
    pub send: String,
    /// 敏感步骤（密码）：日志脱敏。
    #[serde(default)]
    pub secret: bool,
}

/// 自动登录状态机：按步骤匹配提示符并发送；超时/手动接管后停止。
#[derive(Debug)]
pub struct AutoLogin {
    steps: Vec<AutoLoginStep>,
    idx: usize,
    buffer: String,
    pub done: bool,
    pub failed: Option<String>,
}

impl AutoLogin {
    pub fn new(steps: Vec<AutoLoginStep>) -> Self {
        Self { done: steps.is_empty(), steps, idx: 0, buffer: String::new(), failed: None }
    }
    pub fn secrets(&self) -> Vec<String> {
        self.steps.iter().filter(|s| s.secret).map(|s| s.send.clone()).collect()
    }
    /// 喂入输出，返回应发送的 (内容, 是否敏感)。匹配失败提示（login incorrect 等）判定失败。
    pub fn feed(&mut self, output: &[u8]) -> Option<(String, bool)> {
        if self.done || self.failed.is_some() {
            return None;
        }
        self.buffer.push_str(&String::from_utf8_lossy(output));
        if self.buffer.len() > 8192 {
            self.buffer = self.buffer.split_off(self.buffer.len() - 4096);
        }
        let lower = self.buffer.to_ascii_lowercase();
        if ["login incorrect", "authentication failed", "access denied", "密码错误", "登录失败"]
            .iter().any(|p| lower.contains(p))
        {
            self.failed = Some("自动登录被拒绝（提示不匹配或凭据错误），已停止自动发送，请手动接管".into());
            return None;
        }
        let step = self.steps.get(self.idx)?;
        if lower.contains(&step.expect.to_ascii_lowercase()) {
            let out = (step.send.clone(), step.secret);
            self.idx += 1;
            self.buffer.clear();
            if self.idx >= self.steps.len() {
                self.done = true;
            }
            return Some(out);
        }
        None
    }
    pub fn cancel(&mut self) {
        self.done = true;
    }
    pub fn pending_expect(&self) -> Option<&str> {
        self.steps.get(self.idx).map(|s| s.expect.as_str())
    }
}

// ---------- 会话日志 ----------

/// 会话日志：时间戳+方向标记、敏感内容脱敏、大小轮转（.1 备份）。
pub struct SessionLog {
    path: std::path::PathBuf,
    max_bytes: u64,
    secrets: Vec<String>,
    file: Option<std::fs::File>,
    pub last_error: Option<String>,
    buffer: Vec<String>,
}

impl SessionLog {
    pub fn open(path: std::path::PathBuf, max_bytes: u64, secrets: Vec<String>) -> Self {
        let mut log = Self {
            path, max_bytes: if max_bytes == 0 { 10 * 1024 * 1024 } else { max_bytes },
            secrets, file: None, last_error: None, buffer: Vec::new(),
        };
        log.reopen();
        log
    }
    fn reopen(&mut self) {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::OpenOptions::new().create(true).append(true).open(&self.path) {
            Ok(f) => {
                self.file = Some(f);
                self.last_error = None;
                // 补写失败期间的缓冲
                let pending = std::mem::take(&mut self.buffer);
                for line in pending {
                    self.write_line(&line);
                }
            }
            Err(e) => {
                self.last_error = Some(format!("会话日志打开失败 {}: {e}", self.path.display()));
            }
        }
    }
    fn redact(&self, text: &str) -> String {
        let mut out = text.to_string();
        for secret in &self.secrets {
            if !secret.is_empty() {
                out = out.replace(secret, "******");
            }
        }
        out
    }
    fn write_line(&mut self, line: &str) {
        // 轮转
        if let Ok(meta) = std::fs::metadata(&self.path) {
            if meta.len() > self.max_bytes {
                self.file = None;
                let backup = self.path.with_extension("log.1");
                let _ = std::fs::rename(&self.path, &backup);
                self.reopen();
            }
        }
        match &mut self.file {
            Some(f) => {
                if let Err(e) = writeln!(f, "{line}") {
                    self.last_error = Some(format!("会话日志写入失败: {e}"));
                    if self.buffer.len() < 1000 {
                        self.buffer.push(line.to_string());
                    }
                } else {
                    let _ = f.flush();
                }
            }
            None => {
                if self.buffer.len() < 1000 {
                    self.buffer.push(line.to_string());
                }
            }
        }
    }
    pub fn record(&mut self, direction: &str, data: &[u8]) {
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let text = self.redact(&String::from_utf8_lossy(data));
        for line in text.lines() {
            self.write_line(&format!("[{ts}] [{direction}] {line}"));
        }
        if text.is_empty() {
            self.write_line(&format!("[{ts}] [{direction}] <{} bytes>", data.len()));
        }
    }
    pub fn set_path(&mut self, path: std::path::PathBuf) {
        self.path = path;
        self.file = None;
        self.reopen();
    }
}

// ---------- Telnet 长连接会话 ----------

pub struct TelnetSession {
    writer: Arc<tokio::sync::Mutex<tokio::net::tcp::OwnedWriteHalf>>,
    filter: Arc<Mutex<telnet_proto::IacFilter>>,
    closed: Arc<std::sync::atomic::AtomicBool>,
    pub params: TelnetParams,
    log: Arc<Mutex<Option<SessionLog>>>,
    auto_login: Arc<Mutex<Option<AutoLogin>>>,
}

impl TelnetSession {
    pub async fn open(
        params: TelnetParams,
        on_data: DataCallback,
        on_close: CloseCallback,
        auto_login_steps: Vec<AutoLoginStep>,
        log: Option<SessionLog>,
    ) -> Result<Arc<Self>> {
        let conn = TelnetConnection::connect(&params).await?;
        let (stream, filter) = conn.into_stream();
        let (mut read_half, write_half) = stream.into_split();
        let session = Arc::new(Self {
            writer: Arc::new(tokio::sync::Mutex::new(write_half)),
            filter: Arc::new(Mutex::new(filter)),
            closed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            params: params.clone(),
            log: Arc::new(Mutex::new(log)),
            auto_login: Arc::new(Mutex::new(
                if auto_login_steps.is_empty() { None } else { Some(AutoLogin::new(auto_login_steps)) },
            )),
        });
        // 读取任务：持续输出、协商应答、自动登录、日志、背压合并（8ms 窗口）
        {
            let session = session.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let reason;
                loop {
                    if session.closed.load(std::sync::atomic::Ordering::SeqCst) {
                        reason = "本地关闭".to_string();
                        break;
                    }
                    match tokio::time::timeout(Duration::from_millis(200), read_half.read(&mut buf)).await {
                        Ok(Ok(0)) => { reason = "服务端关闭连接".into(); break; }
                        Ok(Ok(n)) => {
                            let (data, replies) = {
                                let mut f = session.filter.lock().unwrap();
                                f.feed(&buf[..n])
                            };
                            if !replies.is_empty() {
                                let mut w = session.writer.lock().await;
                                let _ = w.write_all(&replies).await;
                                let _ = w.flush().await;
                            }
                            if !data.is_empty() {
                                if let Ok(mut log) = session.log.lock() {
                                    if let Some(log) = log.as_mut() { log.record("RX", &data); }
                                }
                                // 自动登录
                                let send = {
                                    let mut al = session.auto_login.lock().unwrap();
                                    al.as_mut().and_then(|a| a.feed(&data))
                                };
                                if let Some((text, _secret)) = send {
                                    let mut payload = text.into_bytes();
                                    payload.extend_from_slice(session.params.line_ending_bytes());
                                    let _ = session.write_raw(&payload).await;
                                }
                                on_data(data);
                            }
                        }
                        Ok(Err(e)) => { reason = format!("读取失败: {e}"); break; }
                        Err(_) => continue,
                    }
                }
                session.closed.store(true, std::sync::atomic::Ordering::SeqCst);
                on_close(reason);
            });
        }
        // 保活心跳 IAC NOP
        if params.keepalive_secs > 0 {
            let session = session.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(params.keepalive_secs)).await;
                    if session.closed.load(std::sync::atomic::Ordering::SeqCst) { break; }
                    let mut w = session.writer.lock().await;
                    if w.write_all(&[telnet_proto::IAC, 241]).await.is_err() { break; }
                    let _ = w.flush().await;
                }
            });
        }
        Ok(session)
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(std::sync::atomic::Ordering::SeqCst)
    }
    pub async fn write_raw(&self, data: &[u8]) -> Result<()> {
        if self.is_closed() {
            return Err(RemoteError::Connect("Telnet 会话已断开，请重连".into()));
        }
        if let Ok(mut log) = self.log.lock() {
            if let Some(log) = log.as_mut() { log.record("TX", data); }
        }
        let mut w = self.writer.lock().await;
        w.write_all(&telnet_proto::escape_iac(data)).await?;
        w.flush().await?;
        Ok(())
    }
    pub async fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        {
            let mut f = self.filter.lock().unwrap();
            f.cols = cols.max(1);
            f.rows = rows.max(1);
        }
        let bytes = telnet_proto::naws_bytes(cols.max(1), rows.max(1));
        let mut w = self.writer.lock().await;
        w.write_all(&bytes).await?;
        w.flush().await?;
        Ok(())
    }
    pub fn cancel_auto_login(&self) {
        if let Ok(mut al) = self.auto_login.lock() {
            if let Some(a) = al.as_mut() { a.cancel(); }
        }
    }
    pub fn auto_login_status(&self) -> (bool, Option<String>) {
        match self.auto_login.lock() {
            Ok(al) => match al.as_ref() {
                Some(a) => (a.done, a.failed.clone()),
                None => (true, None),
            },
            Err(_) => (true, None),
        }
    }
    pub async fn close(&self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut w = self.writer.lock().await;
        let _ = w.shutdown().await;
    }
}

// ---------- 串口长连接会话 ----------

pub struct SerialSession {
    writer: Arc<Mutex<SerialConnection>>,
    closed: Arc<std::sync::atomic::AtomicBool>,
    pub params: SerialParams,
    log: Arc<Mutex<Option<SessionLog>>>,
    auto_login: Arc<Mutex<Option<AutoLogin>>>,
}

impl SerialSession {
    /// 打开串口并启动后台读取线程（设备主动推送持续回调）。
    /// 同一端口重复打开由 OS 报错（占用），错误透传。
    pub fn open(
        params: SerialParams,
        on_data: DataCallback,
        on_close: CloseCallback,
        auto_login_steps: Vec<AutoLoginStep>,
        log: Option<SessionLog>,
    ) -> Result<Arc<Self>> {
        let mut conn = SerialConnection::open(&params)?;
        let mut reader = conn.try_clone()?;
        let session = Arc::new(Self {
            writer: Arc::new(Mutex::new(conn)),
            closed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            params: params.clone(),
            log: Arc::new(Mutex::new(log)),
            auto_login: Arc::new(Mutex::new(
                if auto_login_steps.is_empty() { None } else { Some(AutoLogin::new(auto_login_steps)) },
            )),
        });
        {
            let session = session.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let reason;
                loop {
                    if session.closed.load(std::sync::atomic::Ordering::SeqCst) {
                        reason = "本地关闭".to_string();
                        break;
                    }
                    match reader.read(&mut buf) {
                        Ok(0) => continue, // 超时无数据
                        Ok(n) => {
                            let data = buf[..n].to_vec();
                            if let Ok(mut log) = session.log.lock() {
                                if let Some(log) = log.as_mut() { log.record("RX", &data); }
                            }
                            let send = {
                                let mut al = session.auto_login.lock().unwrap();
                                al.as_mut().and_then(|a| a.feed(&data))
                            };
                            if let Some((text, _)) = send {
                                let mut payload = text.into_bytes();
                                payload.extend_from_slice(b"\r\n");
                                let _ = session.write_raw(&payload);
                            }
                            on_data(data);
                        }
                        Err(e) => {
                            reason = format!("串口读取失败（设备可能已拔出）: {e}");
                            break;
                        }
                    }
                }
                session.closed.store(true, std::sync::atomic::Ordering::SeqCst);
                on_close(reason);
            });
        }
        Ok(session)
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(std::sync::atomic::Ordering::SeqCst)
    }
    pub fn write_raw(&self, data: &[u8]) -> Result<usize> {
        if self.is_closed() {
            return Err(RemoteError::Serial("串口会话已断开，请重新打开".into()));
        }
        if let Ok(mut log) = self.log.lock() {
            if let Some(log) = log.as_mut() { log.record("TX", data); }
        }
        let mut w = self.writer.lock()
            .map_err(|_| RemoteError::Serial("串口会话锁中毒".into()))?;
        w.write(data)
    }
    pub fn set_signals(&self, dtr: Option<bool>, rts: Option<bool>) -> Result<SerialSignals> {
        let mut w = self.writer.lock()
            .map_err(|_| RemoteError::Serial("串口会话锁中毒".into()))?;
        if let Some(dtr) = dtr { w.set_dtr(dtr)?; }
        if let Some(rts) = rts { w.set_rts(rts)?; }
        Ok(w.signals())
    }
    pub fn signals(&self) -> SerialSignals {
        match self.writer.lock() {
            Ok(mut w) => w.signals(),
            Err(_) => SerialSignals::default(),
        }
    }
    pub fn cancel_auto_login(&self) {
        if let Ok(mut al) = self.auto_login.lock() {
            if let Some(a) = al.as_mut() { a.cancel(); }
        }
    }
    pub fn close(&self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// 十六进制字符串 -> 字节（串口/Telnet 十六进制发送）。
pub fn parse_hex(data: &str) -> Result<Vec<u8>> {
    let cleaned: String = data.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
    let cleaned = cleaned.strip_prefix("0x").unwrap_or(&cleaned);
    if cleaned.len() % 2 != 0 {
        return Err(RemoteError::InvalidParams("十六进制长度须为偶数".into()));
    }
    (0..cleaned.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&cleaned[i..i + 2], 16)
            .map_err(|_| RemoteError::InvalidParams(format!("十六进制无效: {}", &cleaned[i..i + 2]))))
        .collect()
}
pub fn to_hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}
