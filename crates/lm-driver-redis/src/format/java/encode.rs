use super::*;
use super::super::*;

// ---- 编码（JSON → Java 流） ----

pub fn encode(value: &Value) -> Result<Vec<u8>> {
    let mut writer = Writer {
        out: vec![0xAC, 0xED, 0x00, 0x05],
        class_desc_handles: HashMap::new(),
        next_handle: 0x7e0000,
    };
    writer.write_value(value)?;
    Ok(writer.out)
}

struct Writer {
    out: Vec<u8>,
    /// 类名 → 已写出的 classdesc handle（同类后续对象用引用）
    class_desc_handles: HashMap<String, u32>,
    next_handle: u32,
}

impl Writer {
    fn alloc_handle(&mut self) -> u32 {
        let id = self.next_handle;
        self.next_handle += 1;
        id
    }

    fn write_utf(&mut self, text: &str) {
        let bytes = encode_modified_utf8(text);
        self.out
            .extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        self.out.extend_from_slice(&bytes);
    }

    fn write_string(&mut self, text: &str) {
        let bytes = encode_modified_utf8(text);
        if bytes.len() > 0xFFFF {
            self.out.push(TC_LONGSTRING);
            self.out
                .extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        } else {
            self.out.push(TC_STRING);
            self.out
                .extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        }
        self.out.extend_from_slice(&bytes);
        self.alloc_handle();
    }

