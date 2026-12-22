use super::*;

pub(crate) fn query_err(e: redis::RedisError) -> DbError {
DbError::Query(e.to_string())
}

/// Redis 回复 → JSON（非 UTF-8 的 bulk string 转 hex 并标注）。
pub fn redis_value_to_json(value: &RedisValue) -> Value {
match value {
RedisValue::Nil => Value::Null,
RedisValue::Int(v) => json!(v),
RedisValue::BulkString(bytes) => match std::str::from_utf8(bytes) {
Ok(s) => Value::String(s.to_string()),
Err(_) => json!({
"$binary_hex": bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
}),
},
RedisValue::Array(items) | RedisValue::Set(items) => {
Value::Array(items.iter().map(redis_value_to_json).collect())
}
RedisValue::SimpleString(s) => Value::String(s.clone()),
RedisValue::Okay => Value::String("OK".to_string()),
RedisValue::Map(pairs) => {
let mut map = Map::new();
for (k, v) in pairs {
let key = match redis_value_to_json(k) {
Value::String(s) => s,
other => other.to_string(),
};
map.insert(key, redis_value_to_json(v));
}
Value::Object(map)
}
RedisValue::Attribute { data,..} => redis_value_to_json(data),
RedisValue::Double(v) => json!(v),
RedisValue::Boolean(v) => json!(v),
RedisValue::VerbatimString { text,..} => Value::String(text.clone()),
RedisValue::BigNumber(v) => Value::String(v.to_string()),
RedisValue::Push { data,..} => {
Value::Array(data.iter().map(redis_value_to_json).collect())
}
RedisValue::ServerError(e) => Value::String(format!("{e:?}")),
}
}

/// 简单命令分词：空白分隔，支持单/双引号包裹（含空格的值）与反斜杠转义。
/// JSON 参数（RedisJSON 的 `{...}`/`[...]`）整体作为一个参数：括号内
/// 引号原样保留、空白不切分，否则 `JSON.SET k $ {"a":1}` 会被剥掉
/// 引号变成非法 JSON。
pub fn parse_command(input: &str) -> Result<Vec<String>> {
let mut args = Vec::new();
let mut current = String::new();
let mut quote: Option<char> = None;
let mut escaped = false;
let mut has_token = false;
let mut depth = 0i32;
for ch in input.chars() {
if escaped {
current.push(ch);
escaped = false;
continue;
}
match quote {
Some(q) => {
if ch == '\\' {
escaped = true;
} else if ch == q {
quote = None;
} else {
current.push(ch);
}
}
None => match ch {
'\'' | '"' if depth == 0 => {
quote = Some(ch);
has_token = true;
}
'\\' if depth == 0 => {
escaped = true;
has_token = true;
}
c if c.is_whitespace() && depth == 0 => {
if has_token ||!current.is_empty() {
args.push(std::mem::take(&mut current));
has_token = false;
}
}
c => {
if c == '{' || c == '[' {
depth += 1;
} else if (c == '}' || c == ']') && depth > 0 {
depth -= 1;
}
current.push(c);
has_token = true;
}
},
}
}
if quote.is_some() {
return Err(DbError::Query("命令引号未闭合".to_string()));
}
if has_token ||!current.is_empty() {
args.push(current);
}
if args.is_empty() {
return Err(DbError::Query("没有可执行的命令".to_string()));
}
Ok(args)
}


