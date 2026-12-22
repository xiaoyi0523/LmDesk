//! 非 SQL 种类导入导出（审计数据源第 10 条）：Mongo/ES/Redis/TDengine
//! 的结构（DDL）导出脚本与 CSV/JSON 导入，全部经驱动 execute 的
//! 原生通道（mongosh / REST 控制台 / Redis 命令 / TD SQL）真执行，
//! 导出脚本可由 import_sql 原样导回。

use super::*;

fn json_text(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_string())
}

fn first_cell(result: &QueryResult) -> Option<&Value> {
    result.rows.first().and_then(|r| r.first())
}

/// Mongo 结构导出：createCollection（含 validator/options）+ createIndex 逐条。
pub(crate) async fn mongo_ddl(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    database: Option<&str>,
    collection: &str,
) -> Result<String> {
    let db = database
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| params.database.as_deref().map(str::trim).filter(|s| !s.is_empty()))
        .ok_or_else(|| DbError::Query("Mongo DDL 导出需要库名（schema）".to_string()))?;
    let prefix = format!("use {db}\n");
    let info = query_one(
        driver,
        params,
        &format!(
            "{prefix}db.runCommand({{\"listCollections\":1,\"filter\":{{\"name\":{}}}}})",
            json_text(&Value::String(collection.to_string()))
        ),
    )
    .await?;
    // runCommand 回复整文档一行：cursor.firstBatch[0].options
    let mut options = Value::Null;
    let mut exists = false;
    if let Some(doc) = first_cell(&info) {
        if let Some(batch) = doc
            .get("cursor")
            .and_then(|c| c.get("firstBatch"))
            .and_then(Value::as_array)
        {
            if let Some(entry) = batch.first() {
                exists = true;
                options = entry.get("options").cloned().unwrap_or(Value::Null);
            }
        }
    }
    if !exists {
        return Err(DbError::Query(format!("集合 {db}.{collection} 不存在")));
    }
    let mut out = format!("// Mongo 集合结构：{db}.{collection}\n{prefix}");
    if options.is_null() || options.as_object().map(|o| o.is_empty()).unwrap_or(false) {
        out.push_str(&format!(
            "db.createCollection({})",
            json_text(&Value::String(collection.to_string()))
        ));
    } else {
        out.push_str(&format!(
            "db.createCollection({}, {})",
            json_text(&Value::String(collection.to_string())),
            serde_json::to_string_pretty(&options).unwrap_or_else(|_| json_text(&options))
        ));
    }
    // 索引（_id_ 默认索引跳过，建集合自动生成）
    let indexes = query_one(
        driver,
        params,
        &format!(
            "{prefix}db.getCollection({}).getIndexes()",
            json_text(&Value::String(collection.to_string()))
        ),
    )
    .await?;
    if let Some(Value::Array(items)) = first_cell(&indexes) {
        for index in items {
            let name = index.get("name").and_then(Value::as_str).unwrap_or("");
            if name == "_id_" {
                continue;
            }
            let Some(key) = index.get("key") else { continue };
            let mut opts = serde_json::Map::new();
            for field in ["name", "unique", "sparse", "expireAfterSeconds"] {
                if let Some(v) = index.get(field) {
                    opts.insert(field.to_string(), v.clone());
                }
            }
            out.push_str(&format!(
                ";\ndb.getCollection({}).createIndex({}, {})",
                json_text(&Value::String(collection.to_string())),
                json_text(key),
                json_text(&Value::Object(opts))
            ));
        }
    }
    Ok(out)
}

/// ES 结构导出：GET /{index} 的 settings/mappings/aliases 拼 PUT 脚本
/// （删 uuid/creation_date 等集群内部字段，settings 只留可重建项）。
pub(crate) async fn es_ddl(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    index: &str,
) -> Result<String> {
    let result = query_one(driver, params, &format!("GET /{index}")).await?;
    let doc = first_cell(&result).cloned().unwrap_or(Value::Null);
    let entry = doc
        .get(index)
        .cloned()
        .or_else(|| doc.as_object().and_then(|o| o.values().next().cloned()))
        .ok_or_else(|| DbError::Query(format!("索引 {index} 不存在或回复形状异常")))?;
    let mut body = serde_json::Map::new();
    if let Some(settings) = entry.get("settings").and_then(|s| s.get("index")) {
        let mut kept = serde_json::Map::new();
        for field in [
            "number_of_shards",
            "number_of_replicas",
            "refresh_interval",
            "max_result_window",
            "analysis",
        ] {
            if let Some(v) = settings.get(field) {
                kept.insert(field.to_string(), v.clone());
            }
        }
        if !kept.is_empty() {
            body.insert(
                "settings".to_string(),
                Value::Object(kept.into_iter().collect()),
            );
        }
    }
    if let Some(mappings) = entry.get("mappings") {
        body.insert("mappings".to_string(), mappings.clone());
    }
    if let Some(aliases) = entry.get("aliases") {
        if aliases.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
            body.insert("aliases".to_string(), aliases.clone());
        }
    }
    Ok(format!(
        "// Elasticsearch 索引结构：{index}\nPUT /{index}\n{}",
        serde_json::to_string_pretty(&Value::Object(body)).unwrap_or_default()
    ))
}

