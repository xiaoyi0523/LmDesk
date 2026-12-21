use super::*;

/// JSON 文档对象 → BSON Document（纯函数）。
///
/// 走 BSON 的 Extended JSON 反序列化：`$oid`/`$date`/
/// `$numberLong`/`$numberInt`/`$numberDouble`/`$numberDecimal`/
/// `$binary`/`$regularExpression`/`$timestamp`/`$minKey`/
/// `$maxKey` 按 mongoexport 形状还原为对应 BSON 类型；普通
/// 数字/字符串/嵌套对象原样。注意本工具表格 JSON 导出把
/// ObjectId 写成裸 hex 字符串，导回时保持字符串（不猜类型），
/// 要还原 ObjectId 请用 `$oid` 形状。
pub fn json_to_document(value: &Value) -> Result<Document> {
    use serde::Deserialize;
    match Bson::deserialize(value.clone()) {
        Ok(Bson::Document(doc)) => Ok(doc),
        Ok(_) => Err(DbError::Query("文档必须是 JSON 对象".to_string())),
        Err(e) => Err(DbError::Query(format!("JSON 转 BSON 失败: {e}"))),
    }
}

/// 文档导入每批 insert_many 的文档数。
pub(crate) const IMPORT_BATCH: usize = 500;

impl MongoDriver {
    /// 批量导入文档到集合（JSON/CSV 导入落库）。
    ///
    /// `docs` 为 (序号, JSON 对象) 列表，序号用于错误报告定位
    /// （JSON 为文档序号、CSV 为文件行号）。Extended JSON 形状
    /// 经 [`json_to_document`] 还原类型；转换失败逐条收集。
    /// 落库每批 500 篇 `insert_many(ordered=false)`：批内坏文档
    /// （重复 _id、校验器拒绝等）逐条收集错误、其余照常入库；
    /// 连接类错误整批记失败并继续下一批（如实报告，不假装成功）。
    pub async fn import_documents(
        &self,
        p: &ConnectionParams,
        database: &str,
        collection: &str,
        docs: Vec<(usize, Value)>,
    ) -> Result<lm_db::transfer::DocumentImportReport> {
        if database.trim().is_empty() || collection.trim().is_empty() {
            return Err(DbError::Query(
                "import_documents 需要非空 database 与 collection".to_string(),
            ));
        }
        let mut report = lm_db::transfer::DocumentImportReport::default();
        let mut converted: Vec<(usize, Document)> = Vec::with_capacity(docs.len());
        for (index, value) in docs {
            match json_to_document(&value) {
                Ok(doc) => converted.push((index, doc)),
                Err(e) => report.push_error(index, e.to_string()),
            }
        }
        if converted.is_empty() {
            return Ok(report);
        }
        let client = connect(p).await?;
        let coll = client.database(database).collection::<Document>(collection);
        for batch in converted.chunks(IMPORT_BATCH) {
            let documents: Vec<Document> = batch.iter().map(|(_, doc)| doc.clone()).collect();
            match coll.insert_many(documents).ordered(false).await {
                Ok(result) => report.inserted += result.inserted_ids.len() as u64,
                Err(e) => match &*e.kind {
                    mongodb::error::ErrorKind::InsertMany(insert_err)
                        if insert_err.write_errors.is_some() =>
                    {
                        let write_errors = insert_err.write_errors.as_ref().expect("已判有");
                        // ordered=false 时批内每篇都被尝试，成功数 = 批大小 - 失败数
                        report.inserted +=
                            (batch.len() - write_errors.len().min(batch.len())) as u64;
                        for write_error in write_errors {
                            let index = batch
                                .get(write_error.index)
                                .map(|(index, _)| *index)
                                .unwrap_or(write_error.index + 1);
                            report.push_error(
                                index,
                                format!(
                                    "写入失败（code {}）: {}",
                                    write_error.code, write_error.message
                                ),
                            );
                        }
                    }
                    _ => {
                        for (index, _) in batch {
                            report.push_error(*index, format!("批量写入失败: {e}"));
                        }
                    }
                },
            }
        }
        Ok(report)
    }
}

/// 从 `usersInfo` 回复提取 `users` 数组转 JSON（纯函数）。
/// 回复缺 `users` 数组（命令形状异常）真实 Err，不返回假空列表。
pub fn extract_users(reply: &Document) -> Result<Value> {
match reply.get("users") {
Some(Bson::Array(users)) => {
Ok(Value::Array(users.iter().map(bson_to_json).collect()))
}
_ => Err(DbError::Query(format!(
"usersInfo 回复缺少 users 数组: {}",
bson_to_json(&Bson::Document(reply.clone()))
))),
}
}

