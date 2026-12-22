//! FTP LIST 行解析与远端路径拼接。

/// LIST 一行解析结果（递归删除用）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FtpListEntry {
    pub name: String,
    pub is_dir: bool,
    /// 文件字节数（LIST 行可解析时）；目录/解析不了为 None。
    pub size: Option<u64>,
    #[serde(default)]
    pub mtime_unix: Option<u64>,
    #[serde(default)]
    pub permissions: Option<u32>,
    /// 原始行（解析失败时保留展示，不静默错位）。
    #[serde(default)]
    pub raw: Option<String>,
    #[serde(default)]
    pub parse_failed: bool,
    #[serde(default)]
    pub is_symlink: bool,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub permissions_text: Option<String>,
    /// LIST 文本时间（无 Unix 时间时展示）。
    #[serde(default)]
    pub mtime: Option<String>,
}
impl Default for FtpListEntry {
    fn default() -> Self {
        Self { name: String::new(), is_dir: false, size: None, mtime_unix: None,
            permissions: None, raw: None, parse_failed: false, is_symlink: false,
            owner: None, group: None, permissions_text: None, mtime: None }
    }
}

/// 解析 FTP LIST 行：支持 Unix（`drwxr-xr-x 2 user group 4096 Dec 20 11:15 name`，
/// 符号链接 `l... name -> target` 按文件处理）与 Windows
/// （`12-20-26 11:15AM <DIR> name` / `... 1234 name`）两种格式。
/// 解析不了返回 None（调用方跳过，不误删）。
pub fn parse_list_line(line: &str) -> Option<FtpListEntry> {
    let line = line.trim_end();
    if line.is_empty() {
        return None;
    }
    let mut parts = line.splitn(2, char::is_whitespace);
    let first = parts.next()?;
    // Unix: 首列 10 字符权限串
    if first.len() == 10
        && matches!(first.chars().next(), Some('d' | '-' | 'l' | 'b' | 'c' | 'p' | 's'))
        && first[1..].chars().all(|c| matches!(c, 'r' | 'w' | 'x' | 's' | 't' | 'S' | 'T' | '-'))
    {
        // 跳过 links/user/group/size/month/day/time 共 7 列，余下为文件名（可含空格）
        let mut rest = line;
        for _ in 0..8 {
            let idx = rest.find(char::is_whitespace)?;
            rest = rest[idx..].trim_start();
        }
        let name = rest.split(" -> ").next()?.trim();
        if name.is_empty() {
            return None;
        }
        let cols: Vec<&str> = line.split_whitespace().collect();
        let size = cols.get(4).and_then(|v| v.parse::<u64>().ok());
        return Some(FtpListEntry {
            name: name.to_string(),
            is_dir: first.starts_with('d'),
            size: if first.starts_with('d') { None } else { size },
            mtime_unix: None,
            permissions: parse_unix_permissions(first),
            raw: Some(line.to_string()),
            parse_failed: false,
            is_symlink: first.starts_with('l'),
            owner: cols.get(2).map(|v| v.to_string()),
            group: cols.get(3).map(|v| v.to_string()),
            permissions_text: Some(first.to_string()),
            mtime: Some(cols[5..8.min(cols.len())].join(" ")).filter(|v| !v.is_empty()),
        });
    }
    // Windows: MM-DD-YY hh:mmAM <DIR>|size name（文件名可含空格）
    let mut rest = line;
    let mut cols: Vec<&str> = Vec::new();
    for _ in 0..3 {
        rest = rest.trim_start();
        let idx = rest.find(char::is_whitespace).unwrap_or(rest.len());
        cols.push(&rest[..idx]);
        rest = &rest[idx..];
    }
    let name = rest.trim();
    if cols[0].len() == 8
        && cols[0].chars().filter(|c| *c == '-').count() == 2
        && (cols[1].ends_with("AM") || cols[1].ends_with("PM"))
        && !name.is_empty()
    {
        let is_dir = cols[2].eq_ignore_ascii_case("<DIR>");
        return Some(FtpListEntry {
            name: name.to_string(),
            is_dir,
            size: if is_dir { None } else { cols[2].parse::<u64>().ok() },
            mtime_unix: None,
            permissions: None,
            raw: Some(line.to_string()),
            parse_failed: false,
            mtime: Some(format!("{} {}", cols[0], cols[1])),
            ..Default::default()
        });
    }
    None
}

