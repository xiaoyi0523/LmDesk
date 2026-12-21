use super::*;
use super::super::*;
use std::rc::Rc;

pub fn decode(bytes: &[u8]) -> Result<Value> {
    if !bytes.starts_with(&[0xAC, 0xED, 0x00, 0x05]) {
        return Err(DbError::Query(
            "不是 Java 序列化流（缺少 AC ED 00 05 魔数）".into(),
        ));
    }
    let mut parser = Parser {
        bytes,
        pos: 4,
        handles: Vec::new(),
    };
    let value = parser.parse_content(0)?;
    if parser.pos != bytes.len() {
        return Err(DbError::Query(format!(
            "Java 序列化解析失败: 尾部有多余字节（偏移 {}）",
            parser.pos
        )));
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    /// handle 表：0x7e0000 起编号，存已解析的 JSON 值/类描述
    handles: Vec<Handle>,
}

#[derive(Clone)]
enum Handle {
    Value(Value),
    ClassDesc(Rc<ClassDesc>),
    Str(String),
}

impl<'a> Parser<'a> {
    fn err(&self, msg: &str) -> DbError {
        DbError::Query(format!("Java 序列化解析失败（偏移 {}）: {msg}", self.pos))
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.pos + n > self.bytes.len() {
            return Err(self.err("数据不完整"));
        }
        let slice = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn push_handle(&mut self, handle: Handle) -> usize {
        self.handles.push(handle);
        0x7e0000 + self.handles.len() - 1
    }

    fn resolve_handle(&self, id: u32) -> Result<Handle> {
        let idx = (id as usize).checked_sub(0x7e0000).ok_or_else(|| {
            self.err(&format!("handle 引用不合法: {id:#x}"))
        })?;
        self.handles
            .get(idx)
            .cloned()
            .ok_or_else(|| self.err(&format!("handle 引用不存在: {id:#x}")))
    }

    /// modified UTF-8（Java DataOutput.writeUTF 口径，含 \0 的两字节编码与代理对）
    fn read_utf(&mut self) -> Result<String> {
        let len = self.u16()? as usize;
        let bytes = self.take(len)?;
        decode_modified_utf8(bytes).ok_or_else(|| self.err("modified UTF-8 不合法"))
    }

    fn read_long_utf(&mut self) -> Result<String> {
        let len = self.u64()? as usize;
        let bytes = self.take(len)?;
        decode_modified_utf8(bytes).ok_or_else(|| self.err("modified UTF-8 不合法"))
    }

    fn parse_content(&mut self, depth: usize) -> Result<Value> {
        if depth > 256 {
            return Err(self.err("嵌套过深"));
        }
        let tag = self.u8()?;
        match tag {
            TC_NULL => Ok(Value::Null),
            TC_REFERENCE => {
                let id = self.u32()?;
                match self.resolve_handle(id)? {
                    Handle::Value(v) => Ok(v),
                    Handle::Str(s) => Ok(Value::String(s)),
                    Handle::ClassDesc(desc) => Ok(json!({ "$java_classdesc": desc.name })),
                }
            }
            TC_STRING => {
                let s = self.read_utf()?;
                self.push_handle(Handle::Str(s.clone()));
                Ok(Value::String(s))
            }
            TC_LONGSTRING => {
                let s = self.read_long_utf()?;
                self.push_handle(Handle::Str(s.clone()));
                Ok(Value::String(s))
            }
            TC_OBJECT => self.parse_object(depth),
            TC_ARRAY => self.parse_array(depth),
            TC_ENUM => {
                let desc = self.parse_class_desc()?;
                let name = match self.parse_content(depth + 1)? {
                    Value::String(s) => s,
                    other => return Err(self.err(&format!("枚举常量名异常: {other}"))),
                };
                let value = json!({ "$java_enum": format!("{}.{}", desc.name, name) });
                self.push_handle(Handle::Value(value.clone()));
                Ok(value)
            }
            TC_CLASS => {
                let desc = self.parse_class_desc()?;
                let value = json!({ "$java_class_literal": desc.name });
                self.push_handle(Handle::Value(value.clone()));
                Ok(value)
            }
            TC_RESET => {
                self.handles.clear();
                self.parse_content(depth)
            }
            TC_EXCEPTION => Err(self.err("流内是序列化异常（TC_EXCEPTION），无法作为值查看")),
            TC_BLOCKDATA | TC_BLOCKDATALONG => {
                Err(self.err("顶层出现 blockdata，流结构异常"))
            }
            other => Err(self.err(&format!("未知标记 {other:#04x}"))),
        }
    }

    fn parse_class_desc(&mut self) -> Result<Rc<ClassDesc>> {
        let tag = self.u8()?;
        match tag {
            TC_NULL => Err(self.err("类描述为 null")),
            TC_REFERENCE => {
                let id = self.u32()?;
                match self.resolve_handle(id)? {
                    Handle::ClassDesc(desc) => Ok(desc),
                    _ => Err(self.err("类描述引用指向非类描述")),
                }
            }
            TC_PROXYCLASSDESC => {
                let count = self.u32()? as usize;
                let mut interfaces = Vec::new();
                for _ in 0..count {
                    interfaces.push(self.read_utf()?);
                }
                // classAnnotation + superClassDesc
                let annotations = self.parse_annotations()?;
                let super_desc = self.parse_super_desc()?;
                let desc = Rc::new(ClassDesc {
                    name: format!("proxy:{}", interfaces.join(",")),
                    suid: 0,
                    flags: SC_SERIALIZABLE,
                    fields: Vec::new(),
                    annotations,
                    super_desc,
                });
                self.push_handle(Handle::ClassDesc(desc.clone()));
                Ok(desc)
            }
            TC_CLASSDESC => {
                let name = self.read_utf()?;
                let suid = self.u64()? as i64;
                // handle 在字段描述之前分配（与 JVM 一致）
                let slot = self.handles.len();
                self.handles.push(Handle::Str(String::new())); // 占位
                let flags = self.u8()?;
                let field_count = self.u16()? as usize;
                let mut fields = Vec::with_capacity(field_count);
                for _ in 0..field_count {
                    let type_code = self.u8()?;
                    let field_name = self.read_utf()?;
                    let class_name = if type_code == b'L' || type_code == b'[' {
                        match self.parse_content(0)? {
                            Value::String(s) => Some(s),
                            _ => return Err(self.err("字段类型签名异常")),
                        }
                    } else {
                        None
                    };
                    fields.push(FieldDesc {
                        name: field_name,
                        type_code,
                        class_name,
                    });
                }
                let annotations = self.parse_annotations()?;
                let super_desc = self.parse_super_desc()?;
                let desc = Rc::new(ClassDesc {
                    name,
                    suid,
                    flags,
                    fields,
                    annotations,
                    super_desc,
                });
                self.handles[slot] = Handle::ClassDesc(desc.clone());
                Ok(desc)
            }
            other => Err(self.err(&format!("类描述标记异常 {other:#04x}"))),
        }
    }

    fn parse_super_desc(&mut self) -> Result<Option<Rc<ClassDesc>>> {
        // superClassDesc 可为 TC_NULL
        if self.bytes.get(self.pos) == Some(&TC_NULL) {
            self.pos += 1;
            return Ok(None);
        }
        Ok(Some(self.parse_class_desc()?))
    }

    /// classAnnotation / objectAnnotation：内容序列以 TC_ENDBLOCKDATA 结束，
    /// blockdata 原样保留为 {"$java_block_b64":...}
    fn parse_annotations(&mut self) -> Result<Vec<Value>> {
        let mut items = Vec::new();
        loop {
            match self.bytes.get(self.pos) {
                Some(&TC_ENDBLOCKDATA) => {
                    self.pos += 1;
                    return Ok(items);
                }
                Some(&TC_BLOCKDATA) => {
                    self.pos += 1;
                    let len = self.u8()? as usize;
                    let bytes = self.take(len)?;
                    items.push(json!({
                        "$java_block_b64": super::super::super::base64_encode(bytes)
                    }));
                }
                Some(&TC_BLOCKDATALONG) => {
                    self.pos += 1;
                    let len = self.u32()? as usize;
                    let bytes = self.take(len)?;
                    items.push(json!({
                        "$java_block_b64": super::super::super::base64_encode(bytes)
                    }));
                }
                Some(_) => items.push(self.parse_content(0)?),
                None => return Err(self.err("annotation 未闭合")),
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Value> {
        let desc = self.parse_class_desc()?;
        let slot = self.handles.len();
        self.handles.push(Handle::Value(Value::Null)); // 占位（自引用先占号）
        let value = self.read_object_data(&desc, depth)?;
        self.handles[slot] = Handle::Value(value.clone());
        Ok(value)
    }

    /// 按类描述链（父类在前）读字段数据与 annotation。
    fn read_object_data(&mut self, desc: &Rc<ClassDesc>, depth: usize) -> Result<Value> {
        if desc.flags & SC_EXTERNALIZABLE != 0 && desc.flags & SC_BLOCK_DATA == 0 {
            return Err(self.err(&format!(
                "类 {} 为 Externalizable 且无 block data，无法通用解析",
                desc.name
            )));
        }
        // 收集链：[最顶层父类, ..., 本类]
        let mut chain = Vec::new();
        let mut cur = Some(desc.clone());
        while let Some(d) = cur {
            chain.push(d.clone());
            cur = d.super_desc.clone();
        }
        chain.reverse();

        let mut fields = Map::new();
        let mut custom: Vec<Value> = Vec::new();
        for class in &chain {
            for field in &class.fields {
                let v = self.read_field_value(field, depth)?;
                fields.insert(field.name.clone(), v);
            }
            if class.flags & (SC_WRITE_METHOD | SC_EXTERNALIZABLE) != 0 {
                let items = self.parse_annotations()?;
                if !items.is_empty() {
                    custom.push(json!({
                        "class": class.name,
                        "items": items,
                    }));
                }
            }
        }
        Ok(object_to_json(desc, &chain, fields, custom))
    }

    fn read_field_value(&mut self, field: &FieldDesc, depth: usize) -> Result<Value> {
        match field.type_code {
            b'Z' => Ok(json!(self.u8()? != 0)),
            b'B' => Ok(json!(self.u8()? as i8)),
            b'C' => {
                let unit = self.u16()?;
                Ok(Value::String(
                    char::from_u32(unit as u32)
                        .map(|c| c.to_string())
                        .unwrap_or_default(),
                ))
            }
            b'S' => Ok(json!(self.u16()? as i16)),
            b'I' => Ok(json!(self.u32()? as i32)),
            b'J' => Ok(json!(self.u64()? as i64)),
            b'F' => Ok(json!(f32::from_be_bytes(
                self.take(4)?.try_into().unwrap()
            ))),
            b'D' => {
                let f = f64::from_be_bytes(self.take(8)?.try_into().unwrap());
                if f.is_finite() {
                    Ok(json!(f))
                } else {
                    Ok(json!({ "$java_double": f.to_string() }))
                }
            }
            b'L' | b'[' => self.parse_content(depth + 1),
            other => Err(self.err(&format!("字段类型码异常 {}", other as char))),
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Value> {
        let desc = self.parse_class_desc()?;
        let slot = self.handles.len();
        self.handles.push(Handle::Value(Value::Null));
        let len = self.u32()? as usize;
        // 数组类名形如 [B / [Ljava.lang.String; / [[I
        let component = desc.name.strip_prefix('[').unwrap_or(&desc.name);
        let value = match component {
            "Z" => {
                let bytes = self.take(len)?;
                Value::Array(bytes.iter().map(|b| json!(*b != 0)).collect())
            }
            "B" => {
                let bytes = self.take(len)?;
                json!({ "$java_bytes_b64": super::super::super::base64_encode(bytes) })
            }
            "C" => {
                let mut s = String::new();
                for _ in 0..len {
                    let unit = self.u16()?;
                    if let Some(c) = char::from_u32(unit as u32) {
                        s.push(c);
                    }
                }
                json!({ "$java_chars": s })
            }
            "S" => {
                let mut items = Vec::with_capacity(len);
                for _ in 0..len {
                    items.push(json!(self.u16()? as i16));
                }
                json!({ "$java_array": "short", "items": items })
            }
            "I" => {
                let mut items = Vec::with_capacity(len);
                for _ in 0..len {
                    items.push(json!(self.u32()? as i32));
                }
                json!({ "$java_array": "int", "items": items })
            }
            "J" => {
                let mut items = Vec::with_capacity(len);
                for _ in 0..len {
                    items.push(json!(self.u64()? as i64));
                }
                json!({ "$java_array": "long", "items": items })
            }
            "F" => {
                let mut items = Vec::with_capacity(len);
                for _ in 0..len {
                    items.push(json!(f32::from_be_bytes(
                        self.take(4)?.try_into().unwrap()
                    )));
                }
                json!({ "$java_array": "float", "items": items })
            }
            "D" => {
                let mut items = Vec::with_capacity(len);
                for _ in 0..len {
                    items.push(json!(f64::from_be_bytes(
                        self.take(8)?.try_into().unwrap()
                    )));
                }
                json!({ "$java_array": "double", "items": items })
            }
            _ => {
                let mut items = Vec::with_capacity(len);
                for _ in 0..len {
                    items.push(self.parse_content(depth + 1)?);
                }
                // 对象数组保留组件类型以便往返
                json!({
                    "$java_array": component,
                    "items": items,
                })
            }
        };
        self.handles[slot] = Handle::Value(value.clone());
        Ok(value)
    }
}

fn class_desc_meta(desc: &ClassDesc) -> Value {
    json!({
        "name": desc.name,
        "suid": desc.suid,
        "flags": desc.flags,
        "fields": desc.fields.iter().map(|f| json!({
            "name": f.name,
            "type": (f.type_code as char).to_string(),
            "class_name": f.class_name,
        })).collect::<Vec<_>>(),
        "annotations": desc.annotations,
        "super": desc.super_desc.as_ref().map(|s| class_desc_meta(s)),
    })
}

/// 对象 → 自然 JSON：常见 JDK 类型特判，其余带 $java_meta 通用形态。
fn object_to_json(
    desc: &Rc<ClassDesc>,
    chain: &[Rc<ClassDesc>],
    fields: Map<String, Value>,
    custom: Vec<Value>,
) -> Value {
    let meta = class_desc_meta(desc);
    let wrap = |mut map: Map<String, Value>| {
        map.insert("$java_meta".into(), meta.clone());
        if !custom.is_empty() {
            map.insert("$java_custom".into(), Value::Array(custom.clone()));
        }
        Value::Object(map)
    };
    match desc.name.as_str() {
        "java.lang.Integer" | "java.lang.Long" | "java.lang.Short" | "java.lang.Byte" => {
            if let Some(v) = fields.get("value") {
                let mut map = Map::new();
                map.insert("$java_number".into(), v.clone());
                map.insert("$java_class".into(), json!(desc.name));
                return wrap(map);
            }
        }
        "java.lang.Double" | "java.lang.Float" | "java.lang.Boolean"
        | "java.lang.Character" => {
            if let Some(v) = fields.get("value") {
                let mut map = Map::new();
                map.insert("$java_number".into(), v.clone());
                map.insert("$java_class".into(), json!(desc.name));
                return wrap(map);
            }
        }
        "java.util.ArrayList" | "java.util.LinkedList" | "java.util.HashSet"
        | "java.util.LinkedHashSet" => {
            // 元素在 writeObject 的 annotation 里（blockdata 头 + 逐个元素）
            let items: Vec<Value> = custom
                .iter()
                .flat_map(|entry| {
                    entry
                        .get("items")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                })
                .filter(|item| item.get("$java_block_b64").is_none())
                .collect();
            let mut map = Map::new();
            map.insert("$java_class".into(), json!(desc.name));
            map.insert("items".into(), Value::Array(items));
            map.insert("fields".into(), Value::Object(fields));
            return wrap(map);
        }
        "java.util.HashMap" | "java.util.LinkedHashMap" | "java.util.Hashtable" => {
            let flat: Vec<Value> = custom
                .iter()
                .flat_map(|entry| {
                    entry
                        .get("items")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                })
                .filter(|item| item.get("$java_block_b64").is_none())
                .collect();
            let entries: Vec<Value> = flat
                .chunks(2)
                .filter(|pair| pair.len() == 2)
                .map(|pair| json!([pair[0], pair[1]]))
                .collect();
            let mut map = Map::new();
            map.insert("$java_class".into(), json!(desc.name));
            map.insert("entries".into(), Value::Array(entries));
            map.insert("fields".into(), Value::Object(fields));
            return wrap(map);
        }
        "java.util.Date" => {
            // fastTime 在 annotation blockdata 里（8 字节）；字段无数据
            let millis = custom
                .iter()
                .flat_map(|entry| {
                    entry
                        .get("items")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                })
                .find_map(|item| {
                    let b64 = item.get("$java_block_b64")?.as_str()?;
                    let bytes = super::super::super::base64_decode(b64).ok()?;
                    if bytes.len() >= 8 {
                        Some(i64::from_be_bytes(bytes[..8].try_into().unwrap()))
                    } else {
                        None
                    }
                });
            if let Some(millis) = millis {
                let mut map = Map::new();
                map.insert("$java_class".into(), json!(desc.name));
                map.insert("$java_date_millis".into(), json!(millis));
                map.insert("fields".into(), Value::Object(fields));
                return wrap(map);
            }
        }
        _ => {}
    }
    let _ = chain;
    let mut map = Map::new();
    map.insert("$java_class".into(), json!(desc.name));
    map.insert("fields".into(), Value::Object(fields));
    wrap(map)
}