fn redis_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_graphic() && c != '"' && c != '\\' && c != '\'')
    {
        arg.to_string()
    } else {
        json_text(&Value::String(arg.to_string()))
    }
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Redis 结构/键导出：table 为 key 或前缀 pattern，逐键 TYPE/TTL/值
/// 生成可导回的命令脚本（上限 1000 键，截断如实注释）。
pub(crate) async fn redis_ddl(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
) -> Result<String> {
    let select = schema
        .and_then(|s| s.trim().trim_start_matches("db").parse::<u8>().ok())
        .map(|db| format!("SELECT {db}\n"))
        .unwrap_or_default();
    let pattern = if table.contains('*') {
        table.to_string()
    } else {
        format!("{table}*")
    };
    // SCAN 分页收键
    let mut keys: Vec<String> = Vec::new();
    let mut cursor = "0".to_string();
    loop {
        let result = query_one(
            driver,
            params,
            &format!(
                "{select}SCAN {cursor} MATCH {} COUNT 500",
                redis_quote(&pattern)
            ),
        )
        .await?;
        // 回复 [cursor, [keys...]] 展开为两行
        let next = result
            .rows
            .first()
            .and_then(|r| r.first())
            .map(value_text)
            .unwrap_or_else(|| "0".to_string());
        if let Some(Value::Array(batch)) = result.rows.get(1).and_then(|r| r.first()) {
            keys.extend(batch.iter().map(value_text));
        }
        cursor = next;
        if cursor == "0" || keys.len() >= 1000 {
            break;
        }
    }
    keys.sort();
    keys.dedup();
    let truncated = keys.len() > 1000;
    keys.truncate(1000);
    if keys.is_empty() {
        return Err(DbError::Query(format!(
            "未找到匹配 {pattern} 的键（表/前缀不存在）"
        )));
    }
    let mut out = format!("// Redis 键结构与值：{pattern}（{} 键）\n{select}", keys.len());
    if truncated {
        out.push_str("// 注意：键数超过 1000，仅导出前 1000 个\n");
    }
    for key in &keys {
        let ty = query_one(driver, params, &format!("{select}TYPE {}", redis_quote(key)))
            .await
            .ok()
            .and_then(|r| first_cell(&r).map(value_text))
            .unwrap_or_default();
        let ttl = query_one(driver, params, &format!("{select}TTL {}", redis_quote(key)))
            .await
            .ok()
            .and_then(|r| first_cell(&r).and_then(|v| v.as_i64()))
            .unwrap_or(-1);
        let read_cmd = match ty.as_str() {
            "string" => format!("GET {}", redis_quote(key)),
            "hash" => format!("HGETALL {}", redis_quote(key)),
            "list" => format!("LRANGE {} 0 -1", redis_quote(key)),
            "set" => format!("SMEMBERS {}", redis_quote(key)),
            "zset" => format!("ZRANGE {} 0 -1 WITHSCORES", redis_quote(key)),
            "stream" => format!("XRANGE {} - +", redis_quote(key)),
            "ReJSON-RL" | "json" => format!("JSON.GET {}", redis_quote(key)),
            other => {
                out.push_str(&format!(
                    "// {key} 类型 {other} 无通用读命令，跳过值导出\n"
                ));
                continue;
            }
        };
        let value = query_one(driver, params, &format!("{select}{read_cmd}"))
            .await
            .ok()
            .and_then(|r| first_cell(&r).cloned())
            .unwrap_or(Value::Null);
        let write = match ty.as_str() {
            "string" => format!(
                "SET {} {}",
                redis_quote(key),
                redis_quote(&value_text(&value))
            ),
            "hash" => {
                let flat: Vec<String> = match &value {
                    Value::Array(items) => items.iter().map(value_text).collect(),
                    Value::Object(map) => map
                        .iter()
                        .flat_map(|(k, v)| [k.clone(), value_text(v)])
                        .collect(),
                    _ => Vec::new(),
                };
                format!(
                    "HSET {} {}",
                    redis_quote(key),
                    flat.iter().map(|a| redis_quote(a)).collect::<Vec<_>>().join(" ")
                )
            }
            "list" | "set" => {
                let items: Vec<String> = match &value {
                    Value::Array(items) => items.iter().map(value_text).collect(),
                    _ => Vec::new(),
                };
                let cmd = if ty == "list" { "RPUSH" } else { "SADD" };
                format!(
                    "{cmd} {} {}",
                    redis_quote(key),
                    items.iter().map(|a| redis_quote(a)).collect::<Vec<_>>().join(" ")
                )
            }
            "zset" => {
                // ZRANGE WITHSCORES 平铺 [member, score, ...] → ZADD score member
                let flat: Vec<String> = match &value {
                    Value::Array(items) => items.iter().map(value_text).collect(),
                    _ => Vec::new(),
                };
                let pairs: Vec<String> = flat
                    .chunks(2)
                    .filter(|c| c.len() == 2)
                    .map(|c| format!("{} {}", redis_quote(&c[1]), redis_quote(&c[0])))
                    .collect();
                format!("ZADD {} {}", redis_quote(key), pairs.join(" "))
            }
            "ReJSON-RL" | "json" => format!(
                "JSON.SET {} $ {}",
                redis_quote(key),
                redis_quote(&value_text(&value))
            ),
            _ => format!("// {key} stream 条目见 JSON 导出，命令脚本不重建"),
        };
        out.push_str(&write);
        out.push('\n');
        if ttl > 0 {
            out.push_str(&format!("EXPIRE {} {ttl}\n", redis_quote(key)));
        }
    }
    Ok(out.trim_end().to_string())
}

