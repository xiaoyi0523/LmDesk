//! 大 key 分析：SCAN 分批 + pipeline 批量取 TYPE/TTL/MEMORY USAGE/长度。
//! 一次只扫一批（COUNT 上限 500），前端循环调用、随时可取消，
//! 不用 KEYS、不阻塞 Redis；MEMORY USAGE 取不到（命令被禁用等）
//! 时 memory 为 null，如实标注不填假数。

use super::*;

/// 单批返回的键元信息。
#[derive(Debug, Clone)]
pub(crate) struct BigKeyItem {
    pub key: String,
    pub kind: String,
    pub memory: Option<i64>,
    pub length: Option<i64>,
    pub ttl: i64,
}

pub(crate) fn length_cmd(kind: &str) -> Option<&'static str> {
    match kind {
        "string" => Some("STRLEN"),
        "hash" => Some("HLEN"),
        "list" => Some("LLEN"),
        "set" => Some("SCARD"),
        "zset" => Some("ZCARD"),
        "stream" => Some("XLEN"),
        _ => None,
    }
}

pub(crate) fn value_as_string(v: &RedisValue) -> Option<String> {
    match v {
        RedisValue::BulkString(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        RedisValue::SimpleString(s) => Some(s.clone()),
        _ => None,
    }
}

pub(crate) fn value_as_i64(v: &RedisValue) -> Option<i64> {
    match v {
        RedisValue::Int(n) => Some(*n),
        RedisValue::BulkString(bytes) => String::from_utf8_lossy(bytes).trim().parse().ok(),
        _ => None,
    }
}

/// 按内存降序（未知内存排最后），同内存按 key 名稳定排序。
pub(crate) fn sort_big_keys(items: &mut [BigKeyItem]) {
    items.sort_by(|a, b| {
        b.memory
            .unwrap_or(-1)
            .cmp(&a.memory.unwrap_or(-1))
            .then_with(|| a.key.cmp(&b.key))
    });
}

/// 逐键取元信息：TYPE 失败/键消失返回 None；MEMORY USAGE 取不到
/// （命令被禁用等）memory 为 None，如实标注不填假数。
async fn fetch_big_key_item(conn: &mut RedisConn, key: &str) -> Option<BigKeyItem> {
    let kind: String = redis::cmd("TYPE")
        .arg(key)
        .query_async(conn)
        .await
        .unwrap_or_else(|_| "none".into());
    if kind == "none" {
        return None;
    }
    let ttl: i64 = redis::cmd("TTL")
        .arg(key)
        .query_async(conn)
        .await
        .unwrap_or(-2);
    let memory: Option<i64> = redis::cmd("MEMORY")
        .arg("USAGE")
        .arg(key)
        .query_async(conn)
        .await
        .ok();
    let length: Option<i64> = match length_cmd(&kind) {
        Some(cmd) => redis::cmd(cmd).arg(key).query_async(conn).await.ok(),
        None => None,
    };
    Some(BigKeyItem { key: key.to_string(), kind, memory, length, ttl })
}

impl RedisDriver {
    /// 扫一批键并取元信息。返回 {cursor, scanned, total, items}，
    /// cursor 为 0 表示扫完；total 为 DBSIZE（进度分母，模式匹配时为近似）。
    pub async fn big_keys_chunk(
        &self,
        p: &ConnectionParams,
        pattern: &str,
        cursor: u64,
        count: usize,
    ) -> Result<Value> {
        let count = count.clamp(10, 500);
        let pattern = if pattern.trim().is_empty() { "*" } else { pattern.trim() };
        let mut conn = connect(p).await?;
        let total: i64 = redis::cmd("DBSIZE")
            .query_async(&mut conn)
            .await
            .unwrap_or(-1);
        let (next, batch): (u64, Vec<String>) = redis::cmd("SCAN")
            .arg(cursor)
            .arg("MATCH")
            .arg(pattern)
            .arg("COUNT")
            .arg(count)
            .query_async(&mut conn)
            .await
            .map_err(query_err)?;
        let scanned = batch.len();
        if batch.is_empty() {
            return Ok(json!({"cursor": next, "scanned": 0, "total": total, "items": []}));
        }

        // 集群 pipeline 跨槽会失败，逐个发；单机/哨兵走 pipeline 一次往返
        let is_cluster = matches!(conn, RedisConn::Cluster(_));
        let mut items: Vec<BigKeyItem> = Vec::with_capacity(batch.len());
        if is_cluster {
            for key in &batch {
                if let Some(item) = fetch_big_key_item(&mut conn, key).await {
                    items.push(item);
                }
            }
        } else {
            let mut pipe = redis::pipe();
            for key in &batch {
                pipe.cmd("TYPE").arg(key);
                pipe.cmd("TTL").arg(key);
                pipe.cmd("MEMORY").arg("USAGE").arg(key);
            }
            // pipeline 任一回复为错误（如 MEMORY 被禁用）整批 Err：
            // 回退逐键取，单键失败只降级该键，不拖垮整批
            let values: Vec<RedisValue> = match pipe.query_async(&mut conn).await {
                Ok(values) => values,
                Err(_) => {
                    for key in &batch {
                        if let Some(item) = fetch_big_key_item(&mut conn, key).await {
                            items.push(item);
                        }
                    }
                    sort_big_keys(&mut items);
                    return Ok(json!({
                        "cursor": next,
                        "scanned": scanned,
                        "total": total,
                        "items": items.iter().map(|it| json!({
                            "key": it.key, "type": it.kind, "memory": it.memory,
                            "length": it.length, "ttl": it.ttl,
                        })).collect::<Vec<_>>(),
                    }));
                }
            };
            for (i, key) in batch.iter().enumerate() {
                let kind = values
                    .get(i * 3)
                    .and_then(value_as_string)
                    .unwrap_or_else(|| "none".into());
                if kind == "none" {
                    continue; // 扫描间隙被删/过期，不展示僵尸键
                }
                let ttl = values.get(i * 3 + 1).and_then(value_as_i64).unwrap_or(-2);
                let memory = values.get(i * 3 + 2).and_then(value_as_i64);
                items.push(BigKeyItem { key: key.clone(), kind, memory, length: None, ttl });
            }
            // 长度命令依赖类型，第二轮 pipeline 只对已知类型发
            let mut pipe = redis::pipe();
            let mut slots: Vec<usize> = Vec::new();
            for (i, item) in items.iter().enumerate() {
                if let Some(cmd) = length_cmd(&item.kind) {
                    pipe.cmd(cmd).arg(&item.key);
                    slots.push(i);
                }
            }
            if !slots.is_empty() {
                if let Ok(values) = pipe.query_async::<Vec<RedisValue>>(&mut conn).await {
                    for (j, &i) in slots.iter().enumerate() {
                        items[i].length = values.get(j).and_then(value_as_i64);
                    }
                }
            }
        }
        sort_big_keys(&mut items);
        Ok(json!({
            "cursor": next,
            "scanned": scanned,
            "total": total,
            "items": items.iter().map(|it| json!({
                "key": it.key, "type": it.kind, "memory": it.memory,
                "length": it.length, "ttl": it.ttl,
            })).collect::<Vec<_>>(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(key: &str, memory: Option<i64>) -> BigKeyItem {
        BigKeyItem { key: key.into(), kind: "string".into(), memory, length: None, ttl: -1 }
    }

    #[test]
    fn sort_desc_unknown_last() {
        let mut items = vec![
            item("small", Some(100)),
            item("unknown", None),
            item("big", Some(9999)),
            item("mid", Some(500)),
        ];
        sort_big_keys(&mut items);
        let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, ["big", "mid", "small", "unknown"]);
    }

    #[test]
    fn length_cmd_by_type() {
        assert_eq!(length_cmd("hash"), Some("HLEN"));
        assert_eq!(length_cmd("stream"), Some("XLEN"));
        assert_eq!(length_cmd("ReJSON-RL"), None);
    }

    #[test]
    fn value_parsing() {
        assert_eq!(value_as_i64(&RedisValue::Int(42)), Some(42));
        assert_eq!(value_as_i64(&RedisValue::Nil), None);
        assert_eq!(
            value_as_string(&RedisValue::BulkString(b"hash".to_vec())),
            Some("hash".into())
        );
    }
}
