//! mongosh 子集执行器（审计数据源第 16 条）：
//! `db.<集合>.<方法>(JSON 参数)` 真执行——find/aggregate（游标
//! 链 sort/limit/skip）、insertOne/insertMany、updateOne/updateMany、
//! deleteOne/deleteMany、bulkWrite、createIndex/dropIndex、
//! countDocuments、distinct、drop、renameCollection、explain；
//! `db.runCommand({...})`、`db.createCollection(name, opts)`、
//! `db.getCollectionNames()`、`use <库>`。参数为 JSON（支持
//! Extended JSON $oid/$date 等，经 json_to_document 还原）与
//! ObjectId("...")/ISODate("...") 构造器写法。

use super::*;

/// 解析出的一条 mongosh 语句。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MongoshStmt {
    UseDb(String),
    RunCommand(Value),
    CreateCollection { name: String, options: Option<Value> },
    GetCollectionNames,
    Collection {
        collection: String,
        method: String,
        args: Vec<Value>,
        chain: Vec<(String, Vec<Value>)>,
    },
}

/// 切分多条 mongosh 语句（分号/换行分隔，尊重字符串与括号深度）。
pub(crate) fn split_mongosh(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_str: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    for (i, ch) in input.char_indices() {
        if let Some(quote) = in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                in_str = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => in_str = Some(ch),
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth -= 1,
            ';' if depth <= 0 => {
                let stmt = input[start..i].trim();
                if !stmt.is_empty() {
                    out.push(stmt.to_string());
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = input[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

/// 宽松 JSON：ObjectId/ISODate 构造器、单引号字符串、无引号键。
pub(crate) fn parse_relaxed_json(text: &str) -> Result<Value> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Value::Null);
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return Ok(value);
    }
    let normalized = normalize_relaxed(trimmed);
    serde_json::from_str::<Value>(&normalized).map_err(|e| {
        DbError::Query(format!("mongosh 参数不是合法 JSON: {e}（原文: {trimmed}）"))
    })
}

fn normalize_relaxed(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        // ObjectId("...") / ISODate("...")
        let rest: String = chars[i..].iter().collect();
        if let Some(hex) = extract_constructor(&rest, "ObjectId") {
            out.push_str(&format!("{{\"$oid\":\"{hex}\"}}"));
            i += constructor_len(&rest, "ObjectId");
            continue;
        }
        if let Some(date) = extract_constructor(&rest, "ISODate") {
            out.push_str(&format!("{{\"$date\":\"{date}\"}}"));
            i += constructor_len(&rest, "ISODate");
            continue;
        }
        if ch == '\'' {
            // 单引号字符串转双引号
            out.push('"');
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                if chars[i] == '"' {
                    out.push('\\');
                }
                if chars[i] == '\\' && i + 1 < chars.len() {
                    out.push(chars[i]);
                    i += 1;
                }
                out.push(chars[i]);
                i += 1;
            }
            out.push('"');
            i += 1;
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' || ch == '$' {
            // 标识符：后跟冒号且前一非空字符为 { 或 , 时作键加引号
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let prev = out.trim_end().chars().last();
            if j < chars.len() && chars[j] == ':' && matches!(prev, Some('{') | Some(',')) {
                out.push_str(&format!("\"{ident}\""));
            } else {
                out.push_str(&ident);
            }
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn extract_constructor(rest: &str, name: &str) -> Option<String> {
    let after = rest.strip_prefix(name)?.trim_start().strip_prefix('(')?;
    let after = after.trim_start();
    let quote = after.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let end = after[1..].find(quote)?;
    Some(after[1..1 + end].to_string())
}

fn constructor_len(rest: &str, name: &str) -> usize {
    // name + ( + 引号串 + ) 的字符数
    let close = rest.find(')').unwrap_or(rest.len() - 1);
    let _ = name;
    rest[..=close].chars().count()
}

/// 切分调用参数列表（顶层逗号）。
fn split_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_str: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    for (i, ch) in text.char_indices() {
        if let Some(quote) = in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                in_str = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => in_str = Some(ch),
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(text[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

/// 取平衡括号内容：text 以 '(' 开头，返回 (括号内, 剩余)。
fn take_parens(text: &str) -> Result<(String, String)> {
    let text = text.trim_start();
    if !text.starts_with('(') {
        return Err(DbError::Query(format!("mongosh 语法错误，期望 (: {text}")));
    }
    let mut depth = 0i32;
    let mut in_str: Option<char> = None;
    let mut escaped = false;
    for (i, ch) in text.char_indices() {
        if let Some(quote) = in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                in_str = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => in_str = Some(ch),
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => {
                depth -= 1;
                if depth == 0 {
                    return Ok((
                        text[1..i].to_string(),
                        text[i + 1..].trim().to_string(),
                    ));
                }
            }
            _ => {}
        }
    }
    Err(DbError::Query(format!("mongosh 括号不闭合: {text}")))
}

fn parse_args(text: &str) -> Result<Vec<Value>> {
    split_args(text)
        .iter()
        .map(|arg| parse_relaxed_json(arg))
        .collect()
}

/// 解析一条 mongosh 语句。
pub(crate) fn parse_mongosh(stmt: &str) -> Result<MongoshStmt> {
    let stmt = stmt.trim().trim_end_matches(';').trim();
    if let Some(db) = stmt.strip_prefix("use ") {
        let db = db.trim().trim_matches(|c| c == '"' || c == '\'');
        if db.is_empty() {
            return Err(DbError::Query("use 需要库名".into()));
        }
        return Ok(MongoshStmt::UseDb(db.to_string()));
    }
    let rest = stmt.strip_prefix("db.").ok_or_else(|| {
        DbError::Unsupported(format!(
            "不支持的语句（mongosh 子集以 db. 开头或 use <库>，SQL 不适用）: {stmt}"
        ))
    })?;
    // db.runCommand / createCollection / getCollectionNames / getCollection
    for (name, _) in [
        ("runCommand", ()),
        ("createCollection", ()),
        ("getCollectionNames", ()),
        ("getCollection", ()),
    ] {
        if let Some(after) = rest.strip_prefix(name) {
            let (args_text, tail) = take_parens(after)?;
            let args = parse_args(&args_text)?;
            return match name {
                "runCommand" => Ok(MongoshStmt::RunCommand(
                    args.into_iter().next().unwrap_or(Value::Null),
                )),
                "createCollection" => {
                    let coll = args
                        .first()
                        .and_then(Value::as_str)
                        .ok_or_else(|| DbError::Query("createCollection 需要集合名".into()))?
                        .to_string();
                    Ok(MongoshStmt::CreateCollection {
                        name: coll,
                        options: args.get(1).cloned(),
                    })
                }
                "getCollectionNames" => Ok(MongoshStmt::GetCollectionNames),
                _ => {
                    // db.getCollection("x").method(...)
                    let coll = args
                        .first()
                        .and_then(Value::as_str)
                        .ok_or_else(|| DbError::Query("getCollection 需要集合名".into()))?
                        .to_string();
                    parse_collection_call(&coll, &tail)
                }
            };
        }
    }
    // db.<集合>.<方法>(...)
    let dot = rest
        .find('.')
        .ok_or_else(|| DbError::Query(format!("mongosh 语法错误: {stmt}")))?;
    let collection = rest[..dot].trim().to_string();
    if collection.is_empty() {
        return Err(DbError::Query(format!("mongosh 集合名为空: {stmt}")));
    }
    parse_collection_call(&collection, &rest[dot..])
}

fn parse_collection_call(collection: &str, tail: &str) -> Result<MongoshStmt> {
    let tail = tail.trim().strip_prefix('.').unwrap_or(tail.trim());
    let paren = tail
        .find('(')
        .ok_or_else(|| DbError::Query(format!("mongosh 方法缺少括号: {tail}")))?;
    let method = tail[..paren].trim().to_string();
    let (args_text, mut rest) = take_parens(&tail[paren..])?;
    let args = parse_args(&args_text)?;
    let mut chain = Vec::new();
    while let Some(after_dot) = rest.strip_prefix('.') {
        let paren = after_dot
            .find('(')
            .ok_or_else(|| DbError::Query(format!("mongosh 链式调用语法错误: {rest}")))?;
        let chain_method = after_dot[..paren].trim().to_string();
        let (chain_args, tail) = take_parens(&after_dot[paren..])?;
        chain.push((chain_method, parse_args(&chain_args)?));
        rest = tail;
    }
    Ok(MongoshStmt::Collection {
        collection: collection.to_string(),
        method,
        args,
        chain,
    })
}

fn doc_arg(args: &[Value], index: usize) -> Result<Document> {
    match args.get(index) {
        None | Some(Value::Null) => Ok(Document::new()),
        Some(value) => json_to_document(value),
    }
}

fn docs_to_result(docs: Vec<Document>) -> QueryResult {
    let page = documents_to_page(docs, 0);
    QueryResult::new(page.columns, page.rows)
}

fn value_result(value: Value) -> QueryResult {
    match value {
        Value::Array(items) => {
            let docs: Vec<Document> = items
                .iter()
                .map(|item| match item {
                    Value::Object(_) => json_to_document(item).unwrap_or_default(),
                    other => doc! { "value": mongodb::bson::to_bson(other).unwrap_or(Bson::Null) },
                })
                .collect();
            docs_to_result(docs)
        }
        Value::Object(_) => docs_to_result(vec![json_to_document(&value).unwrap_or_default()]),
        other => QueryResult::new(vec!["value".into()], vec![vec![other]]),
    }
}

/// 执行上下文：客户端 + 当前库 + 可选事务会话 + 评论标识（中止定位）。
pub(crate) struct MongoshContext<'a> {
    pub client: &'a Client,
    pub database: &'a str,
    pub comment: Option<String>,
}

/// 执行一条已解析语句，返回结果与（use 时的）新当前库。
pub(crate) async fn execute_mongosh(
    ctx: &MongoshContext<'_>,
    stmt: &MongoshStmt,
    limit: Option<usize>,
) -> Result<(QueryResult, Option<String>)> {
    match stmt {
        MongoshStmt::UseDb(db) => Ok((QueryResult::affected(0), Some(db.clone()))),
        MongoshStmt::GetCollectionNames => {
            let names = ctx
                .client
                .database(ctx.database)
                .list_collection_names()
                .await
                .map_err(|e| DbError::Query(format!("列出集合失败: {e}")))?;
            Ok((
                value_result(Value::Array(
                    names.into_iter().map(Value::String).collect(),
                )),
                None,
            ))
        }
        MongoshStmt::RunCommand(command) => {
            let command_doc = json_to_document(command)?;
            let reply = ctx
                .client
                .database(ctx.database)
                .run_command(command_doc)
                .await
                .map_err(|e| DbError::Query(format!("runCommand 失败: {e}")))?;
            Ok((docs_to_result(vec![reply]), None))
        }
        MongoshStmt::CreateCollection { name, options } => {
            let mut command = doc! { "create": name };
            if let Some(options) = options {
                let options_doc = json_to_document(options)?;
                for (k, v) in options_doc {
                    command.insert(k, v);
                }
            }
            ctx.client
                .database(ctx.database)
                .run_command(command)
                .await
                .map_err(|e| DbError::Query(format!("createCollection 失败: {e}")))?;
            Ok((QueryResult::affected(0), None))
        }
        MongoshStmt::Collection {
            collection,
            method,
            args,
            chain,
        } => {
            let result = execute_collection_method(ctx, collection, method, args, chain, limit)
                .await?;
            Ok((result, None))
        }
    }
}

async fn execute_collection_method(
    ctx: &MongoshContext<'_>,
    collection: &str,
    method: &str,
    args: &[Value],
    chain: &[(String, Vec<Value>)],
    limit: Option<usize>,
) -> Result<QueryResult> {
    let coll = ctx
        .client
        .database(ctx.database)
        .collection::<Document>(collection);
    let query_err = |what: &str, e: mongodb::error::Error| {
        DbError::Query(format!("{what} 失败: {e}"))
    };
    match method {
        "find" | "findOne" => {
            let filter = doc_arg(args, 0)?;
            let mut find = coll.find(filter);
            if let Some(projection) = args.get(1).filter(|v| !v.is_null()) {
                find = find.projection(json_to_document(projection)?);
            }
            let mut effective_limit = limit.map(|l| (l + 1) as i64);
            for (chain_method, chain_args) in chain {
                match chain_method.as_str() {
                    "sort" => find = find.sort(doc_arg(chain_args, 0)?),
                    "limit" => {
                        let n = chain_args
                            .first()
                            .and_then(Value::as_i64)
                            .ok_or_else(|| DbError::Query("limit 需要整数".into()))?;
                        effective_limit = Some(match effective_limit {
                            Some(cap) => cap.min(n),
                            None => n,
                        });
                    }
                    "skip" => {
                        let n = chain_args
                            .first()
                            .and_then(Value::as_u64)
                            .ok_or_else(|| DbError::Query("skip 需要非负整数".into()))?;
                        find = find.skip(n);
                    }
                    "batchSize" => {
                        let n = chain_args
                            .first()
                            .and_then(Value::as_u64)
                            .ok_or_else(|| DbError::Query("batchSize 需要正整数".into()))?;
                        find = find.batch_size(n as u32);
                    }
                    other => {
                        return Err(DbError::Unsupported(format!(
                            "find 链式方法 {other} 不支持（sort/limit/skip/batchSize）"
                        )))
                    }
                }
            }
            if method == "findOne" {
                effective_limit = Some(1);
            }
            if let Some(n) = effective_limit {
                find = find.limit(n);
            }
            if let Some(comment) = &ctx.comment {
                find = find.comment(comment.clone());
            }
            let mut cursor = find.await.map_err(|e| query_err("find", e))?;
            let mut docs = Vec::new();
            while let Some(doc) = cursor
                .try_next()
                .await
                .map_err(|e| query_err("读取 find 结果", e))?
            {
                docs.push(doc);
                if let Some(cap) = limit {
                    if docs.len() > cap {
                        break;
                    }
                }
            }
            let mut result = docs_to_result(docs);
            if let Some(cap) = limit {
                if result.rows.len() > cap {
                    result.rows.truncate(cap);
                    result.truncated = true;
                    result.row_limit = Some(cap);
                }
            }
            Ok(result)
        }
        "aggregate" => {
            let pipeline_value = args.first().cloned().unwrap_or(Value::Array(vec![]));
            let stages: Vec<Document> = match pipeline_value {
                Value::Array(items) => items
                    .iter()
                    .map(json_to_document)
                    .collect::<Result<Vec<_>>>()?,
                _ => return Err(DbError::Query("aggregate 参数必须是数组".into())),
            };
            let mut aggregate = coll.aggregate(stages);
            if let Some(comment) = &ctx.comment {
                aggregate = aggregate.comment(comment.clone());
            }
            let mut cursor = aggregate.await.map_err(|e| query_err("aggregate", e))?;
            let cap = limit.unwrap_or(1000);
            let mut docs = Vec::new();
            while docs.len() <= cap {
                match cursor
                    .try_next()
                    .await
                    .map_err(|e| query_err("读取 aggregate 结果", e))?
                {
                    Some(doc) => docs.push(doc),
                    None => break,
                }
            }
            let mut result = docs_to_result(docs);
            if result.rows.len() > cap {
                result.rows.truncate(cap);
                result.truncated = true;
                result.row_limit = Some(cap);
            }
            Ok(result)
        }
        "insertOne" => {
            let document = doc_arg(args, 0)?;
            let result = coll
                .insert_one(document)
                .await
                .map_err(|e| query_err("insertOne", e))?;
            Ok(value_result(json!({
                "acknowledged": true,
                "insertedId": bson_to_json(&result.inserted_id),
            })))
        }
        "insertMany" => {
            let items = match args.first() {
                Some(Value::Array(items)) => items.clone(),
                _ => return Err(DbError::Query("insertMany 参数必须是数组".into())),
            };
            let documents: Vec<Document> = items
                .iter()
                .map(json_to_document)
                .collect::<Result<Vec<_>>>()?;
            let result = coll
                .insert_many(documents)
                .await
                .map_err(|e| query_err("insertMany", e))?;
            let mut result = value_result(json!({
                "acknowledged": true,
                "insertedCount": result.inserted_ids.len(),
            }));
            result.affected = result.rows.len() as u64;
            Ok(result)
        }
        "updateOne" | "updateMany" | "replaceOne" => {
            let filter = doc_arg(args, 0)?;
            let update = doc_arg(args, 1)?;
            let upsert = args
                .get(2)
                .and_then(|v| v.get("upsert"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let result = match method {
                "updateOne" => coll
                    .update_one(filter, update)
                    .upsert(upsert)
                    .await
                    .map_err(|e| query_err("updateOne", e))?,
                "updateMany" => coll
                    .update_many(filter, update)
                    .upsert(upsert)
                    .await
                    .map_err(|e| query_err("updateMany", e))?,
                _ => coll
                    .replace_one(filter, update)
                    .upsert(upsert)
                    .await
                    .map_err(|e| query_err("replaceOne", e))?,
            };
            let mut out = value_result(json!({
                "acknowledged": true,
                "matchedCount": result.matched_count,
                "modifiedCount": result.modified_count,
                "upsertedId": result.upserted_id.as_ref().map(bson_to_json),
            }));
            out.affected = result.modified_count;
            Ok(out)
        }
        "deleteOne" | "deleteMany" => {
            let filter = doc_arg(args, 0)?;
            let result = if method == "deleteOne" {
                coll.delete_one(filter)
                    .await
                    .map_err(|e| query_err("deleteOne", e))?
            } else {
                coll.delete_many(filter)
                    .await
                    .map_err(|e| query_err("deleteMany", e))?
            };
            let mut out = value_result(json!({
                "acknowledged": true,
                "deletedCount": result.deleted_count,
            }));
            out.affected = result.deleted_count;
            Ok(out)
        }
        "bulkWrite" => {
            let operations = match args.first() {
                Some(Value::Array(items)) => items.clone(),
                _ => return Err(DbError::Query("bulkWrite 参数必须是数组".into())),
            };
            // 逐项真执行并汇总（驱动 bulk API 形状复杂，逐项语义等价且错误定位准）
            let mut inserted = 0u64;
            let mut modified = 0u64;
            let mut deleted = 0u64;
            for (index, operation) in operations.iter().enumerate() {
                let (op_name, op_args) = operation
                    .as_object()
                    .and_then(|obj| obj.iter().next())
                    .ok_or_else(|| DbError::Query(format!("bulkWrite 第 {} 项形状错误", index + 1)))?;
                let outcome = Box::pin(execute_collection_method(
                    ctx,
                    collection,
                    op_name,
                    &bulk_op_args(op_name, op_args),
                    &[],
                    None,
                ))
                .await
                .map_err(|e| {
                    DbError::Query(format!("bulkWrite 第 {} 项（{op_name}）失败: {e}", index + 1))
                })?;
                match op_name.as_str() {
                    "insertOne" => inserted += 1,
                    "updateOne" | "updateMany" | "replaceOne" => modified += outcome.affected,
                    "deleteOne" | "deleteMany" => deleted += outcome.affected,
                    _ => {}
                }
            }
            let mut out = value_result(json!({
                "acknowledged": true,
                "insertedCount": inserted,
                "modifiedCount": modified,
                "deletedCount": deleted,
            }));
            out.affected = inserted + modified + deleted;
            Ok(out)
        }
        "createIndex" => {
            let keys = doc_arg(args, 0)?;
            let mut options = mongodb::options::IndexOptions::default();
            if let Some(opts) = args.get(1).filter(|v| !v.is_null()) {
                options.name = opts.get("name").and_then(Value::as_str).map(str::to_string);
                options.unique = opts.get("unique").and_then(Value::as_bool);
                options.sparse = opts.get("sparse").and_then(Value::as_bool);
                options.expire_after = opts
                    .get("expireAfterSeconds")
                    .and_then(Value::as_u64)
                    .map(Duration::from_secs);
            }
            let index = mongodb::IndexModel::builder()
                .keys(keys)
                .options(options)
                .build();
            let name = coll
                .create_index(index)
                .await
                .map_err(|e| query_err("createIndex", e))?;
            Ok(value_result(json!({ "createdIndex": name.index_name })))
        }
        "getIndexes" | "listIndexes" => {
            // 集合不存在（NamespaceNotFound）与驱动 list_indexes 一致回空数组
            let mut cursor = match coll.list_indexes().await {
                Ok(cursor) => cursor,
                Err(e) if crate::ops::is_namespace_not_found(e.kind.as_ref()) => {
                    return Ok(value_result(Value::Array(Vec::new())));
                }
                Err(e) => return Err(query_err("getIndexes", e)),
            };
            let mut indexes = Vec::new();
            loop {
                let index = match cursor.try_next().await {
                    Ok(Some(index)) => index,
                    Ok(None) => break,
                    Err(e) if crate::ops::is_namespace_not_found(e.kind.as_ref()) => {
                        return Ok(value_result(Value::Array(Vec::new())));
                    }
                    Err(e) => return Err(query_err("getIndexes", e)),
                };
                let mut obj = serde_json::Map::new();
                obj.insert(
                    "key".to_string(),
                    bson_to_json(&mongodb::bson::Bson::Document(index.keys.clone())),
                );
                if let Some(options) = &index.options {
                    if let Some(name) = &options.name {
                        obj.insert("name".to_string(), json!(name));
                    }
                    if let Some(unique) = options.unique {
                        obj.insert("unique".to_string(), json!(unique));
                    }
                    if let Some(sparse) = options.sparse {
                        obj.insert("sparse".to_string(), json!(sparse));
                    }
                    if let Some(expire) = options.expire_after {
                        obj.insert("expireAfterSeconds".to_string(), json!(expire.as_secs()));
                    }
                }
                indexes.push(Value::Object(obj));
            }
            Ok(value_result(Value::Array(indexes)))
        }
        "dropIndex" => {
            let name = args
                .first()
                .and_then(Value::as_str)
                .ok_or_else(|| DbError::Query("dropIndex 需要索引名".into()))?;
            coll.drop_index(name)
                .await
                .map_err(|e| query_err("dropIndex", e))?;
            Ok(QueryResult::affected(0))
        }
        "countDocuments" => {
            let filter = doc_arg(args, 0)?;
            let count = coll
                .count_documents(filter)
                .await
                .map_err(|e| query_err("countDocuments", e))?;
            Ok(value_result(json!(count)))
        }
        "distinct" => {
            let field = args
                .first()
                .and_then(Value::as_str)
                .ok_or_else(|| DbError::Query("distinct 需要字段名".into()))?;
            let filter = doc_arg(args, 1)?;
            let values = coll
                .distinct(field, filter)
                .await
                .map_err(|e| query_err("distinct", e))?;
            Ok(value_result(Value::Array(
                values.iter().map(bson_to_json).collect(),
            )))
        }
        "drop" => {
            coll.drop().await.map_err(|e| query_err("drop", e))?;
            Ok(QueryResult::affected(0))
        }
        "renameCollection" => {
            let target = args
                .first()
                .and_then(Value::as_str)
                .ok_or_else(|| DbError::Query("renameCollection 需要目标名".into()))?;
            let drop_target = args
                .get(1)
                .and_then(Value::as_bool)
                .unwrap_or(false);
            ctx.client
                .database("admin")
                .run_command(doc! {
                    "renameCollection": format!("{}.{}", ctx.database, collection),
                    "to": format!("{}.{}", ctx.database, target),
                    "dropTarget": drop_target,
                })
                .await
                .map_err(|e| query_err("renameCollection", e))?;
            Ok(QueryResult::affected(0))
        }
        "explain" => {
            // db.coll.explain("executionStats").find(...) 或 find(...).explain()
            let verbosity = args
                .first()
                .and_then(Value::as_str)
                .unwrap_or("executionStats");
            let (inner_method, inner_args) = if chain.is_empty() {
                ("find", vec![Value::Object(Default::default())])
            } else {
                let (name, chain_args) = &chain[0];
                (name.as_str(), chain_args.clone())
            };
            let command = match inner_method {
                "find" => doc! {
                    "explain": { "find": collection, "filter": doc_arg(&inner_args, 0)? },
                    "verbosity": verbosity,
                },
                "aggregate" => {
                    let stages: Vec<Bson> = match inner_args.first() {
                        Some(Value::Array(items)) => items
                            .iter()
                            .map(|item| {
                                json_to_document(item).map(Bson::Document)
                            })
                            .collect::<Result<Vec<_>>>()?,
                        _ => vec![],
                    };
                    doc! {
                        "explain": { "aggregate": collection, "pipeline": stages, "cursor": {} },
                        "verbosity": verbosity,
                    }
                }
                other => {
                    return Err(DbError::Unsupported(format!(
                        "explain 只支持 find/aggregate，不支持 {other}"
                    )))
                }
            };
            let reply = ctx
                .client
                .database(ctx.database)
                .run_command(command)
                .await
                .map_err(|e| query_err("explain", e))?;
            Ok(docs_to_result(vec![reply]))
        }
        other => Err(DbError::Unsupported(format!(
            "mongosh 方法 {other} 不支持（find/aggregate/insertOne/insertMany/updateOne/updateMany/replaceOne/deleteOne/deleteMany/bulkWrite/createIndex/getIndexes/dropIndex/countDocuments/distinct/drop/renameCollection/explain）"
        ))),
    }
}

/// bulkWrite 单项参数形状 -> 方法参数列表。
fn bulk_op_args(op_name: &str, op: &Value) -> Vec<Value> {
    match op_name {
        "insertOne" => vec![op.get("document").cloned().unwrap_or(Value::Null)],
        "updateOne" | "updateMany" | "replaceOne" => vec![
            op.get("filter").cloned().unwrap_or(Value::Null),
            op.get("update")
                .or_else(|| op.get("replacement"))
                .cloned()
                .unwrap_or(Value::Null),
            json!({ "upsert": op.get("upsert").and_then(Value::as_bool).unwrap_or(false) }),
        ],
        "deleteOne" | "deleteMany" => vec![op.get("filter").cloned().unwrap_or(Value::Null)],
        _ => vec![],
    }
}

/// 写方法判定（会话补偿批/只读拦截用）。
pub(crate) fn is_write_method(method: &str) -> bool {
    matches!(
        method,
        "insertOne"
            | "insertMany"
            | "updateOne"
            | "updateMany"
            | "replaceOne"
            | "deleteOne"
            | "deleteMany"
            | "bulkWrite"
            | "createIndex"
            | "dropIndex"
            | "drop"
            | "renameCollection"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_find_chain_and_relaxed_json() {
        let stmt =
            parse_mongosh("db.users.find({age: {$gt: 18}, name: 'a'}).sort({age: -1}).limit(5)")
                .unwrap();
        match stmt {
            MongoshStmt::Collection {
                collection,
                method,
                args,
                chain,
            } => {
                assert_eq!(collection, "users");
                assert_eq!(method, "find");
                assert_eq!(args[0]["age"]["$gt"], json!(18));
                assert_eq!(args[0]["name"], json!("a"));
                assert_eq!(chain[0].0, "sort");
                assert_eq!(chain[1].1[0], json!(5));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parse_object_id_and_use() {
        let stmt = parse_mongosh(
            "db.users.findOne({_id: ObjectId(\"507f1f77bcf86cd799439011\")})",
        )
        .unwrap();
        match stmt {
            MongoshStmt::Collection { args, .. } => {
                assert_eq!(args[0]["_id"]["$oid"], json!("507f1f77bcf86cd799439011"));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            parse_mongosh("use app").unwrap(),
            MongoshStmt::UseDb("app".into())
        );
        assert_eq!(split_mongosh("db.a.find({x:';'}); db.b.find({})").len(), 2);
    }
}
