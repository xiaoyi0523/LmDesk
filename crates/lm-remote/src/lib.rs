//! Telnet（真实 TCP + IAC 协商处理）、串口（serialport crate）、本地终端 PTY。

pub mod local_terminal;
pub mod log_script;
pub mod server_admin;
pub mod sessions;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    #[error("参数校验失败: {0}")]
    InvalidParams(String),
    #[error("连接失败: {0}")]
    Connect(String),
    #[error("未接通: {0}")]
    Unsupported(String),
    #[error("串口错误: {0}")]
    Serial(String),
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("连接超时")]
    Timeout,
}

pub type Result<T> = std::result::Result<T, RemoteError>;

// ---------- Telnet ----------

pub mod telnet_proto;

fn default_telnet_port() -> u16 {
    23
}
fn default_timeout() -> u64 {
    15
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelnetParams {
    pub host: String,
    #[serde(default = "default_telnet_port")]
    pub port: u16,
    #[serde(default = "default_timeout")]
    pub connect_timeout_secs: u64,
    #[serde(default = "default_term_type")]
    pub terminal_type: String,
    #[serde(default = "default_cols")]
    pub cols: u16,
    #[serde(default = "default_rows")]
    pub rows: u16,
    /// 本地回显（服务端不回显时前端本地显示输入）。
    #[serde(default)]
    pub local_echo: bool,
    /// 行尾模式："crlf" | "cr" | "lf"。
    #[serde(default = "default_line_ending")]
    pub line_ending: String,
    /// 字符编码标签（utf-8/gbk/...），命令层转码。
    #[serde(default = "default_charset_name")]
    pub charset: String,
    /// 保活心跳秒（0=关）：发 IAC NOP。
    #[serde(default)]
    pub keepalive_secs: u64,
}
fn default_term_type() -> String { "xterm-256color".into() }
fn default_cols() -> u16 { 80 }
fn default_rows() -> u16 { 24 }
fn default_line_ending() -> String { "crlf".into() }
fn default_charset_name() -> String { "utf-8".into() }
impl Default for TelnetParams {
    fn default() -> Self {
        Self {
            host: String::new(), port: default_telnet_port(),
            connect_timeout_secs: default_timeout(),
            terminal_type: default_term_type(), cols: default_cols(), rows: default_rows(),
            local_echo: false, line_ending: default_line_ending(),
            charset: default_charset_name(), keepalive_secs: 0,
        }
    }
}

impl TelnetParams {
    pub fn validate(&self) -> Result<()> {
        if self.host.trim().is_empty() || self.host.contains(char::is_whitespace) {
            return Err(RemoteError::InvalidParams("host 无效".into()));
        }
        if self.port == 0 {
            return Err(RemoteError::InvalidParams("port 不能为 0".into()));
        }
        if self.cols == 0 || self.rows == 0 {
            return Err(RemoteError::InvalidParams("cols/rows 不能为 0".into()));
        }
        if !matches!(self.line_ending.as_str(), "crlf" | "cr" | "lf") {
            return Err(RemoteError::InvalidParams(format!(
                "行尾模式无效: {}（应为 crlf/cr/lf）", self.line_ending)));
        }
        Ok(())
    }
    pub fn line_ending_bytes(&self) -> &'static [u8] {
        match self.line_ending.trim().to_ascii_lowercase().as_str() {
            "cr" => b"\r",
            "lf" => b"\n",
            "none" | "无" | "" => b"",
            _ => b"\r\n",
        }
    }
}

pub struct TelnetConnection {
    stream: TcpStream,
    filter: telnet_proto::IacFilter,
}

impl TelnetConnection {
    pub async fn connect(params: &TelnetParams) -> Result<Self> {
        params.validate()?;
        let stream = tokio::time::timeout(
            Duration::from_secs(params.connect_timeout_secs.max(1)),
            TcpStream::connect((params.host.as_str(), params.port)),
        )
        .await
        .map_err(|_| RemoteError::Timeout)?
        .map_err(|e| RemoteError::Connect(e.to_string()))?;
        let _ = stream.set_nodelay(true);
        let mut filter = telnet_proto::IacFilter::default();
        filter.terminal_type = params.terminal_type.clone();
        filter.cols = params.cols;
        filter.rows = params.rows;
        Ok(Self { stream, filter })
    }

    /// 发送数据（自动转义 IAC 字节）。
    pub async fn send(&mut self, data: &[u8]) -> Result<()> {
        self.stream
            .write_all(&telnet_proto::escape_iac(data))
            .await?;
        self.stream.flush().await?;
        Ok(())
    }

