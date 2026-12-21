// ---------------------------------------------------------------------------
// MsgPack
// ---------------------------------------------------------------------------

use super::*;

pub fn decode(bytes: &[u8]) -> Result<Value> {
    let mut parser = Parser { bytes, pos: 0 };
    let value = parser.parse_value(0)?;
    if parser.pos != bytes.len() {
        return Err(DbError::Query(format!(
            "MsgPack 解析失败: 尾部有多余字节（偏移 {}）",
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
        Value::Null => out.push(0xc0),
        Value::Bool(false) => out.push(0xc2),
        Value::Bool(true) => out.push(0xc3),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                write_int(i, out);
            } else if let Some(u) = n.as_u64() {
                write_uint(u, out);
            } else {
                out.push(0xcb);
                out.extend_from_slice(&n.as_f64().unwrap_or(0.0).to_be_bytes());
            }
        }
        Value::String(s) => write_str(s.as_bytes(), out),
        Value::Array(items) => {
            write_array_header(items.len(), out);
            for item in items {
                write_value(item, out)?;
            }
        }
        Value::Object(map) => {
            if let Some(b64) = map.get("$bin_b64").and_then(Value::as_str) {
                let bytes = super::super::base64_decode(b64).map_err(DbError::Query)?;
                write_bin(&bytes, out);
            } else if map.contains_key("$ext_type") {
                let ty = map
                    .get("$ext_type")
                    .and_then(Value::as_i64)
                    .filter(|t| (-128..=127).contains(t))
                    .ok_or_else(|| DbError::Query("MsgPack $ext_type 须为 -128..127".into()))?
                    as i8;
                let b64 = map
                    .get("$ext_b64")
                    .and_then(Value::as_str)
                    .ok_or_else(|| DbError::Query("MsgPack ext 缺少 $ext_b64".into()))?;
                let bytes = super::super::base64_decode(b64).map_err(DbError::Query)?;
                write_ext(ty, &bytes, out);
            } else if let Some(pairs) = map.get("$map").and_then(Value::as_array) {
                write_map_header(pairs.len(), out);
                for pair in pairs {
                    let pair = pair
                        .as_array()
                        .filter(|p| p.len() == 2)
                        .ok_or_else(|| DbError::Query("MsgPack $map 每项须为 [键, 值]".into()))?;
                    write_value(&pair[0], out)?;
                    write_value(&pair[1], out)?;
                }
            } else {
                write_map_header(map.len(), out);
                for (k, v) in map {
                    write_str(k.as_bytes(), out);
                    write_value(v, out)?;
                }
            }
        }
    }
    Ok(())
}

fn write_int(i: i64, out: &mut Vec<u8>) {
    if i >= 0 {
        write_uint(i as u64, out);
    } else if i >= -32 {
        out.push(i as i8 as u8);
    } else if i >= i8::MIN as i64 {
        out.push(0xd0);
        out.push(i as i8 as u8);
    } else if i >= i16::MIN as i64 {
        out.push(0xd1);
        out.extend_from_slice(&(i as i16).to_be_bytes());
    } else if i >= i32::MIN as i64 {
        out.push(0xd2);
        out.extend_from_slice(&(i as i32).to_be_bytes());
    } else {
        out.push(0xd3);
        out.extend_from_slice(&i.to_be_bytes());
    }
}

fn write_uint(u: u64, out: &mut Vec<u8>) {
    if u < 128 {
        out.push(u as u8);
    } else if u <= u8::MAX as u64 {
        out.push(0xcc);
        out.push(u as u8);
    } else if u <= u16::MAX as u64 {
        out.push(0xcd);
        out.extend_from_slice(&(u as u16).to_be_bytes());
    } else if u <= u32::MAX as u64 {
        out.push(0xce);
        out.extend_from_slice(&(u as u32).to_be_bytes());
    } else {
        out.push(0xcf);
        out.extend_from_slice(&u.to_be_bytes());
    }
}

fn write_str(bytes: &[u8], out: &mut Vec<u8>) {
    let len = bytes.len();
    if len < 32 {
        out.push(0xa0 | len as u8);
    } else if len <= u8::MAX as usize {
        out.push(0xd9);
        out.push(len as u8);
    } else if len <= u16::MAX as usize {
        out.push(0xda);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0xdb);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
    out.extend_from_slice(bytes);
}

fn write_bin(bytes: &[u8], out: &mut Vec<u8>) {
    let len = bytes.len();
    if len <= u8::MAX as usize {
        out.push(0xc4);
        out.push(len as u8);
    } else if len <= u16::MAX as usize {
        out.push(0xc5);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0xc6);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
    out.extend_from_slice(bytes);
}

fn write_ext(ty: i8, bytes: &[u8], out: &mut Vec<u8>) {
    match bytes.len() {
        1 => out.push(0xd4),
        2 => out.push(0xd5),
        4 => out.push(0xd6),
        8 => out.push(0xd7),
        16 => out.push(0xd8),
        len if len <= u8::MAX as usize => {
            out.push(0xc7);
            out.push(len as u8);
        }
        len if len <= u16::MAX as usize => {
            out.push(0xc8);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        }
        len => {
            out.push(0xc9);
            out.extend_from_slice(&(len as u32).to_be_bytes());
        }
    }
    out.push(ty as u8);
    out.extend_from_slice(bytes);
}

fn write_array_header(len: usize, out: &mut Vec<u8>) {
    if len < 16 {
        out.push(0x90 | len as u8);
    } else if len <= u16::MAX as usize {
        out.push(0xdc);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0xdd);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
}

fn write_map_header(len: usize, out: &mut Vec<u8>) {
    if len < 16 {
        out.push(0x80 | len as u8);
    } else if len <= u16::MAX as usize {
        out.push(0xde);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0xdf);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn err(&self, msg: &str) -> DbError {
        DbError::Query(format!("MsgPack 解析失败（偏移 {}）: {msg}", self.pos))
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.pos + n > self.bytes.len() {
            return Err(self.err("数据不完整"));
        }
        let slice = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn be_u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn be_u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn be_u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn parse_str(&mut self, len: usize) -> Result<Value> {
        let bytes = self.take(len)?;
        match std::str::from_utf8(bytes) {
            Ok(s) => Ok(Value::String(s.to_string())),
            // 非 UTF-8 的 str 按 bin 保留，往返时变 bin 类型（语义等价于字节）
            Err(_) => Ok(json!({ "$bin_b64": super::super::base64_encode(bytes) })),
        }
    }

    fn parse_array(&mut self, len: usize, depth: usize) -> Result<Value> {
        let mut items = Vec::with_capacity(len.min(1 << 20));
        for _ in 0..len {
            items.push(self.parse_value(depth + 1)?);
        }
        Ok(Value::Array(items))
    }

    fn parse_map(&mut self, len: usize, depth: usize) -> Result<Value> {
        let mut pairs = Vec::with_capacity(len.min(1 << 20));
        let mut all_string_keys = true;
        for _ in 0..len {
            let key = self.parse_value(depth + 1)?;
            if !key.is_string() {
                all_string_keys = false;
            }
            let value = self.parse_value(depth + 1)?;
            pairs.push((key, value));
        }
        if all_string_keys {
            let mut map = Map::new();
            for (k, v) in pairs {
                map.insert(k.as_str().unwrap().to_string(), v);
            }
            Ok(Value::Object(map))
        } else {
            Ok(json!({
                "$map": pairs.into_iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()
            }))
        }
    }

    fn parse_ext(&mut self, len: usize) -> Result<Value> {
        let ty = self.u8()? as i8;
        let bytes = self.take(len)?;
        Ok(json!({
            "$ext_type": ty,
            "$ext_b64": super::super::base64_encode(bytes),
        }))
    }

    fn parse_value(&mut self, depth: usize) -> Result<Value> {
        if depth > 256 {
            return Err(self.err("嵌套过深"));
        }
        let tag = self.u8()?;
        match tag {
            0x00..=0x7f => Ok(json!(tag)),
            0xe0..=0xff => Ok(json!(tag as i8)),
            0x80..=0x8f => self.parse_map((tag & 0x0f) as usize, depth),
            0x90..=0x9f => self.parse_array((tag & 0x0f) as usize, depth),
            0xa0..=0xbf => self.parse_str((tag & 0x1f) as usize),
            0xc0 => Ok(Value::Null),
            0xc1 => Err(self.err("0xc1 为保留标记")),
            0xc2 => Ok(Value::Bool(false)),
            0xc3 => Ok(Value::Bool(true)),
            0xc4 => {
                let len = self.u8()? as usize;
                let bytes = self.take(len)?;
                Ok(json!({ "$bin_b64": super::super::base64_encode(bytes) }))
            }
            0xc5 => {
                let len = self.be_u16()? as usize;
                let bytes = self.take(len)?;
                Ok(json!({ "$bin_b64": super::super::base64_encode(bytes) }))
            }
            0xc6 => {
                let len = self.be_u32()? as usize;
                let bytes = self.take(len)?;
                Ok(json!({ "$bin_b64": super::super::base64_encode(bytes) }))
            }
            0xc7 => {
                let len = self.u8()? as usize;
                self.parse_ext(len)
            }
            0xc8 => {
                let len = self.be_u16()? as usize;
                self.parse_ext(len)
            }
            0xc9 => {
                let len = self.be_u32()? as usize;
                self.parse_ext(len)
            }
            0xca => {
                let f = f32::from_be_bytes(self.take(4)?.try_into().unwrap());
                Ok(json!(f))
            }
            0xcb => {
                let f = f64::from_be_bytes(self.take(8)?.try_into().unwrap());
                if f.is_finite() {
                    Ok(json!(f))
                } else {
                    Ok(json!({ "$msgpack_float": f.to_string() }))
                }
            }
            0xcc => Ok(json!(self.u8()?)),
            0xcd => Ok(json!(self.be_u16()?)),
            0xce => Ok(json!(self.be_u32()?)),
            0xcf => Ok(json!(self.be_u64()?)),
            0xd0 => Ok(json!(self.u8()? as i8)),
            0xd1 => Ok(json!(self.be_u16()? as i16)),
            0xd2 => Ok(json!(self.be_u32()? as i32)),
            0xd3 => Ok(json!(self.be_u64()? as i64)),
            0xd4 => self.parse_ext(1),
            0xd5 => self.parse_ext(2),
            0xd6 => self.parse_ext(4),
            0xd7 => self.parse_ext(8),
            0xd8 => self.parse_ext(16),
            0xd9 => {
                let len = self.u8()? as usize;
                self.parse_str(len)
            }
            0xda => {
                let len = self.be_u16()? as usize;
                self.parse_str(len)
            }
            0xdb => {
                let len = self.be_u32()? as usize;
                self.parse_str(len)
            }
            0xdc => {
                let len = self.be_u16()? as usize;
                self.parse_array(len, depth)
            }
            0xdd => {
                let len = self.be_u32()? as usize;
                self.parse_array(len, depth)
            }
            0xde => {
                let len = self.be_u16()? as usize;
                self.parse_map(len, depth)
            }
            0xdf => {
                let len = self.be_u32()? as usize;
                self.parse_map(len, depth)
            }
        }
    }
}
