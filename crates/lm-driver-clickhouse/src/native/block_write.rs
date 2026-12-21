use super::*;

pub(crate) fn write_column(out: &mut Vec<u8>, col_type: &ColType, values: &[Json]) -> Result<()> {
    match col_type {
        ColType::Bool => {
            for v in values {
                out.push(if v.as_bool().unwrap_or(false) { 1 } else { 0 });
            }
        }
        ColType::Int(bits) | ColType::UInt(bits) => {
            let width = (*bits as usize) / 8;
            for v in values {
                write_int_bytes(out, v, width);
            }
        }
        ColType::Float(32) => {
            for v in values {
                out.extend_from_slice(&(v.as_f64().unwrap_or(0.0) as f32).to_le_bytes());
            }
        }
        ColType::Float(_) => {
            for v in values {
                out.extend_from_slice(&v.as_f64().unwrap_or(0.0).to_le_bytes());
            }
        }
        ColType::String => {
            for v in values {
                write_string(out, &json_text(v));
            }
        }
        ColType::FixedString(n) => {
            for v in values {
                let text = json_text(v);
                let bytes = text.as_bytes();
                let take = bytes.len().min(*n);
                out.extend_from_slice(&bytes[..take]);
                out.resize(out.len() + (n - take), 0);
            }
        }
        ColType::Date => {
            for v in values {
                let days = parse_date(&json_text(v)).unwrap_or(0);
                out.extend_from_slice(&(days as u16).to_le_bytes());
            }
        }
        ColType::Date32 => {
            for v in values {
                let days = parse_date(&json_text(v)).unwrap_or(0);
                out.extend_from_slice(&(days as i32).to_le_bytes());
            }
        }
        ColType::DateTime => {
            for v in values {
                let secs = parse_datetime(&json_text(v)).unwrap_or(0);
                out.extend_from_slice(&(secs as u32).to_le_bytes());
            }
        }
        ColType::DateTime64(precision) => {
            let scale = 10i64.pow(*precision as u32);
            for v in values {
                let raw = match v {
                    Json::Number(n) => n.as_i64().unwrap_or(0),
                    _ => {
                        let text = json_text(v);
                        let (main, frac) = text.split_once('.').unwrap_or((&text, ""));
                        let secs = parse_datetime(main).unwrap_or(0);
                        let mut frac_digits = frac.to_string();
                        frac_digits.truncate(*precision as usize);
                        while frac_digits.len() < *precision as usize {
                            frac_digits.push('0');
                        }
                        secs * scale + frac_digits.parse::<i64>().unwrap_or(0)
                    }
                };
                out.extend_from_slice(&raw.to_le_bytes());
            }
        }
        ColType::Decimal(precision, scale) => {
            let width = match precision {
                0..=9 => 4,
                10..=18 => 8,
                19..=38 => 16,
                _ => 32,
            };
            for v in values {
                write_decimal_bytes(out, &json_text(v), *scale, width);
            }
        }
        ColType::Uuid => {
            for v in values {
                out.extend_from_slice(&parse_uuid(&json_text(v)));
            }
        }
        ColType::IPv4 => {
            for v in values {
                let addr: std::net::Ipv4Addr = json_text(v).parse().unwrap_or(std::net::Ipv4Addr::UNSPECIFIED);
                let octets = addr.octets();
                out.extend_from_slice(&[octets[3], octets[2], octets[1], octets[0]]);
            }
        }
        ColType::IPv6 => {
            for v in values {
                let addr: std::net::Ipv6Addr = json_text(v).parse().unwrap_or(std::net::Ipv6Addr::UNSPECIFIED);
                out.extend_from_slice(&addr.octets());
            }
        }
        ColType::Enum(variants, wide) => {
            for v in values {
                let value = match v {
                    Json::String(name) => variants
                        .iter()
                        .find(|(n, _)| n == name)
                        .map(|(_, value)| *value)
                        .unwrap_or(0),
                    Json::Number(n) => n.as_i64().unwrap_or(0),
                    _ => 0,
                };
                if *wide {
                    out.extend_from_slice(&(value as i16).to_le_bytes());
                } else {
                    out.push(value as i8 as u8);
                }
            }
        }
        ColType::Nullable(inner) => {
            for v in values {
                out.push(if v.is_null() { 1 } else { 0 });
            }
            write_column(out, inner, values)?;
        }
        ColType::LowCardinality(inner) => {
            // 字典去重（保序），索引宽度按字典大小选
            let mut dictionary: Vec<Json> = Vec::new();
            let mut indexes = Vec::with_capacity(values.len());
            for v in values {
                let idx = match dictionary.iter().position(|d| d == v) {
                    Some(idx) => idx,
                    None => {
                        dictionary.push(v.clone());
                        dictionary.len() - 1
                    }
                };
                indexes.push(idx);
            }
            let (index_type, width): (u64, usize) = if dictionary.len() <= 256 {
                (0, 1)
            } else if dictionary.len() <= 65536 {
                (1, 2)
            } else {
                (2, 4)
            };
            // NeedUpdateDictionary | HasAdditionalKeys
            let flags = index_type | (1 << 9) | (1 << 10);
            out.extend_from_slice(&flags.to_le_bytes());
            write_varuint(out, dictionary.len() as u64);
            write_column(out, inner, &dictionary)?;
            write_varuint(out, values.len() as u64);
            for idx in indexes {
                out.extend_from_slice(&idx.to_le_bytes()[..width]);
            }
        }
        ColType::Array(inner) => {
            let mut offset = 0u64;
            let mut elements = Vec::new();
            for v in values {
                let items = v.as_array().cloned().unwrap_or_default();
                offset += items.len() as u64;
                out.extend_from_slice(&offset.to_le_bytes());
                elements.extend(items);
            }
            write_column(out, inner, &elements)?;
        }
        ColType::Tuple(fields) => {
            for (col_idx, (name, field_type)) in fields.iter().enumerate() {
                let column: Vec<Json> = values
                    .iter()
                    .map(|v| match (name, v) {
                        (Some(name), Json::Object(map)) => {
                            map.get(name).cloned().unwrap_or(Json::Null)
                        }
                        (_, Json::Array(items)) => {
                            items.get(col_idx).cloned().unwrap_or(Json::Null)
                        }
                        _ => Json::Null,
                    })
                    .collect();
                write_column(out, field_type, &column)?;
            }
        }
        ColType::Map(key_type, value_type) => {
            let mut offset = 0u64;
            let mut keys = Vec::new();
            let mut vals = Vec::new();
            for v in values {
                let map = v.as_object().cloned().unwrap_or_default();
                offset += map.len() as u64;
                out.extend_from_slice(&offset.to_le_bytes());
                for (k, value) in map {
                    keys.push(Json::String(k));
                    vals.push(value);
                }
            }
            write_column(out, key_type, &keys)?;
            write_column(out, value_type, &vals)?;
        }
    }
    Ok(())
}

