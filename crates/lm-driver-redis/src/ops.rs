use super::*;

/// 全量扫描匹配键。集群模式 SCAN 经集群连接只落单个节点会漏键，
/// 故按 CLUSTER NODES 的主节点逐个直连扫描后合并；单机/哨兵走
/// 既有连接。`cap` 为收集上限（达到即停，调用方决定是否报错）。
pub(crate) async fn scan_all_keys(p: &ConnectionParams, pattern: &str, cap: usize) -> Result<Vec<String>> {
    async fn scan_conn<C: redis::aio::ConnectionLike>(
        conn: &mut C,
        pattern: &str,
        cap: usize,
        keys: &mut Vec<String>,
    ) -> Result<()> {
        let mut cursor = 0u64;
        loop {
            let (next, batch): (u64, Vec<String>) = redis::cmd("SCAN")
                .arg(cursor)
                .arg("MATCH")
                .arg(pattern)
                .arg("COUNT")
                .arg(500)
                .query_async(conn)
                .await
                .map_err(query_err)?;
            keys.extend(batch);
            cursor = next;
            if cursor == 0 || keys.len() >= cap {
                return Ok(());
            }
        }
    }
    let mut keys = Vec::new();
    if redis_mode(p)? != RedisMode::Cluster {
        let mut conn = connect(p).await?;
        scan_conn(&mut conn, pattern, cap, &mut keys).await?;
        return Ok(keys);
    }
    for (host, port) in cluster_masters(p).await? {
        let mut node_conn = cluster_node_conn(p, &host, port).await?;
        scan_conn(&mut node_conn, pattern, cap, &mut keys).await?;
        if keys.len() >= cap {
            break;
        }
    }
    Ok(keys)
}

/// 集群主节点列表（CLUSTER NODES 解析，跳过 fail/disconnected）。
pub(crate) async fn cluster_masters(p: &ConnectionParams) -> Result<Vec<(String, u16)>> {
    let mut conn = connect(p).await?;
    let nodes_text: String = redis::cmd("CLUSTER")
        .arg("NODES")
        .query_async(&mut conn)
        .await
        .map_err(query_err)?;
    let mut masters = Vec::new();
    for line in nodes_text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 3 || !fields[2].split(',').any(|f| f == "master") {
            continue;
        }
        if fields[2].contains("fail") || fields[2].contains("disconnected") {
            continue;
        }
        let addr = fields[1].split('@').next().unwrap_or_default();
        if let Some((host, port)) = addr.rsplit_once(':') {
            if let Ok(port) = port.parse::<u16>() {
                masters.push((host.to_string(), port));
            }
        }
    }
    if masters.is_empty() {
        return Err(DbError::Connection("Redis 集群无可用主节点（CLUSTER NODES 为空）".into()));
    }
    Ok(masters)
}

/// 直连某个集群主节点（SCAN/DBSIZE 等单节点命令用）。
pub(crate) async fn cluster_node_conn(
    p: &ConnectionParams,
    host: &str,
    port: u16,
) -> Result<redis::aio::MultiplexedConnection> {
    let certs = tls_certificates(p)?;
    let config = redis::AsyncConnectionConfig::new()
        .set_connection_timeout(timeout_of(p))
        .set_response_timeout(timeout_of(p));
    let url = node_url(p, host, port, p.username.as_deref(), p.password.as_deref(), Some(0), true);
    let client = match &certs {
        Some(certs) => redis::Client::build_with_tls(url.as_str(), certs.clone()),
        None => redis::Client::open(url.as_str()),
    }
    .map_err(|e| DbError::Connection(format!("解析 Redis 集群节点 URL 失败: {e}")))?;
    client
        .get_multiplexed_async_connection_with_config(&config)
        .await
        .map_err(|e| DbError::Connection(format!("连接 Redis 集群节点 {host}:{port} 失败: {e}")))
}

