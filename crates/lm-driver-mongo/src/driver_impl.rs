use super::*;

/// 集合节点（区分普通集合/视图/时序集合，kind 供前端类型列展示）。
async fn collection_nodes(db: &mongodb::Database) -> Result<Vec<TreeNode>> {
let mut cursor = db.list_collections().await
.map_err(|e| DbError::Query(format!("列出集合失败: {e}")))?;
let mut nodes = Vec::new();
while let Some(spec) = cursor.try_next().await
.map_err(|e| DbError::Query(format!("列出集合失败: {e}")))? {
let kind = match spec.collection_type {
mongodb::results::CollectionType::View => "view",
_ => "collection",
};
nodes.push(TreeNode::new(spec.name, kind).lazy());
}
nodes.sort_by(|a, b| a.name.cmp(&b.name));
Ok(nodes)
}


#[async_trait]
impl DbDriver for MongoDriver {
fn kind(&self) -> &'static str {
"mongo"
}

async fn test_connection(&self, p: &ConnectionParams) -> Result<()> {
let client = connect(p).await?;
let db = p
.database
.as_deref()
.filter(|d|!d.is_empty())
.unwrap_or("admin");
client
.database(db)
.run_command(doc! { "ping": 1})
.await
.map_err(|e| DbError::Connection(format!("MongoDB ping 失败: {e}")))?;
Ok(())
}

async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
let client = connect(p).await?;
let databases = match p.database.as_deref().filter(|d|!d.is_empty()) {
Some(db) => vec![db.to_string()],
None => client
.list_database_names()
.await
.map_err(|e| DbError::Query(format!("列出数据库失败: {e}")))?,
};
let mut tree = Vec::with_capacity(databases.len());
for db in databases {
// 个别库无权限列集合时不拖垮整棵树，该库子节点留空
let children = collection_nodes(&client.database(&db))
.await
.unwrap_or_default();
tree.push(TreeNode::new(db, "database").with_children(children));
}
Ok(tree)
}

async fn list_databases(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>> {
let client = connect(p).await?;
let databases = match p.database.as_deref().filter(|d| !d.is_empty()) {
Some(db) => vec![db.to_string()],
None => client.list_database_names().await
.map_err(|e| DbError::Query(format!("列出数据库失败: {e}")))?,
};
Ok(databases.into_iter().map(|db| TreeNode::new(db, "database").lazy()).collect())
}
async fn list_tables(&self, p: &ConnectionParams, database: Option<&str>, _schema: Option<&str>) -> Result<Vec<TreeNode>> {
let db = database.map(str::trim).filter(|s| !s.is_empty())
.or_else(|| p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
.ok_or_else(|| DbError::Query("未指定数据库".to_string()))?;
let client = connect(p).await?;
collection_nodes(&client.database(db)).await
}
async fn list_columns(&self, p: &ConnectionParams, database: Option<&str>, _schema: Option<&str>, table: &str) -> Result<Vec<TreeNode>> {
let db = database.map(str::trim).filter(|s| !s.is_empty())
.or_else(|| p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
.ok_or_else(|| DbError::Query("未指定数据库".to_string()))?;
// 采样 100 篇文档字段并集作列，comment 带出现率与类型并集
let client = connect(p).await?;
let coll = client.database(db).collection::<Document>(table);
let mut cursor = coll.aggregate(vec![
doc! { "$sample": { "size": 100 } },
]).await.map_err(|e| DbError::Query(format!("采样文档失败: {e}")))?;
let mut total = 0usize;
let mut fields: Vec<(String, usize, Vec<String>)> = Vec::new();
while let Some(document) = cursor.try_next().await
.map_err(|e| DbError::Query(format!("读取采样文档失败: {e}")))? {
total += 1;
for (key, value) in &document {
let type_name = match value {
Bson::String(_) => "string",
Bson::Int32(_) | Bson::Int64(_) => "int",
Bson::Double(_) => "double",
Bson::Boolean(_) => "bool",
Bson::DateTime(_) => "date",
Bson::ObjectId(_) => "objectId",
Bson::Array(_) => "array",
Bson::Document(_) => "object",
Bson::Null => "null",
_ => "other",
}.to_string();
match fields.iter_mut().find(|(name, _, _)| name == key) {
Some((_, count, types)) => {
*count += 1;
if !types.contains(&type_name) { types.push(type_name); }
}
None => fields.push((key.clone(), 1, vec![type_name])),
}
}
}
Ok(fields.into_iter().map(|(name, count, types)| {
let mut node = TreeNode::new(name, "column");
if total > 0 {
node.comment = Some(format!("{} · {}/{}", types.join("|"), count, total));
}
node
}).collect())
}

async fn table_page(
&self,
p: &ConnectionParams,
schema: Option<&str>,
table: &str,
page: u32,
page_size: u32,
) -> Result<TablePage> {
let database = schema
.filter(|s|!s.is_empty())
.or_else(|| p.database.as_deref().filter(|d|!d.is_empty()))
.ok_or_else(|| {
DbError::Query("未指定数据库：schema 与连接参数 database 均为空".to_string())
})?;
self.find_documents(p, database, table, Value::Null, page, page_size)
.await
}

async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
self.execute_mongosh(p, sql, None).await
}

async fn execute_limited(&self, p: &ConnectionParams, sql: &str, limit: usize) -> Result<Vec<QueryResult>> {
self.execute_mongosh(p, sql, Some(limit)).await
}

async fn open_session(&self, p: &ConnectionParams) -> Result<Box<dyn lm_db::DbSession>> {
crate::session::open(p).await
}

async fn cancel_server_query(&self, p: &ConnectionParams, server_id: &str) -> Result<bool> {
crate::session::cancel(p, server_id).await
}

/// 全局搜索：库名 + 集合名子串匹配（大小写不敏感）。
/// 指定了 database 时只搜该库（与 metadata_tree 口径一致）；
/// 未指定时最多扫 50 个库，单库无权限跳过，命中按 limit 截断。
async fn search_objects(
&self,
p: &ConnectionParams,
keyword: &str,
limit: usize,
) -> Result<Vec<SearchObject>> {
let kw = keyword.trim().to_lowercase();
if kw.is_empty() {
return Err(DbError::Query("搜索关键词为空".to_string()));
}
let client = connect(p).await?;
let databases = match p.database.as_deref().filter(|d| !d.is_empty()) {
Some(db) => vec![db.to_string()],
None => client
.list_database_names()
.await
.map_err(|e| DbError::Query(format!("列出数据库失败: {e}")))?,
};
let mut hits = Vec::new();
for db in databases.into_iter().take(50) {
if db.to_lowercase().contains(&kw) {
hits.push(SearchObject {
database: Some(db.clone()),
schema: None,
name: db.clone(),
kind: "database".to_string(),
});
}
let collections = client
.database(&db)
.list_collection_names()
.await
.unwrap_or_default();
for name in collections {
if name.to_lowercase().contains(&kw) {
hits.push(SearchObject {
database: Some(db.clone()),
schema: None,
name,
kind: "collection".to_string(),
});
}
}
if hits.len() >= limit.saturating_mul(4).max(limit) {
break;
}
}
Ok(sort_search_objects(hits, keyword, limit))
}
}

