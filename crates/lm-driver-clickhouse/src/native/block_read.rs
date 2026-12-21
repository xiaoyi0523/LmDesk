use super::*;

// ---------------------------------------------------------------------------
// Block 编解码
// ---------------------------------------------------------------------------

/// 写 Block（BlockInfo + 列数/行数 + 每列名/类型/列式数据）。
pub fn write_block(out: &mut Vec<u8>, block: &Block) -> Result<()> {
    // BlockInfo: 1=is_overflows(u8), 2=bucket_num(i32), 0=end
    write_varuint(out, 1);
    out.push(0);
    write_varuint(out, 2);
    out.extend_from_slice(&(-1i32).to_le_bytes());
    write_varuint(out, 0);
    write_varuint(out, block.columns.len() as u64);
    write_varuint(out, block.rows.len() as u64);
    for (col_idx, (name, type_name)) in block.columns.iter().enumerate() {
        write_string(out, name);
        write_string(out, type_name);
        let col_type = parse_type(type_name)?;
        let values: Vec<Json> = block
            .rows
            .iter()
            .map(|row| row.get(col_idx).cloned().unwrap_or(Json::Null))
            .collect();
        write_column(out, &col_type, &values)?;
    }
    Ok(())
}

/// 读 Block。
pub async fn read_block(reader: &mut Reader) -> Result<Block> {
    // BlockInfo
    loop {
        let field = reader.read_varuint().await?;
        match field {
            0 => break,
            1 => {
                reader.read_u8().await?;
            }
            2 => {
                reader.read_i32().await?;
            }
            other => {
                return Err(DbError::Connection(format!(
                    "ClickHouse BlockInfo 字段异常: {other}"
                )))
            }
        }
    }
    let num_columns = reader.read_varuint().await? as usize;
    let num_rows = reader.read_varuint().await? as usize;
    let mut columns = Vec::with_capacity(num_columns);
    let mut column_values: Vec<Vec<Json>> = Vec::with_capacity(num_columns);
    for _ in 0..num_columns {
        let name = reader.read_string().await?;
        let type_name = reader.read_string().await?;
        let col_type = parse_type(&type_name)?;
        let values = read_column(reader, &col_type, num_rows).await?;
        columns.push((name, type_name));
        column_values.push(values);
    }
    let mut rows = Vec::with_capacity(num_rows);
    for row_idx in 0..num_rows {
        rows.push(
            column_values
                .iter()
                .map(|col| col.get(row_idx).cloned().unwrap_or(Json::Null))
                .collect(),
        );
    }
    Ok(Block { columns, rows })
}

