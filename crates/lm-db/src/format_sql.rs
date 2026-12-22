//! 真词法 SQL 格式化（半成品审计数据源第 12 条）：
//! 按方言词法 token 化（字符串/引用标识符/注释/占位符为原子 token），
//! 只调整关键字大小写、缩进与换行，字符串字面量与注释内容逐字节
//! 保留；格式化前后做 token 等价校验，不等价则放弃并返回原文。

use super::*;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    /// 字符串字面量 / 引用标识符 / 注释：逐字节保留。
    Verbatim(String),
    Word(String),
    Number(String),
    Symbol(String),
}

fn tokenize(sql: &str) -> Result<Vec<Tok>> {
    let chars: Vec<char> = sql.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        // 行注释
        if ch == '-' && next == Some('-') {
            let start = i;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            toks.push(Tok::Verbatim(chars[start..i].iter().collect()));
            continue;
        }
        // 块注释
        if ch == '/' && next == Some('*') {
            let start = i;
            i += 2;
            let mut closed = false;
            while i + 1 < chars.len() {
                if chars[i] == '*' && chars[i + 1] == '/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err(DbError::Query("块注释未闭合，无法格式化".into()));
            }
            toks.push(Tok::Verbatim(chars[start..i].iter().collect()));
            continue;
        }
        // 字符串 / 引用标识符（'' "" `` ]] 转义，\' 反斜杠转义）
        if matches!(ch, '\'' | '"' | '`' | '[') {
            let close = if ch == '[' { ']' } else { ch };
            let start = i;
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '\\' && ch == '\'' {
                    i += 2;
                    continue;
                }
                if chars[i] == close {
                    if chars.get(i + 1) == Some(&close) {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err(DbError::Query("字符串/标识符未闭合，无法格式化".into()));
            }
            toks.push(Tok::Verbatim(chars[start..i].iter().collect()));
            continue;
        }
        // PG dollar-quoting
        if ch == '$' {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j < chars.len() && chars[j] == '$' && (j == i + 1 || !chars[i + 1].is_ascii_digit()) {
                let tag: String = chars[i..=j].iter().collect();
                let rest: String = chars[j + 1..].iter().collect();
                if let Some(end) = rest.find(&tag) {
                    let total = j + 1 + rest[..end].chars().count() + tag.chars().count();
                    toks.push(Tok::Verbatim(chars[i..total].iter().collect()));
                    i = total;
                    continue;
                }
                return Err(DbError::Query("dollar-quoting 未闭合，无法格式化".into()));
            }
        }
        // 词（标识符/关键字，含 $ 与 unicode 字母）
        if ch.is_alphabetic() || ch == '_' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$'))
            {
                i += 1;
            }
            toks.push(Tok::Word(chars[start..i].iter().collect()));
            continue;
        }
        // 数字
        if ch.is_ascii_digit() || (ch == '.' && next.is_some_and(|c| c.is_ascii_digit())) {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '.' | '_'))
            {
                i += 1;
            }
            toks.push(Tok::Number(chars[start..i].iter().collect()));
            continue;
        }
        // 占位符 ? / :name / $1 / @var
        if ch == '?' {
            toks.push(Tok::Verbatim("?".into()));
            i += 1;
            continue;
        }
        if matches!(ch, ':' | '@' | '$')
            && next.is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            // := 与 :: 不是占位符
            let text: String = chars[start..i].iter().collect();
            if text == ":" || text == "@" || text == "$" {
                toks.push(Tok::Symbol(text));
            } else {
                toks.push(Tok::Verbatim(text));
            }
            continue;
        }
        // 多字符运算符
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        if matches!(
            two.as_str(),
            "<=" | ">=" | "<>" | "!=" | "||" | "::" | ":=" | "=>" | "->" | "||="
        ) {
            toks.push(Tok::Symbol(two));
            i += 2;
            continue;
        }
        toks.push(Tok::Symbol(ch.to_string()));
        i += 1;
    }
    Ok(toks)
}

const KEYWORDS: &[&str] = &[
    "select", "from", "where", "group", "by", "order", "having", "limit", "offset",
    "join", "left", "right", "inner", "outer", "full", "cross", "on", "union", "all",
    "distinct", "as", "and", "or", "not", "null", "is", "in", "like", "between",
    "exists", "case", "when", "then", "else", "end", "insert", "into", "values",
    "update", "set", "delete", "create", "table", "alter", "drop", "index", "primary",
    "key", "foreign", "references", "unique", "check", "default", "constraint",
    "begin", "commit", "rollback", "transaction", "explain", "analyze", "show",
    "describe", "use", "with", "returning", "conflict", "do", "nothing", "window",
    "over", "partition", "asc", "desc", "nulls", "first", "last", "fetch", "only",
    "rows", "truncate", "grant", "revoke", "view", "materialized", "temporary",
    "temp", "if", "exists", "cascade", "restrict", "action", "no", "current_timestamp",
    "true", "false", "count", "sum", "avg", "min", "max",
];

/// 换行子句（词序列小写匹配）。
const CLAUSES: &[&[&str]] = &[
    &["select"],
    &["from"],
    &["where"],
    &["group", "by"],
    &["order", "by"],
    &["having"],
    &["limit"],
    &["offset"],
    &["union"],
    &["values"],
    &["set"],
    &["returning"],
    &["window"],
];

