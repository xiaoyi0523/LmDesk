use super::*;

/// 集合不存在（NamespaceNotFound，code 26）：列索引时与 find/table_page
/// 口径一致，吞成空结果而不是报错（空库/未写入集合看索引页应是空列表）。
pub(crate) fn is_namespace_not_found(kind: &mongodb::error::ErrorKind) -> bool {
matches!(kind, mongodb::error::ErrorKind::Command(c) if c.code == 26)
}

impl MongoDriver {
/// 按 JSON 过滤条件分页查询集合文档（`filter` 传 `null` / `{}` 表示全部）。
pub async fn find_documents(
&self,
p: &ConnectionParams,
database: &str,
collection: &str,
filter: Value,
page: u32,
page_size: u32,
) -> Result<TablePage> {
let filter_doc: Document = match filter {
Value::Null => Document::new(),
other => match mongodb::bson::to_bson(&other) {
Ok(Bson::Document(doc)) => doc,
Ok(_) => {
return Err(DbError::Query(
"filter 必须是 JSON 对象".to_string(),
))
}
Err(e) => return Err(DbError::Query(format!("filter 转换 BSON 失败: {e}"))),
},
};
let client = connect(p).await?;
let coll = client
.database(database)
.collection::<Document>(collection);
let total = coll
.count_documents(filter_doc.clone())
.await
.map_err(|e| DbError::Query(format!("统计文档数失败: {e}")))?;
let (page, page_size) = normalize_page(page, page_size);
let mut cursor = coll
.find(filter_doc)
.skip(page_offset(page, page_size))
.limit(i64::from(page_size))
.await
.map_err(|e| DbError::Query(format!("查询文档失败: {e}")))?;
let mut docs = Vec::new();
while let Some(doc) = cursor
.try_next()
.await
.map_err(|e| DbError::Query(format!("读取文档失败: {e}")))?
{
docs.push(doc);
}
Ok(documents_to_page(docs, total as i64))
}

/// mongosh 子集查询：find(filter).sort(sort).limit(n) 真执行。
pub async fn query_documents(
&self,
p: &ConnectionParams,
database: &str,
collection: &str,
filter: Value,
sort: Option<Value>,
limit: i64,
) -> Result<TablePage> {
let to_doc = |v: Value, what: &str| -> Result<Document> {
match mongodb::bson::to_bson(&v) {
Ok(Bson::Document(doc)) => Ok(doc),
_ => Err(DbError::Query(format!("{what} 必须是 JSON 对象"))),
}
};
let filter_doc = if filter.is_null() { Document::new() } else { to_doc(filter, "filter")? };
let sort_doc = match sort {
Some(v) if !v.is_null() => Some(to_doc(v, "sort")?),
_ => None,
};
let limit = limit.clamp(1, 1000);
let client = connect(p).await?;
let coll = client.database(database).collection::<Document>(collection);
let total = coll.count_documents(filter_doc.clone()).await
.map_err(|e| DbError::Query(format!("统计文档数失败: {e}")))?;
let mut find = coll.find(filter_doc).limit(limit);
if let Some(sd) = sort_doc { find = find.sort(sd); }
let mut cursor = find.await.map_err(|e| DbError::Query(format!("查询文档失败: {e}")))?;
let mut docs = Vec::new();
while let Some(doc) = cursor.try_next().await
.map_err(|e| DbError::Query(format!("读取文档失败: {e}")))? {
docs.push(doc);
}
Ok(documents_to_page(docs, total as i64))
}

/// mongosh aggregate(pipeline) 真执行（结果上限 1000 篇）。
pub async fn aggregate_documents(
&self,
p: &ConnectionParams,
database: &str,
collection: &str,
pipeline: Value,
) -> Result<TablePage> {
let stages: Vec<Document> = match pipeline {
Value::Array(items) => items.into_iter().map(|v| match mongodb::bson::to_bson(&v) {
Ok(Bson::Document(doc)) => Ok(doc),
_ => Err(DbError::Query("pipeline 每段必须是 JSON 对象".to_string())),
}).collect::<Result<Vec<_>>>()?,
_ => return Err(DbError::Query("pipeline 必须是 JSON 数组".to_string())),
};
let client = connect(p).await?;
let coll = client.database(database).collection::<Document>(collection);
let mut cursor = coll.aggregate(stages).await
.map_err(|e| DbError::Query(format!("聚合查询失败: {e}")))?;
let mut docs = Vec::new();
while docs.len() < 1000 {
match cursor.try_next().await.map_err(|e| DbError::Query(format!("读取聚合结果失败: {e}")))? {
Some(doc) => docs.push(doc),
None => break,
}
}
let n = docs.len() as i64;
Ok(documents_to_page(docs, n))
}

/// `serverStatus`：在 admin 库执行，整份回复转 JSON（含 host/version/uptime/
/// connections/opcounters/mem 等，字段随版本而异，原样透传不裁剪）。
/// 无服务器/无权限时真实 Err。
pub async fn server_status(&self, p: &ConnectionParams) -> Result<Value> {
let client = connect(p).await?;
let doc = client
.database("admin")
.run_command(doc! { "serverStatus": 1 })
.await
.map_err(|e| DbError::Query(format!("serverStatus 失败: {e}")))?;
Ok(bson_to_json(&Bson::Document(doc)))
}

/// 列出全部数据库的用户：admin 库 `usersInfo: {forAllDBs: true}`，
/// 返回 `users` 数组（每项含 user/db/roles 等）。无服务器/无权限时真实 Err。
pub async fn list_users(&self, p: &ConnectionParams) -> Result<Value> {
let client = connect(p).await?;
let doc = client
.database("admin")
.run_command(doc! { "usersInfo": { "forAllDBs": true } })
.await
.map_err(|e| DbError::Query(format!("usersInfo 失败: {e}")))?;
extract_users(&doc)
}

/// 列出集合的全部索引，返回 JSON 数组（每项含 `key` 字段规格及
/// name/unique/sparse/expireAfterSeconds 等选项，`_id_` 索引也在内）。
/// database/collection 为空直接 Err；无服务器时真实 Err。
pub async fn list_indexes(
&self,
p: &ConnectionParams,
database: &str,
collection: &str,
) -> Result<Value> {
if database.trim().is_empty() || collection.trim().is_empty() {
return Err(DbError::Query(
"list_indexes 需要非空 database 与 collection".to_string(),
));
}
let client = connect(p).await?;
let coll = client.database(database).collection::<Document>(collection);
let mut cursor = match coll.list_indexes().await {
Ok(cursor) => cursor,
Err(e) if is_namespace_not_found(e.kind.as_ref()) => return Ok(Value::Array(Vec::new())),
Err(e) => return Err(DbError::Query(format!("列出索引失败: {e}"))),
};
let mut indexes = Vec::new();
loop {
let index = match cursor.try_next().await {
Ok(Some(index)) => index,
Ok(None) => break,
Err(e) if is_namespace_not_found(e.kind.as_ref()) => return Ok(Value::Array(Vec::new())),
Err(e) => return Err(DbError::Query(format!("读取索引失败: {e}"))),
};
let value = serde_json::to_value(&index)
.map_err(|e| DbError::Query(format!("索引转 JSON 失败: {e}")))?;
indexes.push(value);
}
Ok(Value::Array(indexes))
}
}


