//! DB10 XLSX 导入导出：自带 zip(stored 写 / deflate 读) + SpreadsheetML
//! 读写，不引入新依赖。长 ID、前导零按文本保真；日期走序列值+格式；
//! 空字符串与 NULL 区分；导入坏行报告定位到工作表、行、列。

use super::inflate::{crc32, inflate};
use super::*;
use std::collections::HashMap;

/// 导出用工作表。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XlsxSheet {
    pub name: String,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub rows: Vec<Vec<Value>>,
    /// 强制按文本写的列名（长 ID/前导零防精度丢失）。
    #[serde(default)]
    pub text_columns: Vec<String>,
    /// 按日期写的列名（值须为 YYYY-MM-DD[ HH:MM:SS] 字符串）。
    #[serde(default)]
    pub date_columns: Vec<String>,
}

/// 读回的单元格。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XlsxCell {
    pub value: Value,
    /// 文本型单元格（前导零/长 ID 在此保真）。
    #[serde(default)]
    pub is_text: bool,
    /// 日期型单元格（value 已转 ISO 字符串）。
    #[serde(default)]
    pub is_date: bool,
}

impl XlsxCell {
    fn null() -> Self {
        XlsxCell {
            value: Value::Null,
            is_text: false,
            is_date: false,
        }
    }
}

