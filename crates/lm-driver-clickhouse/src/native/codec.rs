use super::*;

// ---------------------------------------------------------------------------
// 基础编解码（VarUInt LEB128 / String / 定长小端）
// ---------------------------------------------------------------------------

pub fn write_varuint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

pub fn write_string(out: &mut Vec<u8>, text: &str) {
    write_varuint(out, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
}

/// 异步流读取器（带缓冲，逐字段读）。
pub struct Reader {
    pub(crate) stream: Option<std::pin::Pin<Box<dyn tokio::io::AsyncRead + Send>>>,
    pub(crate) buf: Vec<u8>,
    pub(crate) pos: usize,
}

impl Reader {
    pub fn new(stream: std::pin::Pin<Box<dyn tokio::io::AsyncRead + Send>>) -> Self {
        Reader {
            stream: Some(stream),
            buf: Vec::new(),
            pos: 0,
        }
    }

    /// 内存字节 Reader（解压后的 Block 载荷）。
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Reader { stream: None, buf: bytes, pos: 0 }
    }

    async fn fill(&mut self, need: usize) -> Result<()> {
        while self.buf.len() - self.pos < need {
            let mut chunk = vec![0u8; 64 * 1024];
            let Some(stream) = self.stream.as_mut() else {
                return Err(DbError::Connection(
                    "ClickHouse 压缩块载荷不足（内存 Reader 已耗尽）".into(),
                ));
            };
            let n = stream
                .read(&mut chunk)
                .await
                .map_err(|e| DbError::Connection(format!("ClickHouse 原生协议读取失败: {e}")))?;
            if n == 0 {
                return Err(DbError::Connection(
                    "ClickHouse 原生协议连接被服务端关闭".into(),
                ));
            }
            chunk.truncate(n);
            if self.pos > 0 {
                self.buf.drain(..self.pos);
                self.pos = 0;
            }
            self.buf.extend_from_slice(&chunk);
        }
        Ok(())
    }

    pub async fn read_exact(&mut self, n: usize) -> Result<Vec<u8>> {
        self.fill(n).await?;
        let out = self.buf[self.pos..self.pos + n].to_vec();
        self.pos += n;
        Ok(out)
    }

    pub async fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_exact(1).await?[0])
    }

    pub async fn read_varuint(&mut self) -> Result<u64> {
        let mut value: u64 = 0;
        let mut shift = 0;
        loop {
            let byte = self.read_u8().await?;
            value |= ((byte & 0x7f) as u64) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
            if shift >= 64 {
                return Err(DbError::Connection(
                    "ClickHouse 原生协议 VarUInt 过长".into(),
                ));
            }
        }
    }

    pub async fn read_string(&mut self) -> Result<String> {
        let len = self.read_varuint().await? as usize;
        if len > 512 * 1024 * 1024 {
            return Err(DbError::Connection(format!(
                "ClickHouse 原生协议字符串过长: {len}"
            )));
        }
        let bytes = self.read_exact(len).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub(crate) async fn read_i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(
            self.read_exact(4).await?.try_into().unwrap(),
        ))
    }
}

// ---------------------------------------------------------------------------
// 类型解析
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum ColType {
    Bool,
    Int(u16), // 位宽 8/16/32/64/128/256
    UInt(u16),
    Float(u8), // 32/64
    String,
    FixedString(usize),
    Date,
    Date32,
    DateTime,
    DateTime64(u8), // 精度
    Decimal(u8, u8), // 精度, 小数位
    Uuid,
    IPv4,
    IPv6,
    Enum(Vec<(String, i64)>, bool), // (名, 值), 是否 16 位
    Nullable(Box<ColType>),
    LowCardinality(Box<ColType>),
    Array(Box<ColType>),
    Tuple(Vec<(Option<String>, ColType)>),
    Map(Box<ColType>, Box<ColType>),
}