impl MongoDriver {
/// 集合统计：逐集合 `collStats`（count/size/storageSize/totalIndexSize/nindexes），
/// 视图无 collStats 时该项带 error 字段如实标注，不整批失败。
pub async fn collection_stats(
&self,
p: &ConnectionParams,
database: &str,
) -> Result<Value> {
if database.trim().is_empty() {
return Err(DbError::Query("collection_stats 需要非空 database".to_string()));
}
let client = connect(p).await?;
let db = client.database(database);
let names = db.list_collection_names().await
.map_err(|e| DbError::Query(format!("列出集合失败: {e}")))?;
let mut out = Vec::new();
for name in names {
match db.run_command(doc! { "collStats": &name }).await {
Ok(doc) => {
// 采样一篇文档的字段名供列表「采样字段」列（空集合如实留空）
let sample_fields = db.collection::<Document>(&name)
.find_one(doc! {}).await.ok().flatten()
.map(|d| d.keys().cloned().collect::<Vec<_>>().join(", "))
.filter(|v| !v.is_empty());
out.push(serde_json::json!({
"name": name,
"sample_fields": sample_fields,
"count": doc.get_i64("count").or_else(|_| doc.get_i32("count").map(i64::from)).ok(),
"size": doc.get_i64("size").or_else(|_| doc.get_i32("size").map(i64::from)).ok(),
"storage_size": doc.get_i64("storageSize").or_else(|_| doc.get_i32("storageSize").map(i64::from)).ok(),
"total_index_size": doc.get_i64("totalIndexSize").or_else(|_| doc.get_i32("totalIndexSize").map(i64::from)).ok(),
"nindexes": doc.get_i64("nindexes").or_else(|_| doc.get_i32("nindexes").map(i64::from)).ok(),
}))
},
Err(e) => out.push(serde_json::json!({ "name": name, "error": e.to_string() })),
}
}
Ok(Value::Array(out))
}

/// 读取集合校验器：listCollections filter name，取 options.validator /
/// validationLevel / validationAction。集合不存在真实 Err。
pub async fn get_validator(
&self,
p: &ConnectionParams,
database: &str,
collection: &str,
) -> Result<Value> {
if database.trim().is_empty() || collection.trim().is_empty() {
return Err(DbError::Query("get_validator 需要非空 database 与 collection".to_string()));
}
let client = connect(p).await?;
let doc = client.database(database)
.run_command(doc! { "listCollections": 1, "filter": { "name": collection } })
.await
.map_err(|e| DbError::Query(format!("listCollections 失败: {e}")))?;
let first = doc.get_document("cursor").ok()
.and_then(|c| c.get_array("firstBatch").ok())
.and_then(|a| a.first())
.and_then(|b| b.as_document());
match first {
Some(coll) => {
let options = coll.get_document("options").cloned().unwrap_or_default();
Ok(serde_json::json!({
"validator": options.get("validator").map(bson_to_json),
"validation_level": options.get_str("validationLevel").unwrap_or("strict"),
"validation_action": options.get_str("validationAction").unwrap_or("error"),
}))
}
None => Err(DbError::Query(format!("集合 {database}.{collection} 不存在"))),
}
}


/// 新建集合（createCollection；已存在时服务端报错如实返回）。
pub async fn create_collection(&self, p: &ConnectionParams, database: &str, collection: &str) -> Result<()> {
if database.trim().is_empty() || collection.trim().is_empty() {
return Err(DbError::Query("create_collection 需要非空 database 与 collection".to_string()));
}
let client = connect(p).await?;
client.database(database).create_collection(collection).await
.map_err(|e| DbError::Query(format!("新建集合失败: {e}")))?;
Ok(())
}
/// 删除集合（drop，真删集合与索引；不存在时服务端静默成功口径）。
pub async fn drop_collection(&self, p: &ConnectionParams, database: &str, collection: &str) -> Result<()> {
if database.trim().is_empty() || collection.trim().is_empty() {
return Err(DbError::Query("drop_collection 需要非空 database 与 collection".to_string()));
}
let client = connect(p).await?;
client.database(database).collection::<Document>(collection).drop().await
.map_err(|e| DbError::Query(format!("删除集合失败: {e}")))?;
Ok(())
}
/// 重命名集合（admin renameCollection；目标已存在时报错，不覆盖）。
pub async fn rename_collection(&self, p: &ConnectionParams, database: &str, collection: &str, target: &str) -> Result<()> {
if database.trim().is_empty() || collection.trim().is_empty() || target.trim().is_empty() {
return Err(DbError::Query("rename_collection 需要非空 database/collection/target".to_string()));
}
if collection == target { return Err(DbError::Query("新旧集合名相同".to_string())); }
let client = connect(p).await?;
client.database("admin").run_command(doc! {
"renameCollection": format!("{database}.{collection}"),
"to": format!("{database}.{target}"),
"dropTarget": false,
}).await.map_err(|e| DbError::Query(format!("重命名集合失败: {e}")))?;
Ok(())
}
/// 保存集合校验器：collMod 设置 validator（JSON 对象）+ level/action。
pub async fn set_validator(
&self,
p: &ConnectionParams,
database: &str,
collection: &str,
validator: Value,
level: &str,
action: &str,
) -> Result<()> {
if database.trim().is_empty() || collection.trim().is_empty() {
return Err(DbError::Query("set_validator 需要非空 database 与 collection".to_string()));
}
if !matches!(level, "strict" | "moderate" | "off") {
return Err(DbError::Query(format!("validationLevel 无效: {level}")));
}
if !matches!(action, "error" | "warn") {
return Err(DbError::Query(format!("validationAction 无效: {action}")));
}
let validator_doc: Document = match mongodb::bson::to_bson(&validator) {
Ok(Bson::Document(doc)) => doc,
_ => return Err(DbError::Query("validator 必须是 JSON 对象".to_string())),
};
let client = connect(p).await?;
client.database(database)
.run_command(doc! {
"collMod": collection,
"validator": validator_doc,
"validationLevel": level,
"validationAction": action,
})
.await
.map_err(|e| DbError::Query(format!("collMod 保存校验器失败: {e}")))?;
Ok(())
}
}


