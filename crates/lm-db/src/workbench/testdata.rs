//! DB14 测试数据生成：按主外键、唯一约束、范围和分布生成；
//! 固定种子可重复；支持预览与清理本批生成的数据（按主键清单删除）。

use super::*;

/// 单列生成规则（不填时按类型推断）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TestDataColumnRule {
    pub column: String,
    /// 枚举取值（分布权重见 weights；空 = 按类型生成）。
    #[serde(default)]
    pub enum_values: Vec<Value>,
    /// 与 enum_values 等长的权重（空 = 均匀）。
    #[serde(default)]
    pub weights: Vec<u32>,
    /// 数值/日期范围下限（含）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<Value>,
    /// 数值/日期范围上限（含）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<Value>,
    /// 外键引用池：从这些已有主键值里取（保证外键合法）。
    #[serde(default)]
    pub fk_pool: Vec<Value>,
    /// 文本前缀（唯一列自动拼序号）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
}

/// 生成结果：预览行 + 插入 SQL + 清理 SQL。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestDataBatch {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub insert_sql: Vec<String>,
    /// 清理本批数据的 DELETE（按主键清单；无主键时为空并在 notes 说明）。
    pub cleanup_sql: Option<String>,
    pub seed: u64,
    #[serde(default)]
    pub notes: Vec<String>,
}

/// SplitMix64：固定种子可重复的确定性 PRNG。
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            self.next_u64() % n
        }
    }
    fn range_i64(&mut self, min: i64, max: i64) -> i64 {
        if max <= min {
            return min;
        }
        min + self.below((max - min + 1) as u64) as i64
    }
}

fn column_kind(data_type: &str) -> &'static str {
    let lower = data_type.to_ascii_lowercase();
    if lower.contains("bool") || lower == "tinyint(1)" {
        "bool"
    } else if lower.contains("int") || lower.contains("serial") {
        "int"
    } else if lower.contains("decimal") || lower.contains("numeric") || lower.contains("float")
        || lower.contains("double") || lower.contains("real")
    {
        "number"
    } else if lower.contains("datetime") || lower.contains("timestamp") {
        "datetime"
    } else if lower.contains("date") {
        "date"
    } else if lower.contains("time") {
        "time"
    } else if lower.contains("json") {
        "json"
    } else if lower.contains("uuid") {
        "uuid"
    } else {
        "text"
    }
}

