//! 跨类型同步与同步执行引擎（审计数据源第 8 条）：
//! - `compare_schema_cross`：任意源 -> 任意目标，类型经映射矩阵，
//!   非 SQL 目标（Mongo/ES/Redis）生成各自可执行语句；
//! - `compare_data_cross`：数据对比语句按目标方言生成；
//! - `execute_sync_items`：逐条执行，成功/失败/跳过（人工项、
//!   注释占位）三类分开统计，注释 SQL 永不计成功。

use super::*;

/// 跨类型结构对比。源 schema 先经类型映射到目标方言，再走
/// 同类型对比管线；非 SQL 目标走专用生成。
pub fn compare_schema_cross(
    src: &SchemaInfo,
    tgt: &SchemaInfo,
    src_kind: &str,
    tgt_kind: &str,
) -> Vec<SyncItem> {
    let tgt_canonical = canonical_kind(tgt_kind).unwrap_or("ansi");
    let mapped = map_schema_types(src, src_kind, tgt_kind);
    match tgt_canonical {
        "mongo" => compare_schema_mongo(&mapped, tgt),
        "elasticsearch" => compare_schema_es(&mapped, tgt),
        "redis" => compare_schema_redis(&mapped, tgt),
        _ => compare_schema(&mapped, tgt, tgt_kind),
    }
}

fn compare_schema_mongo(src: &SchemaInfo, tgt: &SchemaInfo) -> Vec<SyncItem> {
    let mut items = Vec::new();
    for table in &src.tables {
        if tgt.table(&table.name).is_none() {
            let props: serde_json::Map<String, Value> = table
                .columns
                .iter()
                .map(|c| {
                    (
                        c.name.clone(),
                        serde_json::json!({ "bsonType": c.data_type }),
                    )
                })
                .collect();
            items.push(sync_item(
                "create_table",
                &table.name,
                &table.name,
                format!("新建集合 {}（含 validator）", table.name),
                format!(
                    "db.createCollection({}, {{ validator: {{ $jsonSchema: {{ bsonType: \"object\", properties: {} }} }} }})",
                    serde_json::to_string(&table.name).unwrap_or_default(),
                    Value::Object(props)
                ),
            ));
        }
    }
    items
}

fn compare_schema_es(src: &SchemaInfo, tgt: &SchemaInfo) -> Vec<SyncItem> {
    let mut items = Vec::new();
    for table in &src.tables {
        let props: serde_json::Map<String, Value> = table
            .columns
            .iter()
            .map(|c| {
                (
                    c.name.clone(),
                    serde_json::json!({ "type": c.data_type }),
                )
            })
            .collect();
        if tgt.table(&table.name).is_none() {
            items.push(sync_item(
                "create_table",
                &table.name,
                &table.name,
                format!("新建索引 {}（含 mapping）", table.name),
                format!(
                    "PUT /{}\n{}",
                    table.name,
                    serde_json::json!({ "mappings": { "properties": props } })
                ),
            ));
        } else {
            items.push(sync_item(
                "modify_column",
                &table.name,
                &table.name,
                format!("更新索引 {} mapping（追加字段）", table.name),
                format!(
                    "PUT /{}/_mapping\n{}",
                    table.name,
                    serde_json::json!({ "properties": props })
                ),
            ));
        }
    }
    items
}

fn compare_schema_redis(src: &SchemaInfo, tgt: &SchemaInfo) -> Vec<SyncItem> {
    // Redis 无表结构：结构同步即确认 key 前缀分组，数据同步写 key。
    // 生成可执行探活项并在说明中明示映射方式，不冒充建表。
    src.tables
        .iter()
        .filter(|t| tgt.table(&t.name).is_none())
        .map(|table| {
            sync_item(
                "create_table",
                &table.name,
                &table.name,
                format!(
                    "Redis key 前缀 {}（无表结构，数据同步时以 HASH 写入 {}:*）",
                    table.name, table.name
                ),
                "PING".to_string(),
            )
        })
        .collect()
}

