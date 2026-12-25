//! 按主键对齐的数据差异对比。

use super::*;

// ---------------------------------------------------------------------------
// 数据对比
// ---------------------------------------------------------------------------

/// 数据对比分页批量（与驱动 `MAX_PAGE_SIZE` 一致）。
pub(crate) const DATA_PAGE_SIZE: u32 = 1000;
/// full_replace 每条 INSERT 的行数上限。
pub(crate) const FULL_REPLACE_BATCH: usize = 100;

/// 分页拉取整表（每页 1000 行），返回列名与全部行。
/// 全量载入内存，超大表请谨慎调用（数据同步的固有代价）。
pub(crate) async fn fetch_all_rows(
    driver: &dyn DbDriver,
    params: &ConnectionParams,
    schema: Option<&str>,
    table: &str,
) -> Result<(Vec<String>, Vec<Vec<Value>>)> {
    let mut columns: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<Value>> = Vec::new();
    // P02 同款：全表拉取走 table_scan（无 COUNT、keyset 续读），
    // 不再每批借交互分页重复计数
    let mut cursor: Option<String> = None;
    loop {
        let result = driver
            .table_scan(params, schema, table, cursor.as_deref(), DATA_PAGE_SIZE)
            .await?;
        if cursor.is_none() {
            columns = result.columns.clone();
        }
        let fetched = result.rows.len();
        rows.extend(result.rows);
        match result.next_cursor {
            Some(next) if fetched > 0 => cursor = Some(next),
            _ => break,
        }
    }
    Ok((columns, rows))
}

/// 十进制字符串归一化：`1.00` / `01.0` / `-0` → `1` / `1` / `0`。
/// 非十进制外观（指数记法等）返回 None。
pub(crate) fn normalize_decimal(value: &str) -> Option<String> {
    let value = value.trim();
    let (sign, rest) = match value.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", value.strip_prefix('+').unwrap_or(value)),
    };
    let (int_part, frac_part) = match rest.split_once('.') {
        Some((int, frac)) => (int, frac),
        None => (rest, ""),
    };
    if int_part.is_empty() && frac_part.is_empty() {
        return None;
    }
    if !int_part.chars().all(|c| c.is_ascii_digit())
        || !frac_part.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let int_part = int_part.trim_start_matches('0');
    let int_part = if int_part.is_empty() { "0" } else { int_part };
    let frac_part = frac_part.trim_end_matches('0');
    if int_part == "0" && frac_part.is_empty() {
        return Some("0".to_string());
    }
    if frac_part.is_empty() {
        Some(format!("{sign}{int_part}"))
    } else {
        Some(format!("{sign}{int_part}.{frac_part}"))
    }
}

pub(crate) fn is_bool_type(data_type: &str) -> bool {
    let ty = data_type.to_ascii_lowercase();
    ty.contains("bool") || ty.trim() == "tinyint(1)"
}

pub(crate) fn is_numeric_type(data_type: &str) -> bool {
    let ty = data_type.to_ascii_lowercase();
    [
        "int", "decimal", "numeric", "float", "double", "real", "money", "serial", "year",
    ]
    .iter()
    .any(|needle| ty.contains(needle))
}

/// 单元格值的对齐键：同值不同表示（`1` / `1.0` / `"1.00"` / `true` / `1`）
/// 在数值/布尔列上归一到同一键，避免假差异；字符串列严格按原文。
pub(crate) fn value_key(value: &Value, data_type: &str) -> String {
    // DB-05：大整数标签与数值/数字串同键，跨驱动对齐不误报差异
    if let Some(text) = crate::bigint_text(value) {
        return format!("num:{text}");
    }
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(b) => {
            if is_numeric_type(data_type) && !is_bool_type(data_type) {
                format!("num:{}", i64::from(*b))
            } else {
                format!("bool:{b}")
            }
        }
        Value::Number(n) => {
            if is_bool_type(data_type) {
                if let Some(i) = n.as_i64() {
                    if i == 0 || i == 1 {
                        return format!("bool:{}", i == 1);
                    }
                }
            }
            let text = n.to_string();
            match normalize_decimal(&text) {
                Some(normalized) => format!("num:{normalized}"),
                None => format!("num:{text}"),
            }
        }
        Value::String(s) => {
            if is_bool_type(data_type) {
                match s.trim().to_ascii_lowercase().as_str() {
                    "true" | "t" | "yes" | "1" => return "bool:true".to_string(),
                    "false" | "f" | "no" | "0" => return "bool:false".to_string(),
                    _ => {}
                }
            }
            if is_numeric_type(data_type) {
                if let Some(normalized) = normalize_decimal(s) {
                    return format!("num:{normalized}");
                }
            }
            format!("str:{s}")
        }
        Value::Array(_) | Value::Object(_) => format!("json:{}", canonical_json(value)),
    }
}

