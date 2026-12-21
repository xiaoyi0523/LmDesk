// ---------------------------------------------------------------------------
// PHP serialize
// ---------------------------------------------------------------------------

use super::*;

pub fn decode(bytes: &[u8]) -> Result<Value> {
    let mut parser = Parser { bytes, pos: 0 };
    let value = parser.parse_value()?;
    if parser.pos != bytes.len() {
        return Err(DbError::Query(format!(
            "PHP 序列化解析失败: 尾部有多余字节（偏移 {}）",
            parser.pos
        )));
    }
    Ok(value)
}

pub fn encode(value: &Value) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    write_value(value, &mut out)?;
    Ok(out)
}

fn write_value(value: &Value, out: &mut Vec<u8>) -> Result<()> {
    match value {
        Value::Null => out.extend_from_slice(b"N;"),
        Value::Bool(b) => out.extend_from_slice(if *b { b"b:1;" } else { b"b:0;" }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.extend_from_slice(format!("i:{i};").as_bytes());
            } else if let Some(u) = n.as_u64() {
                // PHP int 为有符号 64 位，超限降为 float（与 PHP 溢出行为一致）
                if u <= i64::MAX as u64 {
                    out.extend_from_slice(format!("i:{u};").as_bytes());
                } else {
                    out.extend_from_slice(format!("d:{};", u as f64).as_bytes());
                }
            } else {
                let f = n.as_f64().unwrap_or(0.0);
                out.extend_from_slice(format!("d:{};", php_float(f)).as_bytes());
            }
        }
        Value::String(s) => write_string(s.as_bytes(), out),
        Value::Array(items) => {
            out.extend_from_slice(format!("a:{}:{{", items.len()).as_bytes());
            for (i, item) in items.iter().enumerate() {
                out.extend_from_slice(format!("i:{i};").as_bytes());
                write_value(item, out)?;
            }
            out.push(b'}');
        }
        Value::Object(map) => {
            if let Some(class) = map.get("$php_class").and_then(Value::as_str) {
                let props = map
                    .get("props")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                out.extend_from_slice(
                    format!("O:{}:\"{}\":{}:{{", class.len(), class, props.len()).as_bytes(),
                );
                for (k, v) in &props {
                    write_string(k.as_bytes(), out);
                    write_value(v, out)?;
                }
                out.push(b'}');
            } else if let Some(f) = map.get("$php_float").and_then(Value::as_str) {
                out.extend_from_slice(format!("d:{f};").as_bytes());
            } else if let Some(name) = map.get("$php_enum").and_then(Value::as_str) {
                out.extend_from_slice(format!("E:{}:\"{}\";", name.len(), name).as_bytes());
            } else if let Some(b64) = map.get("$php_string_b64").and_then(Value::as_str) {
                // 非 UTF-8 的 PHP 字符串往返通道
                let bytes = super::super::base64_decode(b64).map_err(DbError::Query)?;
                write_string(&bytes, out);
            } else {
                out.extend_from_slice(format!("a:{}:{{", map.len()).as_bytes());
                for (k, v) in map {
                    // 纯整数键写回 i:，其余 s:
                    match k.parse::<i64>() {
                        Ok(i) if i.to_string() == *k => {
                            out.extend_from_slice(format!("i:{i};").as_bytes())
                        }
                        _ => write_string(k.as_bytes(), out),
                    }
                    write_value(v, out)?;
                }
                out.push(b'}');
            }
        }
    }
    Ok(())
}

fn write_string(bytes: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(format!("s:{}:\"", bytes.len()).as_bytes());
    out.extend_from_slice(bytes);
    out.extend_from_slice(b"\";");
}