fn is_keyword(word: &str) -> bool {
    KEYWORDS.contains(&word.to_ascii_lowercase().as_str())
}

/// token 等价：Verbatim/Number/Symbol 逐字，Word 忽略大小写。
fn tokens_equivalent(a: &[Tok], b: &[Tok]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| match (x, y) {
            (Tok::Word(p), Tok::Word(q)) => p.eq_ignore_ascii_case(q),
            _ => x == y,
        })
}

/// 格式化 SQL。解析失败返回 Err（调用方保留原文并提示）；
/// 格式化结果与原文 token 不等价时放弃，返回原文。
pub fn format_sql(kind: &str, sql: &str) -> Result<String> {
    let _ = canonical_kind(kind);
    let toks = tokenize(sql)?;
    if toks.is_empty() {
        return Ok(String::new());
    }
    let word_at = |i: usize| -> Option<String> {
        match toks.get(i) {
            Some(Tok::Word(w)) => Some(w.to_ascii_lowercase()),
            _ => None,
        }
    };
    let mut out = String::new();
    let mut depth: i32 = 0;
    let mut line_start = true;
    let mut i = 0;
    while i < toks.len() {
        // 子句换行（顶层括号外；括号内子查询同样换行但带缩进）
        let clause_len = CLAUSES
            .iter()
            .filter(|clause| {
                clause
                    .iter()
                    .enumerate()
                    .all(|(k, w)| word_at(i + k).as_deref() == Some(w))
            })
            .map(|c| c.len())
            .max();
        if clause_len.is_some() && !out.is_empty() && !line_start {
            out.push('\n');
            line_start = true;
        }
        if line_start {
            for _ in 0..depth.max(0) {
                out.push_str("  ");
            }
            line_start = false;
        }
        match &toks[i] {
            Tok::Verbatim(text) => {
                if !out.is_empty()
                    && !out.ends_with([' ', '\n', '(', '.'])
                {
                    out.push(' ');
                }
                out.push_str(text);
                // 行注释后必须换行
                if text.starts_with("--") {
                    out.push('\n');
                    line_start = true;
                }
            }
            Tok::Word(word) => {
                if !out.is_empty() && !out.ends_with([' ', '\n', '(', '.']) {
                    out.push(' ');
                }
                if is_keyword(word) {
                    out.push_str(&word.to_ascii_uppercase());
                } else {
                    out.push_str(word);
                }
            }
            Tok::Number(num) => {
                if !out.is_empty() && !out.ends_with([' ', '\n', '(', '.']) {
                    out.push(' ');
                }
                out.push_str(num);
            }
            Tok::Symbol(sym) => match sym.as_str() {
                "(" => {
                    // 函数调用不加空格，子查询/分组加空格
                    let prev_word = word_at(i.wrapping_sub(1));
                    let is_func = prev_word
                        .as_deref()
                        .is_some_and(|w| !KEYWORDS.contains(&w) || matches!(w, "count" | "sum" | "avg" | "min" | "max" | "exists"));
                    if !is_func
                        && !out.is_empty()
                        && !out.ends_with([' ', '\n', '('])
                    {
                        out.push(' ');
                    }
                    out.push('(');
                    depth += 1;
                }
                ")" => {
                    depth -= 1;
                    out.push(')');
                }
                "," => {
                    out.push(',');
                    if depth == 0 {
                        out.push('\n');
                        line_start = true;
                    } else {
                        out.push(' ');
                    }
                }
                ";" => {
                    out.push_str(";\n\n");
                    line_start = true;
                    depth = 0;
                }
                "." => out.push('.'),
                _ => {
                    if !out.is_empty() && !out.ends_with([' ', '\n', '(']) {
                        out.push(' ');
                    }
                    out.push_str(sym);
                    out.push(' ');
                }
            },
        }
        i += 1;
    }
    let formatted = out.trim().to_string();
    // 等价校验：不等价放弃格式化
    match tokenize(&formatted) {
        Ok(again) if tokens_equivalent(&toks, &again) => Ok(formatted),
        _ => Ok(sql.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_and_comment_bytes_preserved() {
        let sql = "select a, 'x  FROM  y; -- not comment', \"weird col\" from t where b='it''s -- x' /* keep  me */ and c=? and d=:name";
        let out = format_sql("mysql", sql).unwrap();
        assert!(out.contains("'x  FROM  y; -- not comment'"), "{out}");
        assert!(out.contains("'it''s -- x'"), "{out}");
        assert!(out.contains("/* keep  me */"), "{out}");
        assert!(out.contains("?"), "{out}");
        assert!(out.contains(":name"), "{out}");
        assert!(out.contains("SELECT"), "{out}");
        assert!(out.contains("\nFROM"), "{out}");
    }

    #[test]
    fn unclosed_literal_errors() {
        assert!(format_sql("postgres", "select 'abc").is_err());
    }

    #[test]
    fn dollar_quoting_preserved() {
        let sql = "create function f() returns void as $$ begin; select 1; end $$ language plpgsql";
        let out = format_sql("postgres", sql).unwrap();
        assert!(out.contains("$$ begin; select 1; end $$"), "{out}");
    }
}