/// TDengine 结构导出：SHOW CREATE TABLE，失败时 ins_columns 自拼。
pub(crate) async fn td_ddl(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
) -> Result<String> {
    let qualified = match schema.map(str::trim).filter(|s| !s.is_empty()) {
        Some(db) => format!("`{db}`.`{table}`"),
        None => format!("`{table}`"),
    };
    if let Ok(result) = query_one(driver, params, &format!("SHOW CREATE TABLE {qualified}")).await
    {
        if let Some(sql) = extract_create_sql(&result) {
            return Ok(sql.trim_end().trim_end_matches(';').to_string());
        }
    }
    let db = schema
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| params.database.as_deref())
        .ok_or_else(|| DbError::Query("TDengine DDL 导出需要库名（schema）".to_string()))?;
    let result = query_one(
        driver,
        params,
        &format!(
            "SELECT col_name, col_type, col_length, col_source FROM information_schema.ins_columns \
             WHERE db_name = {} AND table_name = {} ORDER BY col_id",
            string_literal("tdengine", db),
            string_literal("tdengine", table)
        ),
    )
    .await?;
    if result.rows.is_empty() {
        return Err(DbError::Query(format!("表 {db}.{table} 不存在")));
    }
    let mut cols = Vec::new();
    let mut tags = Vec::new();
    for row in &result.rows {
        let name = row.first().and_then(cell_string).unwrap_or_default();
        let ty = row.get(1).and_then(cell_string).unwrap_or_default();
        let len = row.get(2).and_then(cell_i64).unwrap_or(0);
        let source = row.get(3).and_then(cell_string).unwrap_or_default();
        let rendered = if len > 0 && matches!(ty.to_ascii_uppercase().as_str(), "BINARY" | "NCHAR" | "VARCHAR" | "VARBINARY" | "GEOMETRY") {
            format!("`{name}` {ty}({len})")
        } else {
            format!("`{name}` {ty}")
        };
        if source.eq_ignore_ascii_case("tag") {
            tags.push(rendered);
        } else {
            cols.push(rendered);
        }
    }
    if tags.is_empty() {
        Ok(format!(
            "CREATE TABLE `{db}`.`{table}` ({})",
            cols.join(", ")
        ))
    } else {
        Ok(format!(
            "CREATE STABLE `{db}`.`{table}` ({}) TAGS ({})",
            cols.join(", "),
            tags.join(", ")
        ))
    }
}