pub(crate) fn read_column<'a>(
    reader: &'a mut Reader,
    col_type: &'a ColType,
    rows: usize,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<Json>>> + Send + 'a>> {
    Box::pin(async move {
        match col_type {
            ColType::Bool => {
                let bytes = reader.read_exact(rows).await?;
                Ok(bytes.iter().map(|b| json!(*b != 0)).collect())
            }
            ColType::Int(bits) => {
                let width = (*bits as usize) / 8;
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let bytes = reader.read_exact(width).await?;
                    out.push(int_json(&bytes, true));
                }
                Ok(out)
            }
            ColType::UInt(bits) => {
                let width = (*bits as usize) / 8;
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let bytes = reader.read_exact(width).await?;
                    out.push(int_json(&bytes, false));
                }
                Ok(out)
            }
            ColType::Float(32) => {
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let bytes = reader.read_exact(4).await?;
                    out.push(json!(f32::from_le_bytes(bytes.try_into().unwrap())));
                }
                Ok(out)
            }
            ColType::Float(_) => {
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let bytes = reader.read_exact(8).await?;
                    let f = f64::from_le_bytes(bytes.try_into().unwrap());
                    out.push(if f.is_finite() {
                        json!(f)
                    } else {
                        Json::String(f.to_string())
                    });
                }
                Ok(out)
            }
            ColType::String => {
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    out.push(Json::String(reader.read_string().await?));
                }
                Ok(out)
            }
            ColType::FixedString(n) => {
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let bytes = reader.read_exact(*n).await?;
                    let end = bytes.iter().rposition(|b| *b != 0).map(|i| i + 1).unwrap_or(0);
                    out.push(Json::String(
                        String::from_utf8_lossy(&bytes[..end]).into_owned(),
                    ));
                }
                Ok(out)
            }
            ColType::Date => {
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let days = u16::from_le_bytes(reader.read_exact(2).await?.try_into().unwrap());
                    out.push(Json::String(format_date(days as i64)));
                }
                Ok(out)
            }
            ColType::Date32 => {
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let days = reader.read_i32().await?;
                    out.push(Json::String(format_date(days as i64)));
                }
                Ok(out)
            }
            ColType::DateTime => {
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let secs = u32::from_le_bytes(reader.read_exact(4).await?.try_into().unwrap());
                    out.push(Json::String(format_datetime(secs as i64)));
                }
                Ok(out)
            }
            ColType::DateTime64(precision) => {
                let scale = 10i64.pow(*precision as u32);
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let raw = i64::from_le_bytes(reader.read_exact(8).await?.try_into().unwrap());
                    let secs = raw.div_euclid(scale);
                    let frac = raw.rem_euclid(scale);
                    out.push(Json::String(format!(
                        "{}.{:0width$}",
                        format_datetime(secs),
                        frac,
                        width = *precision as usize
                    )));
                }
                Ok(out)
            }
            ColType::Decimal(precision, scale) => {
                let width = match precision {
                    0..=9 => 4,
                    10..=18 => 8,
                    19..=38 => 16,
                    _ => 32,
                };
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let bytes = reader.read_exact(width).await?;
                    out.push(Json::String(format_decimal(&bytes, *scale)));
                }
                Ok(out)
            }
            ColType::Uuid => {
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let bytes = reader.read_exact(16).await?;
                    out.push(Json::String(format_uuid(&bytes)));
                }
                Ok(out)
            }
            ColType::IPv4 => {
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let bytes = reader.read_exact(4).await?;
                    // IPv4 以 UInt32 小端存储，展示按大端字节序
                    out.push(Json::String(format!(
                        "{}.{}.{}.{}",
                        bytes[3], bytes[2], bytes[1], bytes[0]
                    )));
                }
                Ok(out)
            }
            ColType::IPv6 => {
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let bytes = reader.read_exact(16).await?;
                    let addr = std::net::Ipv6Addr::from(<[u8; 16]>::try_from(bytes).unwrap());
                    out.push(Json::String(addr.to_string()));
                }
                Ok(out)
            }
            ColType::Enum(variants, wide) => {
                let mut out = Vec::with_capacity(rows);
                for _ in 0..rows {
                    let value = if *wide {
                        i16::from_le_bytes(reader.read_exact(2).await?.try_into().unwrap()) as i64
                    } else {
                        reader.read_u8().await? as i8 as i64
                    };
                    let name = variants
                        .iter()
                        .find(|(_, v)| *v == value)
                        .map(|(n, _)| n.clone())
                        .unwrap_or_else(|| value.to_string());
                    out.push(Json::String(name));
                }
                Ok(out)
            }
            ColType::Nullable(inner) => {
                let null_map = reader.read_exact(rows).await?;
                let values = read_column(reader, inner, rows).await?;
                Ok(values
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| if null_map[i] != 0 { Json::Null } else { v })
                    .collect())
            }
            ColType::LowCardinality(inner) => {
                read_low_cardinality(reader, inner, rows).await
            }
            ColType::Array(inner) => {
                let mut offsets = Vec::with_capacity(rows);
                for _ in 0..rows {
                    offsets.push(u64::from_le_bytes(
                        reader.read_exact(8).await?.try_into().unwrap(),
                    ) as usize);
                }
                let total = offsets.last().copied().unwrap_or(0);
                let elements = read_column(reader, inner, total).await?;
                let mut out = Vec::with_capacity(rows);
                let mut start = 0;
                for end in offsets {
                    out.push(Json::Array(elements[start..end].to_vec()));
                    start = end;
                }
                Ok(out)
            }
            ColType::Tuple(fields) => {
                let mut columns = Vec::with_capacity(fields.len());
                for (_, field_type) in fields {
                    columns.push(read_column(reader, field_type, rows).await?);
                }
                let mut out = Vec::with_capacity(rows);
                for row_idx in 0..rows {
                    if fields.iter().all(|(name, _)| name.is_some()) {
                        let mut map = serde_json::Map::new();
                        for (col_idx, (name, _)) in fields.iter().enumerate() {
                            map.insert(
                                name.clone().unwrap(),
                                columns[col_idx][row_idx].clone(),
                            );
                        }
                        out.push(Json::Object(map));
                    } else {
                        out.push(Json::Array(
                            columns.iter().map(|col| col[row_idx].clone()).collect(),
                        ));
                    }
                }
                Ok(out)
            }
            ColType::Map(key_type, value_type) => {
                let mut offsets = Vec::with_capacity(rows);
                for _ in 0..rows {
                    offsets.push(u64::from_le_bytes(
                        reader.read_exact(8).await?.try_into().unwrap(),
                    ) as usize);
                }
                let total = offsets.last().copied().unwrap_or(0);
                let keys = read_column(reader, key_type, total).await?;
                let values = read_column(reader, value_type, total).await?;
                let mut out = Vec::with_capacity(rows);
                let mut start = 0;
                for end in offsets {
                    let mut map = serde_json::Map::new();
                    for i in start..end {
                        let key = match &keys[i] {
                            Json::String(s) => s.clone(),
                            other => other.to_string(),
                        };
                        map.insert(key, values[i].clone());
                    }
                    out.push(Json::Object(map));
                    start = end;
                }
                Ok(out)
            }
        }
    })
}

pub(crate) async fn read_low_cardinality(
    reader: &mut Reader,
    inner: &ColType,
    rows: usize,
) -> Result<Vec<Json>> {
    // 索引类型 UInt64：低位为索引宽度类型，标志位含
    // HasAdditionalKeys(1<<9)/NeedUpdateDictionary(1<<10)
    let index_type = u64::from_le_bytes(reader.read_exact(8).await?.try_into().unwrap());
    let need_update_dictionary = index_type & (1 << 10) != 0;
    let dictionary = if need_update_dictionary {
        let num_keys = reader.read_varuint().await? as usize;
        // 字典列类型为内层类型（Nullable 时字典含 null 占位）
        read_column(reader, inner, num_keys).await?
    } else {
        Vec::new()
    };
    let num_rows = reader.read_varuint().await? as usize;
    if num_rows != rows {
        return Err(DbError::Connection(format!(
            "ClickHouse LowCardinality 行数不一致: {num_rows} != {rows}"
        )));
    }
    let index_width = match index_type & 0xff {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        other => {
            return Err(DbError::Connection(format!(
                "ClickHouse LowCardinality 索引类型异常: {other}"
            )))
        }
    };
    let mut out = Vec::with_capacity(rows);
    for _ in 0..rows {
        let bytes = reader.read_exact(index_width).await?;
        let mut idx = 0usize;
        for (i, b) in bytes.iter().enumerate() {
            idx |= (*b as usize) << (8 * i);
        }
        out.push(dictionary.get(idx).cloned().unwrap_or(Json::Null));
    }
    Ok(out)
}

