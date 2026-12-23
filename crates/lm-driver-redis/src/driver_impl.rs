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

// 本页键的 type + ttl 取回：单机/哨兵一次 pipeline；集群 pipeline
// 跨槽会 CrossSlot，逐键发单键命令路由
let mut rows = Vec::with_capacity(page_keys.len());
if!page_keys.is_empty() {
let replies: Vec<RedisValue> = if matches!(conn, RedisConn::Cluster(_)) {
let mut replies = Vec::with_capacity(page_keys.len() * 2);
for key in &page_keys {
replies.push(redis::cmd("TYPE").arg(key).query_async(&mut conn).await.map_err(query_err)?);
replies.push(redis::cmd("TTL").arg(key).query_async(&mut conn).await.map_err(query_err)?);
}
replies
} else {
let mut pipe = redis::pipe();
for key in &page_keys {
pipe.cmd("TYPE").arg(key).cmd("TTL").arg(key);
}
pipe.query_async(&mut conn).await.map_err(query_err)?
};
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

async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
// DB 层：db0..dbN（键数来自 INFO keyspace），节点懒加载
let tree = self.metadata_tree(p).await?;
Ok(tree.into_iter().map(|mut node| {
node.has_children = true;
node
}).collect())
}

async fn list_tables(&self, p: &ConnectionParams, database: Option<&str>, _schema: Option<&str>) -> Result<Vec<TreeNode>> {
// 前缀层：SCAN 该 DB 键按首段前缀分组（上限扫描，超出标注）
let db = database.and_then(|s| s.trim().trim_start_matches("db").split(' ').next().and_then(|v| v.parse::<u8>().ok()))
.unwrap_or_else(|| db_index(p));
let mut conn = connect_fresh(p).await?;
if redis_mode(p)? != RedisMode::Cluster && db != 0 {
let _: () = redis::cmd("SELECT").arg(db).query_async(&mut conn).await.map_err(query_err)?;
}
let mut cursor = 0u64;
let mut prefixes: std::collections::BTreeMap<String, u64> = Default::default();
let mut scanned = 0usize;
loop {
let (next, batch): (u64, Vec<String>) = redis::cmd("SCAN").arg(cursor).arg("COUNT").arg(500)
.query_async(&mut conn).await.map_err(query_err)?;
for key in &batch {
let prefix = key.split([':', '/', '_', '-']).next().unwrap_or(key).to_string();
*prefixes.entry(prefix).or_default() += 1;
}
scanned += batch.len();
cursor = next;
if cursor == 0 || scanned >= MAX_SCAN_KEYS { break; }
}
Ok(prefixes.into_iter().map(|(prefix, count)| {
let mut node = TreeNode::new(prefix, "prefix").lazy();
node.column_count = Some(count);
node
}).collect())
}

async fn list_columns(&self, p: &ConnectionParams, database: Option<&str>, schema: Option<&str>, table: &str) -> Result<Vec<TreeNode>> {
// key 层：SCAN MATCH 前缀* 分页取键（table 为前缀，schema 可带 db）
let db = database.or(schema).and_then(|s| s.trim().trim_start_matches("db").split(' ').next().and_then(|v| v.parse::<u8>().ok()))
.unwrap_or_else(|| db_index(p));
let mut conn = connect_fresh(p).await?;
if redis_mode(p)? != RedisMode::Cluster && db != 0 {
let _: () = redis::cmd("SELECT").arg(db).query_async(&mut conn).await.map_err(query_err)?;
}
let pattern = if table.trim().is_empty() || table == "*" { "*".to_string() }
else if table.contains('*') { table.to_string() }
else { format!("{table}*") };
let mut cursor = 0u64;
let mut keys: Vec<String> = Vec::new();
loop {
let (next, batch): (u64, Vec<String>) = redis::cmd("SCAN").arg(cursor)
.arg("MATCH").arg(&pattern).arg("COUNT").arg(500)
.query_async(&mut conn).await.map_err(query_err)?;
keys.extend(batch);
cursor = next;
if cursor == 0 || keys.len() >= 1000 { break; }
}
keys.sort();
keys.truncate(1000);
Ok(keys.into_iter().map(|k| TreeNode::new(k, "key")).collect())
}

async fn search_objects(&self, p: &ConnectionParams, keyword: &str, limit: usize) -> Result<Vec<lm_db::SearchObject>> {
let kw = keyword.trim();
if kw.is_empty() {
return Err(DbError::Query("搜索关键词为空".into()));
}
let pattern = format!("*{}*", kw.replace('*', "\\*").replace('?', "\\?"));
let keys = scan_all_keys(p, &pattern, limit.saturating_mul(4).max(limit)).await?;
let hits = keys.into_iter().map(|name| lm_db::SearchObject {
database: Some(format!("db{}", db_index(p))),
schema: None,
name,
kind: "key".to_string(),
}).collect();
Ok(lm_db::sort_search_objects(hits, keyword, limit))
}

async fn open_session(&self, p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
crate::session::open(p).await
}

async fn cancel_server_query(&self, p: &ConnectionParams, server_id: &str) -> Result<bool> {
crate::session::cancel(p, server_id).await
}

async fn execute_limited(&self, p: &ConnectionParams, sql: &str, limit: usize) -> Result<Vec<QueryResult>> {
let mut results = self.execute(p, sql).await?;
lm_db::truncate_results(&mut results, limit);
Ok(results)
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