impl RedisDriver {
/// SCAN 一批键：返回 `(下一游标, 本批键)`，游标为 0 表示扫完。
pub async fn scan_keys(
&self,
p: &ConnectionParams,
pattern: &str,
cursor: u64,
count: usize,
) -> Result<(u64, Vec<String>)> {
if redis_mode(p)? == RedisMode::Cluster {
// B15: 集群全扫排序后按 offset 游标续取；cursor=offset，下一页为 end，扫完返回 0
let mut keys = scan_all_keys(p, pattern, MAX_SCAN_KEYS).await?;
keys.sort();
keys.dedup();
let start = (cursor as usize).min(keys.len());
let end = (start + count.max(1)).min(keys.len());
let batch = keys[start..end].to_vec();
let next = if end >= keys.len() { 0 } else { end as u64 };
return Ok((next, batch));
}
let mut conn = connect(p).await?;
redis::cmd("SCAN")
.arg(cursor)
.arg("MATCH")
.arg(pattern)
.arg("COUNT")
.arg(count.max(1))
.query_async(&mut conn)
.await
.map_err(query_err)
}

/// 键类型：string / hash / list / set / zset / stream / none（不存在）。
pub async fn key_type(&self, p: &ConnectionParams, key: &str) -> Result<String> {
let mut conn = connect(p).await?;
let t: String = redis::cmd("TYPE")
.arg(key)
.query_async(&mut conn)
.await
.map_err(query_err)?;
Ok(t)
}

pub async fn get_string(&self, p: &ConnectionParams, key: &str) -> Result<Option<String>> {
let mut conn = connect(p).await?;
conn.get(key).await.map_err(query_err)
}

pub async fn set_string(&self, p: &ConnectionParams, key: &str, value: &str) -> Result<()> {
let mut conn = connect(p).await?;
let _: () = conn.set(key, value).await.map_err(query_err)?;
Ok(())
}

/// 按格式查看 string 值（或 hash 字段，`field` 非空时 HGET）：
/// `format` 为 None/空/"auto" 时自动探测。返回
/// `{key, field, type, format, detected, size, value, text}`，
/// value 为可编辑 JSON 树，text 为展示文本（XML 还原文本/binary hexdump）。
pub async fn get_value_formatted(
&self,
p: &ConnectionParams,
key: &str,
field: Option<&str>,
format: Option<&str>,
) -> Result<Value> {
if key.is_empty() {
return Err(DbError::Query("key 不能为空".to_string()));
}
let mut conn = connect(p).await?;
let kind: String = redis::cmd("TYPE").arg(key).query_async(&mut conn).await.map_err(query_err)?;
if kind == "none" {
return Err(DbError::Query(format!("键 {key} 不存在")));
}
let bytes: Option<Vec<u8>> = match field.filter(|f| !f.is_empty()) {
Some(field) => {
if kind != "hash" {
return Err(DbError::Query(format!("键 {key} 类型为 {kind}，只有 hash 可按字段查看")));
}
redis::cmd("HGET").arg(key).arg(field).query_async(&mut conn).await.map_err(query_err)?
}
None => {
if kind != "string" {
return Err(DbError::Query(format!(
"键 {key} 类型为 {kind}，格式查看仅支持 string（hash 请传 field）"
)));
}
redis::cmd("GET").arg(key).query_async(&mut conn).await.map_err(query_err)?
}
};
let bytes = bytes.ok_or_else(|| DbError::Query(format!("键 {key} 不存在")))?;
let detected = format::detect_format(&bytes);
let requested = match format.map(str::trim).filter(|f| !f.is_empty() && *f != "auto") {
Some(raw) => Some(format::ValueFormat::parse(raw)?),
None => None,
};
let decoded = format::decode_value(&bytes, requested)?;
Ok(json!({
"key": key,
"field": field.filter(|f| !f.is_empty()),
"type": kind,
"format": decoded.format.as_str(),
"detected": detected.as_str(),
"size": bytes.len(),
"value": decoded.value,
"text": decoded.text,
}))
}

/// 按格式编辑写回 string 值（或 hash 字段）：`value` 为
/// [`Self::get_value_formatted`] 返回的 JSON 树（text/xml/binary 也可传字符串）。
/// string 写回用 SET 并保留原 TTL（KEEPTTL，老版本不支持时回退普通 SET 后恢复 TTL）。
pub async fn set_value_formatted(
&self,
p: &ConnectionParams,
key: &str,
field: Option<&str>,
format: &str,
value: &Value,
) -> Result<Value> {
if key.is_empty() {
return Err(DbError::Query("key 不能为空".to_string()));
}
let format = format::ValueFormat::parse(format)?;
let bytes = format::encode_value(format, value)?;
let mut conn = connect(p).await?;
match field.filter(|f| !f.is_empty()) {
Some(field) => {
let _: usize = redis::cmd("HSET").arg(key).arg(field).arg(bytes.as_slice())
.query_async(&mut conn).await.map_err(query_err)?;
}
None => {
let ttl: i64 = redis::cmd("TTL").arg(key).query_async(&mut conn).await.map_err(query_err)?;
let kept: std::result::Result<String, _> = redis::cmd("SET")
.arg(key).arg(bytes.as_slice()).arg("KEEPTTL")
.query_async(&mut conn).await;
if kept.is_err() {
let _: String = redis::cmd("SET").arg(key).arg(bytes.as_slice())
.query_async(&mut conn).await.map_err(query_err)?;
if ttl > 0 {
let _: i64 = redis::cmd("EXPIRE").arg(key).arg(ttl)
.query_async(&mut conn).await.map_err(query_err)?;
}
}
}
}
Ok(json!({ "key": key, "format": format.as_str(), "size": bytes.len() }))
}

/// HGETALL，按字段名排序返回（保证展示稳定）。
pub async fn hash_get_all(
&self,
p: &ConnectionParams,
key: &str,
) -> Result<Vec<(String, String)>> {
let mut conn = connect(p).await?;
let map: HashMap<String, String> = conn.hgetall(key).await.map_err(query_err)?;
let mut pairs: Vec<_> = map.into_iter().collect();
pairs.sort_by(|a, b| a.0.cmp(&b.0));
Ok(pairs)
}

pub async fn list_range(
&self,
p: &ConnectionParams,
key: &str,
start: i64,
stop: i64,
) -> Result<Vec<String>> {
let mut conn = connect(p).await?;
conn.lrange(key, start as isize, stop as isize)
.await
.map_err(query_err)
}

/// SMEMBERS，排序返回。
pub async fn set_members(&self, p: &ConnectionParams, key: &str) -> Result<Vec<String>> {
let mut conn = connect(p).await?;
let mut members: Vec<String> = conn.smembers(key).await.map_err(query_err)?;
members.sort();
Ok(members)
}

/// ZRANGE WITHSCORES：`(成员, 分数)` 列表。
pub async fn zset_range(
&self,
p: &ConnectionParams,
key: &str,
start: i64,
stop: i64,
) -> Result<Vec<(String, f64)>> {
let mut conn = connect(p).await?;
conn.zrange_withscores(key, start as isize, stop as isize)
.await
.map_err(query_err)
}

/// TTL 秒数：-2 键不存在，-1 永不过期。
pub async fn ttl(&self, p: &ConnectionParams, key: &str) -> Result<i64> {
let mut conn = connect(p).await?;
redis::cmd("TTL")
.arg(key)
.query_async(&mut conn)
.await
.map_err(query_err)
}

/// 删除一个或多个键，返回实际删除数。
pub async fn delete(&self, p: &ConnectionParams, keys: &[&str]) -> Result<usize> {
if keys.is_empty() {
return Ok(0);
}
let mut conn = connect(p).await?;
conn.del(keys).await.map_err(query_err)
}

pub async fn rename(&self, p: &ConnectionParams, key: &str, new_key: &str) -> Result<()> {
let mut conn = connect(p).await?;
let _: () = conn.rename(key, new_key).await.map_err(query_err)?;
Ok(())
}

/// XRANGE key - + [COUNT count]：按 id 升序取 stream 条目。
/// `count=0` 表示不限制（取全部）；键不存在返回空列表。
pub async fn stream_range(
&self,
p: &ConnectionParams,
key: &str,
count: usize,
) -> Result<Vec<(String, Vec<(String, String)>)>> {
if key.is_empty() {
return Err(DbError::Query("stream key 不能为空".to_string()));
}
let mut conn = connect(p).await?;
Self::stream_range_conn(&mut conn, key, count).await
}

async fn stream_range_conn(
conn: &mut RedisConn,
key: &str,
count: usize,
) -> Result<Vec<(String, Vec<(String, String)>)>> {
let mut cmd = redis::cmd("XRANGE");
cmd.arg(key).arg("-").arg("+");
if count > 0 {
cmd.arg("COUNT").arg(count);
}
let reply: RedisValue = cmd.query_async(conn).await.map_err(query_err)?;
parse_stream_entries(&reply)
}


/// 未知/模块类型兜底查看：TYPE + OBJECT ENCODING + MEMORY USAGE + TTL +
/// DEBUG OBJECT（被禁用时如实记错误）+ DUMP（≤1MB 时带 base64，可 RESTORE 还原）
/// + 按已知模块类型尝试安全只读命令（JSON.GET / TS.INFO / BF.INFO 等）。
/// 返回 JSON 对象供前端渲染；JSON 类型可编辑（[`Self::set_json_value`]）。
pub async fn inspect_unknown(&self, p: &ConnectionParams, key: &str) -> Result<Value> {
    if key.is_empty() {
        return Err(DbError::Query("key 不能为空".to_string()));
    }
    let mut conn = connect(p).await?;
    let kind: String = redis::cmd("TYPE").arg(key).query_async(&mut conn).await.map_err(query_err)?;
    if kind == "none" {
        return Err(DbError::Query(format!("键 {key} 不存在")));
    }
    let encoding: Option<String> = redis::cmd("OBJECT").arg("ENCODING").arg(key)
        .query_async(&mut conn).await.ok();
    let memory: Option<i64> = redis::cmd("MEMORY").arg("USAGE").arg(key)
        .query_async(&mut conn).await.ok();
    let ttl: i64 = redis::cmd("TTL").arg(key).query_async(&mut conn).await.map_err(query_err)?;
    let (debug_object, debug_error) = match redis::cmd("DEBUG").arg("OBJECT").arg(key)
        .query_async::<String>(&mut conn).await
    {
        Ok(v) => (Value::String(v), Value::Null),
        Err(e) => (Value::Null, Value::String(e.to_string())),
    };
    let dump: Option<Vec<u8>> = redis::cmd("DUMP").arg(key).query_async(&mut conn).await.ok();
    let (dump_size, dump_b64) = match &dump {
        Some(bytes) if bytes.len() <= 1024 * 1024 => {
            (json!(bytes.len()), Value::String(base64_encode(bytes)))
        }
        Some(bytes) => (json!(bytes.len()), Value::Null),
        None => (Value::Null, Value::Null),
    };
    // 已知模块类型的安全只读预览（失败如实记 preview_error，不假装）
    let lower = kind.to_lowercase();
    let preview_cmd: Option<Vec<&str>> = if lower.contains("json") {
        Some(vec!["JSON.GET", key, "$"])
    } else if lower.contains("timeseries") || lower.contains("tsdb") {
        Some(vec!["TS.INFO", key])
    } else if lower.contains("bloom") || lower.starts_with("bf") {
        Some(vec!["BF.INFO", key])
    } else if lower.contains("cuckoo") || lower.starts_with("cf") {
        Some(vec!["CF.INFO", key])
    } else if lower.contains("cms") || lower.contains("count-min") {
        Some(vec!["CMS.INFO", key])
    } else if lower.contains("tdigest") {
        Some(vec!["TDIGEST.INFO", key])
    } else if lower.contains("topk") {
        Some(vec!["TOPK.INFO", key])
    } else if lower.contains("vectorset") {
        Some(vec!["VCARD", key])
    } else {
        None
    };
    let (preview, preview_error) = match preview_cmd {
        Some(args) => {
            let mut cmd = redis::cmd(args[0]);
            for a in &args[1..] {
                cmd.arg(a);
            }
            match cmd.query_async::<RedisValue>(&mut conn).await {
                Ok(v) => (redis_value_to_json(&v), Value::Null),
                Err(e) => (Value::Null, Value::String(e.to_string())),
            }
        }
        None => (Value::Null, Value::Null),
    };
    let editable = lower.contains("json");
    Ok(json!({
        "key": key,
        "type": kind,
        "encoding": encoding,
        "memory_usage": memory,
        "ttl": ttl,
        "debug_object": debug_object,
        "debug_error": debug_error,
        "dump_size": dump_size,
        "dump_b64": dump_b64,
        "preview": preview,
        "preview_error": preview_error,
        "editable": editable,
        "edit_hint": if editable {
            "JSON 类型可编辑：保存走 JSON.SET key $ <json>"
        } else {
            "该模块类型无通用编辑命令；可改 TTL/重命名/删除，或导出 DUMP 后 RESTORE 还原"
        },
    }))
}

/// JSON 类型编辑：校验 JSON 合法后 JSON.SET key $ value。
pub async fn set_json_value(&self, p: &ConnectionParams, key: &str, json_text: &str) -> Result<()> {
    if key.is_empty() {
        return Err(DbError::Query("key 不能为空".to_string()));
    }
    let _: Value = serde_json::from_str(json_text)
        .map_err(|e| DbError::Query(format!("JSON 不合法: {e}")))?;
    let mut conn = connect(p).await?;
    let _: String = redis::cmd("JSON.SET").arg(key).arg("$").arg(json_text)
        .query_async(&mut conn).await.map_err(query_err)?;
    Ok(())
}

/// 导出匹配 `pattern`（空按 `*`）的全部键为 JSON `[{key,type,ttl,value}]`。
/// SCAN 分页扫键（去重、按 key 排序保证导出稳定），逐键取 type/ttl/值；
/// 覆盖 string/hash/list/set/zset/stream，未知/模块类型用 DUMP 序列化导出（导入 RESTORE 还原）。扫描中途过期消失的键跳过；
/// 匹配键数超过上限（100000）真实 Err，不静默截断。
/// string 值导出：UTF-8 文本走 String 形状；二进制值（序列化对象等）
/// 不能塞进 JSON 字符串，改走 DUMP 字节导出、导入时 RESTORE 还原，
/// 避免一个二进制键让整批导出失败。
async fn export_string_value(conn: &mut RedisConn, key: &str) -> Result<Option<ExportedValue>> {
    let bytes: Option<Vec<u8>> = conn.get(key).await.map_err(query_err)?;
    match bytes {
        None => Ok(None),
        Some(bytes) => match String::from_utf8(bytes) {
            Ok(v) => Ok(Some(ExportedValue::String(v))),
            Err(_) => {
                let dump: Option<Vec<u8>> = redis::cmd("DUMP")
                    .arg(key)
                    .query_async(conn)
                    .await
                    .map_err(query_err)?;
                Ok(dump.map(|bytes| ExportedValue::Dump {
                    type_name: "string".to_string(),
                    dump_b64: base64_encode(&bytes),
                }))
            }
        },
    }
}

pub async fn export_keys(&self, p: &ConnectionParams, pattern: &str) -> Result<String> {
let pattern = if pattern.trim().is_empty() { "*" } else { pattern };
let mut conn = connect(p).await?;
let mut keys = scan_all_keys(p, pattern, MAX_SCAN_KEYS + 1).await?;
if keys.len() > MAX_SCAN_KEYS {
return Err(DbError::Query(format!(
"匹配键数超过导出上限 {MAX_SCAN_KEYS}，请缩小 pattern"
)));
}
keys.sort();
keys.dedup();

let mut exported = Vec::with_capacity(keys.len());
for key in keys {
let kind: String = redis::cmd("TYPE")
.arg(&key)
.query_async(&mut conn)
.await
.map_err(query_err)?;
if kind == "none" {
continue; // 扫描后已过期/被删
}
let ttl: i64 = redis::cmd("TTL")
.arg(&key)
.query_async(&mut conn)
.await
.map_err(query_err)?;
let value = match kind.as_str() {
"string" => match Self::export_string_value(&mut conn, &key).await? {
Some(v) => v,
None => continue,
},
"hash" => {
let map: HashMap<String, String> =
conn.hgetall(&key).await.map_err(query_err)?;
let mut pairs: Vec<_> = map.into_iter().collect();
pairs.sort_by(|a, b| a.0.cmp(&b.0));
if pairs.is_empty() { continue; }
ExportedValue::Hash(pairs)
}
"list" => {
let items: Vec<String> =
conn.lrange(&key, 0, -1).await.map_err(query_err)?;
if items.is_empty() { continue; }
ExportedValue::List(items)
}
"set" => {
let mut members: Vec<String> =
conn.smembers(&key).await.map_err(query_err)?;
members.sort();
if members.is_empty() { continue; }
ExportedValue::Set(members)
}
"zset" => {
let pairs: Vec<(String, f64)> = conn
.zrange_withscores(&key, 0, -1)
.await
.map_err(query_err)?;
if pairs.is_empty() { continue; }
ExportedValue::ZSet(pairs)
}
"stream" => {
let entries = Self::stream_range_conn(&mut conn, &key, 0).await?;
if entries.is_empty() { continue; }
ExportedValue::Stream(entries)
}
other => {
let dump: Option<Vec<u8>> = redis::cmd("DUMP").arg(&key)
.query_async(&mut conn).await.map_err(query_err)?;
match dump {
Some(bytes) => ExportedValue::Dump {
type_name: other.to_string(),
dump_b64: base64_encode(&bytes),
},
None => continue,
}
}
};
exported.push(ExportedKey { key, ttl, value });
}
exported_keys_to_json(&exported)
}

/// 导入 [`export_keys`] 产出的 JSON，按 type 写回并返回导入键数。
/// 覆盖语义：每键先 DEL 再写（同名异类型/残留字段一并清掉）；
/// `ttl > 0` 时 EXPIRE 设过期，ttl<=0 不设。stream 用 XADD 指定原 id
/// （id 须递增且大于现有最大 id，否则 Redis 报错原样返回）。
/// 非原子：中途出错时已写键不回滚，Err 中带出错键名。
pub async fn import_keys(&self, p: &ConnectionParams, json: &str) -> Result<usize> {
let entries = parse_exported_keys(json)?;
let mut conn = connect(p).await?;
let mut imported = 0usize;
for entry in &entries {
Self::import_one(&mut conn, entry)
.await
.map_err(|e| DbError::Query(format!("导入键 {} 失败: {e}", entry.key)))?;
imported += 1;
}
Ok(imported)
}

async fn import_one(conn: &mut RedisConn, entry: &ExportedKey) -> Result<()> {
let key = &entry.key;
if let ExportedValue::Dump { dump_b64, .. } = &entry.value {
let bytes = base64_decode(dump_b64)
.map_err(|e| DbError::Query(format!("$dump_b64 不合法: {e}")))?;
let ttl_ms = if entry.ttl > 0 { entry.ttl * 1000 } else { 0 };
let _: String = redis::cmd("RESTORE").arg(key).arg(ttl_ms).arg(bytes).arg("REPLACE")
.query_async(conn).await.map_err(query_err)?;
return Ok(());
}
let _: usize = conn.del(key).await.map_err(query_err)?;
match &entry.value {
ExportedValue::String(v) => {
let _: () = conn.set(key, v).await.map_err(query_err)?;
}
ExportedValue::Hash(pairs) => {
if !pairs.is_empty() {
let mut cmd = redis::cmd("HSET");
cmd.arg(key);
for (f, v) in pairs {
cmd.arg(f).arg(v);
}
let _: usize = cmd.query_async(conn).await.map_err(query_err)?;
}
}
ExportedValue::List(items) => {
if !items.is_empty() {
let _: usize = conn.rpush(key, items).await.map_err(query_err)?;
}
}
ExportedValue::Set(members) => {
if !members.is_empty() {
let _: usize = conn.sadd(key, members).await.map_err(query_err)?;
}
}
ExportedValue::ZSet(pairs) => {
if !pairs.is_empty() {
let mut cmd = redis::cmd("ZADD");
cmd.arg(key);
for (member, score) in pairs {
cmd.arg(*score).arg(member);
}
let _: usize = cmd.query_async(conn).await.map_err(query_err)?;
}
}
ExportedValue::Dump { .. } => {} // 已在函数开头 RESTORE 处理
ExportedValue::Stream(entries) => {
for (id, fields) in entries {
let mut cmd = redis::cmd("XADD");
cmd.arg(key).arg(id);
for (f, v) in fields {
cmd.arg(f).arg(v);
}
let _: String = cmd.query_async(conn).await.map_err(query_err)?;
}
}
}
// 空集合写回后键不存在，EXPIRE 无意义；仅键存在时设过期
if entry.ttl > 0 {
let exists: bool = conn.exists(key).await.map_err(query_err)?;
if exists {
let _: bool = conn.expire(key, entry.ttl).await.map_err(query_err)?;
}
}
Ok(())
}
}



