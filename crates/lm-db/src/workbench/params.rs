//! DB09 参数化查询与 SQL 片段模板。
//!
//! 模板语法：`{{名称:类型}}` 或 `{{名称:类型=默认值}}`，类型为
//! text/number/date/datetime/bool/null。执行前按类型收集实参并安全
//! 绑定为字面量（带引号文本、日期、空值都正确处理）；收藏模板只存
//! 模板与参数定义，不保存敏感实参（默认值由用户显式写在模板里除外）。

use super::*;

/// 参数类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    Text,
    Number,
    Date,
    DateTime,
    Bool,
    /// 允许填空值（实参为空/null 时绑定 NULL，其余按文本）。
    NullableText,
}

impl ParamType {
    pub fn label(&self) -> &'static str {
        match self {
            ParamType::Text => "文本",
            ParamType::Number => "数字",
            ParamType::Date => "日期",
            ParamType::DateTime => "日期时间",
            ParamType::Bool => "布尔",
            ParamType::NullableText => "可空文本",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "text" | "string" | "文本" => ParamType::Text,
            "number" | "int" | "float" | "数字" => ParamType::Number,
            "date" | "日期" => ParamType::Date,
            "datetime" | "timestamp" | "日期时间" => ParamType::DateTime,
            "bool" | "boolean" | "布尔" => ParamType::Bool,
            "null" | "nullable" | "可空" => ParamType::NullableText,
            _ => return None,
        })
    }
}

/// 模板参数定义。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateParam {
    pub name: String,
    #[serde(rename = "type")]
    pub param_type: ParamType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

/// SQL 片段/模板（分类收藏；不含实参）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SqlSnippet {
    pub id: String,
    pub name: String,
    /// 分类（如「常用查询」「运维」）。
    #[serde(default)]
    pub category: String,
    pub sql: String,
    pub updated_at: i64,
}

struct Placeholder {
    start: usize,
    end: usize, // 含 }} 之后
    param: TemplateParam,
}

/// 扫描模板占位符：跳过字符串字面量、行注释、块注释内的 `{{...}}`。
fn scan_placeholders(template: &str) -> Result<Vec<Placeholder>> {
    let bytes = template.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' | b'"' | b'`' => {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == quote {
                        if i + 1 < bytes.len() && bytes[i + 1] == quote {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            b'-' if i + 1 < bytes.len() && bytes[i + 1] == b'-' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
            }
            b'{' if i + 1 < bytes.len() && bytes[i + 1] == b'{' => {
                let close = template[i + 2..]
                    .find("}}")
                    .ok_or_else(|| DbError::Query("模板参数未闭合：缺少 }}".into()))?;
                let inner = &template[i + 2..i + 2 + close];
                let (name_type, default) = match inner.split_once('=') {
                    Some((nt, d)) => (nt, Some(d.trim().to_string())),
                    None => (inner, None),
                };
                let (name, ty) = match name_type.split_once(':') {
                    Some((n, t)) => (n.trim().to_string(), t.trim()),
                    None => (name_type.trim().to_string(), "text"),
                };
                if name.is_empty() {
                    return Err(DbError::Query("模板参数名为空".into()));
                }
                let param_type = ParamType::parse(ty).ok_or_else(|| {
                    DbError::Query(format!(
                        "参数「{name}」类型 {ty} 不支持（text/number/date/datetime/bool/null）"
                    ))
                })?;
                out.push(Placeholder {
                    start: i,
                    end: i + 2 + close + 2,
                    param: TemplateParam {
                        name,
                        param_type,
                        default,
                    },
                });
                i += 2 + close + 2;
            }
            _ => i += 1,
        }
    }
    Ok(out)
}

/// 提取模板参数定义（同名只出现一次，类型冲突报错）。
pub fn extract_template_params(template: &str) -> Result<Vec<TemplateParam>> {
    let mut params: Vec<TemplateParam> = Vec::new();
    for ph in scan_placeholders(template)? {
        if let Some(existing) = params.iter().find(|p| p.name == ph.param.name) {
            if existing.param_type != ph.param.param_type {
                return Err(DbError::Query(format!(
                    "参数「{}」在模板中类型不一致（{} 与 {}）",
                    ph.param.name,
                    existing.param_type.label(),
                    ph.param.param_type.label()
                )));
            }
        } else {
            params.push(ph.param);
        }
    }
    Ok(params)
}