    /// 窗口缩放：更新 NAWS 并立即发送子协商。
    pub async fn resize(&mut self, cols: u16, rows: u16) -> Result<()> {
        self.filter.cols = cols.max(1);
        self.filter.rows = rows.max(1);
        let bytes = telnet_proto::naws_bytes(self.filter.cols, self.filter.rows);
        self.stream.write_all(&bytes).await?;
        self.stream.flush().await?;
        Ok(())
    }
    pub fn into_stream(self) -> (TcpStream, telnet_proto::IacFilter) {
        (self.stream, self.filter)
    }

    pub async fn send_line(&mut self, line: &str) -> Result<()> {
        let mut data = line.as_bytes().to_vec();
        data.extend_from_slice(b"\r\n");
        self.send(&data).await
    }

    /// 读一块纯数据（协商字节已过滤、应答已自动回写）。连接关闭返回 Ok(None)。
    pub async fn recv(&mut self) -> Result<Option<Vec<u8>>> {
        let mut buf = [0u8; 8192];
        loop {
            let n = self.stream.read(&mut buf).await?;
            if n == 0 {
                return Ok(None);
            }
            let (data, replies) = self.filter.feed(&buf[..n]);
            if !replies.is_empty() {
                self.stream.write_all(&replies).await?;
                self.stream.flush().await?;
            }
            if !data.is_empty() {
                return Ok(Some(data));
            }
            // 纯协商包，继续读
        }
    }
}

// ---------- 串口 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Parity {
    #[default]
    None,
    Odd,
    Even,
    Mark,
    Space,
}

/// 串口流控。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FlowControl {
    #[default]
    None,
    /// RTS/CTS 硬件流控。
    Hardware,
    /// XON/XOFF 软件流控。
    Software,
}
impl FlowControl {
    pub fn parse(raw: &str) -> Result<Self> {
        let v = raw.trim().to_ascii_lowercase();
        if v.is_empty() || v.contains("none") || v.contains("无") {
            Ok(Self::None)
        } else if v.contains("hardware") || v.contains("rts") || v.contains("硬件") {
            Ok(Self::Hardware)
        } else if v.contains("software") || v.contains("xon") || v.contains("软件") {
            Ok(Self::Software)
        } else {
            Err(RemoteError::InvalidParams(format!("未知流控方式: {raw}")))
        }
    }
    pub fn driver(&self) -> serialport::FlowControl {
        match self {
            Self::None => serialport::FlowControl::None,
            Self::Hardware => serialport::FlowControl::Hardware,
            Self::Software => serialport::FlowControl::Software,
        }
    }
}

impl Parity {
    /// 解析配置里的校验位写法：none/odd/even、N/O/E、无校验(None)/奇校验(Odd)/偶校验(Even)。
    /// Mark/Space 串口驱动（serialport）不支持，返回 Err 明说，不静默降级。
    pub fn parse(raw: &str) -> Result<Self> {
        let v = raw.trim().to_ascii_lowercase();
        if v.is_empty() || v == "n" || v.contains("none") || v.contains("无校验") {
            Ok(Self::None)
        } else if v == "o" || v.contains("odd") || v.contains("奇校验") {
            Ok(Self::Odd)
        } else if v == "e" || v.contains("even") || v.contains("偶校验") {
            Ok(Self::Even)
        } else if v == "m" || v.contains("mark") || v.contains("标记") {
            Ok(Self::Mark)
        } else if v == "s" || v.contains("space") || v.contains("空格") {
            Ok(Self::Space)
        } else {
            Err(RemoteError::InvalidParams(format!("未知校验位: {raw}")))
        }
    }