impl RedisDriver {
    /// 扫描模式：fast=COUNT 1000 无节流；safe=COUNT 100 + 每批 50ms 节流。
    /// 返回 (下一游标, 本批键, 实际 COUNT)。
    pub async fn scan_keys_mode(
        &self,
        p: &ConnectionParams,
        pattern: &str,
        cursor: u64,
        mode: &str,
    ) -> Result<(u64, Vec<String>, usize)> {
        let (count, throttle_ms) = match mode.trim().to_ascii_lowercase().as_str() {
            "fast" | "快速" => (1000usize, 0u64),
            "safe" | "安全" | "" => (100usize, 50u64),
            other => return Err(DbError::Query(format!("未知扫描模式: {other}（应为 fast/safe）"))),
        };
        if throttle_ms > 0 && cursor != 0 {
            tokio::time::sleep(Duration::from_millis(throttle_ms)).await;
        }
        let (next, batch) = self.scan_keys(p, pattern, cursor, count).await?;
        Ok((next, batch, count))
    }

    /// PING 探活（断开/重连按钮真状态）。
    pub async fn ping(&self, p: &ConnectionParams) -> Result<String> {
        let mut conn = connect(p).await?;
        let pong: String = redis::cmd("PING").query_async(&mut conn).await.map_err(query_err)?;
        Ok(pong)
    }

