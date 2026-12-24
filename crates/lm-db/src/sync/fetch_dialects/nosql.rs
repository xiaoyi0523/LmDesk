use super::*;

pub(crate) async fn fetch_schema_cassandra(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema)
        .or_else(|| clean_filter(p.database.as_deref()))
        .ok_or_else(|| DbError::Query("未指定 keyspace".into()))?
        .to_string();
    let lit = sql_literal("cassandra", &database);
    let columns = query_one(
        driver,
        p,
        &format!(
            "SELECT table_name, column_name, type, kind, position \
             FROM system_schema.columns WHERE keyspace_name = {lit}"
        ),
    )
    .await?;
    let mut builder = SchemaBuilder::new();
    let mut rows: Vec<Vec<Value>> = columns.rows.clone();
    rows.sort_by(|a, b| {
        let key = |r: &Vec<Value>| {
            (
                r.first().and_then(cell_string).unwrap_or_default(),
                cell_i64(r.get(4).unwrap_or(&Value::Null)).unwrap_or(0),
            )
        };
        key(a).cmp(&key(b))
    });
    for row in &rows {
        let (Some(table), Some(name), Some(data_type)) = (
            row.first().and_then(cell_string),
            row.get(1).and_then(cell_string),
            row.get(2).and_then(cell_string),
        ) else {
            continue;
        };
        let kind = row.get(3).and_then(cell_string).unwrap_or_default();
        let pk = matches!(kind.as_str(), "partition_key" | "clustering");
        let mut column = col(name, data_type, !pk, None, pk, None);
        if pk {
            column.comment = Some(kind);
        }
        builder.table_mut(&table).columns.push(column);
    }
    if let Ok(indexes) = query_one(
        driver,
        p,
        &format!(
            "SELECT table_name, index_name, options FROM system_schema.indexes \
             WHERE keyspace_name = {lit}"
        ),
    )
    .await
    {
        for row in &indexes.rows {
            let (Some(table), Some(name)) = (
                row.first().and_then(cell_string),
                row.get(1).and_then(cell_string),
            ) else {
                continue;
            };
            // options 是 map，target 键为被索引列
            let target = row
                .get(2)
                .and_then(|v| v.get("target"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
            if let Some(t) = builder.existing_mut(&table) {
                t.indexes.push(IndexSchema {
                    name,
                    columns: target.into_iter().collect(),
                    unique: false,
                });
            }
        }
    }
    Ok(finish(database, builder))
}

/// Mongo：集合 + 多文档采样字段（经驱动 mongosh 执行通道）。
pub(crate) async fn fetch_schema_mongo(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema)
        .or_else(|| clean_filter(p.database.as_deref()))
        .ok_or_else(|| DbError::Query("未指定数据库".into()))?
        .to_string();
    let collections = query_one(
        driver,
        p,
        &format!(
            "db.getSiblingDB({}).getCollectionNames()",
            serde_json::to_string(&database).unwrap_or_default()
        ),
    )
    .await?;
    let names: Vec<String> = collections
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(cell_string))
        .collect();
    let mut builder = SchemaBuilder::new();
    for name in names {
        let sample = query_one(
            driver,
            p,
            &format!(
                "db.getSiblingDB({}).{}.aggregate([{{ $sample: {{ size: 100 }} }}])",
                serde_json::to_string(&database).unwrap_or_default(),
                name
            ),
        )
        .await
        .unwrap_or_default();
        let mut fields: Vec<(String, String, usize)> = Vec::new();
        for row in &sample.rows {
            if let Some(Value::Object(map)) = row.first() {
                for (field, value) in map {
                    let ty = json_type_name(value);
                    match fields.iter_mut().find(|(n, _, _)| n == field) {
                        Some((_, types, count)) => {
                            if !types.split('|').any(|t| t == ty) {
                                types.push('|');
                                types.push_str(ty);
                            }
                            *count += 1;
                        }
                        None => fields.push((field.clone(), ty.to_string(), 1)),
                    }
                }
            }
        }
        let total = sample.rows.len().max(1);
        let t = builder.table_mut(&name);
        t.engine = Some("collection".into());
        for (field, types, count) in fields {
            let mut column = col(
                field.clone(),
                types,
                count < total,
                None,
                field == "_id",
                Some(format!("出现率 {:.0}%", count as f64 * 100.0 / total as f64)),
            );
            column.primary_key = field == "_id";
            t.columns.push(column);
        }
    }
    Ok(finish(database, builder))
}

