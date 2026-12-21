use super::*;

/// BSON → JSON（ObjectId/日期/Decimal128 转字符串，二进制转 hex，正则转 `/pat/opts`）。
pub fn bson_to_json(bson: &Bson) -> Value {
match bson {
Bson::Double(v) => json!(v),
Bson::String(v) | Bson::Symbol(v) | Bson::JavaScriptCode(v) => Value::String(v.clone()),
Bson::Array(items) => Value::Array(items.iter().map(bson_to_json).collect()),
Bson::Document(doc) => Value::Object(
doc.iter()
.map(|(k, v)| (k.clone(), bson_to_json(v)))
.collect::<Map<_, _>>(),
),
Bson::Boolean(v) => json!(v),
Bson::Null | Bson::Undefined => Value::Null,
Bson::RegularExpression(re) => Value::String(format!("/{}/{}", re.pattern, re.options)),
Bson::JavaScriptCodeWithScope(code) => Value::String(code.code.clone()),
Bson::Int32(v) => json!(v),
Bson::Int64(v) => json!(v),
Bson::Timestamp(ts) => json!({"$timestamp": {"t": ts.time, "i": ts.increment}}),
Bson::Binary(bin) => {
Value::String(bin.bytes.iter().map(|b| format!("{b:02x}")).collect())
}
Bson::ObjectId(oid) => Value::String(oid.to_hex()),
Bson::DateTime(dt) => Value::String(dt.try_to_rfc3339_string().unwrap_or_else(|_| dt.timestamp_millis().to_string())),
Bson::Decimal128(d) => Value::String(d.to_string()),
Bson::MaxKey => Value::String("$maxKey".to_string()),
Bson::MinKey => Value::String("$minKey".to_string()),
Bson::DbPointer(ptr) => Value::String(format!("{ptr:?}")),
}
}

/// 文档列表 → 表格（字段并集为列、保持首次出现顺序，缺失字段填 null）。
pub(crate) fn documents_to_page(docs: Vec<Document>, total: i64) -> TablePage {
let mut columns: Vec<String> = Vec::new();
for doc in &docs {
for key in doc.keys() {
if!columns.contains(key) {
columns.push(key.clone());
}
}
}
let rows = docs
.iter()
.map(|doc| {
columns
.iter()
.map(|col| doc.get(col).map_or(Value::Null, bson_to_json))
.collect()
})
.collect();
TablePage::new(columns, rows, total)
}

