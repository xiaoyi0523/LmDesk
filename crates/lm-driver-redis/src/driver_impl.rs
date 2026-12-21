use super::*;

/// 解析 `INFO keyspace`：`db0:keys=12,expires=3,...` → {0: 12}。
pub(crate) fn parse_keyspace(info: &str) -> HashMap<u8, i64> {
let mut out = HashMap::new();
for line in info.lines() {
let line = line.trim();
let Some(rest) = line.strip_prefix("db") else {
continue;
};
let Some((idx, fields)) = rest.split_once(':') else {
continue;
};
let Ok(idx) = idx.parse::<u8>() else { continue};
for field in fields.split(',') {
if let Some(keys) = field.strip_prefix("keys=") {
if let Ok(keys) = keys.parse::<i64>() {
out.insert(idx, keys);
}
}
}
}
out
}

#[async_trait]
impl DbDriver for RedisDriver {
fn kind(&self) -> &'static str {
"redis"
}

async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
let mut conn = connect(p).await?;
let pong: String = redis::cmd("PING")
.query_async(&mut conn)
.await
.map_err(|e| DbError::Connection(format!("Redis PING 失败: {e}")))?;
if pong!= "PONG" {
return Err(DbError::Connection(format!("Redis PING 回复异常: {pong}")));
}
Ok(())
}

async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
let mut conn = connect(p).await?;
if redis_mode(p)? == RedisMode::Cluster {
// 集群只有 db0；DBSIZE 经集群连接只算单节点，逐主节点求和
let mut keys: i64 = 0;
for (host, port) in cluster_masters(p).await? {
let mut node_conn = cluster_node_conn(p, &host, port).await?;
let n: i64 = redis::cmd("DBSIZE").query_async(&mut node_conn).await.map_err(query_err)?;
keys += n;
}
return Ok(vec![TreeNode::new(
format!("db0 · {keys} keys"),
"database",
)]);
}
// 库总数：CONFIG GET databases（被禁时回退默认 16）
let databases: u8 = async {
let pairs: Vec<(String, String)> = redis::cmd("CONFIG")
.arg("GET")
.arg("databases")
.query_async(&mut conn)
.await
.ok()?;
pairs
.into_iter()
.find(|(k, _)| k == "databases")
.and_then(|(_, v)| v.parse::<u8>().ok())
}
.await
.unwrap_or(16);
let info: String = redis::cmd("INFO")
.arg("keyspace")
.query_async(&mut conn)
.await
.map_err(query_err)?;
let keyspace = parse_keyspace(&info);
Ok((0..databases)
.map(|i| {
let keys = keyspace.get(&i).copied().unwrap_or(0);
TreeNode::new(format!("db{i} · {keys} keys"), "database")
})
.collect())
}

async fn table_page(
&self,
p: &ConnectionParams,
schema: Option<&str>,
table: &str,
page: u32,
page_size: u32,
) -> Result<TablePage> {
let mut conn = connect(p).await?;
// schema 传 db3 / 3 时切库；不传用连接参数里的 DB（集群只能 db0）
if let Some(db) = schema.and_then(|s| s.trim().trim_start_matches("db").parse::<u8>().ok())
{
if redis_mode(p)? == RedisMode::Cluster && db != 0 {
return Err(DbError::Connection(
"Redis 集群模式只能使用 db0".into(),
));
}
if db != 0 {
let _: () = redis::cmd("SELECT")
.arg(db)
.query_async(&mut conn)
.await
.map_err(query_err)?;
}
}
let pattern = if table.trim().is_empty() { "*"} else { table};
// 全量扫描匹配键（上限 MAX_SCAN_KEYS）后排序分页，保证 total 准确、翻页稳定；
// 集群模式逐主节点扫描合并（scan_all_keys）
let mut keys = scan_all_keys(p, pattern, MAX_SCAN_KEYS).await?;
keys.sort();
keys.dedup();
let total = keys.len() as i64;
let (page, page_size) = normalize_page(page, page_size);
let start = ((page - 1) * page_size) as usize;
let page_keys: Vec<String> = keys
.into_iter()
.skip(start)
.take(page_size as usize)
.collect();

// 本页键的 type + ttl 一次 pipeline 取回
let mut rows = Vec::with_capacity(page_keys.len());
if!page_keys.is_empty() {
let mut pipe = redis::pipe();
for key in &page_keys {
pipe.cmd("TYPE").arg(key).cmd("TTL").arg(key);
}
let replies: Vec<RedisValue> = pipe.query_async(&mut conn).await.map_err(query_err)?;
for (i, key) in page_keys.iter().enumerate() {
let ty = replies
.get(i * 2)
.map(redis_value_to_json)
.unwrap_or(Value::Null);
let ttl = replies
.get(i * 2 + 1)
.map(redis_value_to_json)
.unwrap_or(Value::Null);
rows.push(vec![Value::String(key.clone()), ty, ttl]);
}
}
Ok(TablePage::new(
vec!["key".to_string(), "type".to_string(), "ttl".to_string()],
rows,
total,
))
}

async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
// 只读模式：连接前先解析并校验全部命令，写命令整批拦截
let parsed: Vec<Vec<String>> = sql
.lines()
.map(str::trim)
.filter(|l|!l.is_empty())
.map(parse_command)
.collect::<Result<Vec<_>>>()?;
for args in &parsed {
lm_db::ensure_readonly_redis_command(p, &args[0])?;
}
let mut results = Vec::new();
let mut conn = connect(p).await?;
for args in &parsed {
let mut cmd = redis::cmd(&args[0].to_ascii_uppercase());
for arg in &args[1..] {
cmd.arg(arg);
}
let reply: RedisValue = cmd.query_async(&mut conn).await.map_err(query_err)?;
let json = redis_value_to_json(&reply);
let rows = match &json {
Value::Array(items) => items.iter().map(|item| vec![item.clone()]).collect(),
other => vec![vec![other.clone()]],
};
// 写命令的整数回复（如 DEL/HSET）记为 affected
let affected = match (&reply, args[0].to_ascii_uppercase().as_str()) {
(RedisValue::Int(n), cmd)
if matches!(
cmd,
"DEL" | "HSET" | "HDEL" | "SADD" | "SREM" | "ZADD" | "ZREM" | "LPUSH"
| "RPUSH" | "EXPIRE" | "PERSIST"
) && *n > 0 =>
{
*n as u64
}
_ => 0,
};
results.push(QueryResult {
columns: vec!["result".to_string()],
rows,
affected,
..Default::default()
});
}
if results.is_empty() {
return Err(DbError::Query("没有可执行的命令".to_string()));
}
Ok(results)
}
}