/// 读回的工作表（rows 含表头行在内，行列与 Excel 坐标对应补齐空位）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XlsxReadSheet {
    pub name: String,
    pub rows: Vec<Vec<XlsxCell>>,
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find(';') else {
            out.push_str(&rest[at..]);
            return out;
        };
        let entity = &rest[at + 1..at + end];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Ok(n) = u32::from_str_radix(&entity[2..], 16) {
                    if let Some(c) = char::from_u32(n) {
                        out.push(c);
                    }
                }
            }
            _ if entity.starts_with('#') => {
                if let Ok(n) = entity[1..].parse::<u32>() {
                    if let Some(c) = char::from_u32(n) {
                        out.push(c);
                    }
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    out
}

/// Excel 列号（1 起）-> 字母（A、AA…）。
pub fn excel_column_name(mut col: usize) -> String {
    let mut name = String::new();
    while col > 0 {
        let rem = (col - 1) % 26;
        name.insert(0, (b'A' + rem as u8) as char);
        col = (col - 1) / 26;
    }
    if name.is_empty() {
        "A".into()
    } else {
        name
    }
}

fn column_index(letters: &str) -> usize {
    letters
        .chars()
        .fold(0usize, |acc, c| acc * 26 + (c as usize - 'A' as usize + 1))
}

/// 日期字符串 -> Excel 序列值（1899-12-30 起算，含时间小数）。
fn date_to_serial(s: &str) -> Option<f64> {
    let (date, time) = match s.split_once([' ', 'T']) {
        Some((d, t)) => (d, Some(t)),
        None => (s, None),
    };
    let p: Vec<i64> = date.split('-').filter_map(|x| x.parse().ok()).collect();
    if p.len() != 3 {
        return None;
    }
    // Howard Hinnant days-from-civil
    let (mut y, m, d) = (p[0], p[1], p[2]);
    y -= if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468; // 距 1970-01-01
    let mut serial = (days + 25569) as f64; // 1970-01-01 的 Excel 序列
    if let Some(time) = time {
        let t: Vec<f64> = time.split(':').filter_map(|x| x.parse().ok()).collect();
        if t.len() >= 2 {
            serial += (t[0] * 3600.0 + t[1] * 60.0 + t.get(2).copied().unwrap_or(0.0)) / 86400.0;
        }
    }
    Some(serial)
}

/// Excel 序列值 -> ISO 日期/日期时间字符串。
fn serial_to_date(serial: f64) -> String {
    let days = serial.floor() as i64 - 25569;
    let secs = ((serial - serial.floor()) * 86400.0).round() as i64;
    // civil-from-days
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    if secs == 0 {
        format!("{y:04}-{m:02}-{d:02}")
    } else {
        format!(
            "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
            secs / 3600,
            (secs % 3600) / 60,
            secs % 60
        )
    }
}

fn sheet_xml(sheet: &XlsxSheet) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
    );
    let write_row = |xml: &mut String, row_idx: usize, cells: &[Value], header: bool| {
        xml.push_str(&format!("<row r=\"{}\">", row_idx + 1));
        for (col_idx, value) in cells.iter().enumerate() {
            let reference = format!("{}{}", excel_column_name(col_idx + 1), row_idx + 1);
            let column_name = sheet.columns.get(col_idx).map(|s| s.as_str()).unwrap_or("");
            let force_text = header || sheet.text_columns.iter().any(|c| c == column_name);
            let force_date = !header && sheet.date_columns.iter().any(|c| c == column_name);
            match value {
                Value::Null => {
                    // 空单元格不写：读回为 NULL，与空字符串区分
                }
                Value::Bool(b) => {
                    xml.push_str(&format!(
                        "<c r=\"{reference}\" t=\"b\"><v>{}</v></c>",
                        if *b { 1 } else { 0 }
                    ));
                }
                Value::Number(n) if !force_text => {
                    // 超过 15 位整数按文本写，防 Excel 精度截断
                    let text = n.to_string();
                    let digits = text.trim_start_matches('-').len();
                    if n.is_i64() || n.is_u64() {
                        if digits > 15 {
                            xml.push_str(&format!(
                                "<c r=\"{reference}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                                xml_escape(&text)
                            ));
                            continue;
                        }
                    }
                    xml.push_str(&format!("<c r=\"{reference}\"><v>{text}</v></c>"));
                }
                _ => {
                    let text = match value {
                        Value::String(s) => s.clone(),
                        // DB-05：大整数标签按文本写，Excel 数字型会截断精度
                        other => crate::bigint_text(other)
                            .map(str::to_string)
                            .unwrap_or_else(|| other.to_string()),
                    };
                    if force_date {
                        if let Some(serial) = date_to_serial(&text) {
                            xml.push_str(&format!(
                                "<c r=\"{reference}\" s=\"1\"><v>{serial}</v></c>"
                            ));
                            continue;
                        }
                    }
                    xml.push_str(&format!(
                        "<c r=\"{reference}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                        xml_escape(&text)
                    ));
                }
            }
        }
        xml.push_str("</row>");
    };
    if !sheet.columns.is_empty() {
        let header: Vec<Value> = sheet
            .columns
            .iter()
            .map(|c| Value::String(c.clone()))
            .collect();
        write_row(&mut xml, 0, &header, true);
    }
    let offset = if sheet.columns.is_empty() { 0 } else { 1 };
    for (i, row) in sheet.rows.iter().enumerate() {
        write_row(&mut xml, i + offset, row, false);
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

fn zip_stored(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&0u16.to_le_bytes()); // time
        out.extend_from_slice(&0x21u16.to_le_bytes()); // date 1980-01-01
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0x21u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&[0u8; 12]); // extra/comment/disk/attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// 写 XLSX 工作簿（多工作表）。工作表名按 Excel 规则校验/截断。
pub fn write_xlsx(sheets: &[XlsxSheet]) -> Result<Vec<u8>> {
    if sheets.is_empty() {
        return Err(DbError::Query("XLSX 至少需要一个工作表".into()));
    }
    let mut names: Vec<String> = Vec::new();
    for sheet in sheets {
        let mut name: String = sheet
            .name
            .chars()
            .filter(|c| !"[]:*?/\\".contains(*c))
            .take(31)
            .collect();
        if name.trim().is_empty() {
            name = format!("工作表{}", names.len() + 1);
        }
        let mut unique = name.clone();
        let mut n = 2;
        while names.contains(&unique) {
            unique = format!("{} ({n})", &name[..name.len().min(26)]);
            n += 1;
        }
        names.push(unique);
    }

    let mut content_types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>",
    );
    let mut workbook = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>",
    );
    let mut rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    for (i, name) in names.iter().enumerate() {
        content_types.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>",
            i + 1
        ));
        workbook.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"/>",
            xml_escape(name),
            i + 1,
            i + 1
        ));
        rels.push_str(&format!(
            "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{}.xml\"/>",
            i + 1,
            i + 1
        ));
    }
    content_types.push_str("</Types>");
    workbook.push_str("</sheets></workbook>");
    rels.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>",
        names.len() + 1
    ));
    let styles = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><numFmts count=\"1\"><numFmt numFmtId=\"164\" formatCode=\"yyyy-mm-dd hh:mm:ss\"/></numFmts><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"164\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/></cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>";
    let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>";

    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), content_types.into_bytes()),
        ("_rels/.rels".into(), root_rels.as_bytes().to_vec()),
        ("xl/workbook.xml".into(), workbook.into_bytes()),
        ("xl/_rels/workbook.xml.rels".into(), rels.into_bytes()),
        ("xl/styles.xml".into(), styles.as_bytes().to_vec()),
    ];
    for (i, sheet) in sheets.iter().enumerate() {
        entries.push((
            format!("xl/worksheets/sheet{}.xml", i + 1),
            sheet_xml(sheet).into_bytes(),
        ));
    }
    Ok(zip_stored(&entries))
}