pub(crate) fn json_text(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        Json::Null => String::new(),
        other => other.to_string(),
    }
}

/// 小端整数 JSON：64 位内用 Number，超 i64 的 UInt64/128/256 用字符串保精度。
pub(crate) fn int_json(bytes: &[u8], signed: bool) -> Json {
    if bytes.len() <= 8 {
        let mut raw = [0u8; 8];
        raw[..bytes.len()].copy_from_slice(bytes);
        if signed {
            // 符号扩展
            if bytes.last().is_some_and(|b| b & 0x80 != 0) {
                for byte in raw.iter_mut().skip(bytes.len()) {
                    *byte = 0xff;
                }
            }
            return json!(i64::from_le_bytes(raw));
        }
        let value = u64::from_le_bytes(raw);
        if value <= i64::MAX as u64 {
            return json!(value);
        }
        return Json::String(value.to_string());
    }
    Json::String(big_int_string(bytes, signed))
}

/// 任意宽度小端整数转十进制字符串（128/256 位）。
pub(crate) fn big_int_string(bytes: &[u8], signed: bool) -> String {
    let negative = signed && bytes.last().is_some_and(|b| b & 0x80 != 0);
    let mut magnitude: Vec<u8> = bytes.to_vec();
    if negative {
        // 二补码取反加一
        for byte in magnitude.iter_mut() {
            *byte = !*byte;
        }
        let mut carry = 1u16;
        for byte in magnitude.iter_mut() {
            let sum = *byte as u16 + carry;
            *byte = sum as u8;
            carry = sum >> 8;
        }
    }
    // 反复除 10 取余
    let mut digits = Vec::new();
    let mut current = magnitude;
    loop {
        let mut remainder = 0u32;
        let mut quotient = vec![0u8; current.len()];
        for i in (0..current.len()).rev() {
            let cur = (remainder << 8) | current[i] as u32;
            quotient[i] = (cur / 10) as u8;
            remainder = cur % 10;
        }
        digits.push((b'0' + remainder as u8) as char);
        current = quotient;
        if current.iter().all(|b| *b == 0) {
            break;
        }
    }
    let text: String = digits.iter().rev().collect();
    if negative {
        format!("-{text}")
    } else {
        text
    }
}