fn date_offset(base_days: i64) -> String {
    // 以 2024-01-01 为基准偏移天数（civil-from-days 简化版）
    let days = base_days + 19723; // 2024-01-01 距 1970-01-01
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn generate_value(
    rng: &mut Rng,
    col: &ColumnSchema,
    rule: Option<&TestDataColumnRule>,
    index: usize,
    unique: bool,
    seed: u64,
) -> Result<Value> {
    if let Some(rule) = rule {
        if !rule.fk_pool.is_empty() {
            // 外键池轮转取，保证分布均匀且可重复
            return Ok(rule.fk_pool[index % rule.fk_pool.len()].clone());
        }
        if !rule.enum_values.is_empty() {
            let picked = if rule.weights.len() == rule.enum_values.len()
                && rule.weights.iter().sum::<u32>() > 0
            {
                let total: u32 = rule.weights.iter().sum();
                let mut roll = rng.below(u64::from(total)) as u32;
                let mut idx = 0;
                for (i, w) in rule.weights.iter().enumerate() {
                    if roll < *w {
                        idx = i;
                        break;
                    }
                    roll -= w;
                    idx = i;
                }
                idx
            } else {
                rng.below(rule.enum_values.len() as u64) as usize
            };
            let mut value = rule.enum_values[picked].clone();
            if unique {
                if let Value::String(s) = &mut value {
                    *s = format!("{s}-{index}");
                }
            }
            return Ok(value);
        }
    }
    let min_i = rule
        .and_then(|r| r.min.as_ref())
        .and_then(|v| v.as_i64());
    let max_i = rule
        .and_then(|r| r.max.as_ref())
        .and_then(|v| v.as_i64());
    Ok(match column_kind(&col.data_type) {
        "bool" => Value::Bool(rng.below(2) == 0),
        "int" => {
            let value = if unique || col.primary_key {
                // 主键/唯一整数用种子偏移 + 序号，保证不撞已有小号段
                (seed % 1_000_000) as i64 * 1000 + index as i64 + 1
            } else {
                rng.range_i64(min_i.unwrap_or(0), max_i.unwrap_or(10000))
            };
            Value::Number(value.into())
        }
        "number" => {
            let min = rule
                .and_then(|r| r.min.as_ref())
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let max = rule
                .and_then(|r| r.max.as_ref())
                .and_then(|v| v.as_f64())
                .unwrap_or(10000.0);
            let value = min + (rng.below(1_000_000) as f64 / 1_000_000.0) * (max - min);
            serde_json::Number::from_f64((value * 100.0).round() / 100.0)
                .map(Value::Number)
                .unwrap_or(Value::Null)
        }
        "date" => Value::String(date_offset(rng.range_i64(0, 700))),
        "datetime" => Value::String(format!(
            "{} {:02}:{:02}:{:02}",
            date_offset(rng.range_i64(0, 700)),
            rng.below(24),
            rng.below(60),
            rng.below(60)
        )),
        "time" => Value::String(format!(
            "{:02}:{:02}:{:02}",
            rng.below(24),
            rng.below(60),
            rng.below(60)
        )),
        "json" => Value::Object(
            [("test".to_string(), Value::Number((index as i64).into()))]
                .into_iter()
                .collect(),
        ),
        "uuid" => {
            // 确定性 UUID 形态（种子+序号派生）
            let a = rng.next_u64();
            let b = rng.next_u64();
            Value::String(format!(
                "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
                (a >> 32) as u32,
                (a >> 16) as u16,
                a as u16 & 0x0fff,
                ((b >> 48) as u16 & 0x3fff) | 0x8000,
                b & 0xffff_ffff_ffff
            ))
        }
        _ => {
            let prefix = rule
                .and_then(|r| r.prefix.clone())
                .unwrap_or_else(|| col.name.clone());
            if unique || col.primary_key {
                Value::String(format!("{prefix}-test-{seed}-{index}"))
            } else if col.name.contains("email") {
                Value::String(format!("user{}@example.com", rng.below(100000)))
            } else if col.name.contains("phone") || col.name.contains("mobile") {
                Value::String(format!("138{:08}", rng.below(100_000_000)))
            } else {
                Value::String(format!("{prefix}-{}", rng.below(100000)))
            }
        }
    })
}

/// 生成一批测试数据。`unique_columns` 为唯一索引列集合；
/// 外键列必须在 rules 里给 fk_pool，否则报错（不生成必然失败的数据）。
pub fn generate_test_data(
    kind: &str,
    schema: Option<&str>,
    table: &TableSchema,
    count: usize,
    seed: u64,
    rules: &[TestDataColumnRule],
) -> Result<TestDataBatch> {
    let canonical = workbench_kind(kind)?;
    if count == 0 || count > 100_000 {
        return Err(DbError::Query("生成行数须在 1..=100000".into()));
    }
    let unique_cols: Vec<String> = table
        .indexes
        .iter()
        .filter(|i| i.unique)
        .flat_map(|i| i.columns.clone())
        .collect();
    let fk_cols: Vec<String> = table
        .foreign_keys
        .iter()
        .flat_map(|fk| fk.columns.clone())
        .collect();
    for fk_col in &fk_cols {
        let has_pool = rules
            .iter()
            .any(|r| &r.column == fk_col && !r.fk_pool.is_empty());
        let col = table.columns.iter().find(|c| &c.name == fk_col);
        if !has_pool && col.map(|c| !c.nullable).unwrap_or(false) {
            return Err(DbError::Query(format!(
                "外键列 {fk_col} 需要提供引用池（已有主键值），否则生成数据必然违反外键"
            )));
        }
    }

    // 自增主键不生成（让数据库分配），其余列都生成
    let gen_columns: Vec<&ColumnSchema> = table
        .columns
        .iter()
        .filter(|c| !(c.auto_increment && c.primary_key))
        .collect();
    let mut notes = Vec::new();
    if gen_columns.len() < table.columns.len() {
        notes.push("自增主键由数据库分配，清理按生成行其他唯一列定位需人工核对".into());
    }
    let mut rng = Rng(seed ^ 0x51_7c_c1_b7_27_22_0a_95);
    let mut rows = Vec::with_capacity(count);
    for index in 0..count {
        let mut row = Vec::with_capacity(gen_columns.len());
        for col in &gen_columns {
            let rule = rules.iter().find(|r| r.column == col.name);
            if fk_cols.contains(&col.name)
                && rule.map(|r| r.fk_pool.is_empty()).unwrap_or(true)
                && col.nullable
            {
                row.push(Value::Null);
                continue;
            }
            let unique = unique_cols.contains(&col.name);
            row.push(generate_value(&mut rng, col, rule, index, unique, seed)?);
        }
        rows.push(row);
    }

    let columns: Vec<String> = gen_columns.iter().map(|c| c.name.clone()).collect();
    let style = quote_style(canonical);
    let qualified = qualified_name(schema, &table.name, style);
    let col_list = columns
        .iter()
        .map(|c| quote_ident(c, style))
        .collect::<Vec<_>>()
        .join(", ");
    let mut insert_sql = Vec::new();
    for chunk in rows.chunks(100) {
        let values: Vec<String> = chunk
            .iter()
            .map(|row| {
                let cells: Vec<String> = row
                    .iter()
                    .map(|v| value_literal(canonical, v))
                    .collect::<Result<_>>()
                    .unwrap_or_default();
                format!("({})", cells.join(", "))
            })
            .collect();
        insert_sql.push(format!(
            "INSERT INTO {qualified} ({col_list}) VALUES {}",
            values.join(", ")
        ));
    }

    // 清理：按生成列中的主键值清单删除；无生成主键时不给假清理语句
    let pk_positions: Vec<usize> = gen_columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.primary_key)
        .map(|(i, _)| i)
        .collect();
    let cleanup_sql = if pk_positions.len() == 1 {
        let pos = pk_positions[0];
        let pk_name = &gen_columns[pos].name;
        let values: Vec<String> = rows
            .iter()
            .filter_map(|row| value_literal(canonical, &row[pos]).ok())
            .collect();
        Some(format!(
            "DELETE FROM {qualified} WHERE {} IN ({})",
            quote_ident(pk_name, style),
            values.join(", ")
        ))
    } else if pk_positions.len() > 1 {
        let conditions: Vec<String> = rows
            .iter()
            .map(|row| {
                let parts: Vec<String> = pk_positions
                    .iter()
                    .map(|&pos| {
                        format!(
                            "{} = {}",
                            quote_ident(&gen_columns[pos].name, style),
                            value_literal(canonical, &row[pos]).unwrap_or_else(|_| "NULL".into())
                        )
                    })
                    .collect();
                format!("({})", parts.join(" AND "))
            })
            .collect();
        Some(format!(
            "DELETE FROM {qualified} WHERE {}",
            conditions.join(" OR ")
        ))
    } else {
        notes.push("表无生成主键（自增或无主键），无法自动清理本批数据，请按预览值人工删除".into());
        None
    };

    Ok(TestDataBatch {
        columns,
        rows,
        insert_sql,
        cleanup_sql,
        seed,
        notes,
    })
}
