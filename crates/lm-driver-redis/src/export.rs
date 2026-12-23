use super::*;

/// 导出条目的值（按 Redis 类型区分；JSON 形状见 [`exported_keys_to_json`]）。
#[derive(Debug, Clone, PartialEq)]
pub enum ExportedValue {
    String(String),
    Hash(Vec<(String, String)>),
    List(Vec<String>),
    Set(Vec<String>),
    /// `(成员, 分数)`，按分数升序（ZRANGE 顺序）。
    ZSet(Vec<(String, f64)>),
    /// `(条目 id, [(字段, 值)])`，按 id 升序（XRANGE 顺序）。
    Stream(Vec<(String, Vec<(String, String)>)>),
    /// 未知/模块类型：DUMP 序列化字节（base64），导入时 RESTORE 还原。
    Dump { type_name: String, dump_b64: String },
}

impl ExportedValue {
    pub fn kind(&self) -> &'static str {
        match self {
            ExportedValue::String(_) => "string",
            ExportedValue::Hash(_) => "hash",
            ExportedValue::List(_) => "list",
            ExportedValue::Set(_) => "set",
            ExportedValue::ZSet(_) => "zset",
            ExportedValue::Stream(_) => "stream",
            ExportedValue::Dump { .. } => "dump",
        }
    }

    /// 导出 JSON 里的 type 字段（Dump 用原始模块类型名）。
    pub fn type_name(&self) -> String {
        match self {
            ExportedValue::Dump { type_name, .. } => type_name.clone(),
            other => other.kind().to_string(),
        }
    }

    fn to_json(&self) -> Value {
        match self {
            ExportedValue::String(v) => Value::String(v.clone()),
            ExportedValue::Hash(pairs) => Value::Object(
                pairs.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect(),
            ),
            ExportedValue::List(items) | ExportedValue::Set(items) => {
                Value::Array(items.iter().cloned().map(Value::String).collect())
            }
            ExportedValue::ZSet(pairs) => Value::Array(
                pairs
                    .iter()
                    .map(|(member, score)| json!({"member": member, "score": score}))
                    .collect(),
            ),
            ExportedValue::Dump { dump_b64, .. } => json!({ "$dump_b64": dump_b64 }),
            ExportedValue::Stream(entries) => Value::Array(
                entries
                    .iter()
                    .map(|(id, fields)| {
                        // fields 用二元数组保字段顺序与重名字段（对象会丢序）
                        json!({
                            "id": id,
                            "fields": fields
                                .iter()
                                .map(|(k, v)| json!([k, v]))
                                .collect::<Vec<_>>(),
                        })
                    })
                    .collect(),
            ),
        }
    }
}

/// 一条导出记录：键名、TTL 秒（-1 永不过期、-2 不存在时不会导出）、值。
#[derive(Debug, Clone, PartialEq)]
pub struct ExportedKey {
    pub key: String,
    pub ttl: i64,
    pub value: ExportedValue,
}

/// 导出记录 → JSON 字符串：`[{key,type,ttl,value}]`（纯函数）。
/// value 形状：string 为字符串，hash 为对象，list/set 为字符串数组，
/// zset 为 `[{member,score}]`，stream 为 `[{id,fields:[[字段,值],...]}]`
/// （fields 用二元数组保序；导入时也接受对象形状）。
pub fn exported_keys_to_json(keys: &[ExportedKey]) -> Result<String> {
    let arr: Vec<Value> = keys
        .iter()
        .map(|k| {
            json!({
                "key": k.key,
                "type": k.value.type_name(),
                "ttl": k.ttl,
                "value": k.value.to_json(),
            })
        })
        .collect();
    serde_json::to_string(&Value::Array(arr))
        .map_err(|e| DbError::Query(format!("导出 JSON 序列化失败: {e}")))
}

pub(crate) fn json_str(v: &Value, ctx: &str) -> Result<String> {
    v.as_str()
        .map(str::to_string)
        .ok_or_else(|| DbError::Query(format!("{ctx} 必须是字符串")))
}

/// hash / stream fields：接受对象 `{f:v}` 或二元数组 `[[f,v],...]`。
pub(crate) fn json_pairs(v: &Value, ctx: &str) -> Result<Vec<(String, String)>> {
    match v {
        Value::Object(map) => map
            .iter()
            .map(|(k, val)| Ok((k.clone(), json_str(val, ctx)?)))
            .collect(),
        Value::Array(items) => items
            .iter()
            .map(|item| {
                let pair = item
                    .as_array()
                    .filter(|a| a.len() == 2)
                    .ok_or_else(|| DbError::Query(format!("{ctx} 数组项必须是 [字段, 值]")))?;
                Ok((json_str(&pair[0], ctx)?, json_str(&pair[1], ctx)?))
            })
            .collect(),
        _ => Err(DbError::Query(format!("{ctx} 必须是对象或 [字段, 值] 数组"))),
    }
}

