// ---------------------------------------------------------------------------
// XML
// ---------------------------------------------------------------------------

use super::*;

#[derive(Debug, Default)]
struct Node {
    tag: String,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<Node>,
}

pub fn decode(text: &str) -> Result<Value> {
    let mut parser = Parser {
        bytes: text.as_bytes(),
        pos: 0,
    };
    parser.skip_misc()?;
    let root = parser.parse_element()?;
    parser.skip_misc()?;
    if parser.pos != parser.bytes.len() {
        return Err(DbError::Query(format!(
            "XML 解析失败: 根元素后有多余内容（偏移 {}）",
            parser.pos
        )));
    }
    Ok(node_to_json(&root))
}

fn node_to_json(node: &Node) -> Value {
    let mut map = Map::new();
    map.insert("$xml".into(), Value::String(node.tag.clone()));
    if !node.attrs.is_empty() {
        let mut attrs = Map::new();
        for (k, v) in &node.attrs {
            attrs.insert(k.clone(), Value::String(v.clone()));
        }
        map.insert("@attrs".into(), Value::Object(attrs));
    }
    let text = node.text.trim();
    if !text.is_empty() {
        map.insert("#text".into(), Value::String(text.to_string()));
    }
    if !node.children.is_empty() {
        map.insert(
            "children".into(),
            Value::Array(node.children.iter().map(node_to_json).collect()),
        );
    }
    Value::Object(map)
}

pub fn encode(value: &Value) -> Result<String> {
    let mut out = String::new();
    write_node(value, 0, &mut out)?;
    Ok(out)
}

fn write_node(value: &Value, depth: usize, out: &mut String) -> Result<()> {
    let map = value
        .as_object()
        .ok_or_else(|| DbError::Query("XML 节点须为对象（含 $xml 标签名）".into()))?;
    let tag = map
        .get("$xml")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| DbError::Query("XML 节点缺少 $xml 标签名".into()))?;
    validate_name(tag)?;
    let indent = "  ".repeat(depth);
    out.push_str(&indent);
    out.push('<');
    out.push_str(tag);
    if let Some(attrs) = map.get("@attrs") {
        let attrs = attrs
            .as_object()
            .ok_or_else(|| DbError::Query("XML @attrs 须为对象".into()))?;
        for (k, v) in attrs {
            validate_name(k)?;
            let v = scalar_text(v)?;
            out.push_str(&format!(" {k}=\"{}\"", escape_attr(&v)));
        }
    }
    let children = map.get("children").and_then(Value::as_array);
    let text = map.get("#text").map(scalar_text).transpose()?;
    match (children, text) {
        (None, None) => out.push_str("/>"),
        (None, Some(text)) => {
            out.push('>');
            out.push_str(&escape_text(&text));
            out.push_str(&format!("</{tag}>"));
        }
        (Some(children), text) => {
            out.push('>');
            if let Some(text) = text {
                out.push('\n');
                out.push_str(&"  ".repeat(depth + 1));
                out.push_str(&escape_text(text.trim()));
            }
            for child in children {
                out.push('\n');
                write_node(child, depth + 1, out)?;
            }
            out.push('\n');
            out.push_str(&indent);
            out.push_str(&format!("</{tag}>"));
        }
    }
    Ok(())
}

fn scalar_text(v: &Value) -> Result<String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Bool(b) => Ok(b.to_string()),
        Value::Null => Ok(String::new()),
        _ => Err(DbError::Query("XML 文本/属性值须为标量".into())),
    }
}

fn validate_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '<' | '>' | '/' | '=' | '"' | '\''))
    {
        return Err(DbError::Query(format!("XML 名称不合法: {name:?}")));
    }
    Ok(())
}

fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attr(s: &str) -> String {
    escape_text(s).replace('"', "&quot;")
}