    /// 键元信息：类型/TTL/内存/编码/长度；失败字段为 null 不假装。
    pub async fn key_meta(&self, p: &ConnectionParams, key: &str) -> Result<Value> {
        let mut conn = connect(p).await?;
        let kind: String = redis::cmd("TYPE").arg(key).query_async(&mut conn).await.map_err(query_err)?;
        if kind == "none" {
            return Ok(json!({"key": key, "exists": false, "type": null, "ttl": -2,
                "memory_usage": null, "encoding": null, "length": null}));
        }
        let ttl: i64 = redis::cmd("TTL").arg(key).query_async(&mut conn).await.map_err(query_err)?;
        let memory: Option<i64> = redis::cmd("MEMORY").arg("USAGE").arg(key)
            .query_async(&mut conn).await.ok();
        let encoding: Option<String> = redis::cmd("OBJECT").arg("ENCODING").arg(key)
            .query_async(&mut conn).await.ok();
        let len_cmd = match kind.as_str() {
            "string" => Some("STRLEN"),
            "hash" => Some("HLEN"),
            "list" => Some("LLEN"),
            "set" => Some("SCARD"),
            "zset" => Some("ZCARD"),
            "stream" => Some("XLEN"),
            _ => None,
        };
        let length: Option<i64> = match len_cmd {
            Some(cmd) => redis::cmd(cmd).arg(key).query_async(&mut conn).await.ok(),
            None => None,
        };
        Ok(json!({"key": key, "exists": true, "type": kind, "ttl": ttl,
            "memory_usage": memory, "encoding": encoding, "length": length}))
    }