fn php_float(f: f64) -> String {
    if f.is_nan() {
        "NAN".into()
    } else if f.is_infinite() {
        if f > 0.0 { "INF".into() } else { "-INF".into() }
    } else if f == f.trunc() && f.abs() < 1e15 {
        format!("{f:.1}")
    } else {
        format!("{f}")
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn err(&self, msg: &str) -> DbError {
        DbError::Query(format!("PHP 序列化解析失败（偏移 {}）: {msg}", self.pos))
    }

    fn expect(&mut self, pat: &[u8]) -> Result<()> {
        if self.bytes[self.pos..].starts_with(pat) {
            self.pos += pat.len();
            Ok(())
        } else {
            Err(self.err(&format!("期望 {}", String::from_utf8_lossy(pat))))
        }
    }

    fn read_until(&mut self, delim: u8) -> Result<&'a [u8]> {
        let start = self.pos;
        match self.bytes[start..].iter().position(|&b| b == delim) {
            Some(i) => {
                self.pos = start + i + 1;
                Ok(&self.bytes[start..start + i])
            }
            None => Err(self.err("数据不完整")),
        }
    }

    fn read_len(&mut self) -> Result<usize> {
        let raw = self.read_until(b':')?;
        std::str::from_utf8(raw)
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or_else(|| self.err("长度不合法"))
    }

    fn read_string_bytes(&mut self) -> Result<Vec<u8>> {
        // s:<len>:"<bytes>";
        self.expect(b"s:")?;
        let len = self.read_len()?;
        self.expect(b"\"")?;
        if self.pos + len > self.bytes.len() {
            return Err(self.err("字符串长度超出数据"));
        }
        let bytes = self.bytes[self.pos..self.pos + len].to_vec();
        self.pos += len;
        self.expect(b"\";")?;
        Ok(bytes)
    }

    fn string_value(bytes: Vec<u8>) -> Value {
        match String::from_utf8(bytes.clone()) {
            Ok(s) => Value::String(s),
            Err(_) => json!({ "$php_string_b64": super::super::base64_encode(&bytes) }),
        }
    }

    fn parse_value(&mut self) -> Result<Value> {
        let tag = *self
            .bytes
            .get(self.pos)
            .ok_or_else(|| self.err("数据不完整"))?;
        match tag {
            b'N' => {
                self.expect(b"N;")?;
                Ok(Value::Null)
            }
            b'b' => {
                self.expect(b"b:")?;
                let raw = self.read_until(b';')?;
                match raw {
                    b"0" => Ok(Value::Bool(false)),
                    b"1" => Ok(Value::Bool(true)),
                    _ => Err(self.err("布尔值须为 0/1")),
                }
            }
            b'i' => {
                self.expect(b"i:")?;
                let raw = self.read_until(b';')?;
                let text = std::str::from_utf8(raw).map_err(|_| self.err("整数不合法"))?;
                text.parse::<i64>()
                    .map(|i| json!(i))
                    .map_err(|_| self.err("整数不合法"))
            }
            b'd' => {
                self.expect(b"d:")?;
                let raw = self.read_until(b';')?;
                let text = std::str::from_utf8(raw).map_err(|_| self.err("浮点不合法"))?;
                let f = match text {
                    "INF" => f64::INFINITY,
                    "-INF" => f64::NEG_INFINITY,
                    "NAN" => f64::NAN,
                    _ => text.parse::<f64>().map_err(|_| self.err("浮点不合法"))?,
                };
                // JSON 无 INF/NAN：以字符串标注保留，encode 时 d: 写回
                // 由 Number 路径处理不了，故用 $php_float 包装
                if f.is_finite() {
                    Ok(json!(f))
                } else {
                    Ok(json!({ "$php_float": text }))
                }
            }
            b's' => Ok(Self::string_value(self.read_string_bytes()?)),
            b'a' => {
                self.expect(b"a:")?;
                let count = self.read_len()?;
                self.expect(b"{")?;
                let mut pairs: Vec<(Value, Value)> = Vec::with_capacity(count);
                for _ in 0..count {
                    let key = self.parse_value()?;
                    let value = self.parse_value()?;
                    pairs.push((key, value));
                }
                self.expect(b"}")?;
                Ok(pairs_to_json(pairs))
            }
            b'O' => {
                self.expect(b"O:")?;
                let class_len = self.read_len()?;
                self.expect(b"\"")?;
                if self.pos + class_len > self.bytes.len() {
                    return Err(self.err("类名长度超出数据"));
                }
                let class =
                    String::from_utf8_lossy(&self.bytes[self.pos..self.pos + class_len])
                        .into_owned();
                self.pos += class_len;
                self.expect(b"\":")?;
                let count = self.read_len()?;
                self.expect(b"{")?;
                let mut props = Map::new();
                for _ in 0..count {
                    let key_bytes = self.read_string_bytes()?;
                    // 属性名可含 \0*\0 / \0类名\0 前缀，JSON 键原样保留
                    let key = String::from_utf8_lossy(&key_bytes).into_owned();
                    let value = self.parse_value()?;
                    props.insert(key, value);
                }
                self.expect(b"}")?;
                Ok(json!({ "$php_class": class, "props": props }))
            }
            b'C' => Err(self.err(
                "Serializable 接口（C:）的自定义数据无法通用解析，请改用 binary 查看",
            )),
            b'E' => {
                // PHP 8.1 枚举 E:<len>:"Class:Case";
                self.expect(b"E:")?;
                let len = self.read_len()?;
                self.expect(b"\"")?;
                if self.pos + len > self.bytes.len() {
                    return Err(self.err("枚举名长度超出数据"));
                }
                let name =
                    String::from_utf8_lossy(&self.bytes[self.pos..self.pos + len]).into_owned();
                self.pos += len;
                self.expect(b"\";")?;
                Ok(json!({ "$php_enum": name }))
            }
            b'r' | b'R' => Err(self.err("引用（r:/R:）无法映射为独立 JSON 树")),
            other => Err(self.err(&format!("未知类型标记 {}", other as char))),
        }
    }
}

fn pairs_to_json(pairs: Vec<(Value, Value)>) -> Value {
    // 键为 0..n-1 连续整数 → JSON 数组
    let is_list = pairs.iter().enumerate().all(|(i, (k, _))| {
        k.as_i64() == Some(i as i64)
    });
    if is_list {
        return Value::Array(pairs.into_iter().map(|(_, v)| v).collect());
    }
    let mut map = Map::new();
    for (k, v) in pairs {
        let key = match &k {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            other => other.to_string(),
        };
        map.insert(key, v);
    }
    Value::Object(map)
}