fn valid_date(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 3 {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (
        parts[0].parse::<i32>(),
        parts[1].parse::<u32>(),
        parts[2].parse::<u32>(),
    ) else {
        return false;
    };
    (1900..=9999).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)
}

fn bind_value(canonical: &str, param: &TemplateParam, raw: Option<&Value>) -> Result<String> {
    if matches!(raw, Some(Value::Null)) {
        // 显式空值绑定 NULL（与未填写严格区分）
        return Ok("NULL".to_string());
    }
    let text: Option<String> = match raw {
        None => param.default.clone(),
        Some(Value::String(s)) => Some(s.clone()),
        Some(other) => Some(match other {
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            _ => {
                return Err(DbError::Query(format!(
                    "参数「{}」不能是对象/数组",
                    param.name
                )))
            }
        }),
    };
    let Some(text) = text else {
        return Err(DbError::Query(format!("参数「{}」未填写", param.name)));
    };
    let trimmed = text.trim();
    Ok(match param.param_type {
        ParamType::Text => str_literal(canonical, &text),
        ParamType::NullableText => {
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
                "NULL".to_string()
            } else {
                str_literal(canonical, &text)
            }
        }
        ParamType::Number => {
            // 严格数字校验后原样绑定，杜绝注入
            let n: f64 = trimmed.parse().map_err(|_| {
                DbError::Query(format!("参数「{}」不是合法数字: {text}", param.name))
            })?;
            if !n.is_finite() {
                return Err(DbError::Query(format!("参数「{}」不是有限数字", param.name)));
            }
            trimmed.to_string()
        }
        ParamType::Date => {
            if !valid_date(trimmed) {
                return Err(DbError::Query(format!(
                    "参数「{}」不是合法日期（YYYY-MM-DD）: {text}",
                    param.name
                )));
            }
            str_literal(canonical, trimmed)
        }
        ParamType::DateTime => {
            let (date, time) = trimmed
                .split_once([' ', 'T'])
                .ok_or_else(|| DbError::Query(format!("参数「{}」不是合法日期时间: {text}", param.name)))?;
            let time_ok = {
                let p: Vec<&str> = time.split(':').collect();
                (p.len() == 2 || p.len() == 3)
                    && p.iter().all(|x| {
                        x.parse::<f64>()
                            .map(|v| (0.0..60.0).contains(&v))
                            .unwrap_or(false)
                    })
            };
            if !valid_date(date) || !time_ok {
                return Err(DbError::Query(format!(
                    "参数「{}」不是合法日期时间（YYYY-MM-DD HH:MM:SS）: {text}",
                    param.name
                )));
            }
            str_literal(canonical, &format!("{date} {time}"))
        }
        ParamType::Bool => {
            let b = match trimmed.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "是" => true,
                "false" | "0" | "no" | "否" => false,
                _ => {
                    return Err(DbError::Query(format!(
                        "参数「{}」不是合法布尔值: {text}",
                        param.name
                    )))
                }
            };
            value_literal(canonical, &Value::Bool(b))?
        }
    })
}

/// 把实参绑定进模板，返回可执行 SQL。实参以名称为键（JSON 对象）。
pub fn bind_template(kind: &str, template: &str, values: &Value) -> Result<String> {
    let canonical = workbench_kind(kind)?;
    let placeholders = scan_placeholders(template)?;
    if placeholders.is_empty() {
        return Ok(template.to_string());
    }
    let obj = values.as_object();
    let mut out = String::with_capacity(template.len());
    let mut cursor = 0;
    for ph in &placeholders {
        out.push_str(&template[cursor..ph.start]);
        let raw = obj.and_then(|o| o.get(&ph.param.name));
        out.push_str(&bind_value(canonical, &ph.param, raw)?);
        cursor = ph.end;
    }
    out.push_str(&template[cursor..]);
    Ok(out)
}

/// 收藏模板前校验：参数定义合法；返回参数列表供界面展示。
/// 实参不入收藏——本函数不接收实参，从结构上杜绝保存敏感值。
pub fn validate_snippet(snippet: &SqlSnippet) -> Result<Vec<TemplateParam>> {
    if snippet.name.trim().is_empty() {
        return Err(DbError::Query("模板名称为空".into()));
    }
    if snippet.sql.trim().is_empty() {
        return Err(DbError::Query("模板 SQL 为空".into()));
    }
    extract_template_params(&snippet.sql)
}
