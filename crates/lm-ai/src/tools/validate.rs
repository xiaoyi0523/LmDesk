use super::*;

/// 工具参数 schema 校验（A15，轻量自写、不引新依赖）：按工具定义的
/// `parameters` 做 required / 类型 / enum / additionalProperties /
/// 数组 items / 嵌套对象校验。不合规返回中文说明（回填模型修正），
/// 调用方不得执行。容忍项（防误伤合法调用）：可选字段传 null 视为
/// 未传；integer 接受 100.0 这类整数值浮点；无 properties 的自由
/// 对象（如 mongo filter）不限制键。未知键一律拒绝（schema 已明示
/// additionalProperties=false；内部 `__` 标记由调用方先剥离）。
pub fn validate_tool_args(def: &ToolDef, args: &Value) -> Result<(), String> {
    validate_schema(&def.parameters, args, "参数", 0)
        .map_err(|e| format!("工具 {} 参数不合规，未执行：{e}。请按工具 schema 修正后重试", def.name))
}

pub(super) fn json_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

pub(super) fn validate_schema(schema: &Value, value: &Value, path: &str, depth: usize) -> Result<(), String> {
    if depth > 32 {
        return Err(format!("{path} 嵌套过深"));
    }
    if let Some(allowed) = schema.get("enum").and_then(|v| v.as_array()) {
        // 空串视为未传（执行器有缺省处理），不误伤；其余必须命中枚举
        if value.as_str() != Some("") && !allowed.iter().any(|a| a == value) {
            let list: Vec<String> = allowed.iter().map(|a| a.to_string()).collect();
            return Err(format!("{path} 必须是 {} 之一，实际 {}", list.join("/"), value));
        }
    }
    let Some(kind) = schema.get("type").and_then(|v| v.as_str()) else {
        return Ok(());
    };
    let type_ok = match kind {
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" => value
            .as_i64()
            .is_some()
            || value.as_u64().is_some()
            || value.as_f64().is_some_and(|f| f.is_finite() && f.fract() == 0.0),
        "number" => value.is_number(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "null" => value.is_null(),
        _ => true,
    };
    if !type_ok {
        return Err(format!(
            "{path} 应为 {kind}，实际 {}",
            json_type_name(value)
        ));
    }
    match kind {
        "object" => {
            let obj = value.as_object().unwrap();
            let props = schema.get("properties").and_then(|v| v.as_object());
            let required: Vec<&str> = schema
                .get("required")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|r| r.as_str()).collect())
                .unwrap_or_default();
            for key in &required {
                match obj.get(*key) {
                    None | Some(Value::Null) => {
                        return Err(format!("缺少必填{path} {key}"));
                    }
                    _ => {}
                }
            }
            if let Some(props) = props {
                if !props.is_empty() {
                    for (key, val) in obj {
                        match props.get(key) {
                            Some(sub) => {
                                // 可选字段 null = 未传，不误伤
                                if val.is_null() && !required.contains(&key.as_str()) {
                                    continue;
                                }
                                validate_schema(sub, val, &format!("{path} {key}"), depth + 1)?;
                            }
                            None => {
                                if schema.get("additionalProperties")
                                    != Some(&Value::Bool(true))
                                {
                                    return Err(format!(
                                        "未知{path} {key}（additionalProperties=false，不接受 schema 外参数）"
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        "array" => {
            let arr = value.as_array().unwrap();
            if let Some(min) = schema.get("minItems").and_then(|v| v.as_u64()) {
                if (arr.len() as u64) < min {
                    return Err(format!("{path} 至少 {min} 项，实际 {} 项", arr.len()));
                }
            }
            if let Some(max) = schema.get("maxItems").and_then(|v| v.as_u64()) {
                if (arr.len() as u64) > max {
                    return Err(format!("{path} 至多 {max} 项，实际 {} 项", arr.len()));
                }
            }
            if let Some(items) = schema.get("items") {
                for (i, item) in arr.iter().enumerate() {
                    validate_schema(items, item, &format!("{path}[{i}]"), depth + 1)?;
                }
            }
        }
        "string" => {
            let text = value.as_str().unwrap();
            if let Some(min) = schema.get("minLength").and_then(|v| v.as_u64()) {
                if (text.chars().count() as u64) < min {
                    return Err(format!("{path} 长度至少 {min}"));
                }
            }
            if let Some(max) = schema.get("maxLength").and_then(|v| v.as_u64()) {
                if (text.chars().count() as u64) > max {
                    return Err(format!("{path} 长度至多 {max}"));
                }
            }
        }
        "integer" | "number" => {
            if let Some(n) = value.as_f64() {
                if let Some(min) = schema.get("minimum").and_then(|v| v.as_f64()) {
                    if n < min {
                        return Err(format!("{path} 应 ≥ {min}，实际 {n}"));
                    }
                }
                if let Some(max) = schema.get("maximum").and_then(|v| v.as_f64()) {
                    if n > max {
                        return Err(format!("{path} 应 ≤ {max}，实际 {n}"));
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}
