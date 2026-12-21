//! DB15 表格批量编辑：按主键定位（排序/翻页/刷新不改错行）、
//! 批量粘贴、逐行变更预览、乐观冲突处理、单行撤回、失败保留待处理。

use super::*;
use std::collections::BTreeMap;

/// 一行的一处单元格变更。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CellChange {
    pub column: String,
    pub old_value: Value,
    pub new_value: Value,
}

/// 一行的全部变更（主键定位）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowChange {
    /// 主键列名 -> 值（定位键，排序刷新后仍指向同一行）。
    pub pk: Vec<(String, Value)>,
    pub changes: Vec<CellChange>,
    /// 应用状态：pending / applied / conflict / failed。
    #[serde(default = "default_pending")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

fn default_pending() -> String {
    "pending".into()
}

impl RowChange {
    /// 行定位键字符串（内部索引，值序列化保证类型区分）。
    pub fn key(&self) -> String {
        self.pk
            .iter()
            .map(|(k, v)| format!("{k}={}", serde_json::to_string(v).unwrap_or_default()))
            .collect::<Vec<_>>()
            .join("\u{1f}")
    }
}

/// 变更集：跨页累积，逐行可撤回，失败项保留。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ChangeSet {
    pub rows: Vec<RowChange>,
}

impl ChangeSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// 记录一处编辑：同行同列重复编辑保留最初 old_value；
    /// 改回原值则移除该变更（行无变更时整行移除）。
    pub fn record(
        &mut self,
        pk: Vec<(String, Value)>,
        column: &str,
        old_value: Value,
        new_value: Value,
    ) -> Result<()> {
        if pk.is_empty() {
            return Err(DbError::Query(
                "批量编辑需要主键定位，该表无主键不能批量编辑".into(),
            ));
        }
        let probe = RowChange {
            pk: pk.clone(),
            changes: Vec::new(),
            status: default_pending(),
            message: None,
        };
        let key = probe.key();
        let row = match self.rows.iter_mut().find(|r| r.key() == key) {
            Some(row) => row,
            None => {
                self.rows.push(RowChange {
                    pk,
                    changes: Vec::new(),
                    status: default_pending(),
                    message: None,
                });
                self.rows.last_mut().expect("刚推入")
            }
        };
        if let Some(existing) = row.changes.iter_mut().find(|c| c.column == column) {
            if existing.old_value == new_value {
                row.changes.retain(|c| c.column != column);
            } else {
                existing.new_value = new_value;
            }
        } else if old_value != new_value {
            row.changes.push(CellChange {
                column: column.to_string(),
                old_value,
                new_value,
            });
        }
        self.rows.retain(|r| !r.changes.is_empty());
        Ok(())
    }

    /// 单独撤回某行全部变更。
    pub fn revert_row(&mut self, pk: &[(String, Value)]) -> bool {
        let probe = RowChange {
            pk: pk.to_vec(),
            changes: Vec::new(),
            status: default_pending(),
            message: None,
        };
        let key = probe.key();
        let before = self.rows.len();
        self.rows.retain(|r| r.key() != key);
        self.rows.len() != before
    }

    pub fn pending_count(&self) -> usize {
        self.rows.iter().filter(|r| r.status == "pending").count()
    }

    /// 应用结果回填：成功行移除，冲突/失败保留待处理并记原因。
    pub fn apply_outcomes(&mut self, outcomes: &[(String, bool, Option<String>)]) {
        let map: BTreeMap<&str, &(String, bool, Option<String>)> =
            outcomes.iter().map(|o| (o.0.as_str(), o)).collect();
        self.rows.retain_mut(|row| {
            match map.get(row.key().as_str()) {
                Some((_, true, _)) => false, // 成功移除
                Some((_, false, message)) => {
                    row.status = if message
                        .as_deref()
                        .map(|m| m.contains("冲突"))
                        .unwrap_or(false)
                    {
                        "conflict".into()
                    } else {
                        "failed".into()
                    };
                    row.message = message.clone();
                    true // 失败保留
                }
                None => true,
            }
        });
    }
}

/// 逐行变更预览 SQL：WHERE 带主键 + 旧值（乐观锁），
/// 期间被他人改过则影响 0 行 -> 冲突，不会覆盖。
pub fn preview_change_sql(
    kind: &str,
    schema: Option<&str>,
    table: &str,
    row: &RowChange,
) -> Result<String> {
    let canonical = workbench_kind(kind)?;
    let style = quote_style(canonical);
    if row.pk.is_empty() {
        return Err(DbError::Query("变更行缺少主键定位".into()));
    }
    if row.changes.is_empty() {
        return Err(DbError::Query("变更行没有实际变更".into()));
    }
    let sets: Vec<String> = row
        .changes
        .iter()
        .map(|c| {
            Ok(format!(
                "{} = {}",
                quote_ident(&c.column, style),
                value_literal(canonical, &c.new_value)?
            ))
        })
        .collect::<Result<_>>()?;
    let mut conditions: Vec<String> = Vec::new();
    for (name, value) in &row.pk {
        conditions.push(eq_condition(canonical, name, value)?);
    }
    for change in &row.changes {
        // 旧值也进 WHERE：主键列本身被改时 pk 条件已含旧值，不重复
        if row.pk.iter().any(|(name, _)| name == &change.column) {
            continue;
        }
        conditions.push(eq_condition(canonical, &change.column, &change.old_value)?);
    }
    Ok(format!(
        "UPDATE {} SET {} WHERE {}",
        qualified_name(schema, table, style),
        sets.join(", "),
        conditions.join(" AND ")
    ))
}

