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

pub mod telnet_proto {
    //! RFC 854 IAC 协商字节处理（纯函数，可单测）。

    pub const IAC: u8 = 255;
    pub const DONT: u8 = 254;
    pub const DO: u8 = 253;
    pub const WONT: u8 = 252;
    pub const WILL: u8 = 251;
    pub const SB: u8 = 250;
    pub const SE: u8 = 240;
    pub const OPT_ECHO: u8 = 1;
    pub const OPT_SUPPRESS_GO_AHEAD: u8 = 3;
    pub const OPT_TERMINAL_TYPE: u8 = 24;
    pub const OPT_WINDOW_SIZE: u8 = 31;
    pub const OPT_BINARY: u8 = 0;

    /// 对服务端协商的应答策略：接受 ECHO / SUPPRESS_GO_AHEAD / WINDOW_SIZE / TERMINAL_TYPE，
    /// 其余拒绝。返回要回写的字节（可能为空）。
    pub fn negotiation_reply(cmd: u8, opt: u8) -> Vec<u8> {
        let accept = matches!(
            opt,
            OPT_ECHO | OPT_SUPPRESS_GO_AHEAD | OPT_TERMINAL_TYPE | OPT_WINDOW_SIZE | OPT_BINARY
        );
        match cmd {
            WILL => vec![IAC, if accept { DO } else { DONT }, opt],
            DO => vec![IAC, if accept { WILL } else { WONT }, opt],
            _ => Vec::new(), // WONT/DONT 不回（避免协商环路）
        }
    }

    /// 过滤输入流中的 IAC 协商序列，返回 (纯数据, 需回写的协商应答)。
    /// 处理：IAC IAC -> 字面 255；IAC WILL/WONT/DO/DONT opt；IAC SB ... IAC SE 子协商整段丢弃；
    /// 其余 IAC 命令（2 字节）丢弃。末尾不完整的 IAC 序列保留在 `pending` 中由调用方下次拼上——
    /// 本函数为无状态版本：不完整尾巴直接丢弃，流式场景请用 [`IacFilter`]。
    pub fn filter_iac(input: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut filter = IacFilter::default();
        let (data, replies) = filter.feed(input);
        (data, replies)
    }

    /// 有状态 IAC 过滤器：跨包保留不完整协商序列。
    pub struct IacFilter {
        pending: Vec<u8>,
        in_subnegotiation: bool,
        sub_payload: Vec<u8>,
        /// 终端类型（TTYPE 子协商回复），默认 xterm-256color。
        pub terminal_type: String,
        /// 窗口尺寸（NAWS 子协商回复与 resize 发送）。
        pub cols: u16,
        pub rows: u16,
    }
    impl Default for IacFilter {
        fn default() -> Self {
            Self {
                pending: Vec::new(),
                in_subnegotiation: false,
                sub_payload: Vec::new(),
                terminal_type: "xterm-256color".into(),
                cols: 80,
                rows: 24,
            }
        }
    }
    /// NAWS 子协商字节：IAC SB 31 <cols:u16be> <rows:u16be> IAC SE（255 双写）。
    pub fn naws_bytes(cols: u16, rows: u16) -> Vec<u8> {
        let mut out = vec![IAC, SB, OPT_WINDOW_SIZE];
        for v in [cols, rows] {
            for b in v.to_be_bytes() {
                out.push(b);
                if b == IAC { out.push(IAC); }
            }
        }
        out.extend_from_slice(&[IAC, SE]);
        out
    }
    /// TTYPE IS 子协商字节。
    pub fn ttype_is_bytes(term: &str) -> Vec<u8> {
        let mut out = vec![IAC, SB, OPT_TERMINAL_TYPE, 0];
        out.extend_from_slice(&escape_iac(term.as_bytes()));
        out.extend_from_slice(&[IAC, SE]);
        out
    }