/// 解析 ClickHouse 类型字符串（如 `Nullable(LowCardinality(String))`）。
pub fn parse_type(raw: &str) -> Result<ColType> {
    let raw = raw.trim();
    let (name, args) = match raw.find('(') {
        Some(idx) if raw.ends_with(')') => (
            raw[..idx].trim(),
            Some(split_top_level(&raw[idx + 1..raw.len() - 1])),
        ),
        _ => (raw, None),
    };
    let arg = |i: usize| -> Result<&str> {
        args.as_ref()
            .and_then(|a| a.get(i))
            .map(|s| s.trim())
            .ok_or_else(|| DbError::Query(format!("ClickHouse 类型参数缺失: {raw}")))
    };
    match name {
        "Bool" => Ok(ColType::Bool),
        "Int8" => Ok(ColType::Int(8)),
        "Int16" => Ok(ColType::Int(16)),
        "Int32" => Ok(ColType::Int(32)),
        "Int64" => Ok(ColType::Int(64)),
        "Int128" => Ok(ColType::Int(128)),
        "Int256" => Ok(ColType::Int(256)),
        "UInt8" => Ok(ColType::UInt(8)),
        "UInt16" => Ok(ColType::UInt(16)),
        "UInt32" => Ok(ColType::UInt(32)),
        "UInt64" => Ok(ColType::UInt(64)),
        "UInt128" => Ok(ColType::UInt(128)),
        "UInt256" => Ok(ColType::UInt(256)),
        "Float32" => Ok(ColType::Float(32)),
        "Float64" => Ok(ColType::Float(64)),
        "String" => Ok(ColType::String),
        "FixedString" => Ok(ColType::FixedString(
            arg(0)?.parse().map_err(|_| DbError::Query(format!("FixedString 长度不合法: {raw}")))?,
        )),
        "Date" => Ok(ColType::Date),
        "Date32" => Ok(ColType::Date32),
        "DateTime" => Ok(ColType::DateTime),
        "DateTime64" => Ok(ColType::DateTime64(
            arg(0)?.parse().map_err(|_| DbError::Query(format!("DateTime64 精度不合法: {raw}")))?,
        )),
        "Decimal" => Ok(ColType::Decimal(
            arg(0)?.parse().map_err(|_| DbError::Query(format!("Decimal 精度不合法: {raw}")))?,
            arg(1)?.parse().map_err(|_| DbError::Query(format!("Decimal 小数位不合法: {raw}")))?,
        )),
        "Decimal32" => Ok(ColType::Decimal(9, parse_scale(arg(0)?, raw)?)),
        "Decimal64" => Ok(ColType::Decimal(18, parse_scale(arg(0)?, raw)?)),
        "Decimal128" => Ok(ColType::Decimal(38, parse_scale(arg(0)?, raw)?)),
        "Decimal256" => Ok(ColType::Decimal(76, parse_scale(arg(0)?, raw)?)),
        "UUID" => Ok(ColType::Uuid),
        "IPv4" => Ok(ColType::IPv4),
        "IPv6" => Ok(ColType::IPv6),
        "Enum8" | "Enum16" | "Enum" => {
            let mut variants = Vec::new();
            for part in args.unwrap_or_default() {
                let (label, value) = part
                    .rsplit_once('=')
                    .ok_or_else(|| DbError::Query(format!("Enum 定义不合法: {raw}")))?;
                variants.push((
                    label.trim().trim_matches('\'').to_string(),
                    value
                        .trim()
                        .parse::<i64>()
                        .map_err(|_| DbError::Query(format!("Enum 值不合法: {raw}")))?,
                ));
            }
            Ok(ColType::Enum(variants, name == "Enum16"))
        }
        "Nullable" => Ok(ColType::Nullable(Box::new(parse_type(arg(0)?)?))),
        "LowCardinality" => Ok(ColType::LowCardinality(Box::new(parse_type(arg(0)?)?))),
        "Array" => Ok(ColType::Array(Box::new(parse_type(arg(0)?)?))),
        "Tuple" => {
            let mut fields = Vec::new();
            for part in args.unwrap_or_default() {
                // 具名 Tuple: `name Type`（name 可为反引号标识符）
                let part = part.trim();
                let (field_name, type_str) = split_tuple_field(part);
                fields.push((field_name, parse_type(type_str)?));
            }
            Ok(ColType::Tuple(fields))
        }
        "Nested" => {
            // Nested(a T, b U) == Array(Tuple(a T, b U))
            let mut fields = Vec::new();
            for part in args.unwrap_or_default() {
                let (field_name, type_str) = split_tuple_field(part.trim());
                fields.push((field_name, parse_type(type_str)?));
            }
            Ok(ColType::Array(Box::new(ColType::Tuple(fields))))
        }
        "Map" => Ok(ColType::Map(
            Box::new(parse_type(arg(0)?)?),
            Box::new(parse_type(arg(1)?)?),
        )),
        "SimpleAggregateFunction" => parse_type(arg(1)?),
        other => Err(DbError::Unsupported(format!(
            "ClickHouse 原生协议暂不支持类型 {other}（{raw}），请改用 HTTP 协议连接"
        ))),
    }
}

pub(crate) fn parse_scale(raw: &str, whole: &str) -> Result<u8> {
    raw.parse()
        .map_err(|_| DbError::Query(format!("Decimal 小数位不合法: {whole}")))
}

pub(crate) fn split_tuple_field(part: &str) -> (Option<String>, &str) {
    // 具名形式首个词是字段名且后面还有类型；类型本身以大写字母开头且
    // 无空格（Tuple/Map 等带括号）。启发式：空格分隔且第一段不是已知类型名。
    if let Some((first, rest)) = part.split_once(char::is_whitespace) {
        let first = first.trim().trim_matches('`');
        let known = matches!(
            first,
            "Nullable" | "Array" | "Tuple" | "Map" | "LowCardinality" | "String" | "DateTime64"
        );
        if !known && !rest.trim().is_empty() {
            return (Some(first.to_string()), rest.trim());
        }
    }
    (None, part)
}

/// 按顶层逗号拆分（尊重括号与单引号）。
pub fn split_top_level(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut in_quote = false;
    let mut escaped = false;
    let mut current = String::new();
    for ch in text.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quote => {
                current.push(ch);
                escaped = true;
            }
            '\'' => {
                in_quote = !in_quote;
                current.push(ch);
            }
            '(' if !in_quote => {
                depth += 1;
                current.push(ch);
            }
            ')' if !in_quote => {
                depth -= 1;
                current.push(ch);
            }
            ',' if !in_quote && depth == 0 => {
                parts.push(current.trim().to_string());
                current = String::new();
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current.trim().to_string());
    }
    parts
}