/// 拼接远端路径（FTP 一律 `/` 分隔）。
pub fn join_remote(base: &str, name: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), name)
}

/// 解析 MLSD 行：`type=file;size=123;modify=20261220111500;perm=adfr; name`
/// （事实区以 `;` 分隔、空格后为文件名，可含空格）。目录 type=dir/cdir/pdir。
pub fn parse_mlsd_line(line: &str) -> Option<FtpListEntry> {
    let (facts, name) = line.split_once("; ")?;
    if name.is_empty() {
        return None;
    }
    let mut entry = FtpListEntry {
        name: name.to_string(),
        raw: Some(line.to_string()),
        ..Default::default()
    };
    for fact in facts.split(';') {
        let Some((k, v)) = fact.split_once('=') else { continue };
        match k.trim().to_ascii_lowercase().as_str() {
            "type" => {
                entry.is_dir = matches!(v.trim(), "dir" | "cdir" | "pdir");
                entry.is_symlink = v.trim().contains("slink") || v.trim() == "OS.unix=slink";
            }
            "unix.owner" => entry.owner = Some(v.trim().to_string()),
            "unix.group" => entry.group = Some(v.trim().to_string()),
            "size" => entry.size = v.trim().parse().ok(),
            "modify" => entry.mtime_unix = parse_mlsd_time(v.trim()),
            "unix.mode" => {
                entry.permissions = u32::from_str_radix(v.trim(), 8).ok().map(|m| m & 0o7777)
            }
            _ => {}
        }
    }
    if entry.is_dir {
        entry.size = None;
    }
    Some(entry)
}

/// MLSD modify 时间 YYYYMMDDHHMMSS[.fff]（UTC）-> Unix 秒（无 chrono 依赖手算）。
pub fn parse_mlsd_time(s: &str) -> Option<u64> {
    if s.len() < 14 || !s[..14].chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n = |a: usize, b: usize| s[a..b].parse::<i64>().ok();
    let (y, mo, d, h, mi, sec) = (n(0, 4)?, n(4, 6)?, n(6, 8)?, n(8, 10)?, n(10, 12)?, n(12, 14)?);
    // days-from-civil（Howard Hinnant 算法）
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = if yy >= 0 { yy } else { yy - 399 } / 400;
    let yoe = yy - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let secs = days * 86400 + h * 3600 + mi * 60 + sec;
    u64::try_from(secs).ok()
}

/// 批量解析目录行：MLSD 优先逐行试，失败回退 LIST；都失败保留原始行
/// （parse_failed=true，name=原始文本），不静默错位成错误文件。
pub fn parse_dir_lines(lines: &[String], mlsd: bool) -> Vec<FtpListEntry> {
    lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let parsed = if mlsd {
                parse_mlsd_line(line).or_else(|| parse_list_line(line))
            } else {
                parse_list_line(line).or_else(|| parse_mlsd_line(line))
            };
            parsed.unwrap_or_else(|| FtpListEntry {
                name: line.clone(),
                raw: Some(line.clone()),
                parse_failed: true,
                ..Default::default()
            })
        })
        .collect()
}

/// Unix 权限串（drwxr-xr-x）-> 权限位。
pub fn parse_unix_permissions(perm: &str) -> Option<u32> {
    let b = perm.as_bytes();
    if b.len() != 10 { return None; }
    let mut mode = 0u32;
    for (i, &c) in b[1..].iter().enumerate() {
        let bit = 1u32 << (8 - i);
        match c {
            b'r' | b'w' | b'x' => mode |= bit,
            b's' => mode |= bit | if i < 3 { 0o4000 } else { 0o2000 },
            b't' => mode |= bit | 0o1000,
            b'S' => mode |= if i < 3 { 0o4000 } else { 0o2000 },
            b'T' => mode |= 0o1000,
            b'-' => {}
            _ => return None,
        }
    }
    Some(mode)
}