    impl IacFilter {
        pub fn feed(&mut self, input: &[u8]) -> (Vec<u8>, Vec<u8>) {
            let mut buf = std::mem::take(&mut self.pending);
            buf.extend_from_slice(input);
            let mut data = Vec::new();
            let mut replies = Vec::new();
            let mut i = 0;
            while i < buf.len() {
                if self.in_subnegotiation {
                    if buf[i] == IAC {
                        if i + 1 >= buf.len() {
                            break;
                        }
                        if buf[i + 1] == SE {
                            self.in_subnegotiation = false;
                            // TTYPE SEND(1) -> 回 TTYPE IS <term>
                            if self.sub_payload.first() == Some(&OPT_TERMINAL_TYPE)
                                && self.sub_payload.get(1) == Some(&1)
                            {
                                replies.extend(ttype_is_bytes(&self.terminal_type));
                            }
                            self.sub_payload.clear();
                            i += 2;
                            continue;
                        }
                        if buf[i + 1] == IAC {
                            self.sub_payload.push(IAC);
                        }
                        i += 2;
                        continue;
                    }
                    self.sub_payload.push(buf[i]);
                    i += 1;
                    continue;
                }
                if buf[i] != IAC {
                    data.push(buf[i]);
                    i += 1;
                    continue;
                }
                // buf[i] == IAC
                if i + 1 >= buf.len() {
                    break; // 不完整，留待下包
                }
                let cmd = buf[i + 1];
                match cmd {
                    IAC => {
                        data.push(IAC);
                        i += 2;
                    }
                    WILL | WONT | DO | DONT => {
                        if i + 2 >= buf.len() {
                            break;
                        }
                        replies.extend(negotiation_reply(cmd, buf[i + 2]));
                        // DO NAWS -> 立即发当前窗口尺寸
                        if cmd == DO && buf[i + 2] == OPT_WINDOW_SIZE {
                            replies.extend(naws_bytes(self.cols, self.rows));
                        }
                        i += 3;
                    }
                    SB => {
                        self.in_subnegotiation = true;
                        i += 2;
                    }
                    _ => {
                        i += 2; // 其他 2 字节命令丢弃
                    }
                }
            }
            self.pending = buf[i..].to_vec();
            (data, replies)
        }
    }

    /// 发送数据转义：字面 255 双写。
    pub fn escape_iac(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len());
        for &b in data {
            out.push(b);
            if b == IAC {
                out.push(IAC);
            }
        }
        out
    }
}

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

pub mod charset {
    //! 所选 charset 的真转码：接收增量解码（分包边界不乱码）、发送按编码编码。
    //! UTF-8/GBK/GB2312/GB18030 走 encoding_rs（GB2312 按 WHATWG 映射到 GBK 超集）；
    //! ISO-8859-1 与 ASCII 手工逐字节（encoding_rs 把 iso-8859-1 标签映射到
    //! windows-1252，0x80..=0x9F 段与真 Latin-1 不同，故不用它）。

    use encoding_rs::{CoderResult, Decoder, Encoding, GB18030, GBK, UTF_8};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Charset {
        Utf8,
        Gbk,
        Gb2312,
        Gb18030,
        Iso8859_1,
        Ascii,
    }

    pub const CHARSET_NAMES: [&str; 6] =
        ["UTF-8", "GBK", "GB2312", "GB18030", "ISO-8859-1", "ASCII"];

    impl Charset {
        /// 解析前端/配置里的编码名（大小写不敏感；Latin1/空/自动按 ISO-8859-1/UTF-8）。
        /// 未知名称返回 None，调用方应报错而不是静默回退。
        pub fn parse(name: &str) -> Option<Self> {
            match name.trim().to_ascii_uppercase().replace('_', "-").as_str() {
                "" | "自动" | "AUTO" | "UTF-8" | "UTF8" => Some(Self::Utf8),
                "GBK" => Some(Self::Gbk),
                "GB2312" | "GB-2312" | "EUC-CN" => Some(Self::Gb2312),
                "GB18030" | "GB-18030" => Some(Self::Gb18030),
                "ISO-8859-1" | "ISO8859-1" | "LATIN1" | "LATIN-1" => Some(Self::Iso8859_1),
                "ASCII" | "US-ASCII" => Some(Self::Ascii),
                _ => None,
            }
        }