/// CSV 文档导入（Mongo/ES/Redis）：逐批真执行，失败逐项收集。
pub(crate) async fn import_csv_documents(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
    content: &str,
    has_header: bool,
) -> Result<ImportCsvReport> {
    let (docs, row_errors) = csv_to_documents(content, has_header)?;
    let mut report = ImportCsvReport::default();
    for error in row_errors {
        report.failed += 1;
        if report.errors.len() < MAX_REPORT_ERRORS {
            report.errors.push(CsvImportError {
                row: error.index,
                error: error.error,
            });
        }
    }
    let doc_report = import_document_values(driver, params, schema, table, docs).await?;
    report.inserted = doc_report.inserted;
    report.failed += doc_report.failed;
    for error in doc_report.errors {
        if report.errors.len() < MAX_REPORT_ERRORS {
            report.errors.push(CsvImportError {
                row: error.index,
                error: error.error,
            });
        }
    }
    Ok(report)
}

/// JSON 文档导入（Mongo/ES/Redis 与 SQL 表统一入口）。
pub async fn import_json_documents(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
    content: &str,
) -> Result<DocumentImportReport> {
    let docs = parse_json_documents(content)?;
    let numbered: Vec<(usize, Value)> = docs.into_iter().enumerate().map(|(i, d)| (i + 1, d)).collect();
    import_document_values(driver, params, schema, table, numbered).await
}

fn infer_es_mapping(docs: &[(usize, Value)]) -> Value {
    let mut properties = serde_json::Map::new();
    for (_, doc) in docs {
        if let Some(map) = doc.as_object() {
            for (field, value) in map {
                let ty = match value {
                    Value::Bool(_) => "boolean",
                    Value::Number(n) if n.is_i64() || n.is_u64() => "long",
                    Value::Number(_) => "double",
                    Value::String(s) => {
                        // ISO 日期外观 → date，其余 keyword+text 双字段由 ES 默认动态映射更合适，
                        // 这里只给 date/keyword 明确类型
                        if s.len() >= 10
                            && s.as_bytes().get(4) == Some(&b'-')
                            && s.as_bytes().get(7) == Some(&b'-')
                        {
                            "date"
                        } else {
                            "keyword"
                        }
                    }
                    Value::Object(_) => "object",
                    Value::Array(_) => continue,
                    Value::Null => continue,
                };
                properties
                    .entry(field.clone())
                    .or_insert_with(|| serde_json::json!({ "type": ty }));
            }
        }
    }
    serde_json::json!({ "mappings": { "properties": properties } })
}