pub(crate) fn write_int_bytes(out: &mut Vec<u8>, value: &Json, width: usize) {
    let mut bytes = vec![0u8; width];
    match value {
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                bytes[..width.min(8)].copy_from_slice(&i.to_le_bytes()[..width.min(8)]);
                if i < 0 && width > 8 {
                    for byte in bytes.iter_mut().skip(8) {
                        *byte = 0xff;
                    }
                }
            } else if let Some(u) = n.as_u64() {
                bytes[..width.min(8)].copy_from_slice(&u.to_le_bytes()[..width.min(8)]);
            }
        }
        Json::String(text) => {
            // 十进制字符串转小端（大整数）
            let (negative, digits) = match text.strip_prefix('-') {
                Some(rest) => (true, rest),
                None => (false, text.as_str()),
            };
            for ch in digits.chars().filter(|c| c.is_ascii_digit()) {
                let mut carry = ch as u32 - '0' as u32;
                for byte in bytes.iter_mut() {
                    let cur = *byte as u32 * 10 + carry;
                    *byte = cur as u8;
                    carry = cur >> 8;
                }
            }
            if negative {
                for byte in bytes.iter_mut() {
                    *byte = !*byte;
                }
                let mut carry = 1u16;
                for byte in bytes.iter_mut() {
                    let sum = *byte as u16 + carry;
                    *byte = sum as u8;
                    carry = sum >> 8;
                }
            }
        }
        Json::Bool(b) => bytes[0] = if *b { 1 } else { 0 },
        _ => {}
    }
    out.extend_from_slice(&bytes);
}

pub(crate) fn format_decimal(bytes: &[u8], scale: u8) -> String {
    let raw = big_int_string(bytes, true);
    let (negative, digits) = match raw.strip_prefix('-') {
        Some(rest) => (true, rest.to_string()),
        None => (false, raw),
    };
    let scale = scale as usize;
    let padded = format!("{:0>width$}", digits, width = scale + 1);
    let split = padded.len() - scale;
    let text = if scale == 0 {
        padded
    } else {
        format!("{}.{}", &padded[..split], &padded[split..])
    };
    if negative {
        format!("-{text}")
    } else {
        text
    }
}

pub(crate) fn write_decimal_bytes(out: &mut Vec<u8>, text: &str, scale: u8, width: usize) {
    let text = text.trim();
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (int_part, frac_part) = rest.split_once('.').unwrap_or((rest, ""));
    let mut frac = frac_part.to_string();
    frac.truncate(scale as usize);
    while frac.len() < scale as usize {
        frac.push('0');
    }
    let digits = format!("{}{}", int_part.trim_start_matches('0'), frac);
    let signed = if negative {
        format!("-{}", if digits.is_empty() { "0" } else { &digits })
    } else {
        digits
    };
    write_int_bytes(out, &Json::String(signed), width);
}

pub(crate) fn format_uuid(bytes: &[u8]) -> String {
    // 原生协议 UUID 按两个 UInt64 小端存储，展示时逐半区反转
    let mut raw = [0u8; 16];
    raw[..8].copy_from_slice(&bytes[..8]);
    raw[..8].reverse();
    raw[8..].copy_from_slice(&bytes[8..16]);
    raw[8..].reverse();
    let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

pub(crate) fn parse_uuid(text: &str) -> [u8; 16] {
    let hex: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let mut raw = [0u8; 16];
    if hex.len() == 32 {
        for i in 0..16 {
            raw[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0);
        }
    }
    raw[..8].reverse();
    raw[8..].reverse();
    raw
}

/// 天数（1970-01-01 起）→ YYYY-MM-DD（Howard Hinnant civil 算法）。
pub(crate) fn format_date(days: i64) -> String {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

pub(crate) fn parse_date(text: &str) -> Option<i64> {
    let mut parts = text.trim().split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

pub(crate) fn format_datetime(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    format!(
        "{} {:02}:{:02}:{:02}",
        format_date(days),
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

pub(crate) fn parse_datetime(text: &str) -> Option<i64> {
    let text = text.trim();
    let (date, time) = text.split_once([' ', 'T']).unwrap_or((text, "00:00:00"));
    let days = parse_date(date)?;
    let mut parts = time.split(':');
    let h: i64 = parts.next().unwrap_or("0").parse().ok()?;
    let m: i64 = parts.next().unwrap_or("0").parse().ok()?;
    let s: i64 = parts
        .next()
        .unwrap_or("0")
        .split('.')
        .next()?
        .parse()
        .ok()?;
    Some(days * 86_400 + h * 3600 + m * 60 + s)
}

