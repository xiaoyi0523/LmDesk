//! 真 Redis 验证未知类型兜底：inspect_unknown / DUMP 导出导入往返 / JSON.SET 预期。
//! 用法：set -a; source ~/.lmdesk-test-env; cargo run -p lmdesk-app --example redis_unknown_test
use lm_db::ConnectionParams;

#[tokio::main]
async fn main() {
    let pw = std::env::var("LM_REDIS_PW").unwrap_or_default();
    let p = ConnectionParams {
        asset_id: None,
        host: Some("127.0.0.1".into()),
        port: Some(16379),
        username: None,
        password: if pw.is_empty() { None } else { Some(pw) },
        database: Some("15".into()),
        extra: serde_json::Value::Null,
        pool_size: None,
    };
    let d = lm_driver_redis::RedisDriver;
    // 造 string + stream + hash 键
    d.set_string(&p, "lm:unknown:str", "hello").await.expect("set");
    use lm_db::DbDriver;
    let _ = d.execute(&p, "XADD lm:unknown:stream * event test").await;
    let _ = d.execute(&p, "HSET lm:unknown:hash f1 v1").await;
    for key in ["lm:unknown:str", "lm:unknown:stream", "lm:unknown:hash"] {
        match d.inspect_unknown(&p, key).await {
            Ok(v) => println!("[OK] inspect {key}: type={} encoding={} memory={} dump_size={} editable={}",
                v["type"], v["encoding"], v["memory_bytes"], v["dump_size"], v["editable"]),
            Err(e) => println!("[FAIL] inspect {key}: {e}"),
        }
    }
    // 不存在键应报错
    println!("[{}] inspect 不存在键: {:?}", if d.inspect_unknown(&p, "lm:unknown:nope").await.is_err() { "OK" } else { "FAIL" }, "应 Err");
    // 导出（含 DUMP 兜底路径的普通类型）→ 删 → 导入往返
    let json = d.export_keys(&p, "lm:unknown:*").await.expect("export");
    println!("[OK] export {} 字节", json.len());
    for key in ["lm:unknown:str", "lm:unknown:stream", "lm:unknown:hash"] {
        let _ = d.delete(&p, &[key]).await;
    }
    let n = d.import_keys(&p, &json).await.expect("import");
    let back = d.get_string(&p, "lm:unknown:str").await.expect("get");
    println!("[{}] import {n} 条, string 往返={:?}", if back.as_deref() == Some("hello") { "OK" } else { "FAIL" }, back);
    // JSON.SET：无 ReJSON 模块时预期真实报错
    match d.set_json_value(&p, "lm:unknown:json", "{\"a\":1}").await {
        Ok(()) => {
            let v = d.inspect_unknown(&p, "lm:unknown:json").await;
            println!("[OK] JSON.SET 成功（有 ReJSON），inspect={:?}", v.map(|x| x["type"].clone()));
        }
        Err(e) => println!("[OK] JSON.SET 真实报错（无 ReJSON 模块，符合预期）: {e}"),
    }
    for key in ["lm:unknown:str", "lm:unknown:stream", "lm:unknown:hash", "lm:unknown:json"] {
        let _ = d.delete(&p, &[key]).await;
    }
    println!("清理完成");
}