/// JSON 值规范化序列化（对象键排序），供对齐键使用。
pub(crate) fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|key| {
                    format!(
                        "{}:{}",
                        Value::String((*key).clone()),
                        canonical_json(&map[*key])
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        other => other.to_string(),
    }
}

pub(crate) fn display_value(value: &Value) -> String {
    if let Some(b64) = crate::blob_base64(value) {
        return format!("base64:{b64}");
    }
    match value {
        Value::Null => "NULL".to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// D06：按共有列类型给二进制列值打类型标记（SQL 种类），
/// 文本列形似 base64: 的内容保持文本；NoSQL 种类不打标记。
fn tag_aligned_rows(
    kind: &str,
    sync_columns: &[&ColumnSchema],
    rows: Vec<Vec<Value>>,
) -> Vec<Vec<Value>> {
    if matches!(kind, "mongo" | "elasticsearch" | "redis") {
        return rows;
    }
    rows.into_iter().map(|row| {
        row.into_iter().enumerate().map(|(i, v)| {
            match sync_columns.get(i) {
                Some(col) => crate::tag_binary_value(&col.data_type, v),
                None => v,
            }
        }).collect()
    }).collect()
}

/// 按主键对齐对比源/目标数据，生成把目标对齐到源的行级同步项。
///
/// - `kind` 仅支持 mysql / postgres / sqlite（源目标须同种类，
///   由调用方保证），其他返回 [`DbError::Unsupported`]；
/// - 先 [`fetch_schema`] 两边（同一 `schema`），再逐表全量拉行
///   （`table_scan` 每批 1000 行无计数扫描）；`tables` 为空表示源中全部表；
/// - 有主键表按主键对齐生成 `insert_row` / `update_row`（只 SET
///   变化列）/ `delete_row`，执行顺序为删 → 改 → 插（避免唯一键冲突）；
///   主键取源表主键，源无主键时退用目标主键（其列须在源中存在）；
/// - 无主键表：`warning` 明确提示无法按行对齐；`allow_full_replace`
///   时生成一条 `full_replace` 项（`DELETE FROM` + 全部 INSERT 的
///   多语句 SQL），否则 `items` 为空；
/// - 只同步源/目标共有列；目标缺列、表不存在、主键为空的行被跳过
///   等情况都写进 `warning`，不静默吞掉；
/// - 值字面量经 transfer 层转义（NULL/数字/布尔/字符串均正确处理）。
pub async fn compare_data(
    src_driver: &dyn DbDriver,
    src: &ConnectionParams,
    tgt_driver: &dyn DbDriver,
    tgt: &ConnectionParams,
    kind: &str,
    src_schema_name: Option<&str>,
    tgt_schema_name: Option<&str>,
    tables: &[String],
    allow_full_replace: bool,
) -> Result<Vec<TableDataDiff>> {
    let kind = ensure_supported(kind, "数据同步")?;
    let src_schema = fetch_schema(src_driver, src, kind, src_schema_name).await?;
    let tgt_schema = fetch_schema(tgt_driver, tgt, kind, tgt_schema_name).await?;

    let table_names: Vec<String> = if tables.is_empty() {
        src_schema.tables.iter().map(|t| t.name.clone()).collect()
    } else {
        let mut seen: HashSet<String> = HashSet::new();
        tables
            .iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty() && seen.insert(t.to_ascii_lowercase()))
            .collect()
    };

    let mut diffs = Vec::new();
    for table_name in &table_names {
        diffs.push(
            compare_table_data(
                src_driver,
                src,
                tgt_driver,
                tgt,
                kind,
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

#[allow(clippy::too_many_arguments)]
pub(crate) async fn compare_table_data(
    src_driver: &dyn DbDriver,
    src: &ConnectionParams,
    tgt_driver: &dyn DbDriver,
    tgt: &ConnectionParams,
    kind: &'static str,
    src_schema_name: Option<&str>,
    tgt_schema_name: Option<&str>,
    table_name: &str,
    src_schema: &SchemaInfo,
    tgt_schema: &SchemaInfo,
    allow_full_replace: bool,
) -> Result<TableDataDiff> {
    let src_table = src_schema.table(table_name);
    let tgt_table = tgt_schema.table(table_name);
    let mut warnings: Vec<String> = Vec::new();
    let finish = |primary_key: Vec<String>, items: Vec<SyncItem>, warnings: Vec<String>| {
        TableDataDiff {
            table: table_name.to_string(),
            primary_key,
            items,
            warning: if warnings.is_empty() {
                None
            } else {
                Some(warnings.join("；"))
            },
        }
    };

    let (Some(src_table), Some(tgt_table)) = (src_table, tgt_table) else {
        if src_table.is_none() {
            warnings.push(format!("源中不存在表 {table_name}，已跳过"));
        }
        if tgt_table.is_none() {
            warnings.push(format!(
                "目标中不存在表 {table_name}，请先做结构同步建表，已跳过数据对比"
            ));
        }
        let pk = src_table
            .or(tgt_table)
            .map(|t| t.primary_key_columns())
            .unwrap_or_default();
        return Ok(finish(pk, Vec::new(), warnings));
    };

    // 同步列 = 源/目标共有列（源序）；目标缺列明确提示
    let sync_columns: Vec<&ColumnSchema> = src_table
        .columns
        .iter()
        .filter(|c| tgt_table.column(&c.name).is_some())
        .collect();
    let missing: Vec<&str> = src_table
        .columns
        .iter()
        .filter(|c| tgt_table.column(&c.name).is_none())
        .map(|c| c.name.as_str())
        .collect();
    if !missing.is_empty() {
        warnings.push(format!(
            "目标表 {table_name} 缺少列 {}，这些列未参与数据同步（请先做结构同步）",
            missing.join(", ")
        ));
    }
    if sync_columns.is_empty() {
        warnings.push(format!("表 {table_name} 源/目标无共有列，无法同步数据"));
        return Ok(finish(
            src_table.primary_key_columns(),
            Vec::new(),
            warnings,
        ));
    }
    let sync_names: Vec<String> = sync_columns.iter().map(|c| c.name.clone()).collect();

    // 主键：源优先，源无主键时退用目标主键（列须在共有列中）
    // B06: 目标须具备相同主键列，否则按主键 WHERE 可能命中多行
    let mut primary_key = src_table.primary_key_columns();
    let tgt_pk = tgt_table.primary_key_columns();
    if primary_key.is_empty() {
        if !tgt_pk.is_empty()
            && tgt_pk
                .iter()
                .all(|c| sync_names.iter().any(|s| s.eq_ignore_ascii_case(c)))
        {
            primary_key = tgt_pk.clone();
        }
    } else if !tgt_pk.is_empty() {
        let same_pk = primary_key.len() == tgt_pk.len()
            && primary_key.iter().zip(&tgt_pk).all(|(a, b)| a.eq_ignore_ascii_case(b));
        if !same_pk {
            warnings.push(format!(
                "表 {table_name} 源主键 ({}) 与目标主键 ({}) 不一致，拒绝生成按行写计划",
                primary_key.join(", "),
                tgt_pk.join(", ")
            ));
            return Ok(finish(primary_key, Vec::new(), warnings));
        }
    } else {
        warnings.push(format!(
            "表 {table_name} 目标无主键（源主键为 {}），拒绝生成按行写计划以免误改多行",
            primary_key.join(", ")
        ));
        return Ok(finish(primary_key, Vec::new(), warnings));
    }
    let pk_in_sync = primary_key
        .iter()
        .all(|c| sync_names.iter().any(|s| s.eq_ignore_ascii_case(c)));

    // 无主键（或主键列不在共有列中）：全量替换或只警告
    if primary_key.is_empty() || !pk_in_sync {
        if !primary_key.is_empty() && !pk_in_sync {
            warnings.push(format!(
                "表 {table_name} 主键列 {} 在目标中缺失，无法按主键对齐（请先做结构同步）",
                primary_key.join(", ")
            ));
            return Ok(finish(primary_key, Vec::new(), warnings));
        }
        warnings.push(format!(
            "表 {table_name} 无主键，无法按行对齐增删改{}",
            if allow_full_replace {
                "；已生成全量替换（删除目标全部行后插入源全部行）"
            } else {
                "；未生成数据同步项（如需同步请允许全量替换）"
            }
        ));
        if !allow_full_replace {
            return Ok(finish(primary_key, Vec::new(), warnings));
        }
        let (page_columns, src_rows) =
            fetch_all_rows(src_driver, src, src_schema_name, table_name).await?;
        let src_aligned = tag_aligned_rows(kind, &sync_columns,
            align_rows(&page_columns, &src_rows, &sync_names, table_name, "源")?);
        // A05: 同一连接事务内 DELETE + INSERT，失败则驱动回滚（单次 execute 共用连接）
        // A04: DELETE/INSERT 带目标 schema 限定名
        if matches!(kind, "mongo" | "elasticsearch" | "redis") {
            let clear = match kind {
                "mongo" => format!("db.{table_name}.deleteMany({{}})"),
                "elasticsearch" => format!(
                    "POST /{table_name}/_delete_by_query\n{{\"query\":{{\"match_all\":{{}}}}}}"
                ),
                _ => format!("SCAN 0 MATCH {table_name}:* COUNT 1000"),
            };
            let mut statements = vec![clear];
            for row in &src_aligned {
                statements.push(row_insert_sql(
                    kind,
                    tgt_schema_name,
                    table_name,
                    &sync_names,
                    row,
                    &primary_key,
                ));
            }
            let item = sync_item(
                "full_replace",
                table_name,
                table_name,
                format!(
                    "全量替换表 {table_name}（清空目标后插入源 {} 行）",
                    src_aligned.len()
                ),
                statements.join("\n"),
            );
            return Ok(finish(primary_key, vec![item], warnings));
        }
        let begin = if matches!(kind, "mysql" | "mariadb") {
            "START TRANSACTION;"
        } else {
            "BEGIN;"
        };
        let mut statements = vec![
            begin.to_string(),
            format!(
                "DELETE FROM {};",
                q_table(kind, tgt_schema_name, table_name)
            ),
        ];
        for batch in src_aligned.chunks(FULL_REPLACE_BATCH) {
            statements.push(build_insert(
                kind,
                tgt_schema_name,
                table_name,
                &sync_names,
                batch,
            ));
        }
        statements.push("COMMIT;".to_string());
        let item = sync_item(
            "full_replace",
            table_name,
            table_name,
            format!(
                "全量替换表 {table_name}（事务内删除目标全部行，插入源 {} 行）",
                src_aligned.len()
            ),
            statements.join("\n"),
        );
        return Ok(finish(primary_key, vec![item], warnings));
    }

    // 有主键：全量拉两边行并对齐
    let (src_page_columns, src_rows) =
        fetch_all_rows(src_driver, src, src_schema_name, table_name).await?;
    let (tgt_page_columns, tgt_rows) =
        fetch_all_rows(tgt_driver, tgt, tgt_schema_name, table_name).await?;
    let src_aligned = tag_aligned_rows(kind, &sync_columns,
        align_rows(&src_page_columns, &src_rows, &sync_names, table_name, "源")?);
    let tgt_aligned = tag_aligned_rows(kind, &sync_columns,
        align_rows(&tgt_page_columns, &tgt_rows, &sync_names, table_name, "目标")?);

    let pk_indices: Vec<usize> = primary_key
        .iter()
        .map(|pk| {
            sync_names
                .iter()
                .position(|s| s.eq_ignore_ascii_case(pk))
                .expect("主键列已校验在共有列中")
        })
        .collect();
    let row_key = |row: &[Value]| -> Option<String> {
        let mut parts = Vec::with_capacity(pk_indices.len());
        for &idx in &pk_indices {
            let value = row.get(idx).unwrap_or(&Value::Null);
            if value.is_null() {
                return None;
            }
            parts.push(value_key(value, &sync_columns[idx].data_type));
        }
        // D07：类型化元组编码作内部键。旧 \u{1f} 拼接会被值内
        // 控制字符跨列移位碰撞（("a\u{1f}str:b","c") 与
        // ("a","b\u{1f}str:c") 同键），JSON 数组编码无歧义。
        Some(serde_json::to_string(&parts).unwrap_or_default())
    };
    let pk_display = |row: &[Value]| -> String {
        primary_key
            .iter()
            .zip(&pk_indices)
            .map(|(name, &idx)| {
                format!(
                    "{name}={}",
                    display_value(row.get(idx).unwrap_or(&Value::Null))
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let pk_where = |row: &[Value]| -> String {
        primary_key
            .iter()
            .zip(&pk_indices)
            .map(|(name, &idx)| {
                format!(
                    "{} = {}",
                    q(kind, name),
                    sql_value_literal(kind, row.get(idx).unwrap_or(&Value::Null))
                )
            })
            .collect::<Vec<_>>()
            .join(" AND ")
    };

    // B06/D07: 用类型化元组键（value_key 数组编码）作条目 ID，不用展示串
    let index_rows = |rows: &[Vec<Value>], side: &str, warnings: &mut Vec<String>| {
        let mut map: HashMap<String, Vec<Value>> = HashMap::new();
        let mut null_pk = 0usize;
        let mut duplicate_pk = 0usize;
        for row in rows {
            match row_key(row) {
                None => null_pk += 1,
                Some(key) => {
                    if map.insert(key, row.clone()).is_some() {
                        duplicate_pk += 1;
                    }
                }
            }
        }
        if null_pk > 0 {
            warnings.push(format!(
                "{side}表 {table_name} 有 {null_pk} 行主键为空，无法对齐，已跳过"
            ));
        }
        if duplicate_pk > 0 {
            warnings.push(format!(
                "{side}表 {table_name} 有 {duplicate_pk} 组主键重复，拒绝生成写计划（请先清理重复键）"
            ));
        }
        (map, duplicate_pk)
    };
    let (src_map, src_dup) = index_rows(&src_aligned, "源", &mut warnings);
    let (tgt_map, tgt_dup) = index_rows(&tgt_aligned, "目标", &mut warnings);
    if src_dup > 0 || tgt_dup > 0 {
        return Ok(finish(primary_key, Vec::new(), warnings));
    }

    let mut deletes: Vec<(String, SyncItem)> = Vec::new();
    let mut updates: Vec<(String, SyncItem)> = Vec::new();
    let mut inserts: Vec<(String, SyncItem)> = Vec::new();

    for (key, src_row) in &src_map {
        match tgt_map.get(key) {
            None => {
                let display = pk_display(src_row);
                inserts.push((
                    key.clone(),
                    sync_item(
                        "insert_row",
                        table_name,
                        key, // B06: 类型化键作 ID，展示串只进 description
                        format!("插入行 {table_name} ({display})"),
                        row_insert_sql(
                            kind,
                            tgt_schema_name,
                            table_name,
                            &sync_names,
                            src_row,
                            &primary_key,
                        ),
                    ),
                ));
            }
            Some(tgt_row) => {
                let changed: Vec<usize> = (0..sync_names.len())
                    .filter(|&idx| !pk_indices.contains(&idx))
                    .filter(|&idx| {
                        value_key(
                            src_row.get(idx).unwrap_or(&Value::Null),
                            &sync_columns[idx].data_type,
                        ) != value_key(
                            tgt_row.get(idx).unwrap_or(&Value::Null),
                            &sync_columns[idx].data_type,
                        )
                    })
                    .collect();
                if !changed.is_empty() {
                    let display = pk_display(src_row);
                    let pk_pairs: Vec<(String, Value)> = primary_key
                        .iter()
                        .zip(&pk_indices)
                        .map(|(name, &idx)| {
                            (name.clone(), tgt_row.get(idx).cloned().unwrap_or(Value::Null))
                        })
                        .collect();
                    let change_pairs: Vec<(String, Value)> = changed
                        .iter()
                        .map(|&idx| {
                            (
                                sync_names[idx].clone(),
                                src_row.get(idx).cloned().unwrap_or(Value::Null),
                            )
                        })
                        .collect();
                    updates.push((
                        key.clone(),
                        sync_item(
                            "update_row",
                            table_name,
                            key,
                            format!(
                                "更新行 {table_name} ({display})，变化列：{}",
                                changed
                                    .iter()
                                    .map(|&idx| sync_names[idx].as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                            row_write_sql(
                                kind,
                                tgt_schema_name,
                                table_name,
                                &pk_pairs,
                                &change_pairs,
                                false,
                            ),
                        ),
                    ));
                }
            }
        }
    }
    for (key, tgt_row) in &tgt_map {
        if !src_map.contains_key(key) {
            let display = pk_display(tgt_row);
            deletes.push((
                key.clone(),
                sync_item(
                    "delete_row",
                    table_name,
                    key,
                    format!("删除行 {table_name} ({display})（目标多出）"),
                    row_write_sql(
                        kind,
                        tgt_schema_name,
                        table_name,
                        &primary_key
                            .iter()
                            .zip(&pk_indices)
                            .map(|(name, &idx)| {
                                (
                                    name.clone(),
                                    tgt_row.get(idx).cloned().unwrap_or(Value::Null),
                                )
                            })
                            .collect::<Vec<_>>(),
                        &[],
                        true,
                    ),
                ),
            ));
        }
    }

    // 执行顺序：删 → 改 → 插（先释放唯一键占用）；组内按主键键排序保证确定性
    let mut items = Vec::new();
    for mut group in [deletes, updates, inserts] {
        group.sort_by(|a, b| a.0.cmp(&b.0));
        items.extend(group.into_iter().map(|(_, item)| item));
    }
    Ok(finish(primary_key, items, warnings))
}

/// 把扫描批次的行按列名对齐到同步列序；驱动未返回某列时报错
/// （宁可失败也不生成错位数据的同步 SQL）。
pub(crate) fn align_rows(
    page_columns: &[String],
    rows: &[Vec<Value>],
    sync_names: &[String],
    table: &str,
    side: &str,
) -> Result<Vec<Vec<Value>>> {
    // 扫描列名为空时按同步列序兜底（部分驱动空表不返回列名）
    if page_columns.is_empty() {
        return Ok(rows
            .iter()
            .map(|row| {
                (0..sync_names.len())
                    .map(|idx| row.get(idx).cloned().unwrap_or(Value::Null))
                    .collect()
            })
            .collect());
    }
    let mut indices = Vec::with_capacity(sync_names.len());
    for name in sync_names {
        match page_columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(name))
        {
            Some(idx) => indices.push(idx),
            None => {
                return Err(DbError::Query(format!(
                    "{side}表 {table} 的分页结果缺少列 {name}，无法对齐数据"
                )))
            }
        }
    }
    Ok(rows
        .iter()
        .map(|row| {
            indices
                .iter()
                .map(|&idx| row.get(idx).cloned().unwrap_or(Value::Null))
                .collect()
        })
        .collect())
}

/// 行级插入语句按目标方言生成（审计第 8 条）：SQL 方言 INSERT，
/// Mongo insertOne，ES _bulk，Redis HSET（key=表:主键）。
pub(crate) fn row_insert_sql(
    kind: &str,
    schema: Option<&str>,
    table: &str,
    columns: &[String],
    row: &[Value],
    primary_key: &[String],
) -> String {
    match kind {
        "mongo" => {
            let doc: serde_json::Map<String, Value> = columns
                .iter()
                .cloned()
                .zip(row.iter().cloned())
                .collect();
            format!("db.{table}.insertOne({})", Value::Object(doc))
        }
        "elasticsearch" => {
            let doc: serde_json::Map<String, Value> = columns
                .iter()
                .cloned()
                .zip(row.iter().cloned())
                .collect();
            format!(
                "POST /{table}/_bulk\n{{\"index\":{{}}}}\n{}",
                Value::Object(doc)
            )
        }
        "redis" => {
            let pk_value = primary_key
                .first()
                .and_then(|pk| {
                    columns
                        .iter()
                        .position(|c| c.eq_ignore_ascii_case(pk))
                        .and_then(|i| row.get(i))
                })
                .map(display_value)
                .unwrap_or_default();
            let fields: Vec<String> = columns
                .iter()
                .zip(row.iter())
                .map(|(c, v)| format!("{c} {}", redis_arg(&display_value(v))))
                .collect();
            format!("HSET {table}:{pk_value} {}", fields.join(" "))
        }
        _ => build_insert(kind, schema, table, columns, std::slice::from_ref(&row.to_vec())),
    }
}

fn redis_arg(value: &str) -> String {
    if value.is_empty() || value.chars().any(|c| c.is_whitespace() || c == '"') {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_string()
    }
}

/// 行级更新/删除语句按目标方言生成。`pk_pairs` 为主键列=值，
/// `changes` 为变化列=新值（删除时为空）。
pub(crate) fn row_write_sql(
    kind: &str,
    schema: Option<&str>,
    table: &str,
    pk_pairs: &[(String, Value)],
    changes: &[(String, Value)],
    delete: bool,
) -> String {
    match kind {
        "mongo" => {
            let filter: serde_json::Map<String, Value> =
                pk_pairs.iter().cloned().collect();
            if delete {
                format!("db.{table}.deleteOne({})", Value::Object(filter))
            } else {
                let set: serde_json::Map<String, Value> =
                    changes.iter().cloned().collect();
                format!(
                    "db.{table}.updateOne({}, {{ $set: {} }})",
                    Value::Object(filter),
                    Value::Object(set)
                )
            }
        }
        "elasticsearch" => {
            if delete {
                let query: serde_json::Map<String, Value> = pk_pairs
                    .iter()
                    .map(|(k, v)| (k.clone(), serde_json::json!({ "term": { k: v } })))
                    .collect();
                let _ = query;
                let must: Vec<Value> = pk_pairs
                    .iter()
                    .map(|(k, v)| serde_json::json!({ "term": { k: v } }))
                    .collect();
                format!(
                    "POST /{table}/_delete_by_query\n{}",
                    serde_json::json!({ "query": { "bool": { "must": must } } })
                )
            } else {
                let must: Vec<Value> = pk_pairs
                    .iter()
                    .map(|(k, v)| serde_json::json!({ "term": { k: v } }))
                    .collect();
                let source = changes
                    .iter()
                    .map(|(k, _)| format!("ctx._source.{k} = params.{k};"))
                    .collect::<Vec<_>>()
                    .join(" ");
                let params: serde_json::Map<String, Value> =
                    changes.iter().cloned().collect();
                format!(
                    "POST /{table}/_update_by_query\n{}",
                    serde_json::json!({
                        "query": { "bool": { "must": must } },
                        "script": { "source": source, "params": params }
                    })
                )
            }
        }
        "redis" => {
            let pk_value = pk_pairs
                .first()
                .map(|(_, v)| display_value(v))
                .unwrap_or_default();
            if delete {
                format!("DEL {table}:{pk_value}")
            } else {
                let fields: Vec<String> = changes
                    .iter()
                    .map(|(c, v)| format!("{c} {}", redis_arg(&display_value(v))))
                    .collect();
                format!("HSET {table}:{pk_value} {}", fields.join(" "))
            }
        }
        "clickhouse" => {
            let where_sql = pk_pairs
                .iter()
                .map(|(k, v)| format!("{} = {}", q(kind, k), sql_value_literal(kind, v)))
                .collect::<Vec<_>>()
                .join(" AND ");
            if delete {
                format!(
                    "ALTER TABLE {} DELETE WHERE {where_sql};",
                    q_table(kind, schema, table)
                )
            } else {
                let set_clause = changes
                    .iter()
                    .map(|(k, v)| format!("{} = {}", q(kind, k), sql_value_literal(kind, v)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "ALTER TABLE {} UPDATE {set_clause} WHERE {where_sql};",
                    q_table(kind, schema, table)
                )
            }
        }
        _ => {
            let where_sql = pk_pairs
                .iter()
                .map(|(k, v)| format!("{} = {}", q(kind, k), sql_value_literal(kind, v)))
                .collect::<Vec<_>>()
                .join(" AND ");
            if delete {
                format!(
                    "DELETE FROM {} WHERE {where_sql};",
                    q_table(kind, schema, table)
                )
            } else {
                let set_clause = changes
                    .iter()
                    .map(|(k, v)| format!("{} = {}", q(kind, k), sql_value_literal(kind, v)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "UPDATE {} SET {set_clause} WHERE {where_sql};",
                    q_table(kind, schema, table)
                )
            }
        }
    }
}