fn unescape(s: &str) -> Result<String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(idx) = rest.find('&') {
        out.push_str(&rest[..idx]);
        let tail = &rest[idx..];
        let end = tail
            .find(';')
            .ok_or_else(|| DbError::Query("XML 实体缺少分号".into()))?;
        let entity = &tail[1..end];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                let n = u32::from_str_radix(&entity[2..], 16)
                    .map_err(|_| DbError::Query(format!("XML 字符引用不合法: &{entity};")))?;
                out.push(
                    char::from_u32(n)
                        .ok_or_else(|| DbError::Query(format!("XML 字符引用不合法: &{entity};")))?,
                );
            }
            _ if entity.starts_with('#') => {
                let n: u32 = entity[1..]
                    .parse()
                    .map_err(|_| DbError::Query(format!("XML 字符引用不合法: &{entity};")))?;
                out.push(
                    char::from_u32(n)
                        .ok_or_else(|| DbError::Query(format!("XML 字符引用不合法: &{entity};")))?,
                );
            }
            other => {
                return Err(DbError::Query(format!(
                    "XML 未知实体 &{other};（仅支持预定义实体与字符引用）"
                )))
            }
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn err(&self, msg: &str) -> DbError {
        DbError::Query(format!("XML 解析失败（偏移 {}）: {msg}", self.pos))
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.bytes[self.pos..].starts_with(pat.as_bytes())
    }

    fn expect(&mut self, pat: &str) -> Result<()> {
        if self.starts_with(pat) {
            self.pos += pat.len();
            Ok(())
        } else {
            Err(self.err(&format!("期望 {pat}")))
        }
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    /// 跳过声明/处理指令/注释/DOCTYPE 与空白。
    fn skip_misc(&mut self) -> Result<()> {
        loop {
            self.skip_ws();
            if self.starts_with("<?") {
                self.skip_until("?>")?;
            } else if self.starts_with("<!--") {
                self.skip_until("-->")?;
            } else if self.starts_with("<!DOCTYPE") || self.starts_with("<!doctype") {
                // DOCTYPE 可能含内部子集 [ ... ]，简单按括号深度跳过
                let mut depth = 0i32;
                while let Some(b) = self.peek() {
                    self.pos += 1;
                    match b {
                        b'[' => depth += 1,
                        b']' => depth -= 1,
                        b'>' if depth <= 0 => break,
                        _ => {}
                    }
                }
            } else {
                return Ok(());
            }
        }
    }

    fn skip_until(&mut self, pat: &str) -> Result<()> {
        match self.bytes[self.pos..]
            .windows(pat.len())
            .position(|w| w == pat.as_bytes())
        {
            Some(i) => {
                self.pos += i + pat.len();
                Ok(())
            }
            None => Err(self.err("注释/处理指令未闭合")),
        }
    }

    fn parse_name(&mut self) -> Result<String> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':') || b >= 0x80 {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(self.err("期望元素/属性名"));
        }
        Ok(String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned())
    }

    fn parse_element(&mut self) -> Result<Node> {
        self.expect("<")?;
        let tag = self.parse_name()?;
        let mut node = Node {
            tag: tag.clone(),
            ..Default::default()
        };
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'/') => {
                    self.expect("/>")?;
                    return Ok(node);
                }
                Some(b'>') => {
                    self.pos += 1;
                    break;
                }
                Some(_) => {
                    let name = self.parse_name()?;
                    self.skip_ws();
                    self.expect("=")?;
                    self.skip_ws();
                    let quote = self.peek().ok_or_else(|| self.err("属性值缺失"))?;
                    if quote != b'"' && quote != b'\'' {
                        return Err(self.err("属性值须加引号"));
                    }
                    self.pos += 1;
                    let start = self.pos;
                    while let Some(b) = self.peek() {
                        if b == quote {
                            break;
                        }
                        self.pos += 1;
                    }
                    let raw = String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned();
                    self.expect(std::str::from_utf8(&[quote]).unwrap())?;
                    node.attrs.push((name, unescape(&raw)?));
                }
                None => return Err(self.err("元素未闭合")),
            }
        }
        // 内容：文本 / CDATA / 子元素 / 注释，直到结束标签
        loop {
            if self.pos >= self.bytes.len() {
                return Err(self.err("元素未闭合（缺少结束标签）"));
            }
            if self.starts_with("</") {
                self.pos += 2;
                let close = self.parse_name()?;
                self.skip_ws();
                self.expect(">")?;
                if close != tag {
                    return Err(self.err(&format!(
                        "结束标签 </{close}> 与开始标签 <{tag}> 不匹配"
                    )));
                }
                return Ok(node);
            }
            if self.starts_with("<![CDATA[") {
                self.pos += 9;
                let start = self.pos;
                match self.bytes[self.pos..]
                    .windows(3)
                    .position(|w| w == b"]]>")
                {
                    Some(i) => {
                        node.text
                            .push_str(&String::from_utf8_lossy(&self.bytes[start..start + i]));
                        self.pos += i + 3;
                    }
                    None => return Err(self.err("CDATA 未闭合")),
                }
            } else if self.starts_with("<!--") {
                self.skip_until("-->")?;
            } else if self.starts_with("<?") {
                self.skip_until("?>")?;
            } else if self.peek() == Some(b'<') {
                let child = self.parse_element()?;
                node.children.push(child);
            } else {
                let start = self.pos;
                while let Some(b) = self.peek() {
                    if b == b'<' {
                        break;
                    }
                    self.pos += 1;
                }
                let raw = String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned();
                node.text.push_str(&unescape(&raw)?);
            }
        }
    }
}