    fn write_value(&mut self, value: &Value) -> Result<()> {
        match value {
            Value::Null => {
                self.out.push(TC_NULL);
                Ok(())
            }
            Value::String(s) => {
                self.write_string(s);
                Ok(())
            }
            Value::Bool(b) => self.write_boxed("java.lang.Boolean", json!(b)),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    if i >= i32::MIN as i64 && i <= i32::MAX as i64 {
                        self.write_boxed("java.lang.Integer", json!(i))
                    } else {
                        self.write_boxed("java.lang.Long", json!(i))
                    }
                } else {
                    self.write_boxed("java.lang.Double", json!(n.as_f64().unwrap_or(0.0)))
                }
            }
            Value::Array(items) => {
                // 裸数组按 ArrayList 构造
                let mut map = Map::new();
                map.insert("$java_class".into(), json!("java.util.ArrayList"));
                map.insert("items".into(), Value::Array(items.clone()));
                self.write_object(&Value::Object(map))
            }
            Value::Object(map) => {
                if let Some(b64) = map.get("$java_bytes_b64").and_then(Value::as_str) {
                    let bytes = super::super::super::base64_decode(b64).map_err(DbError::Query)?;
                    return self.write_byte_array(&bytes);
                }
                if map.contains_key("$java_class") || map.contains_key("$java_meta") {
                    return self.write_object(value);
                }
                if let Some(enum_name) = map.get("$java_enum").and_then(Value::as_str) {
                    return self.write_enum(enum_name);
                }
                if let Some(array) = map.get("$java_array").and_then(Value::as_str) {
                    let items = map
                        .get("items")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    return self.write_typed_array(array, &items);
                }
                if let Some(chars) = map.get("$java_chars").and_then(Value::as_str) {
                    let units: Vec<u16> = chars.encode_utf16().collect();
                    self.write_array_header("[C", units.len());
                    for unit in units {
                        self.out.extend_from_slice(&unit.to_be_bytes());
                    }
                    return Ok(());
                }
                // 普通对象按 HashMap<String,Object> 构造
                let entries: Vec<Value> = map
                    .iter()
                    .map(|(k, v)| json!([k, v]))
                    .collect();
                let mut wrapped = Map::new();
                wrapped.insert("$java_class".into(), json!("java.util.HashMap"));
                wrapped.insert("entries".into(), Value::Array(entries));
                self.write_object(&Value::Object(wrapped))
            }
        }
    }

    fn write_boxed(&mut self, class: &str, inner: Value) -> Result<()> {
        let mut map = Map::new();
        map.insert("$java_class".into(), json!(class));
        map.insert("$java_number".into(), inner);
        self.write_object(&Value::Object(map))
    }

    fn write_enum(&mut self, full_name: &str) -> Result<()> {
        let (class, constant) = full_name
            .rsplit_once('.')
            .ok_or_else(|| DbError::Query(format!("Java 枚举名不合法: {full_name}")))?;
        self.out.push(TC_ENUM);
        let meta = json!({
            "name": class, "suid": 0, "flags": SC_ENUM | SC_SERIALIZABLE,
            "fields": [], "annotations": [], "super": {
                "name": "java.lang.Enum", "suid": 0, "flags": SC_SERIALIZABLE,
                "fields": [], "annotations": [], "super": null
            }
        });
        self.write_class_desc(&meta)?;
        self.alloc_handle();
        self.write_string(constant);
        Ok(())
    }

    fn write_array_header(&mut self, class_name: &str, len: usize) {
        self.out.push(TC_ARRAY);
        let meta = json!({
            "name": class_name, "suid": 0, "flags": SC_SERIALIZABLE,
            "fields": [], "annotations": [], "super": null
        });
        // 数组 classdesc 失败只可能是内部错误，忽略返回值保持签名简单
        let _ = self.write_class_desc(&meta);
        self.alloc_handle();
        self.out.extend_from_slice(&(len as u32).to_be_bytes());
    }

    fn write_byte_array(&mut self, bytes: &[u8]) -> Result<()> {
        self.write_array_header("[B", bytes.len());
        self.out.extend_from_slice(bytes);
        Ok(())
    }

    fn write_typed_array(&mut self, component: &str, items: &[Value]) -> Result<()> {
        let (class_name, code) = match component {
            "short" => ("[S", 'S'),
            "int" => ("[I", 'I'),
            "long" => ("[J", 'J'),
            "float" => ("[F", 'F'),
            "double" => ("[D", 'D'),
            "boolean" => ("[Z", 'Z'),
            other => {
                // 对象数组：component 形如 Ljava.lang.String; 或 [I
                let class_name = format!("[{other}");
                self.write_array_header(&class_name, items.len());
                for item in items {
                    self.write_value(item)?;
                }
                return Ok(());
            }
        };
        self.write_array_header(class_name, items.len());
        for item in items {
            self.write_primitive(code as u8, item)?;
        }
        Ok(())
    }

    fn write_primitive(&mut self, type_code: u8, value: &Value) -> Result<()> {
        match type_code {
            b'Z' => self.out.push(if value.as_bool().unwrap_or(false) { 1 } else { 0 }),
            b'B' => self.out.push(value.as_i64().unwrap_or(0) as i8 as u8),
            b'C' => {
                let unit = value
                    .as_str()
                    .and_then(|s| s.encode_utf16().next())
                    .unwrap_or(0);
                self.out.extend_from_slice(&unit.to_be_bytes());
            }
            b'S' => self
                .out
                .extend_from_slice(&(value.as_i64().unwrap_or(0) as i16).to_be_bytes()),
            b'I' => self
                .out
                .extend_from_slice(&(value.as_i64().unwrap_or(0) as i32).to_be_bytes()),
            b'J' => self
                .out
                .extend_from_slice(&value.as_i64().unwrap_or(0).to_be_bytes()),
            b'F' => self.out.extend_from_slice(
                &(value.as_f64().unwrap_or(0.0) as f32).to_be_bytes(),
            ),
            b'D' => {
                let f = value
                    .as_f64()
                    .or_else(|| {
                        value
                            .get("$java_double")
                            .and_then(Value::as_str)
                            .and_then(|s| s.parse().ok())
                    })
                    .unwrap_or(0.0);
                self.out.extend_from_slice(&f.to_be_bytes());
            }
            _ => return Err(DbError::Query(format!("Java 字段类型码异常 {}", type_code as char))),
        }
        Ok(())
    }

    /// 写 classdesc（或引用已写过的同类描述），返回是否新写。
    fn write_class_desc(&mut self, meta: &Value) -> Result<()> {
        let name = meta
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| DbError::Query("Java $java_meta 缺少类名".into()))?;
        if let Some(handle) = self.class_desc_handles.get(name) {
            self.out.push(TC_REFERENCE);
            self.out.extend_from_slice(&handle.to_be_bytes());
            return Ok(());
        }
        self.out.push(TC_CLASSDESC);
        self.write_utf(name);
        let suid = meta.get("suid").and_then(Value::as_i64).unwrap_or(0);
        self.out.extend_from_slice(&suid.to_be_bytes());
        let handle = self.alloc_handle();
        self.class_desc_handles.insert(name.to_string(), handle);
        let flags = meta.get("flags").and_then(Value::as_u64).unwrap_or(2) as u8;
        self.out.push(flags);
        let fields = meta
            .get("fields")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        self.out
            .extend_from_slice(&(fields.len() as u16).to_be_bytes());
        for field in &fields {
            let type_code = field
                .get("type")
                .and_then(Value::as_str)
                .and_then(|t| t.bytes().next())
                .unwrap_or(b'L');
            self.out.push(type_code);
            self.write_utf(field.get("name").and_then(Value::as_str).unwrap_or(""));
            if type_code == b'L' || type_code == b'[' {
                let sig = field
                    .get("class_name")
                    .and_then(Value::as_str)
                    .unwrap_or("Ljava/lang/Object;");
                self.write_string(sig);
            }
        }
        // classAnnotation
        if let Some(annotations) = meta.get("annotations").and_then(Value::as_array) {
            for item in annotations {
                self.write_annotation_item(item)?;
            }
        }
        self.out.push(TC_ENDBLOCKDATA);
        // superClassDesc
        match meta.get("super") {
            Some(super_meta) if !super_meta.is_null() => {
                self.write_class_desc(super_meta)?;
            }
            _ => self.out.push(TC_NULL),
        }
        Ok(())
    }

    fn write_annotation_item(&mut self, item: &Value) -> Result<()> {
        if let Some(b64) = item.get("$java_block_b64").and_then(Value::as_str) {
            let bytes = super::super::super::base64_decode(b64).map_err(DbError::Query)?;
            if bytes.len() <= 255 {
                self.out.push(TC_BLOCKDATA);
                self.out.push(bytes.len() as u8);
            } else {
                self.out.push(TC_BLOCKDATALONG);
                self.out
                    .extend_from_slice(&(bytes.len() as u32).to_be_bytes());
            }
            self.out.extend_from_slice(&bytes);
            Ok(())
        } else {
            self.write_value(item)
        }
    }

    /// 已知 JDK 类的默认 meta（无 $java_meta 时从零构造用）。
    fn default_meta(class: &str) -> Option<Value> {
        let field = |name: &str, ty: &str, sig: Option<&str>| {
            json!({ "name": name, "type": ty, "class_name": sig })
        };
        let meta = |name: &str, suid: i64, flags: u8, fields: Vec<Value>, super_meta: Value| {
            json!({
                "name": name, "suid": suid, "flags": flags,
                "fields": fields, "annotations": [], "super": super_meta
            })
        };
        let number_super = meta(
            "java.lang.Number",
            -8742448824652078965,
            SC_SERIALIZABLE,
            vec![],
            Value::Null,
        );
        Some(match class {
            "java.lang.Integer" => meta(class, 1360826667806852920, SC_SERIALIZABLE,
                vec![field("value", "I", None)], number_super),
            "java.lang.Long" => meta(class, 4290774380558885855, SC_SERIALIZABLE,
                vec![field("value", "J", None)], number_super),
            "java.lang.Short" => meta(class, 7515723908773894738, SC_SERIALIZABLE,
                vec![field("value", "S", None)], number_super),
            "java.lang.Byte" => meta(class, -801541823161191398, SC_SERIALIZABLE,
                vec![field("value", "B", None)], number_super),
            "java.lang.Double" => meta(class, -9172774392245257468, SC_SERIALIZABLE,
                vec![field("value", "D", None)], number_super),
            "java.lang.Float" => meta(class, -2671257302660747028, SC_SERIALIZABLE,
                vec![field("value", "F", None)], number_super),
            "java.lang.Boolean" => meta(class, -3665804199014368530, SC_SERIALIZABLE,
                vec![field("value", "Z", None)], Value::Null),
            "java.lang.Character" => meta(class, 3786198910865385080, SC_SERIALIZABLE,
                vec![field("value", "C", None)], Value::Null),
            "java.util.ArrayList" => meta(class, 8683452581122892189,
                SC_SERIALIZABLE | SC_WRITE_METHOD,
                vec![field("size", "I", None)],
                meta("java.util.AbstractList", 7528190054484249153, SC_SERIALIZABLE, vec![],
                    meta("java.util.AbstractCollection", 3053995032091335093,
                        SC_SERIALIZABLE, vec![], Value::Null))),
            "java.util.HashMap" => meta(class, 362498820763181265,
                SC_SERIALIZABLE | SC_WRITE_METHOD,
                vec![
                    field("loadFactor", "F", None),
                    field("threshold", "I", None),
                ],
                meta("java.util.AbstractMap", -6426028081105594321, SC_SERIALIZABLE,
                    vec![], Value::Null)),
            "java.util.Date" => meta(class, 7523967970034938905,
                SC_SERIALIZABLE | SC_WRITE_METHOD, vec![], Value::Null),
            _ => return None,
        })
    }

    fn write_object(&mut self, value: &Value) -> Result<()> {
        let map = value
            .as_object()
            .ok_or_else(|| DbError::Query("Java 对象须为 JSON 对象".into()))?;
        let class = map
            .get("$java_class")
            .and_then(Value::as_str)
            .or_else(|| {
                map.get("$java_meta")
                    .and_then(|m| m.get("name"))
                    .and_then(Value::as_str)
            })
            .ok_or_else(|| DbError::Query("Java 对象缺少 $java_class".into()))?
            .to_string();
        let meta = match map.get("$java_meta") {
            Some(meta) => meta.clone(),
            None => Self::default_meta(&class).ok_or_else(|| {
                DbError::Query(format!(
                    "Java 类 {class} 无 $java_meta（字段描述），无法从零构造；请保留查看时返回的 $java_meta 再编辑"
                ))
            })?,
        };
        self.out.push(TC_OBJECT);
        self.write_class_desc(&meta)?;
        self.alloc_handle();

        // 字段值来源：fields 对象 / $java_number / 集合的 size 等默认值
        let mut fields: Map<String, Value> = map
            .get("fields")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if let Some(number) = map.get("$java_number") {
            fields.insert("value".into(), number.clone());
        }
        let items = map.get("items").and_then(Value::as_array).cloned();
        let entries = map.get("entries").and_then(Value::as_array).cloned();
        if class == "java.util.ArrayList" {
            if let Some(items) = &items {
                fields.insert("size".into(), json!(items.len()));
            }
        }
        if class == "java.util.HashMap" {
            fields.entry("loadFactor").or_insert(json!(0.75));
            fields.entry("threshold").or_insert(json!(12));
        }

        // 类链（父类在前）逐类写字段 + annotation
        let mut chain = Vec::new();
        let mut cur = Some(meta.clone());
        while let Some(m) = cur {
            chain.push(m.clone());
            cur = m.get("super").filter(|s| !s.is_null()).cloned();
        }
        chain.reverse();

        let custom: Vec<Value> = map
            .get("$java_custom")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let has_custom = !custom.is_empty();
        // 集合类编辑了 items/entries 时，custom 里的旧元素已过期：
        // 以 items/entries 为准重建 annotation（保留 blockdata 头并按
        // 新元素数修正 ArrayList/HashMap 的容量字段块）。
        let rebuild_collection = (items.is_some()
            && matches!(
                class.as_str(),
                "java.util.ArrayList" | "java.util.LinkedList" | "java.util.HashSet"
                    | "java.util.LinkedHashSet"
            ))
            || (entries.is_some()
                && matches!(
                    class.as_str(),
                    "java.util.HashMap" | "java.util.LinkedHashMap" | "java.util.Hashtable"
                ));

        for class_meta in &chain {
            let class_name = class_meta
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if let Some(field_descs) = class_meta.get("fields").and_then(Value::as_array) {
                for field in field_descs {
                    let field_name =
                        field.get("name").and_then(Value::as_str).unwrap_or("");
                    let type_code = field
                        .get("type")
                        .and_then(Value::as_str)
                        .and_then(|t| t.bytes().next())
                        .unwrap_or(b'L');
                    let field_value =
                        fields.get(field_name).cloned().unwrap_or(Value::Null);
                    if type_code == b'L' || type_code == b'[' {
                        self.write_value(&field_value)?;
                    } else {
                        self.write_primitive(type_code, &field_value)?;
                    }
                }
            }
            let flags = class_meta.get("flags").and_then(Value::as_u64).unwrap_or(0) as u8;
            if flags & (SC_WRITE_METHOD | SC_EXTERNALIZABLE) != 0 {
                if rebuild_collection && class_name == class {
                    self.write_collection_annotation(&class, items.as_deref(), entries.as_deref())?;
                } else if has_custom {
                    // 原样回放该类的 annotation 内容
                    for entry in &custom {
                        if entry.get("class").and_then(Value::as_str) == Some(&class_name) {
                            if let Some(items) =
                                entry.get("items").and_then(Value::as_array)
                            {
                                for item in items {
                                    self.write_annotation_item(item)?;
                                }
                            }
                        }
                    }
                    self.out.push(TC_ENDBLOCKDATA);
                } else if class == "java.util.Date" && class_name == class {
                    let millis = map
                        .get("$java_date_millis")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    self.out.push(TC_BLOCKDATA);
                    self.out.push(8);
                    self.out.extend_from_slice(&millis.to_be_bytes());
                    self.out.push(TC_ENDBLOCKDATA);
                } else if rebuild_collection {
                    self.out.push(TC_ENDBLOCKDATA);
                } else {
                    // 无 custom 记录的 writeObject 类：只能写空 annotation，
                    // 明确报错而不是写出坏流
                    return Err(DbError::Query(format!(
                        "Java 类 {class_name} 有自定义 writeObject 且无 $java_custom 记录，无法重建"
                    )));
                }
            }
        }
        Ok(())
    }

    fn write_collection_annotation(
        &mut self,
        class: &str,
        items: Option<&[Value]>,
        entries: Option<&[Value]>,
    ) -> Result<()> {
        match class {
            "java.util.ArrayList" => {
                // writeObject: blockdata(capacity int) + 逐个元素
                let items = items.unwrap_or(&[]);
                self.out.push(TC_BLOCKDATA);
                self.out.push(4);
                self.out
                    .extend_from_slice(&(items.len() as i32).to_be_bytes());
                for item in items {
                    self.write_value(item)?;
                }
            }
            "java.util.HashMap" | "java.util.LinkedHashMap" => {
                // writeObject: blockdata(capacity int + size int) + 键值交替
                let entries = entries.unwrap_or(&[]);
                self.out.push(TC_BLOCKDATA);
                self.out.push(8);
                self.out.extend_from_slice(&16i32.to_be_bytes());
                self.out
                    .extend_from_slice(&(entries.len() as i32).to_be_bytes());
                for entry in entries {
                    let pair = entry
                        .as_array()
                        .filter(|p| p.len() == 2)
                        .ok_or_else(|| DbError::Query("Java Map entries 每项须为 [键, 值]".into()))?;
                    self.write_value(&pair[0])?;
                    self.write_value(&pair[1])?;
                }
            }
            _ => {
                // LinkedList/HashSet 等：元素逐个写（无 blockdata 头的近似；
                // 带 $java_custom 时走原样回放路径，不到这里）
                if let Some(items) = items {
                    for item in items {
                        self.write_value(item)?;
                    }
                }
                if let Some(entries) = entries {
                    for entry in entries {
                        if let Some(pair) = entry.as_array().filter(|p| p.len() == 2) {
                            self.write_value(&pair[0])?;
                            self.write_value(&pair[1])?;
                        }
                    }
                }
            }
        }
        self.out.push(TC_ENDBLOCKDATA);
        Ok(())
    }
}