    /// 集合分页：hash/set/zset 走 HSCAN/SSCAN/ZSCAN 游标，
    /// list 走 LRANGE offset 分页。返回 {cursor, items:[[k,v]...], total}。
    pub async fn collection_page(
        &self,
        p: &ConnectionParams,
        key: &str,
        cursor: u64,
        count: usize,
        pattern: &str,
    ) -> Result<Value> {
        let mut conn = connect(p).await?;
        let kind: String = redis::cmd("TYPE").arg(key).query_async(&mut conn).await.map_err(query_err)?;
        let count = count.clamp(1, 1000);
        let pattern = if pattern.trim().is_empty() { "*" } else { pattern };
        match kind.as_str() {
            "hash" => {
                let (next, items): (u64, Vec<(String, String)>) = redis::cmd("HSCAN")
                    .arg(key).arg(cursor).arg("MATCH").arg(pattern).arg("COUNT").arg(count)
                    .query_async(&mut conn).await.map_err(query_err)?;
                let total: i64 = redis::cmd("HLEN").arg(key).query_async(&mut conn).await.unwrap_or(-1);
                Ok(json!({"cursor": next, "total": total,
                    "items": items.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()}))
            }
            "set" => {
                let (next, items): (u64, Vec<String>) = redis::cmd("SSCAN")
                    .arg(key).arg(cursor).arg("MATCH").arg(pattern).arg("COUNT").arg(count)
                    .query_async(&mut conn).await.map_err(query_err)?;
                let total: i64 = redis::cmd("SCARD").arg(key).query_async(&mut conn).await.unwrap_or(-1);
                Ok(json!({"cursor": next, "total": total,
                    "items": items.iter().map(|m| json!([m, null])).collect::<Vec<_>>()}))
            }
            "zset" => {
                let (next, items): (u64, Vec<(String, f64)>) = redis::cmd("ZSCAN")
                    .arg(key).arg(cursor).arg("MATCH").arg(pattern).arg("COUNT").arg(count)
                    .query_async(&mut conn).await.map_err(query_err)?;
                let total: i64 = redis::cmd("ZCARD").arg(key).query_async(&mut conn).await.unwrap_or(-1);
                Ok(json!({"cursor": next, "total": total,
                    "items": items.iter().map(|(m, s)| json!([m, s])).collect::<Vec<_>>()}))
            }
            "list" => {
                let start = cursor as i64;
                let stop = start + count as i64 - 1;
                let items: Vec<String> = conn.lrange(key, start as isize, stop as isize)
                    .await.map_err(query_err)?;
                let total: i64 = redis::cmd("LLEN").arg(key).query_async(&mut conn).await.unwrap_or(-1);
                let next = if total >= 0 && stop + 1 >= total { 0 } else { (stop + 1) as u64 };
                Ok(json!({"cursor": next, "total": total,
                    "items": items.iter().enumerate()
                        .map(|(i, v)| json!([start + i as i64, v])).collect::<Vec<_>>()}))
            }
            "none" => Err(DbError::Query(format!("键 {key} 不存在"))),
            other => Err(DbError::Query(format!("类型 {other} 不支持集合分页"))),
        }
    }