// ---------------------------------------------------------------------------
// 读取
// ---------------------------------------------------------------------------

fn zip_entries(data: &[u8]) -> Result<HashMap<String, Vec<u8>>> {
    // 找 End Of Central Directory
    if data.len() < 22 {
        return Err(DbError::Query("文件不是有效的 XLSX（zip 太小）".into()));
    }
    let mut eocd = None;
    for i in (0..=data.len() - 22).rev() {
        if data[i..i + 4] == [0x50, 0x4b, 0x05, 0x06] {
            eocd = Some(i);
            break;
        }
    }
    let eocd = eocd.ok_or_else(|| DbError::Query("文件不是有效的 XLSX（找不到 zip 目录）".into()))?;
    let count = u16::from_le_bytes([data[eocd + 10], data[eocd + 11]]) as usize;
    let mut pos = u32::from_le_bytes([
        data[eocd + 16],
        data[eocd + 17],
        data[eocd + 18],
        data[eocd + 19],
    ]) as usize;
    let mut entries = HashMap::new();
    for _ in 0..count {
        if pos + 46 > data.len() || data[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err(DbError::Query("XLSX zip 目录损坏".into()));
        }
        let method = u16::from_le_bytes([data[pos + 10], data[pos + 11]]);
        let compressed = u32::from_le_bytes([
            data[pos + 20],
            data[pos + 21],
            data[pos + 22],
            data[pos + 23],
        ]) as usize;
        let uncompressed = u32::from_le_bytes([
            data[pos + 24],
            data[pos + 25],
            data[pos + 26],
            data[pos + 27],
        ]) as usize;
        let name_len = u16::from_le_bytes([data[pos + 28], data[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([data[pos + 30], data[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([data[pos + 32], data[pos + 33]]) as usize;
        let local_offset = u32::from_le_bytes([
            data[pos + 42],
            data[pos + 43],
            data[pos + 44],
            data[pos + 45],
        ]) as usize;
        let name = String::from_utf8_lossy(&data[pos + 46..pos + 46 + name_len]).into_owned();
        // 本地头定位数据区
        if local_offset + 30 > data.len()
            || data[local_offset..local_offset + 4] != [0x50, 0x4b, 0x03, 0x04]
        {
            return Err(DbError::Query("XLSX zip 本地头损坏".into()));
        }
        let local_name = u16::from_le_bytes([
            data[local_offset + 26],
            data[local_offset + 27],
        ]) as usize;
        let local_extra = u16::from_le_bytes([
            data[local_offset + 28],
            data[local_offset + 29],
        ]) as usize;
        let start = local_offset + 30 + local_name + local_extra;
        let end = start + compressed;
        if end > data.len() {
            return Err(DbError::Query("XLSX zip 数据截断".into()));
        }
        let limit = 256 * 1024 * 1024;
        let content = match method {
            0 => data[start..end].to_vec(),
            8 => inflate(&data[start..end], limit.min(uncompressed.max(1) * 2 + 1024))?,
            other => {
                return Err(DbError::Unsupported(format!(
                    "XLSX zip 压缩方法 {other} 不支持（仅 stored/deflate）"
                )))
            }
        };
        entries.insert(name, content);
        pos += 46 + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

/// 取标签属性值（简单扫描，够 SpreadsheetML 用）。
fn attr(tag: &str, name: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{name}={quote}");
        if let Some(at) = tag.find(&needle) {
            // 确保是属性边界（前一字符为空白）
            if at == 0 || tag.as_bytes()[at - 1].is_ascii_whitespace() {
                let rest = &tag[at + needle.len()..];
                if let Some(end) = rest.find(quote) {
                    return Some(xml_unescape(&rest[..end]));
                }
            }
        }
    }
    None
}

/// 提取所有 `<tag ...>inner</tag>` 的 (属性串, 内部文本)。
fn elements<'a>(xml: &'a str, tag: &str) -> Vec<(String, &'a str)> {
    let mut out = Vec::new();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut rest = xml;
    while let Some(at) = rest.find(&open) {
        let after = &rest[at + open.len()..];
        // 标签名后必须是空白、> 或 /
        match after.chars().next() {
            Some(c) if c.is_whitespace() || c == '>' || c == '/' => {}
            _ => {
                rest = after;
                continue;
            }
        }
        let Some(gt) = after.find('>') else { break };
        let attrs = after[..gt].to_string();
        if attrs.ends_with('/') {
            out.push((attrs, ""));
            rest = &after[gt + 1..];
            continue;
        }
        let inner_start = at + open.len() + gt + 1;
        let Some(close_at) = rest[inner_start..].find(&close) else {
            break;
        };
        out.push((attrs, &rest[inner_start..inner_start + close_at]));
        rest = &rest[inner_start + close_at + close.len()..];
    }
    out
}

fn text_of(inner: &str) -> String {
    // 拼接所有 <t>...</t>（共享字符串/富文本），无 t 时取纯文本
    let ts = elements(inner, "t");
    if ts.is_empty() {
        xml_unescape(inner.trim())
    } else {
        ts.iter().map(|(_, t)| xml_unescape(t)).collect()
    }
}

fn date_style_indexes(styles_xml: &str) -> Vec<bool> {
    // 自定义格式 id -> formatCode 是否日期
    let mut custom: HashMap<String, bool> = HashMap::new();
    for (attrs, _) in elements(styles_xml, "numFmt") {
        if let (Some(id), Some(code)) = (attr(&attrs, "numFmtId"), attr(&attrs, "formatCode")) {
            let lower = code.to_ascii_lowercase();
            let is_date = (lower.contains('y') || lower.contains('d'))
                && !lower.contains("general");
            custom.insert(id, is_date);
        }
    }
    let builtin_date = |id: u32| {
        matches!(id, 14..=22 | 27..=36 | 45..=47 | 50 | 57)
    };
    // cellXfs 内的 xf 顺序即样式下标
    let xfs_section = styles_xml
        .split("<cellXfs")
        .nth(1)
        .unwrap_or("")
        .split("</cellXfs>")
        .next()
        .unwrap_or("");
    elements(xfs_section, "xf")
        .iter()
        .map(|(attrs, _)| {
            let id = attr(attrs, "numFmtId").unwrap_or_else(|| "0".into());
            custom
                .get(&id)
                .copied()
                .unwrap_or_else(|| id.parse::<u32>().map(builtin_date).unwrap_or(false))
        })
        .collect()
}

/// 读 XLSX 工作簿：全部工作表、共享字符串、日期格式识别。
pub fn read_xlsx(data: &[u8]) -> Result<Vec<XlsxReadSheet>> {
    let entries = zip_entries(data)?;
    let get_text = |name: &str| -> Option<String> {
        entries
            .get(name)
            .map(|b| String::from_utf8_lossy(b).into_owned())
    };
    let workbook = get_text("xl/workbook.xml")
        .ok_or_else(|| DbError::Query("XLSX 缺少 xl/workbook.xml".into()))?;
    let rels = get_text("xl/_rels/workbook.xml.rels").unwrap_or_default();
    let mut rel_map: HashMap<String, String> = HashMap::new();
    for (attrs, _) in elements(&rels, "Relationship") {
        if let (Some(id), Some(target)) = (attr(&attrs, "Id"), attr(&attrs, "Target")) {
            rel_map.insert(id, target);
        }
    }
    let shared: Vec<String> = get_text("xl/sharedStrings.xml")
        .map(|xml| {
            elements(&xml, "si")
                .iter()
                .map(|(_, inner)| text_of(inner))
                .collect()
        })
        .unwrap_or_default();
    let date_styles = get_text("xl/styles.xml")
        .map(|xml| date_style_indexes(&xml))
        .unwrap_or_default();

    let mut sheets = Vec::new();
    for (attrs, _) in elements(&workbook, "sheet") {
        let name = attr(&attrs, "name").unwrap_or_else(|| "工作表".into());
        let rid = attr(&attrs, "r:id").or_else(|| attr(&attrs, "id"));
        let target = rid
            .as_ref()
            .and_then(|id| rel_map.get(id).cloned())
            .unwrap_or_else(|| format!("worksheets/sheet{}.xml", sheets.len() + 1));
        let path = if let Some(stripped) = target.strip_prefix('/') {
            stripped.to_string()
        } else if target.starts_with("xl/") {
            target.clone()
        } else {
            format!("xl/{target}")
        };
        let Some(xml) = get_text(&path) else {
            return Err(DbError::Query(format!("XLSX 工作表「{name}」文件缺失: {path}")));
        };
        sheets.push(parse_sheet(&name, &xml, &shared, &date_styles));
    }
    if sheets.is_empty() {
        return Err(DbError::Query("XLSX 没有工作表".into()));
    }
    Ok(sheets)
}

fn parse_sheet(
    name: &str,
    xml: &str,
    shared: &[String],
    date_styles: &[bool],
) -> XlsxReadSheet {
    let mut rows_map: HashMap<usize, HashMap<usize, XlsxCell>> = HashMap::new();
    let mut max_row = 0usize;
    let mut max_col = 0usize;
    for (row_attrs, row_inner) in elements(xml, "row") {
        let row_idx = attr(&row_attrs, "r")
            .and_then(|v| v.parse::<usize>().ok())
            .map(|r| r.saturating_sub(1))
            .unwrap_or(max_row);
        let mut next_col = 0usize;
        for (cell_attrs, cell_inner) in elements(row_inner, "c") {
            let col_idx = attr(&cell_attrs, "r")
                .and_then(|r| {
                    let letters: String =
                        r.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
                    if letters.is_empty() {
                        None
                    } else {
                        Some(column_index(&letters).saturating_sub(1))
                    }
                })
                .unwrap_or(next_col);
            next_col = col_idx + 1;
            let cell_type = attr(&cell_attrs, "t").unwrap_or_default();
            let style_idx = attr(&cell_attrs, "s")
                .and_then(|v| v.parse::<usize>().ok());
            let is_date_style = style_idx
                .and_then(|i| date_styles.get(i).copied())
                .unwrap_or(false);
            let raw_v = elements(cell_inner, "v")
                .first()
                .map(|(_, v)| xml_unescape(v.trim()));
            let cell = match cell_type.as_str() {
                "s" => {
                    let idx = raw_v
                        .as_deref()
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(usize::MAX);
                    match shared.get(idx) {
                        Some(text) => XlsxCell {
                            value: Value::String(text.clone()),
                            is_text: true,
                            is_date: false,
                        },
                        None => XlsxCell::null(),
                    }
                }
                "inlineStr" => XlsxCell {
                    value: Value::String(text_of(cell_inner)),
                    is_text: true,
                    is_date: false,
                },
                "str" => XlsxCell {
                    value: Value::String(raw_v.unwrap_or_default()),
                    is_text: true,
                    is_date: false,
                },
                "b" => XlsxCell {
                    value: Value::Bool(raw_v.as_deref() == Some("1")),
                    is_text: false,
                    is_date: false,
                },
                "e" => XlsxCell {
                    value: Value::String(format!("#错误:{}", raw_v.unwrap_or_default())),
                    is_text: true,
                    is_date: false,
                },
                _ => match raw_v {
                    None => XlsxCell::null(),
                    Some(v) => {
                        if let Ok(i) = v.parse::<i64>() {
                            if is_date_style {
                                XlsxCell {
                                    value: Value::String(serial_to_date(i as f64)),
                                    is_text: false,
                                    is_date: true,
                                }
                            } else {
                                XlsxCell {
                                    value: Value::Number(i.into()),
                                    is_text: false,
                                    is_date: false,
                                }
                            }
                        } else if let Ok(f) = v.parse::<f64>() {
                            if is_date_style {
                                XlsxCell {
                                    value: Value::String(serial_to_date(f)),
                                    is_text: false,
                                    is_date: true,
                                }
                            } else {
                                XlsxCell {
                                    value: serde_json::Number::from_f64(f)
                                        .map(Value::Number)
                                        .unwrap_or(Value::String(v)),
                                    is_text: false,
                                    is_date: false,
                                }
                            }
                        } else {
                            XlsxCell {
                                value: Value::String(v),
                                is_text: true,
                                is_date: false,
                            }
                        }
                    }
                },
            };
            max_row = max_row.max(row_idx + 1);
            max_col = max_col.max(col_idx + 1);
            rows_map.entry(row_idx).or_default().insert(col_idx, cell);
        }
        max_row = max_row.max(row_idx + 1);
    }
    let rows = (0..max_row)
        .map(|r| {
            (0..max_col)
                .map(|c| {
                    rows_map
                        .get(&r)
                        .and_then(|row| row.get(&c).cloned())
                        .unwrap_or_else(XlsxCell::null)
                })
                .collect()
        })
        .collect();
    XlsxReadSheet {
        name: name.to_string(),
        rows,
    }
}

// ---------------------------------------------------------------------------
// 导入映射
// ---------------------------------------------------------------------------

/// 导入列映射。未知字段拒绝（D03：旧字段名误传不能静默错位）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct XlsxColumnMapping {
    /// 源列下标（0 起）或源表头名（二选一，表头名优先）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_name: Option<String>,
    pub target: String,
    /// text / number / date / bool。
    #[serde(default = "default_text_type")]
    pub target_type: String,
    #[serde(default = "default_true_import")]
    pub nullable: bool,
    /// 单元格文本等于此标记时按 NULL（默认 "NULL"；空串关闭）。
    #[serde(default = "default_null_token")]
    pub null_token: String,
    /// 空单元格保留为空字符串（仅 text 型；默认按 NULL）。
    #[serde(default)]
    pub keep_empty_string: bool,
}

fn default_text_type() -> String {
    "text".into()
}
fn default_true_import() -> bool {
    true
}
fn default_null_token() -> String {
    "NULL".into()
}

/// 导入坏行报告（定位到工作表、行、列）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XlsxImportError {
    pub sheet: String,
    /// Excel 行号（1 起）。
    pub row: usize,
    /// Excel 列字母。
    pub column: String,
    pub message: String,
}

/// 映射结果：可导入行 + 坏行报告（坏行整行剔除）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct XlsxMappedImport {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub errors: Vec<XlsxImportError>,
    /// 跳过的全空行数。
    pub skipped_empty: usize,
}

fn convert_cell(
    cell: &XlsxCell,
    mapping: &XlsxColumnMapping,
) -> std::result::Result<Value, String> {
    let is_empty_text = matches!(&cell.value, Value::String(s) if s.is_empty());
    if cell.value.is_null() || is_empty_text {
        if mapping.keep_empty_string && mapping.target_type == "text" && is_empty_text {
            return Ok(Value::String(String::new()));
        }
        if mapping.nullable {
            return Ok(Value::Null);
        }
        return Err("必填列为空".into());
    }
    if let Value::String(s) = &cell.value {
        if !mapping.null_token.is_empty() && s == &mapping.null_token {
            if mapping.nullable {
                return Ok(Value::Null);
            }
            return Err(format!("必填列为 {} 标记", mapping.null_token));
        }
    }
    match mapping.target_type.as_str() {
        "text" => Ok(match &cell.value {
            Value::String(s) => Value::String(s.clone()),
            Value::Number(n) => {
                // 数字型长 ID 已在 Excel 里丢精度，明确报错而不是导入错值
                let text = n.to_string();
                if text.trim_start_matches('-').len() > 15 && !text.contains('.') {
                    return Err("数字型长 ID 超过 15 位可能已丢精度，请在 Excel 中设为文本格式后重导".into());
                }
                Value::String(text)
            }
            Value::Bool(b) => Value::String(b.to_string()),
            other => Value::String(other.to_string()),
        }),
        "number" => match &cell.value {
            Value::Number(n) => Ok(Value::Number(n.clone())),
            Value::String(s) => {
                let trimmed = s.trim();
                // 前导零文本转数字会丢零，明确报错让用户改映射为文本
                if trimmed.len() > 1
                    && trimmed.starts_with('0')
                    && trimmed.chars().all(|c| c.is_ascii_digit())
                {
                    return Err(format!("「{s}」带前导零，转数字会丢零，请映射为文本"));
                }
                // DB-05：整数文本先 i64/u64 精确解析并打标签，
                // 不落 f64（u64 大整数经 f64 必丢位）
                trimmed
                    .parse::<i64>()
                    .map(|i| crate::normalize_bigints(Value::from(i)))
                    .or_else(|_| trimmed.parse::<u64>().map(|u| crate::normalize_bigints(Value::from(u))))
                    .or_else(|_| {
                        trimmed.parse::<f64>().ok().and_then(serde_json::Number::from_f64).map(Value::Number).ok_or_else(|| format!("「{s}」不是合法数字"))
                    })
            }
            other => Err(format!("{other} 不能转数字")),
        },
        "date" => match &cell.value {
            Value::String(s) if cell.is_date => Ok(Value::String(s.clone())),
            Value::String(s) => {
                let normalized = s.trim().replace('/', "-");
                if date_to_serial(&normalized).is_some()
                    && normalized.chars().filter(|c| *c == '-').count() >= 2
                {
                    Ok(Value::String(normalized))
                } else {
                    Err(format!("「{s}」不是合法日期"))
                }
            }
            other => Err(format!("{other} 不能转日期")),
        },
        "bool" => match &cell.value {
            Value::Bool(b) => Ok(Value::Bool(*b)),
            Value::Number(n) => Ok(Value::Bool(n.as_i64() != Some(0))),
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "是" => Ok(Value::Bool(true)),
                "false" | "0" | "no" | "否" => Ok(Value::Bool(false)),
                _ => Err(format!("「{s}」不是合法布尔值")),
            },
            other => Err(format!("{other} 不能转布尔")),
        },
        other => Err(format!("目标类型 {other} 不支持")),
    }
}

/// 按映射把工作表转成待导入行。`header_row` 为表头行号（1 起，
/// 0 表示无表头、数据从第 1 行起，映射只能用 source_index）。
pub fn map_xlsx_import(
    sheet: &XlsxReadSheet,
    header_row: usize,
    mappings: &[XlsxColumnMapping],
) -> Result<XlsxMappedImport> {
    if mappings.is_empty() {
        return Err(DbError::Query("导入映射为空".into()));
    }
    let header: Vec<String> = if header_row >= 1 {
        sheet
            .rows
            .get(header_row - 1)
            .map(|row| {
                row.iter()
                    .map(|c| match &c.value {
                        Value::String(s) => s.clone(),
                        Value::Null => String::new(),
                        other => other.to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut source_indexes = Vec::new();
    for mapping in mappings {
        let idx = if let Some(name) = mapping.source_name.as_deref().filter(|n| !n.is_empty()) {
            header
                .iter()
                .position(|h| h == name)
                .ok_or_else(|| DbError::Query(format!("工作表「{}」找不到表头列「{name}」", sheet.name)))?
        } else {
            mapping
                .source_index
                .ok_or_else(|| DbError::Query(format!("映射列「{}」未指定源列", mapping.target)))?
        };
        source_indexes.push(idx);
    }

    let mut result = XlsxMappedImport {
        columns: mappings.iter().map(|m| m.target.clone()).collect(),
        ..Default::default()
    };
    let start = if header_row >= 1 { header_row } else { 0 };
    for (row_idx, row) in sheet.rows.iter().enumerate().skip(start) {
        if row.iter().all(|c| c.value.is_null()) {
            result.skipped_empty += 1;
            continue;
        }
        let mut converted = Vec::with_capacity(mappings.len());
        let mut row_errors = Vec::new();
        for (mapping, &src) in mappings.iter().zip(&source_indexes) {
            let cell = row.get(src).cloned().unwrap_or_else(XlsxCell::null);
            match convert_cell(&cell, mapping) {
                Ok(value) => converted.push(value),
                Err(message) => row_errors.push(XlsxImportError {
                    sheet: sheet.name.clone(),
                    row: row_idx + 1,
                    column: excel_column_name(src + 1),
                    message: format!("列「{}」: {message}", mapping.target),
                }),
            }
        }
        if row_errors.is_empty() {
            result.rows.push(converted);
        } else {
            result.errors.extend(row_errors);
        }
    }
    Ok(result)
}