pub(crate) fn json_str_array(v: &Value, ctx: &str) -> Result<Vec<String>> {
    v.as_array()
        .ok_or_else(|| DbError::Query(format!("{ctx} 必须是字符串数组")))?
        .iter()
        .map(|item| json_str(item, ctx))
        .collect()
}

/// 解析导出 JSON（纯函数，[`exported_keys_to_json`] 的逆操作，形状校验严格）。
/// `ttl` 缺省按 -1（永不过期）；未知 type / 形状不符真实 Err，不静默跳过。
pub fn parse_exported_keys(input: &str) -> Result<Vec<ExportedKey>> {
    let root: Value = serde_json::from_str(input)
        .map_err(|e| DbError::Query(format!("导入 JSON 解析失败: {e}")))?;
    let items = root
        .as_array()
        .ok_or_else(|| DbError::Query("导入 JSON 顶层必须是数组".to_string()))?;
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let ctx = format!("第 {} 条", i + 1);
        let obj = item
            .as_object()
            .ok_or_else(|| DbError::Query(format!("{ctx} 必须是对象")))?;
        let key = obj
            .get("key")
            .map(|v| json_str(v, &ctx))
            .transpose()?
            .filter(|k| !k.is_empty())
            .ok_or_else(|| DbError::Query(format!("{ctx} 缺少非空 key")))?;
        let kind = obj
            .get("type")
            .map(|v| json_str(v, &ctx))
            .transpose()?
            .ok_or_else(|| DbError::Query(format!("{ctx} 缺少 type")))?;
        let ttl = match obj.get("ttl") {
            None | Some(Value::Null) => -1,
            Some(v) => v
                .as_i64()
                .ok_or_else(|| DbError::Query(format!("{ctx} ttl 必须是整数秒")))?,
        };
        let raw = obj
            .get("value")
            .ok_or_else(|| DbError::Query(format!("{ctx} 缺少 value")))?;
        // $dump_b64 形状优先：模块类型与二进制 string 都走 DUMP/RESTORE
        if let Some(b64) = raw.get("$dump_b64").and_then(Value::as_str) {
            base64_decode(b64)
                .map_err(|e| DbError::Query(format!("{ctx} $dump_b64 不合法: {e}")))?;
            out.push(ExportedKey {
                key,
                ttl,
                value: ExportedValue::Dump {
                    type_name: kind.clone(),
                    dump_b64: b64.to_string(),
                },
            });
            continue;
        }
        let value = match kind.as_str() {
            "string" => ExportedValue::String(json_str(raw, &ctx)?),
            "hash" => ExportedValue::Hash(json_pairs(raw, &ctx)?),
            "list" => ExportedValue::List(json_str_array(raw, &ctx)?),
            "set" => ExportedValue::Set(json_str_array(raw, &ctx)?),
            "zset" => {
                let arr = raw
                    .as_array()
                    .ok_or_else(|| DbError::Query(format!("{ctx} zset value 必须是数组")))?;
                let mut pairs = Vec::with_capacity(arr.len());
                for entry in arr {
                    // 接受 {member,score} 或 [member, score]
                    let (member, score) = match entry {
                        Value::Object(m) => (
                            m.get("member").map(|v| json_str(v, &ctx)).transpose()?,
                            m.get("score").and_then(Value::as_f64),
                        ),
                        Value::Array(a) if a.len() == 2 => {
                            (Some(json_str(&a[0], &ctx)?), a[1].as_f64())
                        }
                        _ => (None, None),
                    };
                    match (member, score) {
                        (Some(member), Some(score)) if score.is_finite() => {
                            pairs.push((member, score))
                        }
                        _ => {
                            return Err(DbError::Query(format!(
                                "{ctx} zset 项必须是 {{member,score}} 且 score 为有限数"
                            )))
                        }
                    }
                }
                ExportedValue::ZSet(pairs)
            }
            "stream" => {
                let arr = raw
                    .as_array()
                    .ok_or_else(|| DbError::Query(format!("{ctx} stream value 必须是数组")))?;
                let mut entries = Vec::with_capacity(arr.len());
                for entry in arr {
                    let e = entry
                        .as_object()
                        .ok_or_else(|| DbError::Query(format!("{ctx} stream 项必须是对象")))?;
                    let id = e
                        .get("id")
                        .map(|v| json_str(v, &ctx))
                        .transpose()?
                        .filter(|id| !id.is_empty())
                        .ok_or_else(|| DbError::Query(format!("{ctx} stream 项缺少非空 id")))?;
                    let fields = e
                        .get("fields")
                        .map(|v| json_pairs(v, &ctx))
                        .transpose()?
                        .filter(|f| !f.is_empty())
                        .ok_or_else(|| {
                            DbError::Query(format!("{ctx} stream 项 fields 不能为空"))
                        })?;
                    entries.push((id, fields));
                }
                ExportedValue::Stream(entries)
            }
            other => {
                // 未知/模块类型：value 须为 {"$dump_b64": "..."}（DUMP 导出形状）
                match raw.get("$dump_b64").and_then(Value::as_str) {
                    Some(b64) => {
                        base64_decode(b64).map_err(|e| {
                            DbError::Query(format!("{ctx} $dump_b64 不合法: {e}"))
                        })?;
                        ExportedValue::Dump {
                            type_name: other.to_string(),
                            dump_b64: b64.to_string(),
                        }
                    }
                    None => {
                        return Err(DbError::Query(format!(
                            "{ctx} type 不支持: {other}（仅 string/hash/list/set/zset/stream，或带 $dump_b64 的模块类型）"
                        )))
                    }
                }
            }
        };
        out.push(ExportedKey { key, ttl, value });
    }
    Ok(out)
}


