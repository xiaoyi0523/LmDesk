mod decode;
mod encode;

pub use decode::decode;
pub use encode::encode;

// ---------------------------------------------------------------------------
// Java 序列化（ObjectOutputStream 协议子集，覆盖常见缓存对象）
// ---------------------------------------------------------------------------

use super::*;
use std::collections::HashMap;
use std::rc::Rc;

const TC_NULL: u8 = 0x70;
const TC_REFERENCE: u8 = 0x71;
const TC_CLASSDESC: u8 = 0x72;
const TC_OBJECT: u8 = 0x73;
const TC_STRING: u8 = 0x74;
const TC_ARRAY: u8 = 0x75;
const TC_CLASS: u8 = 0x76;
const TC_BLOCKDATA: u8 = 0x77;
const TC_ENDBLOCKDATA: u8 = 0x78;
const TC_RESET: u8 = 0x79;
const TC_BLOCKDATALONG: u8 = 0x7a;
const TC_EXCEPTION: u8 = 0x7b;
const TC_LONGSTRING: u8 = 0x7c;
const TC_PROXYCLASSDESC: u8 = 0x7d;
const TC_ENUM: u8 = 0x7e;

const SC_WRITE_METHOD: u8 = 0x01;
const SC_SERIALIZABLE: u8 = 0x02;
const SC_EXTERNALIZABLE: u8 = 0x04;
const SC_BLOCK_DATA: u8 = 0x08;
const SC_ENUM: u8 = 0x10;

#[derive(Debug, Clone)]
struct FieldDesc {
    name: String,
    type_code: u8, // Z B C S I J F D L [
    class_name: Option<String>, // L/[ 时的签名，如 Ljava/lang/String;
}

#[derive(Debug, Clone)]
struct ClassDesc {
    name: String,
    suid: i64,
    flags: u8,
    fields: Vec<FieldDesc>,
    annotations: Vec<Value>, // classAnnotation 内容（通常空）
    super_desc: Option<Rc<ClassDesc>>,
}


fn decode_modified_utf8(bytes: &[u8]) -> Option<String> {
    // 先把 modified UTF-8 转成 UTF-16 code units，再拼成 String
    let mut units: Vec<u16> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            units.push(b as u16);
            i += 1;
        } else if b & 0xE0 == 0xC0 {
            if i + 1 >= bytes.len() {
                return None;
            }
            let unit = ((b as u16 & 0x1F) << 6) | (bytes[i + 1] as u16 & 0x3F);
            units.push(unit);
            i += 2;
        } else if b & 0xF0 == 0xE0 {
            if i + 2 >= bytes.len() {
                return None;
            }
            let unit = ((b as u16 & 0x0F) << 12)
                | ((bytes[i + 1] as u16 & 0x3F) << 6)
                | (bytes[i + 2] as u16 & 0x3F);
            units.push(unit);
            i += 3;
        } else {
            return None;
        }
    }
    String::from_utf16(&units).ok()
}

fn encode_modified_utf8(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for unit in text.encode_utf16() {
        if unit == 0 {
            out.extend_from_slice(&[0xC0, 0x80]);
        } else if unit < 0x80 {
            out.push(unit as u8);
        } else if unit < 0x800 {
            out.push(0xC0 | (unit >> 6) as u8);
            out.push(0x80 | (unit & 0x3F) as u8);
        } else {
            out.push(0xE0 | (unit >> 12) as u8);
            out.push(0x80 | ((unit >> 6) & 0x3F) as u8);
            out.push(0x80 | (unit & 0x3F) as u8);
        }
    }
    out
}
