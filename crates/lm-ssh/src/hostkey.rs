//! SSH 主机密钥信任库（TOFU）：首次确认、严格比对、密钥变更阻断、
//! OpenSSH known_hosts 导入/导出、审计日志。命令层在认证前先 probe
//! 指纹（RejectAll 握手，密码/私钥签名不发送），查信任库决定放行/弹窗。

use super::*;

/// 一条信任记录。`key_openssh` 为 "algo base64"（导出 known_hosts 用），
/// 导入的记录同样带；仅指纹记录（旧数据）导出时跳过并计数。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostKeyRecord {
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    #[serde(default)]
    pub key_openssh: Option<String>,
    #[serde(default)]
    pub first_seen_unix: u64,
    #[serde(default)]
    pub last_confirmed_unix: u64,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub note: String,
}

/// probe 到的主机密钥（认证前）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostKeyInfo {
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    pub key_openssh: Option<String>,
}

/// 信任判定结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum HostKeyDecision {
    /// 已信任且指纹一致，可直接连接（Strict）。
    Trusted { record: HostKeyRecord },
    /// 未知主机：须用户确认指纹后写入信任库才能连接。
    Unknown { info: HostKeyInfo },
    /// 密钥已变更：阻断，须高风险确认更新记录。
    Changed { info: HostKeyInfo, existing: HostKeyRecord },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HostKeyStore {
    #[serde(default)]
    pub records: Vec<HostKeyRecord>,
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl HostKeyStore {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
    pub fn find(&self, host: &str, port: u16) -> Option<&HostKeyRecord> {
        self.records.iter().find(|r| r.host == host && r.port == port)
    }
    pub fn decide(&self, info: &HostKeyInfo) -> HostKeyDecision {
        match self.find(&info.host, info.port) {
            None => HostKeyDecision::Unknown { info: info.clone() },
            Some(r) if r.fingerprint == info.fingerprint => {
                HostKeyDecision::Trusted { record: r.clone() }
            }
            Some(r) => HostKeyDecision::Changed {
                info: info.clone(),
                existing: r.clone(),
            },
        }
    }
    /// 写入/更新信任记录（首次确认或密钥轮换确认后调用），返回旧记录。
    pub fn trust(&mut self, info: &HostKeyInfo, source: &str, note: &str) -> Option<HostKeyRecord> {
        let now = now_unix();
        if let Some(old) = self.records.iter_mut().find(|r| r.host == info.host && r.port == info.port) {
            let prev = old.clone();
            old.algorithm = info.algorithm.clone();
            old.fingerprint = info.fingerprint.clone();
            old.key_openssh = info.key_openssh.clone().or(prev.key_openssh.clone());
            old.last_confirmed_unix = now;
            old.source = source.to_string();
            if !note.is_empty() { old.note = note.to_string(); }
            return Some(prev);
        }
        self.records.push(HostKeyRecord {
            host: info.host.clone(),
            port: info.port,
            algorithm: info.algorithm.clone(),
            fingerprint: info.fingerprint.clone(),
            key_openssh: info.key_openssh.clone(),
            first_seen_unix: now,
            last_confirmed_unix: now,
            source: source.to_string(),
            note: note.to_string(),
        });
        None
    }
    pub fn revoke(&mut self, host: &str, port: u16) -> bool {
        let before = self.records.len();
        self.records.retain(|r| !(r.host == host && r.port == port));
        self.records.len() != before
    }
    /// 导入 OpenSSH known_hosts 文本：支持 `host algo base64`、
    /// `[host]:port algo base64`、逗号多主机；跳过哈希主机（|1|…）、
    /// @cert-authority/@revoked 与注释。返回 (导入数, 跳过数)。
    pub fn import_known_hosts(&mut self, text: &str) -> (usize, usize) {
        let (mut imported, mut skipped) = (0usize, 0usize);
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
                continue;
            }
            let mut parts = line.split_whitespace();
            let (Some(hosts), Some(algo), Some(b64)) = (parts.next(), parts.next(), parts.next())
            else { skipped += 1; continue };
            if hosts.starts_with("|1|") { skipped += 1; continue; }
            let Some(blob) = base64_decode(b64) else { skipped += 1; continue };
            // SSH 线格式校验：blob 须以长度前缀的算法名开头，与 algo 列一致，
            // 否则任意三词文本（如 "not a host key"）会被当信任记录导入
            let wire_ok = blob.len() >= 4 + algo.len()
                && u32::from_be_bytes([blob[0], blob[1], blob[2], blob[3]]) as usize == algo.len()
                && &blob[4..4 + algo.len()] == algo.as_bytes();
            if !wire_ok { skipped += 1; continue; }
            let fingerprint = format!("SHA256:{}", base64_encode_nopad(&sha256(&blob)));
            for h in hosts.split(',') {
                let (host, port) = parse_known_host(h);
                if host.is_empty() { skipped += 1; continue; }
                self.trust(&HostKeyInfo {
                    host, port,
                    algorithm: algo.to_string(),
                    fingerprint: fingerprint.clone(),
                    key_openssh: Some(format!("{algo} {b64}")),
                }, "known_hosts_import", "");
                imported += 1;
            }
        }
        (imported, skipped)
    }
    /// 导出 OpenSSH known_hosts 文本（无 key_openssh 的记录跳过）。
    /// 返回 (文本, 跳过数)。
    pub fn export_known_hosts(&self) -> (String, usize) {
        let mut out = String::new();
        let mut skipped = 0;
        for r in &self.records {
            match &r.key_openssh {
                Some(key) => {
                    let host = if r.port == 22 { r.host.clone() } else { format!("[{}]:{}", r.host, r.port) };
                    out.push_str(&format!("{host} {key}\n"));
                }
                None => skipped += 1,
            }
        }
        (out, skipped)
    }
}

