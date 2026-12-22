use super::*;

/// 解析 `INSERT INTO t [(cols)] VALUES (...),(...)`：
/// 返回 (含 VALUES 的语句头, 行)——原生协议下服务端见 VALUES 后
/// 等客户端回送数据块，语句头不能去掉 VALUES。非此形态返回 None。
pub fn parse_insert_values(sql: &str) -> Option<(String, Vec<Vec<Json>>)> {
    let upper = sql.to_ascii_uppercase();
    if !upper.trim_start().starts_with("INSERT") {
        return None;
    }
    // 找顶层 VALUES 关键字
    let bytes = sql.as_bytes();
    let mut depth = 0i32;
    let mut in_quote = false;
    let mut i = 0;
    let mut values_at = None;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if in_quote {
            if ch == '\\' {
                i += 2;
                continue;
            }
            if ch == '\'' {
                in_quote = false;
            }
            i += 1;
            continue;
        }
        match ch {
            '\'' => in_quote = true,
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth == 0
                && upper[i..].starts_with("VALUES")
                && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
                && upper[i + 6..]
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_ascii_alphanumeric()) =>
            {
                values_at = Some(i);
                break;
            }
            _ => {}
        }
        i += 1;
    }
    let values_at = values_at?;
    let head = sql[..values_at + 6].trim().to_string();
    let rest = sql[values_at + 6..].trim().trim_end_matches(';').trim();
    let mut rows = Vec::new();
    for tuple in split_tuples(rest)? {
        let mut row = Vec::new();
        for literal in split_top_level(&tuple) {
            row.push(parse_literal(&literal));
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return None;
    }
    Some((head, rows))
}

pub(crate) fn split_tuples(text: &str) -> Option<Vec<String>> {
    let mut tuples = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] as char).is_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b',' {
            i += 1;
            continue;
        }
        if bytes[i] != b'(' {
            return None;
        }
        let start = i + 1;
        let mut depth = 1i32;
        let mut in_quote = false;
        i += 1;
        while i < bytes.len() && depth > 0 {
            let ch = bytes[i] as char;
            if in_quote {
                if ch == '\\' {
                    i += 2;
                    continue;
                }
                if ch == '\'' {
                    // '' 转义
                    if bytes.get(i + 1) == Some(&b'\'') {
                        i += 2;
                        continue;
                    }
                    in_quote = false;
                }
            } else {
                match ch {
                    '\'' => in_quote = true,
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
            }
            i += 1;
        }
        if depth != 0 {
            return None;
        }
        tuples.push(text[start..i - 1].to_string());
    }
    Some(tuples)
}

pub(crate) fn parse_literal(raw: &str) -> Json {
    let text = raw.trim();
    if text.eq_ignore_ascii_case("null") {
        return Json::Null;
    }
    if text.eq_ignore_ascii_case("true") {
        return json!(true);
    }
    if text.eq_ignore_ascii_case("false") {
        return json!(false);
    }
    if text.starts_with('\'') && text.ends_with('\'') && text.len() >= 2 {
        let inner = &text[1..text.len() - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some(other) => out.push(other),
                    None => out.push('\\'),
                },
                '\'' => {
                    // '' 已在 split 阶段保留，这里把双写还原为单引号
                    out.push('\'');
                }
                _ => out.push(ch),
            }
        }
        return Json::String(out.replace("''", "'"));
    }
    if let Ok(i) = text.parse::<i64>() {
        return json!(i);
    }
    if let Ok(u) = text.parse::<u64>() {
        return json!(u);
    }
    if let Ok(f) = text.parse::<f64>() {
        return json!(f);
    }
    Json::String(text.to_string())
}

