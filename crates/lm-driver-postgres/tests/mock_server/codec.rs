use super::*;

// ---------------------------------------------------------------------------
// 值编解码
// ---------------------------------------------------------------------------

pub(super) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub(super) fn date_days_since_2000(s: &str) -> i32 {
    let mut p = s.split('-');
    let y: i64 = p.next().unwrap_or("2000").parse().unwrap_or(2000);
    let m: i64 = p.next().unwrap_or("1").parse().unwrap_or(1);
    let d: i64 = p.next().unwrap_or("1").parse().unwrap_or(1);
    (days_from_civil(y, m, d) - days_from_civil(2000, 1, 1)) as i32
}

pub(super) fn time_micros(s: &str) -> i64 {
    let (hms, frac) = s.split_once('.').unwrap_or((s, ""));
    let mut p = hms.split(':');
    let h: i64 = p.next().unwrap_or("0").parse().unwrap_or(0);
    let m: i64 = p.next().unwrap_or("0").parse().unwrap_or(0);
    let sec: i64 = p.next().unwrap_or("0").parse().unwrap_or(0);
    let micros: i64 = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<6}")[..6].parse().unwrap_or(0)
    };
    ((h * 3600 + m * 60 + sec) * 1_000_000) + micros
}

pub(super) fn numeric_binary(s: &str) -> Vec<u8> {
    let (neg, rest) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let (int_part, frac_part) = rest.split_once('.').unwrap_or((rest, ""));
    let dscale = frac_part.len() as u16;
    // 按 base-10000 分组：整数部分从右每 4 位， 小数部分从左每 4 位补零
    let mut groups: Vec<(i32, u16)> = Vec::new(); // (weight, digit)
    let int_digits = int_part.trim_start_matches('0');
    if !int_digits.is_empty() {
        let bytes = int_digits.as_bytes();
        let mut end = bytes.len();
        let mut weight = 0i32;
        while end > 0 {
            let start = end.saturating_sub(4);
            let g: u16 = int_digits[start..end].parse().unwrap_or(0);
            groups.push((weight, g));
            weight += 1;
            end = start;
        }
    }
    if !frac_part.is_empty() {
        let mut weight = -1i32;
        let mut start = 0;
        while start < frac_part.len() {
            let end = (start + 4).min(frac_part.len());
            let chunk = format!("{:0<4}", &frac_part[start..end]);
            let g: u16 = chunk.parse().unwrap_or(0);
            groups.push((weight, g));
            weight -= 1;
            start = end;
        }
    }
    groups.sort_by(|a, b| b.0.cmp(&a.0));
    // 去掉首尾零组
    while groups.first().is_some_and(|g| g.1 == 0) {
        groups.remove(0);
    }
    while groups.last().is_some_and(|g| g.1 == 0) {
        groups.pop();
    }
    let weight = groups.first().map(|g| g.0).unwrap_or(0) as i16;
    let mut out = Vec::new();
    out.extend_from_slice(&(groups.len() as u16).to_be_bytes());
    out.extend_from_slice(&weight.to_be_bytes());
    out.extend_from_slice(&(if neg { 0x4000u16 } else { 0 }).to_be_bytes());
    out.extend_from_slice(&dscale.to_be_bytes());
    for (_, g) in groups {
        out.extend_from_slice(&g.to_be_bytes());
    }
    out
}