fn parse_known_host(h: &str) -> (String, u16) {
    let h = h.trim();
    if let Some(rest) = h.strip_prefix('[') {
        if let Some((host, port)) = rest.split_once("]:") {
            return (host.to_string(), port.parse().unwrap_or(22));
        }
    }
    (h.to_string(), 22)
}

/// 审计日志追加一行 JSON（主机密钥确认/更新/撤销）。
pub fn append_host_key_audit(path: &Path, action: &str, info: &HostKeyInfo, old_fingerprint: Option<&str>) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let line = serde_json::json!({
        "ts_unix": now_unix(), "action": action,
        "host": info.host, "port": info.port, "algorithm": info.algorithm,
        "fingerprint": info.fingerprint, "old_fingerprint": old_fingerprint,
    });
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        use std::io::Write;
        let _ = writeln!(f, "{line}");
    }
}

// ---- base64 / SHA-256（known_hosts 指纹计算用，避免新增依赖）----
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(s.len());
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    for chunk in vals.chunks(4) {
        if chunk.len() < 2 { return None; }
        let n = chunk.iter().fold(0u32, |acc, &v| (acc << 6) | v as u32) << (6 * (4 - chunk.len()));
        out.push((n >> 16) as u8);
        if chunk.len() > 2 { out.push((n >> 8) as u8); }
        if chunk.len() > 3 { out.push(n as u8); }
    }
    Some(out)
}
pub fn base64_encode_nopad(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().fold(0u32, |acc, &b| (acc << 8) | b as u32) << (8 * (3 - chunk.len()));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 { out.push(T[(n >> 6) as usize & 63] as char); }
        if chunk.len() > 2 { out.push(T[n as usize & 63] as char); }
    }
    out
}
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
        0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
        0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
        0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
        0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
        0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
        0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
        0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19];
    let bitlen = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 { msg.push(0); }
    msg.extend_from_slice(&bitlen.to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i*4], block[i*4+1], block[i*4+2], block[i*4+3]]);
        }
        for i in 16..64 {
            let s0 = w[i-15].rotate_right(7) ^ w[i-15].rotate_right(18) ^ (w[i-15] >> 3);
            let s1 = w[i-2].rotate_right(17) ^ w[i-2].rotate_right(19) ^ (w[i-2] >> 10);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        for (hi, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *hi = hi.wrapping_add(v);
        }
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i*4..i*4+4].copy_from_slice(&v.to_be_bytes());
    }
    out
}
