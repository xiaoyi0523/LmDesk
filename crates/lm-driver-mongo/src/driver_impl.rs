use super::*;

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
let collections = client
.database(&db)
.list_collection_names()
.await
.unwrap_or_default();
let children = collections
.into_iter()
.map(|name| TreeNode::new(name, "collection"))
.collect();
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
let names = client.database(db).list_collection_names().await
.map_err(|e| DbError::Query(format!("列出集合失败: {e}")))?;
Ok(names.into_iter().map(|n| TreeNode::new(n, "collection").lazy()).collect())
}
async fn list_columns(&self, p: &ConnectionParams, database: Option<&str>, _schema: Option<&str>, table: &str) -> Result<Vec<TreeNode>> {
let db = database.map(str::trim).filter(|s| !s.is_empty())
.or_else(|| p.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
.ok_or_else(|| DbError::Query("未指定数据库".to_string()))?;
// 采样首篇文档字段作列（与集合采样字段口径一致）
let page = self.find_documents(p, db, table, Value::Null, 1, 1).await?;
Ok(page.columns.into_iter().map(|n| TreeNode::new(n, "column")).collect())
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

async fn execute(&self, _p: &ConnectionParams, _sql: &str) -> Result<Vec<QueryResult>> {
Err(DbError::Unsupported(
"MongoDB 不支持 SQL 执行；请用 find_documents 按 JSON 过滤条件查询集合文档"
.to_string(),
))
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