pub(super) fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_i64() || n.is_u64() => "int64",
        Value::Number(_) => "double",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// ES：GET /_mapping 全索引映射 -> 表/列（字段类型）。
pub(crate) async fn fetch_schema_elasticsearch(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    _schema: Option<&str>,
) -> Result<SchemaInfo> {
    let result = query_one(driver, p, "GET /_mapping").await?;
    let mut builder = SchemaBuilder::new();
    if let Some(Value::Object(indices)) = result.rows.first().and_then(|r| r.first()) {
        for (index, def) in indices {
            if index.starts_with('.') {
                continue;
            }
            let t = builder.table_mut(index);
            t.engine = Some("index".into());
            collect_es_fields(
                def.get("mappings")
                    .and_then(|m| m.get("properties"))
                    .unwrap_or(&Value::Null),
                "",
                &mut t.columns,
            );
        }
    }
    Ok(finish(String::new(), builder))
}

pub(super) fn collect_es_fields(properties: &Value, prefix: &str, out: &mut Vec<ColumnSchema>) {
    let Value::Object(map) = properties else {
        return;
    };
    for (name, def) in map {
        let full = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        let ty = def
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("object")
            .to_string();
        out.push(col(full.clone(), ty, true, None, name == "_id", None));
        if let Some(sub) = def.get("properties") {
            collect_es_fields(sub, &full, out);
        }
    }
}

/// Redis：key 前缀分组为「表」，类型为列语义（SCAN 分页，不全量 KEYS）。
pub(crate) async fn fetch_schema_redis(
    driver: &dyn DbDriver,
    p: &ConnectionParams,
    schema: Option<&str>,
) -> Result<SchemaInfo> {
    let database = clean_filter(schema).unwrap_or("0").to_string();
    let mut builder = SchemaBuilder::new();
    let mut cursor = 0u64;
    let mut scanned = 0usize;
    loop {
        let result = query_one(
            driver,
            p,
            &format!("SCAN {cursor} COUNT 500"),
        )
        .await?;
        // 驱动返回一行：[cursor, [keys...]] 或逐 key 行，两种都认
        let mut next_cursor: Option<u64> = None;
        let mut keys: Vec<String> = Vec::new();
        for row in &result.rows {
            for cell in row {
                match cell {
                    Value::Array(items) => {
                        for item in items {
                            if let Some(k) = item.as_str() {
                                keys.push(k.to_string());
                            }
                        }
                    }
                    Value::String(s) => {
                        if next_cursor.is_none() {
                            if let Ok(n) = s.parse::<u64>() {
                                next_cursor = Some(n);
                                continue;
                            }
                        }
                        keys.push(s.clone());
                    }
                    Value::Number(n) => {
                        if next_cursor.is_none() {
                            next_cursor = n.as_u64();
                        }
                    }
                    _ => {}
                }
            }
        }
        for key in keys {
            scanned += 1;
            let prefix = key
                .split([':', '/', '-'])
                .next()
                .unwrap_or(&key)
                .to_string();
            let t = builder.table_mut(&prefix);
            t.engine = Some("key-prefix".into());
            if t.columns.is_empty() {
                t.columns.push(col(
                    "key".into(),
                    "string".into(),
                    false,
                    None,
                    true,
                    None,
                ));
                t.columns.push(col(
                    "value".into(),
                    "any".into(),
                    true,
                    None,
                    false,
                    None,
                ));
            }
        }
        match next_cursor {
            Some(0) | None => break,
            Some(n) => cursor = n,
        }
        if scanned > 200_000 {
            break;
        }
    }
    Ok(finish(database, builder))
}