impl MongoDriver {
/// mongosh 子集执行（execute/execute_limited 共用）。
pub async fn execute_mongosh(
&self,
p: &ConnectionParams,
sql: &str,
limit: Option<usize>,
) -> Result<Vec<QueryResult>> {
use crate::mongosh::{
execute_mongosh, is_write_method, parse_mongosh, split_mongosh, MongoshContext,
MongoshStmt,
};
let statements = split_mongosh(sql);
if statements.is_empty() {
return Err(DbError::Query("mongosh 语句为空".into()));
}
let client = connect(p).await?;
let mut database = p
.database
.as_deref()
.map(str::trim)
.filter(|s| !s.is_empty())
.unwrap_or("admin")
.to_string();
let mut results = Vec::with_capacity(statements.len());
for text in &statements {
let stmt = parse_mongosh(text)?;
let is_write = match &stmt {
MongoshStmt::Collection { method, .. } => is_write_method(method),
MongoshStmt::CreateCollection { .. } => true,
_ => false,
};
if p.is_readonly() && is_write {
return Err(DbError::Query("只读连接已拦截写语句".into()));
}
let ctx = MongoshContext {
client: &client,
database: &database,
comment: None,
};
let (result, new_db) = execute_mongosh(&ctx, &stmt, limit).await?;
if let Some(db) = new_db {
database = db;
}
results.push(result);
}
Ok(results)
}
}

#[cfg(test)]
mod namespace_tests {
use super::is_namespace_not_found;

#[test]
fn namespace_not_found_only_code_26() {
let kind = |code: i32| {
let cmd: mongodb::error::CommandError = serde_json::from_value(serde_json::json!({
"code": code, "codeName": "NamespaceNotFound", "errmsg": "ns does not exist"
})).unwrap();
mongodb::error::ErrorKind::Command(cmd)
};
assert!(is_namespace_not_found(&kind(26)));
assert!(!is_namespace_not_found(&kind(13)));
assert!(!is_namespace_not_found(&mongodb::error::ErrorKind::Shutdown));
}
}
