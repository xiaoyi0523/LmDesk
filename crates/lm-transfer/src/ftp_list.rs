//! FTP LIST 行解析与远端路径拼接。

/// LIST 一行解析结果（递归删除用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtpListEntry {
    pub name: String,
    pub is_dir: bool,
    /// 文件字节数（LIST 行可解析时）；目录/解析不了为 None。
    pub size: Option<u64>,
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
        let size = line.split_whitespace().nth(4).and_then(|v| v.parse::<u64>().ok());
        return Some(FtpListEntry {
            name: name.to_string(),
            is_dir: first.starts_with('d'),
            size: if first.starts_with('d') { None } else { size },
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
        });
    }
    None
}

/// 拼接远端路径（FTP 一律 `/` 分隔）。
pub fn join_remote(base: &str, name: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), name)
}
