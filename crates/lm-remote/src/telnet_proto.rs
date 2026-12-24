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
    pub(super) pending: Vec<u8>,
    pub(super) in_subnegotiation: bool,
    pub(super) sub_payload: Vec<u8>,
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
