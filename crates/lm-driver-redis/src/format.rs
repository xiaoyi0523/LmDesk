//! Redis string 值格式查看/编辑后端：XML / PHP 序列化 / MsgPack /
//! Java 序列化 / 二进制（hex/base64），外加 text / JSON。
//!
//! 统一模型：[`decode_value`] 把原始字节解成可编辑的 JSON 树
//! （`value`）+ 人类可读文本（`text`）；[`encode_value`] 把编辑后的
//! JSON 树（或文本）按目标格式重新序列化为字节写回。往返语义：
//! decode→encode→decode 后 JSON 树相等（字节级不保证与原值逐字相同，
//! 如 PHP 数组键序、Java handle 编号、XML 空白）。
//!
//! 各格式 JSON 约定：
//! - XML：`{"$xml":"tag","@attrs":{...},"#text":"...","children":[...]}`，
//!   无属性/无子元素时省略对应键；纯文本元素 `children` 省略。
//! - PHP：标量直映射；数组若键为 0..n-1 连续整数映射 JSON 数组，
//!   否则映射对象（整数键转字符串）；对象
//!   `{"$php_class":"Foo","props":{...}}`（属性名含 `\0*\0`/`\0类\0`
//!   前缀时原样保留在键里，往返不丢可见性信息）。
//! - MsgPack：bin → `{"$bin_b64":...}`，ext →
//!   `{"$ext_type":n,"$ext_b64":...}`，非字符串键 map →
//!   `{"$map":[[k,v],...]}`；其余直映射。
//! - Java：字符串/数值包装类/数组/List/Set/Map 尽量映射自然 JSON；
//!   普通对象 `{"$java_class":"com.Foo","fields":{...}}` 并附
//!   `$java_meta`（serialVersionUID、字段描述、父类链、自定义
//!   writeObject 的 blockdata 原样保留），encode 据此重建流。
//!   无 `$java_meta` 时只支持字符串/null/数组/常见集合的从零构造。
//! - Binary：`{"$binary_hex":...,"$binary_b64":...,"size":n}`，
//!   编辑时给 hex 或 b64 文本均可。

use lm_db::{DbError, Result};
use serde_json::{json, Map, Value};

/// 值格式（前端格式下拉与命令层共用字符串口径）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueFormat {
    Text,
    Json,
    Xml,
    Php,
    MsgPack,
    Java,
    Binary,
}

impl ValueFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            ValueFormat::Text => "text",
            ValueFormat::Json => "json",
            ValueFormat::Xml => "xml",
            ValueFormat::Php => "php",
            ValueFormat::MsgPack => "msgpack",
            ValueFormat::Java => "java",
            ValueFormat::Binary => "binary",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "text" | "string" | "raw" => Ok(ValueFormat::Text),
            "json" => Ok(ValueFormat::Json),
            "xml" => Ok(ValueFormat::Xml),
            "php" | "php_serialize" | "php-serialize" => Ok(ValueFormat::Php),
            "msgpack" | "messagepack" | "mpack" => Ok(ValueFormat::MsgPack),
            "java" | "java_serialize" | "jdk" => Ok(ValueFormat::Java),
            "binary" | "bin" | "hex" | "base64" => Ok(ValueFormat::Binary),
            other => Err(DbError::Query(format!(
                "不支持的 Redis 值格式: {other}（应为 text/json/xml/php/msgpack/java/binary）"
            ))),
        }
    }
}

/// 探测字节最可能的格式（只作默认展示，用户可手动切换强制解析）。
/// 顺序：Java 魔数 → PHP 序列化特征 → JSON → XML → MsgPack
/// （须完整解完且非纯文本）→ UTF-8 文本 → 二进制。
pub fn detect_format(bytes: &[u8]) -> ValueFormat {
    if bytes.starts_with(&[0xAC, 0xED, 0x00, 0x05]) {
        return ValueFormat::Java;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        let t = text.trim();
        if is_php_serialized(t) && php::decode(t.as_bytes()).is_ok() {
            return ValueFormat::Php;
        }
        if (t.starts_with('{') || t.starts_with('['))
            && serde_json::from_str::<Value>(t).is_ok()
        {
            return ValueFormat::Json;
        }
        if t.starts_with('<') && xml::decode(t).is_ok() {
            return ValueFormat::Xml;
        }
        // 纯文本优先于 MsgPack：如 "hello" 的首字节也是 fixstr 头，
        // 但整串按 MsgPack 解不完（有尾随字节）时自然落到文本。
        if msgpack::decode(bytes).is_ok() && !is_plain_text(bytes) {
            return ValueFormat::MsgPack;
        }
        return ValueFormat::Text;
    }
    if msgpack::decode(bytes).is_ok() {
        return ValueFormat::MsgPack;
    }
    ValueFormat::Binary
}