pub(crate) const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(B64[(b[0] >> 2) as usize] as char);
        out.push(B64[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[(b[2] & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_decode(s: &str) -> std::result::Result<Vec<u8>, String> {
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.len() % 4 != 0 {
        return Err("长度不是 4 的倍数".into());
    }
    let val = |b: u8| -> std::result::Result<u8, String> {
        B64.iter()
            .position(|&c| c == b)
            .map(|i| i as u8)
            .ok_or_else(|| format!("非法字符 {}", b as char))
    };
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for chunk in clean.chunks(4) {
        let pad = chunk.iter().filter(|&&b| b == b'=').count();
        if pad > 2 {
            return Err("填充过多".into());
        }
        let v = [
            val(chunk[0])?,
            val(chunk[1])?,
            if pad >= 2 { 0 } else { val(chunk[2])? },
            if pad >= 1 { 0 } else { val(chunk[3])? },
        ];
        out.push((v[0] << 2) | (v[1] >> 4));
        if pad < 2 {
            out.push(((v[1] & 15) << 4) | (v[2] >> 2));
        }
        if pad < 1 {
            out.push(((v[2] & 3) << 6) | v[3]);
        }
    }
    Ok(out)
}

/// XRANGE 回复 → `(id, [(字段, 值)])` 列表（纯函数）。
/// 回复形状：`[[id, [f1, v1, f2, v2, ...]], ...]`；非 UTF-8 字节真实 Err。
pub fn parse_stream_entries(reply: &RedisValue) -> Result<Vec<(String, Vec<(String, String)>)>> {
    fn as_text(v: &RedisValue) -> Result<String> {
        match v {
            RedisValue::BulkString(bytes) => String::from_utf8(bytes.clone())
                .map_err(|_| DbError::Query("stream 内容含非 UTF-8 字节".to_string())),
            RedisValue::SimpleString(s) => Ok(s.clone()),
            other => Err(DbError::Query(format!("stream 回复形状异常: {other:?}"))),
        }
    }
    let items = match reply {
        RedisValue::Array(items) => items,
        RedisValue::Nil => return Ok(Vec::new()),
        other => return Err(DbError::Query(format!("XRANGE 回复形状异常: {other:?}"))),
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let pair = match item {
            RedisValue::Array(pair) if pair.len() == 2 => pair,
            other => return Err(DbError::Query(format!("stream 条目形状异常: {other:?}"))),
        };
        let id = as_text(&pair[0])?;
        let flat = match &pair[1] {
            RedisValue::Array(flat) => flat,
            other => return Err(DbError::Query(format!("stream 字段形状异常: {other:?}"))),
        };
        if flat.len() % 2 != 0 {
            return Err(DbError::Query("stream 字段个数为奇数".to_string()));
        }
        let mut fields = Vec::with_capacity(flat.len() / 2);
        for chunk in flat.chunks_exact(2) {
            fields.push((as_text(&chunk[0])?, as_text(&chunk[1])?));
        }
        out.push((id, fields));
    }
    Ok(out)
}