fn eq_condition(canonical: &str, column: &str, value: &Value) -> Result<String> {
    let col = quote_ident(column, quote_style(canonical));
    if value.is_null() {
        Ok(format!("{col} IS NULL"))
    } else {
        Ok(format!("{col} = {}", value_literal(canonical, value)?))
    }
}

/// 解析批量粘贴文本（TSV/CSV，Excel 复制默认 TSV）为行列矩阵。
/// 引号包裹的字段可含分隔符/换行（CSV 规则）。
pub fn parse_paste(text: &str) -> Vec<Vec<String>> {
    let delimiter = if text.contains('\t') { '\t' } else { ',' };
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut in_quotes = false;
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            in_quotes = true;
        } else if c == delimiter {
            row.push(std::mem::take(&mut field));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
        } else {
            field.push(c);
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    // 去掉末尾全空行（复制常带尾随换行）
    while rows
        .last()
        .map(|r| r.iter().all(|f| f.is_empty()))
        .unwrap_or(false)
    {
        rows.pop();
    }
    rows
}

/// 把粘贴矩阵应用到当前页行（从起始行列起），生成变更集增量。
/// `page_rows` 为当前页数据（列序与 columns 一致），主键列必须在列中；
/// 类型按旧值推断（数字列粘贴数字、NULL 标记转空值）。
pub fn paste_into_changeset(
    changeset: &mut ChangeSet,
    columns: &[String],
    pk_columns: &[String],
    page_rows: &[Vec<Value>],
    start_row: usize,
    start_col: usize,
    paste_text: &str,
) -> Result<usize> {
    if pk_columns.is_empty() {
        return Err(DbError::Query("批量编辑需要主键定位，该表无主键".into()));
    }
    let pk_indexes: Vec<usize> = pk_columns
        .iter()
        .map(|pk| {
            columns
                .iter()
                .position(|c| c == pk)
                .ok_or_else(|| DbError::Query(format!("当前页缺少主键列 {pk}")))
        })
        .collect::<Result<_>>()?;
    let matrix = parse_paste(paste_text);
    let mut applied = 0usize;
    for (r, paste_row) in matrix.iter().enumerate() {
        let Some(page_row) = page_rows.get(start_row + r) else {
            break; // 超出当前页的行不处理（不跨页猜行）
        };
        let pk: Vec<(String, Value)> = pk_columns
            .iter()
            .zip(&pk_indexes)
            .map(|(name, &idx)| {
                (
                    name.clone(),
                    page_row.get(idx).cloned().unwrap_or(Value::Null),
                )
            })
            .collect();
        if pk.iter().any(|(_, v)| v.is_null()) {
            return Err(DbError::Query(format!(
                "第 {} 行主键为空，无法定位",
                start_row + r + 1
            )));
        }
        for (c, text) in paste_row.iter().enumerate() {
            let col_idx = start_col + c;
            let Some(column) = columns.get(col_idx) else {
                break;
            };
            if pk_columns.contains(column) {
                continue; // 主键列粘贴跳过，防改错行
            }
            let old_value = page_row.get(col_idx).cloned().unwrap_or(Value::Null);
            let new_value = coerce_paste_value(text, &old_value);
            changeset.record(pk.clone(), column, old_value, new_value)?;
            applied += 1;
        }
    }
    Ok(applied)
}

fn coerce_paste_value(text: &str, old_value: &Value) -> Value {
    if text == "NULL" {
        return Value::Null;
    }
    match old_value {
        Value::Number(_) => text
            .trim()
            .parse::<i64>()
            .map(|i| Value::Number(i.into()))
            .or_else(|_| {
                text.trim()
                    .parse::<f64>()
                    .ok()
                    .and_then(serde_json::Number::from_f64)
                    .map(Value::Number)
                    .ok_or(())
            })
            .unwrap_or_else(|_| Value::String(text.to_string())),
        Value::Bool(_) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Value::Bool(true),
            "false" | "0" => Value::Bool(false),
            _ => Value::String(text.to_string()),
        },
        _ => Value::String(text.to_string()),
    }
}