    pub fn letter(&self) -> char {
        match self {
            Self::None => 'N',
            Self::Odd => 'O',
            Self::Even => 'E',
            Self::Mark => 'M',
            Self::Space => 'S',
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialParams {
    /// 如 /dev/ttyUSB0、COM3。
    pub port_name: String,
    #[serde(default = "default_baud")]
    pub baud_rate: u32,
    #[serde(default = "default_data_bits")]
    pub data_bits: u8,
    #[serde(default = "default_stop_bits")]
    pub stop_bits: u8,
    #[serde(default)]
    pub parity: Parity,
    #[serde(default = "default_serial_timeout_ms")]
    pub timeout_ms: u64,
    /// 停止位 x2：2=1 位、3=1.5 位、4=2 位（stop_bits 为兼容字段）。
    #[serde(default = "default_stop_bits_x2")]
    pub stop_bits_x2: u8,
    #[serde(default)]
    pub flow_control: FlowControl,
    /// 打开时 DTR 电平（None 不改）。
    #[serde(default)]
    pub dtr: Option<bool>,
    #[serde(default)]
    pub rts: Option<bool>,
}
fn default_stop_bits_x2() -> u8 { 2 }

fn default_baud() -> u32 {
    115200
}
fn default_data_bits() -> u8 {
    8
}
fn default_stop_bits() -> u8 {
    1
}
fn default_serial_timeout_ms() -> u64 {
    1000
}

impl SerialParams {
    pub fn validate(&self) -> Result<()> {
        if self.port_name.trim().is_empty() {
            return Err(RemoteError::InvalidParams("port_name 不能为空".into()));
        }
        if self.baud_rate == 0 {
            return Err(RemoteError::InvalidParams("baud_rate 不能为 0".into()));
        }
        if !(5..=8).contains(&self.data_bits) {
            return Err(RemoteError::InvalidParams("data_bits 须为 5..=8".into()));
        }
        if !matches!(self.stop_bits_x2, 2 | 3 | 4) {
            return Err(RemoteError::InvalidParams("停止位须为 1 / 1.5 / 2".into()));
        }
        // 平台不支持的组合在打开前明确报错（不静默改相近值）
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        if matches!(self.parity, Parity::Mark | Parity::Space) {
            return Err(RemoteError::InvalidParams(
                "校验位 Mark/Space 在当前平台串口驱动不支持（Linux/Windows 支持）".into()));
        }
        #[cfg(not(target_os = "windows"))]
        if self.stop_bits_x2 == 3 {
            return Err(RemoteError::InvalidParams(
                "停止位 1.5 在当前平台不支持（Windows DCB 支持，termios 只有 1/2）".into()));
        }
        Ok(())
    }

    /// 从连接 extra 读取串口参数真下发：优先 extra.config（配置编辑器表单
    /// baudRate/dataBits/stopBits/parity 字符串），其次 extra 顶层键
    /// （baud_rate/data_bits/stop_bits/parity，数字或字符串均可）。
    /// 停止位 1.5 驱动不支持，明确报错不静默改 1。
    pub fn from_extra(port_name: &str, extra: &serde_json::Value) -> Result<Self> {
        let cfg = extra.get("config").cloned().unwrap_or(serde_json::Value::Null);
        let pick = |keys: &[&str]| -> Option<serde_json::Value> {
            for src in [&cfg, extra] {
                for k in keys {
                    if let Some(v) = src.get(k) {
                        if !v.is_null() && v.as_str().map(|t| !t.trim().is_empty()).unwrap_or(true) {
                            return Some(v.clone());
                        }
                    }
                }
            }
            None
        };
        let as_u32 = |v: &serde_json::Value| -> Option<u32> {
            v.as_u64().map(|n| n as u32).or_else(|| v.as_str()?.trim().parse().ok())
        };
        let baud_rate = pick(&["baudRate", "baud_rate"]).and_then(|v| as_u32(&v)).unwrap_or(115200);
        let data_bits = pick(&["dataBits", "data_bits"]).and_then(|v| as_u32(&v)).unwrap_or(8) as u8;
        let stop_bits = match pick(&["stopBits", "stop_bits"]) {
            None => 1,
            Some(v) => {
                let text = v.as_str().map(|t| t.trim().to_string())
                    .unwrap_or_else(|| v.to_string());
                match text.as_str() {
                    "1" | "1.0" => 1,
                    "2" | "2.0" => 2,
                    "1.5" => 1, // stop_bits_x2=3 在下方单独记录
                    other => return Err(RemoteError::InvalidParams(format!("未知停止位: {other}"))),
                }
            }
        };
        let parity = match pick(&["parity"]) {
            None => Parity::None,
            Some(v) => Parity::parse(v.as_str().unwrap_or(&v.to_string()))?,
        };
        let timeout_ms = pick(&["timeoutMs", "timeout_ms"]).and_then(|v| as_u32(&v)).unwrap_or(1000) as u64;
        let stop_bits_x2 = match pick(&["stopBits", "stop_bits"]) {
            Some(v) => {
                let text = v.as_str().map(|t| t.trim().to_string()).unwrap_or_else(|| v.to_string());
                match text.as_str() {
                    "1.5" => 3,
                    "2" | "2.0" => 4,
                    _ => 2,
                }
            }
            None => 2,
        };
        let flow_control = match pick(&["flowControl", "flow_control"]) {
            None => FlowControl::None,
            Some(v) => FlowControl::parse(v.as_str().unwrap_or(&v.to_string()))?,
        };
        let pick_bool = |keys: &[&str]| pick(keys).and_then(|v| v.as_bool());
        let params = Self {
            port_name: port_name.to_string(),
            baud_rate,
            data_bits,
            stop_bits,
            parity,
            timeout_ms,
            stop_bits_x2,
            flow_control,
            dtr: pick_bool(&["dtr"]),
            rts: pick_bool(&["rts"]),
        };
        params.validate()?;
        Ok(params)
    }

    /// 参数 -> serialport 驱动枚举（无硬件单测映射用，open 时真下发同一组值）。
    pub fn driver_settings(&self) -> (serialport::DataBits, serialport::StopBits, serialport::Parity) {
        let data_bits = match self.data_bits {
            5 => serialport::DataBits::Five,
            6 => serialport::DataBits::Six,
            7 => serialport::DataBits::Seven,
            _ => serialport::DataBits::Eight,
        };
        let stop_bits = if self.stop_bits == 2 {
            serialport::StopBits::Two
        } else {
            serialport::StopBits::One
        };
        let parity = match self.parity {
            Parity::None => serialport::Parity::None,
            Parity::Odd => serialport::Parity::Odd,
            Parity::Even => serialport::Parity::Even,
            // Mark/Space 先按 Even 打开，再由平台层 termios/DCB 改 CMSPAR/校验位
            Parity::Mark | Parity::Space => serialport::Parity::Even,
        };
        (data_bits, stop_bits, parity)
    }

    /// 如 "115200 8N1" / "9600 7E2"，UI 显示真实参数用。
    pub fn summary(&self) -> String {
        let stop = match self.stop_bits_x2 { 3 => "1.5", 4 => "2", _ => "1" };
        format!("{} {}{}{}", self.baud_rate, self.data_bits, self.parity.letter(), stop)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialPortInfo {
    pub port_name: String,
    pub port_type: String,
}

/// 列出系统串口（真实枚举；无串口时返回空 vec）。
pub fn list_serial_ports() -> Result<Vec<SerialPortInfo>> {
    let ports = serialport::available_ports()
        .map_err(|e| RemoteError::Serial(e.to_string()))?;
    Ok(ports
        .into_iter()
        .map(|p| SerialPortInfo {
            port_name: p.port_name,
            port_type: format!("{:?}", p.port_type),
        })
        .collect())
}

/// 串口连接（serialport 为同步 IO；读写为阻塞调用，调用方应在 spawn_blocking 中使用长读）。
pub struct SerialConnection {
    port: Box<dyn serialport::SerialPort>,
}

/// 串口输入信号状态。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct SerialSignals {
    pub cts: Option<bool>,
    pub dsr: Option<bool>,
    pub cd: Option<bool>,
    pub ri: Option<bool>,
}

impl SerialConnection {
    pub fn open(params: &SerialParams) -> Result<Self> {
        params.validate()?;
        let (data_bits, stop_bits, parity) = params.driver_settings();
        let builder = serialport::new(&params.port_name, params.baud_rate)
            .data_bits(data_bits)
            .stop_bits(stop_bits)
            .parity(parity)
            .flow_control(params.flow_control.driver())
            .timeout(Duration::from_millis(params.timeout_ms.max(1)));
        #[cfg(unix)]
        let mut port: Box<dyn serialport::SerialPort> = {
            let native = builder.open_native()
                .map_err(|e| RemoteError::Serial(format!("打开串口 {} 失败: {e}", params.port_name)))?;
            #[cfg(target_os = "linux")]
            apply_termios_mark_space(&native, params)?;
            Box::new(native)
        };
        #[cfg(windows)]
        let mut port: Box<dyn serialport::SerialPort> = {
            let native = builder.open_native()
                .map_err(|e| RemoteError::Serial(format!("打开串口 {} 失败: {e}", params.port_name)))?;
            apply_dcb_mark_space(&native, params)?;
            Box::new(native)
        };
        #[cfg(not(any(unix, windows)))]
        let mut port: Box<dyn serialport::SerialPort> = builder.open()
            .map_err(|e| RemoteError::Serial(e.to_string()))?;
        if let Some(dtr) = params.dtr {
            port.write_data_terminal_ready(dtr)
                .map_err(|e| RemoteError::Serial(format!("设置 DTR 失败: {e}")))?;
        }
        if let Some(rts) = params.rts {
            port.write_request_to_send(rts)
                .map_err(|e| RemoteError::Serial(format!("设置 RTS 失败: {e}")))?;
        }
        Ok(Self { port })
    }

    pub fn write(&mut self, data: &[u8]) -> Result<usize> {
        use std::io::Write;
        let n = self.port.write(data)?;
        self.port.flush()?;
        Ok(n)
    }

    /// 读一块数据；超时返回 Ok(0)。
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        use std::io::Read;
        match self.port.read(buf) {
            Ok(n) => Ok(n),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(0),
            Err(e) => Err(RemoteError::Io(e)),
        }
    }

    pub fn set_dtr(&mut self, level: bool) -> Result<()> {
        self.port.write_data_terminal_ready(level)
            .map_err(|e| RemoteError::Serial(format!("设置 DTR 失败: {e}")))
    }
    pub fn set_rts(&mut self, level: bool) -> Result<()> {
        self.port.write_request_to_send(level)
            .map_err(|e| RemoteError::Serial(format!("设置 RTS 失败: {e}")))
    }
    /// 读输入信号（平台/硬件不支持的为 None，界面标注）。
    pub fn signals(&mut self) -> SerialSignals {
        SerialSignals {
            cts: self.port.read_clear_to_send().ok(),
            dsr: self.port.read_data_set_ready().ok(),
            cd: self.port.read_carrier_detect().ok(),
            ri: self.port.read_ring_indicator().ok(),
        }
    }
    pub fn try_clone(&self) -> Result<Self> {
        Ok(Self {
            port: self.port.try_clone()
                .map_err(|e| RemoteError::Serial(format!("克隆串口句柄失败: {e}")))?,
        })
    }
}

/// Linux termios CMSPAR 实现 Mark/Space 校验（serialport 枚举没有）。
#[cfg(target_os = "linux")]
fn apply_termios_mark_space(port: &serialport::TTYPort, params: &SerialParams) -> Result<()> {
    use std::os::unix::io::AsRawFd;
    if !matches!(params.parity, Parity::Mark | Parity::Space) {
        return Ok(());
    }
    unsafe {
        let mut tio: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(port.as_raw_fd(), &mut tio) != 0 {
            return Err(RemoteError::Serial("tcgetattr 失败，无法设置 Mark/Space 校验".into()));
        }
        const CMSPAR: libc::tcflag_t = 0o10000000000;
        tio.c_cflag |= libc::PARENB | CMSPAR;
        if params.parity == Parity::Mark {
            tio.c_cflag |= libc::PARODD;
        } else {
            tio.c_cflag &= !libc::PARODD;
        }
        if libc::tcsetattr(port.as_raw_fd(), libc::TCSANOW, &tio) != 0 {
            return Err(RemoteError::Serial(
                "tcsetattr 失败：设备/驱动不支持 Mark/Space 校验".into()));
        }
    }
    Ok(())
}

/// Windows DCB 实现 Mark/Space 校验与 1.5 停止位。
#[cfg(windows)]
fn apply_dcb_mark_space(port: &serialport::COMPort, params: &SerialParams) -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    if !matches!(params.parity, Parity::Mark | Parity::Space) && params.stop_bits_x2 != 3 {
        return Ok(());
    }
    unsafe {
        use windows_sys::Win32::Devices::Communication::{
            GetCommState, SetCommState, DCB, MARKPARITY, SPACEPARITY, STOPBITS_15,
        };
        let handle = port.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
        let mut dcb: DCB = std::mem::zeroed();
        dcb.DCBlength = std::mem::size_of::<DCB>() as u32;
        if GetCommState(handle, &mut dcb) == 0 {
            return Err(RemoteError::Serial("GetCommState 失败，无法设置校验/停止位".into()));
        }
        match params.parity {
            Parity::Mark => dcb.Parity = MARKPARITY,
            Parity::Space => dcb.Parity = SPACEPARITY,
            _ => {}
        }
        if params.stop_bits_x2 == 3 {
            dcb.StopBits = STOPBITS_15 as u8;
        }
        if SetCommState(handle, &dcb) == 0 {
            return Err(RemoteError::Serial(
                "SetCommState 失败：设备/驱动不支持 Mark/Space 或 1.5 停止位".into()));
        }
    }
    Ok(())
}


// ---------- 终端字符编码（SSH/Telnet/串口共用，命令层调用） ----------

pub mod charset;

#[cfg(test)]
mod tests;