pub(super) fn encode_binary(val: &Val, oid: u32) -> Vec<u8> {
    match val {
        Val::Bool(b) => vec![if *b { 1 } else { 0 }],
        Val::Int(v) => match oid {
            OID_INT2 => (*v as i16).to_be_bytes().to_vec(),
            OID_INT4 => (*v as i32).to_be_bytes().to_vec(),
            _ => v.to_be_bytes().to_vec(),
        },
        Val::Oid(v) => v.to_be_bytes().to_vec(),
        Val::Char(v) => vec![*v as u8],
        Val::Float(f) => {
            if oid == OID_FLOAT4 {
                (*f as f32).to_be_bytes().to_vec()
            } else {
                f.to_be_bytes().to_vec()
            }
        }
        Val::Text(s) => s.as_bytes().to_vec(),
        Val::Bytes(b) => b.clone(),
        Val::Decimal(s) => numeric_binary(s),
        Val::Money(s) => {
            let cents = (s.parse::<f64>().unwrap_or(0.0) * 100.0).round() as i64;
            cents.to_be_bytes().to_vec()
        }
        Val::Uuid(s) => {
            let hex: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
            (0..16)
                .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0))
                .collect()
        }
        Val::Json(s) => {
            if oid == OID_JSONB {
                let mut out = vec![1u8];
                out.extend_from_slice(s.as_bytes());
                out
            } else {
                s.as_bytes().to_vec()
            }
        }
        Val::Date(s) => date_days_since_2000(s).to_be_bytes().to_vec(),
        Val::Time(s) => {
            let mut out = time_micros(s).to_be_bytes().to_vec();
            if oid == OID_TIMETZ {
                out.extend_from_slice(&0i32.to_be_bytes());
            }
            out
        }
        Val::Timestamp(s) => {
            let (date, time) = s.split_once(' ').unwrap_or((s, "00:00:00"));
            let days = date_days_since_2000(date) as i64;
            (days * 86_400_000_000 + time_micros(time)).to_be_bytes().to_vec()
        }
        Val::Inet(s, is_cidr) => {
            let (addr, prefix) = match s.split_once('/') {
                Some((a, p)) => (a, p.parse::<u8>().unwrap_or(32)),
                None => (s.as_str(), if s.contains(':') { 128 } else { 32 }),
            };
            if addr.contains(':') {
                let ip: std::net::Ipv6Addr = addr.parse().unwrap_or(std::net::Ipv6Addr::UNSPECIFIED);
                let mut out = vec![3u8, prefix, if *is_cidr { 1 } else { 0 }, 16];
                out.extend_from_slice(&ip.octets());
                out
            } else {
                let ip: std::net::Ipv4Addr = addr.parse().unwrap_or(std::net::Ipv4Addr::UNSPECIFIED);
                let mut out = vec![2u8, prefix, if *is_cidr { 1 } else { 0 }, 4];
                out.extend_from_slice(&ip.octets());
                out
            }
        }
        Val::Interval => {
            let mut out = Vec::new();
            out.extend_from_slice(&3_600_000_000i64.to_be_bytes()); // 1h micros
            out.extend_from_slice(&2i32.to_be_bytes()); // days
            out.extend_from_slice(&1i32.to_be_bytes()); // months
            out
        }
        Val::Array(items, elem_oid) => {
            let mut out = Vec::new();
            out.extend_from_slice(&1i32.to_be_bytes()); // ndim
            out.extend_from_slice(&(if items.iter().any(|v| v.is_none()) { 1i32 } else { 0 }).to_be_bytes());
            out.extend_from_slice(&elem_oid.to_be_bytes());
            out.extend_from_slice(&(items.len() as i32).to_be_bytes());
            out.extend_from_slice(&1i32.to_be_bytes()); // lower bound
            for item in items {
                match item {
                    None => out.extend_from_slice(&(-1i32).to_be_bytes()),
                    Some(v) => {
                        let bytes = encode_binary(v, *elem_oid);
                        out.extend_from_slice(&(bytes.len() as i32).to_be_bytes());
                        out.extend_from_slice(&bytes);
                    }
                }
            }
            out
        }
    }
}

pub(super) fn encode_text(val: &Val, _oid: u32) -> Vec<u8> {
    match val {
        Val::Bool(b) => if *b { b"t".to_vec() } else { b"f".to_vec() },
        Val::Int(v) => v.to_string().into_bytes(),
        Val::Oid(v) => v.to_string().into_bytes(),
        Val::Char(v) => vec![*v as u8],
        Val::Float(f) => f.to_string().into_bytes(),
        Val::Text(s) | Val::Decimal(s) | Val::Uuid(s) | Val::Json(s) | Val::Date(s)
        | Val::Money(s) => s.as_bytes().to_vec(),
        Val::Time(s) => s.as_bytes().to_vec(),
        Val::Timestamp(s) => s.as_bytes().to_vec(),
        Val::Bytes(b) => {
            let mut out = b"\\x".to_vec();
            for byte in b {
                out.extend_from_slice(format!("{byte:02x}").as_bytes());
            }
            out
        }
        Val::Inet(s, _) => s.as_bytes().to_vec(),
        Val::Interval => b"1 mon 2 days 01:00:00".to_vec(),
        Val::Array(items, elem_oid) => {
            let parts: Vec<String> = items
                .iter()
                .map(|item| match item {
                    None => "NULL".to_string(),
                    Some(v) => String::from_utf8_lossy(&encode_text(v, *elem_oid)).into_owned(),
                })
                .collect();
            format!("{{{}}}", parts.join(",")).into_bytes()
        }
    }
}