        pub fn name(&self) -> &'static str {
            match self {
                Self::Utf8 => "UTF-8",
                Self::Gbk => "GBK",
                Self::Gb2312 => "GB2312",
                Self::Gb18030 => "GB18030",
                Self::Iso8859_1 => "ISO-8859-1",
                Self::Ascii => "ASCII",
            }
        }

        fn encoding(&self) -> Option<&'static Encoding> {
            match self {
                Self::Utf8 => Some(UTF_8),
                Self::Gbk | Self::Gb2312 => Some(GBK),
                Self::Gb18030 => Some(GB18030),
                Self::Iso8859_1 | Self::Ascii => None,
            }
        }

        /// 发送方向：Unicode 文本 -> 所选编码字节。无法表示的字符替换为 '?'，
        /// 不用 encoding_rs 默认的数值字符引用（&#...;）污染终端输入。
        pub fn encode(&self, text: &str) -> Vec<u8> {
            match self {
                Self::Iso8859_1 => text
                    .chars()
                    .map(|c| if (c as u32) <= 0xFF { c as u8 } else { b'?' })
                    .collect(),
                Self::Ascii => text
                    .chars()
                    .map(|c| if (c as u32) <= 0x7F { c as u8 } else { b'?' })
                    .collect(),
                _ => {
                    let enc = self.encoding().unwrap();
                    let (bytes, _, had_errors) = enc.encode(text);
                    if !had_errors {
                        return bytes.into_owned();
                    }
                    let mut out = Vec::with_capacity(bytes.len());
                    for c in text.chars() {
                        let mut buf = [0u8; 4];
                        let (b, _, err) = enc.encode(c.encode_utf8(&mut buf));
                        if err {
                            out.push(b'?');
                        } else {
                            out.extend_from_slice(&b);
                        }
                    }
                    out
                }
            }
        }

        pub fn decoder(&self) -> CharsetDecoder {
            CharsetDecoder {
                charset: *self,
                inner: self.encoding().map(|e| e.new_decoder()),
            }
        }

        /// 一次性解码（内部仍走增量解码器并 flush）。
        pub fn decode(&self, bytes: &[u8]) -> String {
            let mut d = self.decoder();
            let mut s = d.decode_chunk(bytes);
            s.push_str(&d.finish());
            s
        }
    }

    /// 增量解码器：跨包保留未完整的多字节序列，分包边界不产生替换字符。
    /// 切换编码时丢弃旧解码器、新建即可（新数据按新编码解）。
    pub struct CharsetDecoder {
        charset: Charset,
        inner: Option<Decoder>,
    }

    impl CharsetDecoder {
        pub fn charset(&self) -> Charset {
            self.charset
        }

        pub fn decode_chunk(&mut self, bytes: &[u8]) -> String {
            self.decode_inner(bytes, false)
        }

        /// 流结束时 flush：残缺序列产出 U+FFFD。
        pub fn finish(&mut self) -> String {
            self.decode_inner(&[], true)
        }

        fn decode_inner(&mut self, bytes: &[u8], last: bool) -> String {
            match self.charset {
                Charset::Iso8859_1 => bytes.iter().map(|&b| b as char).collect(),
                Charset::Ascii => bytes
                    .iter()
                    .map(|&b| if b <= 0x7F { b as char } else { '\u{FFFD}' })
                    .collect(),
                _ => {
                    let dec = self.inner.as_mut().expect("encoding_rs 解码器");
                    let mut out = String::new();
                    let mut rest = bytes;
                    loop {
                        // 预留足够空间，避免 OutputFull 时反复扩容
                        let need = dec
                            .max_utf8_buffer_length(rest.len())
                            .unwrap_or(rest.len() * 3 + 8);
                        out.reserve(need);
                        let (result, read, _) = dec.decode_to_string(rest, &mut out, last);
                        rest = &rest[read..];
                        match result {
                            CoderResult::InputEmpty => break,
                            CoderResult::OutputFull => continue,
                        }
                    }
                    out
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::telnet_proto::*;
    use super::*;

    #[test]
    fn iac_filter_strips_negotiation_and_replies() {
        // IAC WILL ECHO, "hi", IAC DO WINDOW_SIZE, IAC IAC, "!"
        let input = [IAC, WILL, OPT_ECHO, b'h', b'i', IAC, DO, OPT_WINDOW_SIZE, IAC, IAC, b'!'];
        let (data, replies) = filter_iac(&input);
        assert_eq!(data, vec![b'h', b'i', 255, b'!']);
        assert_eq!(
            replies,
            vec![IAC, DO, OPT_ECHO, IAC, WILL, OPT_WINDOW_SIZE,
                IAC, SB, OPT_WINDOW_SIZE, 0, 80, 0, 24, IAC, SE]
        );
    }

    #[test]
    fn iac_filter_rejects_unknown_and_subnegotiation() {
        // IAC WILL 99（未知选项应 DONT）, IAC SB 24 ... IAC SE, "ok"
        let input = [
            IAC, WILL, 99, IAC, SB, OPT_TERMINAL_TYPE, 0, b'x', IAC, SE, b'o', b'k',
        ];
        let (data, replies) = filter_iac(&input);
        assert_eq!(data, b"ok");
        assert_eq!(replies, vec![IAC, DONT, 99]);
    }

    #[test]
    fn iac_filter_cross_packet() {
        let mut f = IacFilter::default();
        let (d1, r1) = f.feed(&[b'a', IAC, WILL]);
        assert_eq!(d1, b"a");
        assert!(r1.is_empty());
        let (d2, r2) = f.feed(&[OPT_ECHO, b'b']);
        assert_eq!(d2, b"b");
        assert_eq!(r2, vec![IAC, DO, OPT_ECHO]);
    }

    #[test]
    fn escape_roundtrip() {
        let raw = [1u8, 255, 2, 255, 255];
        let escaped = escape_iac(&raw);
        let (data, _) = filter_iac(&escaped);
        assert_eq!(data, raw);
    }

    #[tokio::test]
    async fn telnet_connect_refused_is_err() {
        let params = TelnetParams {
            host: "127.0.0.1".into(),
            port: 1,
            connect_timeout_secs: 3,
            ..Default::default()
        };
        assert!(TelnetConnection::connect(&params).await.is_err());
    }

    #[tokio::test]
    async fn telnet_loopback_echo_with_negotiation() {
        // 本地起一个假 telnet 服务：先发协商，再回显收到的数据。
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            sock.write_all(&[IAC, WILL, OPT_ECHO]).await.unwrap();
            let mut buf = [0u8; 64];
            // 读协商应答 + 数据，整体回显
            let n = sock.read(&mut buf).await.unwrap();
            sock.write_all(&buf[..n]).await.unwrap();
        });
        let params = TelnetParams {
            host: "127.0.0.1".into(),
            port: addr.port(),
            connect_timeout_secs: 3,
            ..Default::default()
        };
        let mut conn = TelnetConnection::connect(&params).await.unwrap();
        conn.send(b"ping").await.unwrap();
        // 服务端回显里含协商应答字节，客户端过滤后应只剩 ping（可能分包，累积读）
        let mut got = Vec::new();
        for _ in 0..4 {
            match tokio::time::timeout(Duration::from_secs(2), conn.recv()).await {
                Ok(Ok(Some(chunk))) => {
                    got.extend(chunk);
                    if got.len() >= 4 {
                        break;
                    }
                }
                _ => break,
            }
        }
        assert_eq!(got, b"ping");
    }

    #[test]
    fn serial_params_validate_and_list() {
        let mut p = SerialParams {
            port_name: "/dev/ttyUSB0".into(),
            baud_rate: 115200,
            data_bits: 8,
            stop_bits: 1,
            parity: Parity::None,
            timeout_ms: 100,
            stop_bits_x2: 2,
            flow_control: FlowControl::None,
            dtr: None,
            rts: None,
        };
        assert!(p.validate().is_ok());
        p.data_bits = 9;
        assert!(p.validate().is_err());
        // 枚举真实执行（结果可为空）
        let _ = list_serial_ports().unwrap();
        // 打开不存在的串口真实 Err
        let bad = SerialParams {
            port_name: "/dev/lm-nonexistent-serial".into(),
            ..p.clone()
        };
        let bad = SerialParams { data_bits: 8, ..bad };
        assert!(SerialConnection::open(&bad).is_err());
    }

    #[test]
    fn charset_gbk_chinese_roundtrip() {
        use super::charset::Charset;
        let text = "中文测试·串口·终端 abc 123";
        for cs in [Charset::Gbk, Charset::Gb2312, Charset::Gb18030, Charset::Utf8] {
            let bytes = cs.encode(text);
            assert_eq!(cs.decode(&bytes), text, "{cs:?}");
        }
        // GBK 字节确实不是 UTF-8（真转码而非透传）
        assert_ne!(Charset::Gbk.encode("中文"), "中文".as_bytes());
        assert_eq!(Charset::Gbk.encode("中文"), vec![0xD6, 0xD0, 0xCE, 0xC4]);
    }

    #[test]
    fn charset_streaming_split_boundary_no_garbage() {
        use super::charset::Charset;
        // GBK 中文逐字节喂入：分包边界不能出替换字符
        let bytes = Charset::Gbk.encode("中文分包边界测试");
        let mut dec = Charset::Gbk.decoder();
        let mut out = String::new();
        for b in &bytes {
            out.push_str(&dec.decode_chunk(&[*b]));
        }
        out.push_str(&dec.finish());
        assert_eq!(out, "中文分包边界测试");
        assert!(!out.contains('\u{FFFD}'));
        // UTF-8 三字节字在中间断开同样不乱码
        let bytes = "终端".as_bytes();
        let mut dec = Charset::Utf8.decoder();
        let mut out = dec.decode_chunk(&bytes[..2]);
        out.push_str(&dec.decode_chunk(&bytes[2..]));
        out.push_str(&dec.finish());
        assert_eq!(out, "终端");
        // 残缺序列 finish 时才产出替换字符
        let mut dec = Charset::Gbk.decoder();
        assert_eq!(dec.decode_chunk(&[0xD6]), "");
        assert!(dec.finish().contains('\u{FFFD}'));
    }

    #[test]
    fn charset_latin1_ascii_and_parse() {
        use super::charset::Charset;
        // 真 ISO-8859-1：0x80 是控制符 U+0080，不是 windows-1252 的 €
        assert_eq!(Charset::Iso8859_1.decode(&[0x80, 0xE9]), "\u{80}\u{E9}");
        assert_eq!(Charset::Iso8859_1.encode("caf\u{E9}中"), vec![b'c', b'a', b'f', 0xE9, b'?']);
        assert_eq!(Charset::Ascii.decode(&[b'a', 0x80]), "a\u{FFFD}");
        assert_eq!(Charset::Ascii.encode("a中b"), b"a?b");
        assert_eq!(Charset::parse("latin1"), Some(Charset::Iso8859_1));
        assert_eq!(Charset::parse("GB18030"), Some(Charset::Gb18030));
        assert_eq!(Charset::parse(""), Some(Charset::Utf8));
        assert_eq!(Charset::parse("koi8-r"), None);
        // GBK 无法表示的字符编码为 ?，不出现数值字符引用
        let enc = Charset::Gbk.encode("a\u{1F600}b");
        assert_eq!(enc, b"a?b");
    }

    #[test]
    fn serial_params_from_extra_and_driver_mapping() {
        // 配置编辑器表单形态（extra.config 字符串）
        let extra = serde_json::json!({"config": {
            "baudRate": "9600", "dataBits": "7", "stopBits": "2", "parity": "偶校验(Even)"}});
        let p = SerialParams::from_extra("/dev/ttyUSB0", &extra).unwrap();
        assert_eq!(p.summary(), "9600 7E2");
        let (db, sb, par) = p.driver_settings();
        assert_eq!(format!("{db:?}"), "Seven");
        assert_eq!(format!("{sb:?}"), "Two");
        assert_eq!(format!("{par:?}"), "Even");
        // 顶层键数字形态
        let extra = serde_json::json!({"baud_rate": 57600, "data_bits": 8, "stop_bits": 1, "parity": "odd"});
        let p = SerialParams::from_extra("COM3", &extra).unwrap();
        assert_eq!(p.summary(), "57600 8O1");
        // 缺省 115200 8N1
        let p = SerialParams::from_extra("COM3", &serde_json::json!({})).unwrap();
        assert_eq!(p.summary(), "115200 8N1");
        // Mark/Space 与 1.5 停止位真解析（平台不支持时打开前明确报错）
        // 1.5 停止位仅 Windows DCB 支持：非 Windows 明确报错不静默降级
        let r = SerialParams::from_extra("COM3",
            &serde_json::json!({"config": {"stopBits": "1.5", "parity": "标记(Mark)",
                "flowControl": "硬件 RTS/CTS"}}));
        #[cfg(windows)]
        {
            let p = r.unwrap();
            assert_eq!(p.stop_bits_x2, 3);
            assert_eq!(p.parity, Parity::Mark);
            assert_eq!(p.flow_control, FlowControl::Hardware);
        }
        #[cfg(not(windows))]
        assert!(r.is_err());
        let p = SerialParams::from_extra("COM3",
            &serde_json::json!({"config": {"parity": "标记(Mark)",
                "flowControl": "软件 XON/XOFF"}}));
        #[cfg(any(target_os = "linux", windows))]
        {
            let p = p.unwrap();
            assert_eq!(p.parity, Parity::Mark);
            assert_eq!(p.flow_control, FlowControl::Software);
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        assert!(p.is_err());
        let bad = serde_json::json!({"config": {"dataBits": "9"}});
        assert!(SerialParams::from_extra("COM3", &bad).is_err());
    }

    #[test]
    fn platform_probe_and_service_parse() {
        assert_eq!(server_admin::parse_platform("Linux x\nsystemctl=yes"), server_admin::RemotePlatform::LinuxSystemd);
        assert_eq!(server_admin::parse_platform("Darwin\nlaunchctl=yes"), server_admin::RemotePlatform::MacOs);
        assert_eq!(server_admin::parse_platform("Microsoft Windows [Version 10]"), server_admin::RemotePlatform::Windows);
        let units = server_admin::parse_service_list(server_admin::RemotePlatform::LinuxSystemd,
            "nginx.service loaded active running A web server\n");
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].name, "nginx.service");
    }

    #[test]
    fn auto_login_state_machine_and_log_redaction() {
        let mut login = sessions::AutoLogin::new(vec![
            sessions::AutoLoginStep { expect: "login:".into(), send: "admin".into(), secret: false },
            sessions::AutoLoginStep { expect: "password:".into(), send: "s3cret".into(), secret: true },
        ]);
        assert_eq!(login.feed(b"switch login: ").map(|v| v.0), Some("admin".to_string()));
        assert_eq!(login.feed(b"Password: ").map(|v| v.0), Some("s3cret".to_string()));
        assert!(login.done);
        let dir = std::env::temp_dir().join(format!("lm-session-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.log");
        let mut log = sessions::SessionLog::open(path.clone(), 1024, vec!["s3cret".into()]);
        log.record("out", b"pw=s3cret ok");
        drop(log);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("s3cret"), "{text}");
        assert!(text.contains("******"));
        let _ = std::fs::remove_dir_all(&dir);
    }

}