/// 跨类型数据对比：源/目标各自 fetch_schema，行级语句按目标方言
/// 生成（compare_table_data 的 kind 即目标方言）。
#[allow(clippy::too_many_arguments)]
pub async fn compare_data_cross(
    src_driver: &dyn DbDriver,
    src: &ConnectionParams,
    src_kind: &str,
    tgt_driver: &dyn DbDriver,
    tgt: &ConnectionParams,
    tgt_kind: &str,
    src_schema_name: Option<&str>,
    tgt_schema_name: Option<&str>,
    tables: &[String],
    allow_full_replace: bool,
) -> Result<Vec<TableDataDiff>> {
    let src_canonical = ensure_supported(src_kind, "数据同步")?;
    let tgt_canonical = ensure_supported(tgt_kind, "数据同步")?;
    let src_schema = fetch_schema(src_driver, src, src_canonical, src_schema_name).await?;
    let tgt_schema = fetch_schema(tgt_driver, tgt, tgt_canonical, tgt_schema_name).await?;
    let table_names: Vec<String> = if tables.is_empty() {
        src_schema.tables.iter().map(|t| t.name.clone()).collect()
    } else {
        tables.to_vec()
    };
    let mut diffs = Vec::new();
    for table_name in &table_names {
        diffs.push(
            compare_table_data(
                src_driver,
                src,
                tgt_driver,
                tgt,
                tgt_canonical,
                src_schema_name,
                tgt_schema_name,
                table_name,
                &src_schema,
                &tgt_schema,
                allow_full_replace,
            )
            .await?,
        );
    }
    Ok(diffs)
}

/// 同步项执行结局。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncItemOutcome {
    pub id: String,
    pub description: String,
    /// success / failed / skipped
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// 同步执行报告（三类分开统计）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SyncExecuteReport {
    pub total: usize,
    pub success: usize,
    pub failed: usize,
    pub skipped: usize,
    pub outcomes: Vec<SyncItemOutcome>,
}

/// 是否为注释占位 SQL（只有注释/空语句）：永不计成功。
pub fn is_comment_only_sql(sql: &str) -> bool {
    split_sql_statements(sql).iter().all(|stmt| {
        let text = stmt.trim();
        text.is_empty()
            || text.starts_with("--")
            || (text.starts_with("/*") && text.ends_with("*/"))
    })
}

/// 逐条执行同步项：人工项（manual）与注释占位计 skipped 并给出
/// 原因；真语句逐条执行、失败收集继续。`on_progress(done,total)`
/// 供任务中心进度。
pub async fn execute_sync_items(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    items: &[SyncItem],
    mut on_progress: impl FnMut(usize, usize),
) -> SyncExecuteReport {
    let mut report = SyncExecuteReport {
        total: items.len(),
        ..Default::default()
    };
    for (i, item) in items.iter().enumerate() {
        let outcome = if item.manual {
            report.skipped += 1;
            SyncItemOutcome {
                id: item.id.clone(),
                description: item.description.clone(),
                status: "skipped".into(),
                error: Some("需人工处理项，未自动执行".into()),
            }
        } else if is_comment_only_sql(&item.sql) {
            report.skipped += 1;
            SyncItemOutcome {
                id: item.id.clone(),
                description: item.description.clone(),
                status: "skipped".into(),
                error: Some("占位说明无可执行语句，未计成功".into()),
            }
        } else {
            match driver.execute(params, &item.sql).await {
                Ok(_) => {
                    report.success += 1;
                    SyncItemOutcome {
                        id: item.id.clone(),
                        description: item.description.clone(),
                        status: "success".into(),
                        error: None,
                    }
                }
                Err(e) => {
                    report.failed += 1;
                    SyncItemOutcome {
                        id: item.id.clone(),
                        description: item.description.clone(),
                        status: "failed".into(),
                        error: Some(e.to_string()),
                    }
                }
            }
        };
        report.outcomes.push(outcome);
        on_progress(i + 1, items.len());
    }
    report
}