    /// 二进制安全读 string：返回 {exists, size, base64, hex, text(可打印时)}。
    pub async fn get_bytes(&self, p: &ConnectionParams, key: &str) -> Result<Value> {
        let mut conn = connect(p).await?;
        let bytes: Option<Vec<u8>> = conn.get(key).await.map_err(query_err)?;
        Ok(match bytes {
            None => json!({"exists": false, "size": 0, "base64": null, "hex": null, "text": null}),
            Some(bytes) => json!({
                "exists": true,
                "size": bytes.len(),
                "base64": base64_encode(&bytes),
                "hex": bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "),
                "text": String::from_utf8(bytes.clone()).ok(),
            }),
        })
    }

    /// 二进制安全写 string（base64 入参，保留 TTL）。
    pub async fn set_bytes(&self, p: &ConnectionParams, key: &str, base64: &str) -> Result<usize> {
        let bytes = base64_decode(base64).map_err(DbError::Query)?;
        let mut conn = connect(p).await?;
        let ttl: i64 = redis::cmd("TTL").arg(key).query_async(&mut conn).await.unwrap_or(-1);
        let _: () = conn.set(key, bytes.as_slice()).await.map_err(query_err)?;
        if ttl > 0 {
            let _: bool = conn.expire(key, ttl).await.map_err(query_err)?;
        }
        Ok(bytes.len())
    }