/// 文档值落库：按 kind 分发 mongosh insertMany / ES _bulk / Redis HSET，
/// SQL 种类按文档字段并集拼 INSERT。
pub(crate) async fn import_document_values(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
    docs: Vec<(usize, Value)>,
) -> Result<DocumentImportReport> {
    let mut report = DocumentImportReport::default();
    if docs.is_empty() {
        return Ok(report);
    }
    match canonical_kind(driver.kind()) {
        Some("mongo") => {
            let db = schema
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| params.database.as_deref())
                .ok_or_else(|| DbError::Query("Mongo 导入需要库名（schema）".to_string()))?;
            for batch in docs.chunks(500) {
                let array: Vec<Value> = batch.iter().map(|(_, d)| d.clone()).collect();
                let stmt = format!(
                    "use {db}\ndb.getCollection({}).insertMany({}, {{\"ordered\":false}})",
                    json_text(&Value::String(table.to_string())),
                    json_text(&Value::Array(array))
                );
                match driver.execute(params, &stmt).await {
                    Ok(results) => {
                        let inserted = results.first().map(|r| r.affected).unwrap_or(0);
                        if inserted as usize == batch.len() || inserted == 0 {
                            // insertMany affected 为插入数；0 可能是驱动未回填，按整批成功计
                            report.inserted += batch.len() as u64;
                        } else {
                            report.inserted += inserted;
                            for (row, _) in &batch[inserted as usize..] {
                                report.push_error(*row, "insertMany 部分失败（ordered=false）".into());
                            }
                        }
                    }
                    Err(_) => {
                        // 整批失败降级逐条定位
                        for (row, doc) in batch {
                            let single = format!(
                                "use {db}\ndb.getCollection({}).insertOne({})",
                                json_text(&Value::String(table.to_string())),
                                json_text(doc)
                            );
                            match driver.execute(params, &single).await {
                                Ok(_) => report.inserted += 1,
                                Err(e) => report.push_error(*row, e.to_string()),
                            }
                        }
                    }
                }
            }
        }
        Some("elasticsearch") => {
            // mapping 推断建索引（已存在则忽略错误继续 bulk）
            let mapping = infer_es_mapping(&docs);
            let _ = driver
                .execute(params, &format!("PUT /{table}\n{}", json_text(&mapping)))
                .await;
            for batch in docs.chunks(500) {
                let mut ndjson = String::new();
                for (_, doc) in batch {
                    ndjson.push_str("{\"index\":{}}\n");
                    ndjson.push_str(&json_text(doc));
                    ndjson.push('\n');
                }
                let stmt = format!("POST /{table}/_bulk\n{ndjson}");
                match driver.execute(params, &stmt).await {
                    Ok(results) => {
                        // rest 层把 _bulk items 逐项展开为行，失败行含 error 字段
                        let rows = results.first().map(|r| r.rows.clone()).unwrap_or_default();
                        if rows.len() == batch.len() {
                            for ((row, _), result_row) in batch.iter().zip(rows.iter()) {
                                let cell = result_row.first().cloned().unwrap_or(Value::Null);
                                let failed = cell.get("error").is_some()
                                    || cell
                                        .get("status")
                                        .and_then(Value::as_u64)
                                        .map(|s| s >= 300)
                                        .unwrap_or(false);
                                if failed {
                                    report.push_error(
                                        *row,
                                        cell.get("error")
                                            .map(json_text)
                                            .unwrap_or_else(|| "bulk 写入失败".into()),
                                    );
                                } else {
                                    report.inserted += 1;
                                }
                            }
                        } else {
                            report.inserted += batch.len() as u64;
                        }
                    }
                    Err(e) => {
                        for (row, _) in batch {
                            report.push_error(*row, e.to_string());
                        }
                    }
                }
            }
        }
        Some("redis") => {
            let select = schema
                .and_then(|s| s.trim().trim_start_matches("db").parse::<u8>().ok())
                .map(|db| format!("SELECT {db}\n"))
                .unwrap_or_default();
            for (row, doc) in &docs {
                let Some(map) = doc.as_object() else {
                    report.push_error(*row, "文档不是对象".into());
                    continue;
                };
                let key_value = map
                    .get("key")
                    .or_else(|| map.get("id"))
                    .map(value_text)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| row.to_string());
                let key = format!("{table}:{key_value}");
                let mut args: Vec<String> = Vec::new();
                for (field, value) in map {
                    if value.is_null() {
                        continue;
                    }
                    args.push(redis_quote(field));
                    args.push(redis_quote(&value_text(value)));
                }
                if args.is_empty() {
                    report.push_error(*row, "文档无可写字段".into());
                    continue;
                }
                let stmt = format!("{select}HSET {} {}", redis_quote(&key), args.join(" "));
                match driver.execute(params, &stmt).await {
                    Ok(_) => report.inserted += 1,
                    Err(e) => report.push_error(*row, e.to_string()),
                }
            }
        }
        _ => {
            // SQL 表：字段并集为列，缺失补 NULL，逐批 INSERT
            let mut columns: Vec<String> = Vec::new();
            for (_, doc) in &docs {
                if let Some(map) = doc.as_object() {
                    for field in map.keys() {
                        if !columns.contains(field) {
                            columns.push(field.clone());
                        }
                    }
                }
            }
            if columns.is_empty() {
                return Err(DbError::Other("文档无字段，无法导入".to_string()));
            }
            for batch in docs.chunks(CSV_IMPORT_BATCH) {
                let rows: Vec<Vec<Value>> = batch
                    .iter()
                    .map(|(_, doc)| {
                        columns
                            .iter()
                            .map(|c| doc.get(c).cloned().unwrap_or(Value::Null))
                            .collect()
                    })
                    .collect();
                let sql = build_insert(driver.kind(), schema, table, &columns, &rows);
                match driver.execute(params, &sql).await {
                    Ok(_) => report.inserted += batch.len() as u64,
                    Err(_) => {
                        for ((row, _), values) in batch.iter().zip(rows.iter()) {
                            let single = build_insert(
                                driver.kind(),
                                schema,
                                table,
                                &columns,
                                std::slice::from_ref(values),
                            );
                            match driver.execute(params, &single).await {
                                Ok(_) => report.inserted += 1,
                                Err(e) => report.push_error(*row, e.to_string()),
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(report)
}