fn is_plain_text(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes)
        .map(|t| !t.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')))
        .unwrap_or(false)
}

fn is_php_serialized(t: &str) -> bool {
    // N; / b:0; / i:1; / d:1.5; / s:3:".."; / a:1:{..} / O:3:"Foo":..
    if t == "N;" {
        return true;
    }
    let mut chars = t.chars();
    match (chars.next(), chars.next()) {
        (Some(c), Some(':')) => matches!(c, 'b' | 'i' | 'd' | 's' | 'a' | 'O' | 'C' | 'E'),
        _ => false,
    }
}

/// 解码结果：JSON 树 + 展示文本。
#[derive(Debug, Clone)]
pub struct DecodedValue {
    pub format: ValueFormat,
    pub value: Value,
    pub text: String,
}

/// 按指定格式（None = 自动探测）解码原始字节。
pub fn decode_value(bytes: &[u8], format: Option<ValueFormat>) -> Result<DecodedValue> {
    let format = format.unwrap_or_else(|| detect_format(bytes));
    let value = match format {
        ValueFormat::Text => {
            let text = String::from_utf8(bytes.to_vec()).map_err(|_| {
                DbError::Query("值不是合法 UTF-8 文本，请改用 binary 格式查看".into())
            })?;
            return Ok(DecodedValue {
                format,
                text: text.clone(),
                value: Value::String(text),
            });
        }
        ValueFormat::Json => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| DbError::Query("值不是合法 UTF-8，无法按 JSON 解析".into()))?;
            serde_json::from_str(text)
                .map_err(|e| DbError::Query(format!("JSON 解析失败: {e}")))?
        }
        ValueFormat::Xml => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| DbError::Query("值不是合法 UTF-8，无法按 XML 解析".into()))?;
            xml::decode(text)?
        }
        ValueFormat::Php => php::decode(bytes)?,
        ValueFormat::MsgPack => msgpack::decode(bytes)?,
        ValueFormat::Java => java::decode(bytes)?,
        ValueFormat::Binary => json!({
            "$binary_hex": hex_encode(bytes),
            "$binary_b64": super::base64_encode(bytes),
            "size": bytes.len(),
        }),
    };
    let text = match format {
        ValueFormat::Xml => xml::encode(&value)?,
        ValueFormat::Binary => hex_dump(bytes),
        _ => serde_json::to_string_pretty(&value).unwrap_or_default(),
    };
    Ok(DecodedValue {
        format,
        value,
        text,
    })
}

/// 把编辑后的值按格式编码回字节。`value` 为 JSON 树；
/// text/xml/binary 也接受 JSON 字符串（原始文本/hex/base64）。
pub fn encode_value(format: ValueFormat, value: &Value) -> Result<Vec<u8>> {
    match format {
        ValueFormat::Text => match value {
            Value::String(s) => Ok(s.clone().into_bytes()),
            other => Ok(other.to_string().into_bytes()),
        },
        ValueFormat::Json => match value {
            Value::String(s) => {
                // 字符串须本身是合法 JSON，避免把裸文本写成坏 JSON
                let _: Value = serde_json::from_str(s)
                    .map_err(|e| DbError::Query(format!("JSON 不合法: {e}")))?;
                Ok(s.clone().into_bytes())
            }
            other => Ok(serde_json::to_string(other)?.into_bytes()),
        },
        ValueFormat::Xml => match value {
            Value::String(s) => {
                xml::decode(s)?; // 先校验
                Ok(s.clone().into_bytes())
            }
            other => Ok(xml::encode(other)?.into_bytes()),
        },
        ValueFormat::Php => php::encode(value),
        ValueFormat::MsgPack => msgpack::encode(value),
        ValueFormat::Java => java::encode(value),
        ValueFormat::Binary => binary::encode(value),
    }
}

pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hex_decode(text: &str) -> Result<Vec<u8>> {
    let cleaned: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let cleaned = cleaned.strip_prefix("0x").unwrap_or(&cleaned);
    if cleaned.len() % 2 != 0 {
        return Err(DbError::Query("hex 文本长度须为偶数".into()));
    }
    let mut out = Vec::with_capacity(cleaned.len() / 2);
    let bytes = cleaned.as_bytes();
    for pair in bytes.chunks(2) {
        let hi = hex_val(pair[0])?;
        let lo = hex_val(pair[1])?;
        out.push(hi * 16 + lo);
    }
    Ok(out)
}

fn hex_val(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(DbError::Query(format!("hex 文本含非法字符 {}", b as char))),
    }
}

/// 经典 hexdump：偏移 + hex + ASCII，每行 16 字节（展示用）。
pub fn hex_dump(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (i, chunk) in bytes.chunks(16).enumerate() {
        out.push_str(&format!("{:08x}  ", i * 16));
        for j in 0..16 {
            if j < chunk.len() {
                out.push_str(&format!("{:02x} ", chunk[j]));
            } else {
                out.push_str("   ");
            }
            if j == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        for &b in chunk {
            out.push(if (0x20..0x7f).contains(&b) {
                b as char
            } else {
                '.'
            });
        }
        out.push_str("|\n");
    }
    out
}

mod binary;
mod xml;
mod php;
mod msgpack;
mod java;
#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(format: ValueFormat, bytes: &[u8]) -> Value {
        let decoded = decode_value(bytes, Some(format)).unwrap();
        let encoded = encode_value(format, &decoded.value).unwrap();
        let again = decode_value(&encoded, Some(format)).unwrap();
        assert_eq!(decoded.value, again.value, "{format:?} 往返 JSON 应相等");
        decoded.value
    }

    #[test]
    fn detect_formats() {
        assert_eq!(detect_format(b"hello world"), ValueFormat::Text);
        assert_eq!(detect_format(br#"{"a":1}"#), ValueFormat::Json);
        assert_eq!(detect_format(b"<root><a>1</a></root>"), ValueFormat::Xml);
        assert_eq!(detect_format(b"a:1:{s:1:\"k\";i:42;}"), ValueFormat::Php);
        assert_eq!(
            detect_format(&[0xAC, 0xED, 0x00, 0x05, 0x74, 0x00, 0x02, b'h', b'i']),
            ValueFormat::Java
        );
        assert_eq!(
            detect_format(&[0x81, 0xa1, b'a', 0x01]),
            ValueFormat::MsgPack
        );
        assert_eq!(detect_format(&[0x00, 0x01, 0x02, 0xff]), ValueFormat::Binary);
    }

    #[test]
    fn xml_roundtrip() {
        let xml = r#"<?xml version="1.0"?><root id="1" name="a&amp;b"><item>hello</item><item x="2">world &lt;3</item><empty/></root>"#;
        let value = roundtrip(ValueFormat::Xml, xml.as_bytes());
        assert_eq!(value["$xml"], "root");
        assert_eq!(value["@attrs"]["name"], "a&b");
        assert_eq!(value["children"][0]["#text"], "hello");
        assert_eq!(value["children"][1]["#text"], "world <3");
        // 编辑后写回
        let mut edited = value.clone();
        edited["children"][0]["#text"] = json!("changed");
        let bytes = encode_value(ValueFormat::Xml, &edited).unwrap();
        let again = decode_value(&bytes, Some(ValueFormat::Xml)).unwrap();
        assert_eq!(again.value["children"][0]["#text"], "changed");
        // CDATA + 注释
        let value = roundtrip(
            ValueFormat::Xml,
            b"<a><!--c--><![CDATA[<raw>]]></a>",
        );
        assert_eq!(value["#text"], "<raw>");
        assert!(decode_value(b"<a><b></a>", Some(ValueFormat::Xml)).is_err());
        assert!(decode_value(b"not xml", Some(ValueFormat::Xml)).is_err());
    }

    #[test]
    fn php_roundtrip() {
        let value = roundtrip(
            ValueFormat::Php,
            br#"a:3:{s:4:"name";s:5:"alice";s:3:"age";i:30;s:4:"tags";a:2:{i:0;s:1:"x";i:1;s:1:"y";}}"#,
        );
        assert_eq!(value["name"], "alice");
        assert_eq!(value["tags"], json!(["x", "y"]));
        // 对象 + 受保护属性
        let php = "O:4:\"User\":2:{s:4:\"name\";s:3:\"bob\";s:7:\"\0*\0role\";s:5:\"admin\";}";
        let value = roundtrip(ValueFormat::Php, php.as_bytes());
        assert_eq!(value["$php_class"], "User");
        assert_eq!(value["props"]["name"], "bob");
        // 标量与嵌套
        assert_eq!(roundtrip(ValueFormat::Php, b"N;"), Value::Null);
        assert_eq!(roundtrip(ValueFormat::Php, b"b:1;"), json!(true));
        assert_eq!(roundtrip(ValueFormat::Php, b"d:1.5;"), json!(1.5));
        assert_eq!(roundtrip(ValueFormat::Php, b"i:-42;"), json!(-42));
        // 整数键非连续 → 对象
        let value = roundtrip(ValueFormat::Php, b"a:2:{i:5;s:1:\"a\";i:9;s:1:\"b\";}");
        assert_eq!(value, json!({ "5": "a", "9": "b" }));
        // 从 JSON 构造
        let bytes = encode_value(ValueFormat::Php, &json!({ "k": [1, 2.5, null, true] })).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "a:1:{s:1:\"k\";a:4:{i:0;i:1;i:1;d:2.5;i:2;N;i:3;b:1;}}"
        );
        assert!(decode_value(b"a:1:{s:1:\"k\";", Some(ValueFormat::Php)).is_err());
    }

    #[test]
    fn msgpack_roundtrip() {
        // {"a": [1, -2, "x", true, null, 1.5]}
        let bytes = encode_value(
            ValueFormat::MsgPack,
            &json!({ "a": [1, -2, "x", true, null, 1.5] }),
        )
        .unwrap();
        let value = roundtrip(ValueFormat::MsgPack, &bytes);
        assert_eq!(value, json!({ "a": [1, -2, "x", true, null, 1.5] }));
        // bin / ext / 非字符串键
        let value = json!({
            "bin": { "$bin_b64": "AAEC" },
            "ext": { "$ext_type": 5, "$ext_b64": "aGk=" },
            "m": { "$map": [[1, "one"], [2, "two"]] }
        });
        let bytes = encode_value(ValueFormat::MsgPack, &value).unwrap();
        let again = decode_value(&bytes, Some(ValueFormat::MsgPack)).unwrap();
        assert_eq!(again.value, value);
        // 大整数边界
        for n in [0i64, 127, 128, 255, 256, 65535, 65536, -32, -33, -128, -129, i64::MIN] {
            let bytes = encode_value(ValueFormat::MsgPack, &json!(n)).unwrap();
            assert_eq!(
                decode_value(&bytes, Some(ValueFormat::MsgPack)).unwrap().value,
                json!(n)
            );
        }
        let bytes = encode_value(ValueFormat::MsgPack, &json!(u64::MAX)).unwrap();
        assert_eq!(
            decode_value(&bytes, Some(ValueFormat::MsgPack)).unwrap().value,
            json!(u64::MAX)
        );
        assert!(decode_value(&[0x81, 0xa1], Some(ValueFormat::MsgPack)).is_err());
        assert!(decode_value(&[0xc1], Some(ValueFormat::MsgPack)).is_err());
    }

    #[test]
    fn java_string_and_boxed_roundtrip() {
        // String "hi"
        let bytes = [0xAC, 0xED, 0x00, 0x05, 0x74, 0x00, 0x02, b'h', b'i'];
        assert_eq!(roundtrip(ValueFormat::Java, &bytes), json!("hi"));
        // 从 JSON 构造 Integer / ArrayList / HashMap 再解回
        let bytes = encode_value(ValueFormat::Java, &json!(42)).unwrap();
        let value = decode_value(&bytes, Some(ValueFormat::Java)).unwrap().value;
        assert_eq!(value["$java_class"], "java.lang.Integer");
        assert_eq!(value["$java_number"], 42);
        roundtrip(ValueFormat::Java, &bytes);

        let bytes = encode_value(ValueFormat::Java, &json!(["a", 1, null])).unwrap();
        let value = roundtrip(ValueFormat::Java, &bytes);
        assert_eq!(value["$java_class"], "java.util.ArrayList");
        assert_eq!(value["items"][0], "a");
        assert_eq!(value["items"][1]["$java_number"], 1);
        assert_eq!(value["items"][2], Value::Null);

        let bytes = encode_value(ValueFormat::Java, &json!({ "k": "v", "n": 7 })).unwrap();
        let value = roundtrip(ValueFormat::Java, &bytes);
        assert_eq!(value["$java_class"], "java.util.HashMap");
        assert_eq!(value["entries"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn java_custom_object_roundtrip() {
        // 手工构造 com.example.User{name:String, age:int} 的序列化流
        let mut bytes = vec![0xAC, 0xED, 0x00, 0x05, 0x73, 0x72];
        let utf = |b: &mut Vec<u8>, s: &str| {
            b.extend_from_slice(&(s.len() as u16).to_be_bytes());
            b.extend_from_slice(s.as_bytes());
        };
        utf(&mut bytes, "com.example.User");
        bytes.extend_from_slice(&12345i64.to_be_bytes()); // suid
        bytes.push(0x02); // SC_SERIALIZABLE
        bytes.extend_from_slice(&2u16.to_be_bytes()); // 2 fields (JVM 按原始类型在前排序: age, name)
        bytes.push(b'I');
        utf(&mut bytes, "age");
        bytes.push(b'L');
        utf(&mut bytes, "name");
        bytes.push(0x74); // TC_STRING 字段签名
        utf(&mut bytes, "Ljava/lang/String;");
        bytes.push(0x78); // classAnnotation end
        bytes.push(0x70); // superClassDesc null
        bytes.extend_from_slice(&30i32.to_be_bytes()); // age
        bytes.push(0x74);
        utf(&mut bytes, "alice"); // name

        let value = roundtrip(ValueFormat::Java, &bytes);
        assert_eq!(value["$java_class"], "com.example.User");
        assert_eq!(value["fields"]["age"], 30);
        assert_eq!(value["fields"]["name"], "alice");
        // 编辑字段后写回再解
        let mut edited = value.clone();
        edited["fields"]["age"] = json!(31);
        edited["fields"]["name"] = json!("bob");
        let encoded = encode_value(ValueFormat::Java, &edited).unwrap();
        let again = decode_value(&encoded, Some(ValueFormat::Java)).unwrap();
        assert_eq!(again.value["fields"]["age"], 31);
        assert_eq!(again.value["fields"]["name"], "bob");
    }

    #[test]
    fn java_byte_array_and_reference() {
        // byte[] {1,2,3}
        let mut bytes = vec![0xAC, 0xED, 0x00, 0x05, 0x75, 0x72];
        bytes.extend_from_slice(&2u16.to_be_bytes());
        bytes.extend_from_slice(b"[B");
        bytes.extend_from_slice(&0i64.to_be_bytes());
        bytes.push(0x02);
        bytes.extend_from_slice(&0u16.to_be_bytes());
        bytes.push(0x78);
        bytes.push(0x70);
        bytes.extend_from_slice(&3u32.to_be_bytes());
        bytes.extend_from_slice(&[1, 2, 3]);
        let value = roundtrip(ValueFormat::Java, &bytes);
        assert_eq!(value["$java_bytes_b64"], "AQID");
    }

    #[test]
    fn binary_roundtrip() {
        let bytes = [0x00, 0x01, 0xfe, 0xff, b'A'];
        let decoded = decode_value(&bytes, Some(ValueFormat::Binary)).unwrap();
        assert_eq!(decoded.value["$binary_hex"], "0001feff41");
        assert!(decoded.text.contains("00000000"));
        assert_eq!(
            encode_value(ValueFormat::Binary, &decoded.value).unwrap(),
            bytes
        );
        assert_eq!(
            encode_value(ValueFormat::Binary, &json!("00 01 fe ff 41")).unwrap(),
            bytes
        );
        assert_eq!(
            encode_value(ValueFormat::Binary, &json!("AAH+/0E=")).unwrap(),
            bytes
        );
        assert!(encode_value(ValueFormat::Binary, &json!("zz")).is_err());
    }

    #[test]
    fn text_and_json() {
        assert_eq!(
            decode_value(b"hello", None).unwrap().value,
            json!("hello")
        );
        assert_eq!(
            encode_value(ValueFormat::Json, &json!({ "a": 1 })).unwrap(),
            br#"{"a":1}"#
        );
        assert!(encode_value(ValueFormat::Json, &json!("not json")).is_err());
        assert!(ValueFormat::parse("yaml").is_err());
    }
}