    /// 导出（pipeline 批量取 type/ttl，进度回调 + 取消）。
    /// on_progress(done, total)；cancel 置位返回已取消错误。
    pub async fn export_keys_progress(
        &self,
        p: &ConnectionParams,
        pattern: &str,
        cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
        on_progress: Option<std::sync::Arc<dyn Fn(u64, u64) + Send + Sync>>,
    ) -> Result<String> {
        let pattern = if pattern.trim().is_empty() { "*" } else { pattern };
        let mut keys = scan_all_keys(p, pattern, MAX_SCAN_KEYS + 1).await?;
        if keys.len() > MAX_SCAN_KEYS {
            return Err(DbError::Query(format!(
                "匹配键数超过导出上限 {MAX_SCAN_KEYS}，请缩小 pattern")));
        }
        keys.sort();
        keys.dedup();
        let total = keys.len() as u64;
        let mut conn = connect(p).await?;
        let mut exported = Vec::with_capacity(keys.len());
        for (idx, chunk) in keys.chunks(100).enumerate() {
            if cancel.as_ref().is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst)) {
                return Err(DbError::Query("导出已取消".into()));
            }
            // 批量 TYPE+TTL：单机/哨兵 pipeline；集群跨槽 CrossSlot，逐键发
            let replies: Vec<RedisValue> = if matches!(conn, RedisConn::Cluster(_)) {
                let mut replies = Vec::with_capacity(chunk.len() * 2);
                for key in chunk {
                    replies.push(redis::cmd("TYPE").arg(key).query_async(&mut conn).await.map_err(query_err)?);
                    replies.push(redis::cmd("TTL").arg(key).query_async(&mut conn).await.map_err(query_err)?);
                }
                replies
            } else {
                let mut pipe = redis::pipe();
                for key in chunk {
                    pipe.cmd("TYPE").arg(key);
                    pipe.cmd("TTL").arg(key);
                }
                pipe.query_async(&mut conn).await.map_err(query_err)?
            };
            for (i, key) in chunk.iter().enumerate() {
                let kind = match replies.get(i * 2) {
                    Some(RedisValue::BulkString(b)) => String::from_utf8_lossy(b).into_owned(),
                    Some(RedisValue::SimpleString(s)) => s.clone(),
                    _ => continue,
                };
                if kind == "none" {
                    continue;
                }
                let ttl = match replies.get(i * 2 + 1) {
                    Some(RedisValue::Int(n)) => *n,
                    _ => -1,
                };
                let value = match kind.as_str() {
                    "string" => match Self::export_string_value(&mut conn, key).await? {
                        Some(v) => v,
                        None => continue,
                    },
                    "hash" => {
                        let map: HashMap<String, String> = conn.hgetall(key).await.map_err(query_err)?;
                        let mut pairs: Vec<_> = map.into_iter().collect();
                        pairs.sort_by(|a, b| a.0.cmp(&b.0));
                        if pairs.is_empty() { continue; }
                        ExportedValue::Hash(pairs)
                    }
                    "list" => {
                        let items: Vec<String> = conn.lrange(key, 0, -1).await.map_err(query_err)?;
                        if items.is_empty() { continue; }
                        ExportedValue::List(items)
                    }
                    "set" => {
                        let mut members: Vec<String> = conn.smembers(key).await.map_err(query_err)?;
                        members.sort();
                        if members.is_empty() { continue; }
                        ExportedValue::Set(members)
                    }
                    "zset" => {
                        let pairs: Vec<(String, f64)> =
                            conn.zrange_withscores(key, 0, -1).await.map_err(query_err)?;
                        if pairs.is_empty() { continue; }
                        ExportedValue::ZSet(pairs)
                    }
                    "stream" => {
                        let entries = Self::stream_range_conn(&mut conn, key, 0).await?;
                        if entries.is_empty() { continue; }
                        ExportedValue::Stream(entries)
                    }
                    other => {
                        let dump: Option<Vec<u8>> = redis::cmd("DUMP").arg(key)
                            .query_async(&mut conn).await.map_err(query_err)?;
                        match dump {
                            Some(bytes) => ExportedValue::Dump {
                                type_name: other.to_string(),
                                dump_b64: base64_encode(&bytes),
                            },
                            None => continue,
                        }
                    }
                };
                exported.push(ExportedKey { key: key.clone(), ttl, value });
            }
            if let Some(cb) = &on_progress {
                cb(((idx + 1) * 100).min(total as usize) as u64, total);
            }
        }
        exported_keys_to_json(&exported)
    }
}
