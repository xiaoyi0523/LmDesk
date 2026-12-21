//! Redis 驱动本地 mock 服务器测试：真跑 RESP 协议（内存数据），
//! 覆盖 test_connection / 元数据 / 分页 / execute / 专用 API / 导入导出 /
//! 认证失败与错误回复。不依赖真实 Redis。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver, DbError};
use lm_driver_redis::RedisDriver;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

#[derive(Clone, Debug)]
enum Val {
    Str(String),
    Hash(Vec<(String, String)>),
    List(Vec<String>),
    Set(Vec<String>),
    ZSet(Vec<(String, f64)>),
    Stream(Vec<(String, Vec<(String, String)>)>),
}

impl Val {
    fn kind(&self) -> &'static str {
        match self {
            Val::Str(_) => "string",
            Val::Hash(_) => "hash",
            Val::List(_) => "list",
            Val::Set(_) => "set",
            Val::ZSet(_) => "zset",
            Val::Stream(_) => "stream",
        }
    }
}

#[derive(Default)]
struct Db {
    data: HashMap<String, Val>,
    ttl: HashMap<String, i64>,
    password: Option<String>,
    authed: bool,
}

fn bulk(s: &str) -> String {
    format!("${}\r\n{s}\r\n", s.len())
}
fn array(items: &[String]) -> String {
    let mut out = format!("*{}\r\n", items.len());
    for it in items {
        out.push_str(it);
    }
    out
}
fn glob_match(pattern: &str, key: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        return key.starts_with(prefix);
    }
    pattern == key
}

fn handle(db: &mut Db, args: &[String]) -> String {
    if args.is_empty() {
        return "-ERR empty command\r\n".into();
    }
    let cmd = args[0].to_ascii_uppercase();
    // 认证门禁（PING/AUTH/CLIENT 放行，方便驱动探活路径真实报错）
    if db.password.is_some() && !db.authed && !matches!(cmd.as_str(), "AUTH" | "CLIENT") {
        return "-NOAUTH Authentication required.\r\n".into();
    }
    let a = |i: usize| args.get(i).cloned().unwrap_or_default();
    match cmd.as_str() {
        "PING" => "+PONG\r\n".into(),
        "CLIENT" | "SELECT" | "RESET" => "+OK\r\n".into(),
        "AUTH" => {
            let given = args.last().cloned().unwrap_or_default();
            if db.password.as_deref() == Some(given.as_str()) {
                db.authed = true;
                "+OK\r\n".into()
            } else {
                "-WRONGPASS invalid username-password pair\r\n".into()
            }
        }
        "SET" => {
            db.data.insert(a(1), Val::Str(a(2)));
            db.ttl.remove(&a(1));
            "+OK\r\n".into()
        }
        "GET" => match db.data.get(&a(1)) {
            Some(Val::Str(v)) => bulk(v),
            Some(_) => "-WRONGTYPE Operation against a key holding the wrong kind of value\r\n".into(),
            None => "$-1\r\n".into(),
        },
        "DEL" => {
            let mut n = 0;
            for k in &args[1..] {
                if db.data.remove(k).is_some() {
                    db.ttl.remove(k);
                    n += 1;
                }
            }
            format!(":{n}\r\n")
        }
        "EXISTS" => format!(":{}\r\n", i64::from(db.data.contains_key(&a(1)))),
        "TYPE" => {
            let t = db.data.get(&a(1)).map(|v| v.kind()).unwrap_or("none");
            format!("+{t}\r\n")
        }
        "TTL" => {
            if !db.data.contains_key(&a(1)) {
                ":-2\r\n".into()
            } else {
                format!(":{}\r\n", db.ttl.get(&a(1)).copied().unwrap_or(-1))
            }
        }
        "EXPIRE" => {
            if db.data.contains_key(&a(1)) {
                db.ttl.insert(a(1), a(2).parse().unwrap_or(0));
                ":1\r\n".into()
            } else {
                ":0\r\n".into()
            }
        }
        "RENAME" => match db.data.remove(&a(1)) {
            Some(v) => {
                db.data.insert(a(2), v);
                if let Some(t) = db.ttl.remove(&a(1)) {
                    db.ttl.insert(a(2), t);
                }
                "+OK\r\n".into()
            }
            None => "-ERR no such key\r\n".into(),
        },
        "HSET" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| Val::Hash(Vec::new()));
            let mut added = 0;
            if let Val::Hash(pairs) = entry {
                let mut i = 2;
                while i + 1 < args.len() {
                    if let Some(p) = pairs.iter_mut().find(|(f, _)| *f == args[i]) {
                        p.1 = args[i + 1].clone();
                    } else {
                        pairs.push((args[i].clone(), args[i + 1].clone()));
                        added += 1;
                    }
                    i += 2;
                }
            }
            format!(":{added}\r\n")
        }
        "HGETALL" => match db.data.get(&a(1)) {
            Some(Val::Hash(pairs)) => {
                let items: Vec<String> = pairs
                    .iter()
                    .flat_map(|(f, v)| [bulk(f), bulk(v)])
                    .collect();
                array(&items)
            }
            _ => "*0\r\n".into(),
        },
        "RPUSH" | "LPUSH" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| Val::List(Vec::new()));
            if let Val::List(items) = entry {
                for v in &args[2..] {
                    if cmd == "RPUSH" {
                        items.push(v.clone());
                    } else {
                        items.insert(0, v.clone());
                    }
                }
                format!(":{}\r\n", items.len())
            } else {
                "-WRONGTYPE\r\n".into()
            }
        }
        "LRANGE" => match db.data.get(&a(1)) {
            Some(Val::List(items)) => {
                let start: i64 = a(2).parse().unwrap_or(0);
                let stop: i64 = a(3).parse().unwrap_or(-1);
                let len = items.len() as i64;
                let s = if start < 0 { (len + start).max(0) } else { start } as usize;
                let e = if stop < 0 { len + stop } else { stop.min(len - 1) };
                if e < s as i64 {
                    return "*0\r\n".into();
                }
                let slice: Vec<String> = items[s..=(e as usize)].iter().map(|v| bulk(v)).collect();
                array(&slice)
            }
            _ => "*0\r\n".into(),
        },
        "SADD" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| Val::Set(Vec::new()));
            let mut added = 0;
            if let Val::Set(members) = entry {
                for m in &args[2..] {
                    if !members.contains(m) {
                        members.push(m.clone());
                        added += 1;
                    }
                }
            }
            format!(":{added}\r\n")
        }
        "SMEMBERS" => match db.data.get(&a(1)) {
            Some(Val::Set(members)) => array(&members.iter().map(|m| bulk(m)).collect::<Vec<_>>()),
            _ => "*0\r\n".into(),
        },
        "ZADD" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| Val::ZSet(Vec::new()));
            let mut added = 0;
            if let Val::ZSet(pairs) = entry {
                let mut i = 2;
                while i + 1 < args.len() {
                    let score: f64 = args[i].parse().unwrap_or(0.0);
                    if let Some(p) = pairs.iter_mut().find(|(m, _)| *m == args[i + 1]) {
                        p.1 = score;
                    } else {
                        pairs.push((args[i + 1].clone(), score));
                        added += 1;
                    }
                    i += 2;
                }
                pairs.sort_by(|x, y| x.1.partial_cmp(&y.1).unwrap());
            }
            format!(":{added}\r\n")
        }
        "ZRANGE" => match db.data.get(&a(1)) {
            Some(Val::ZSet(pairs)) => {
                let with_scores = args.iter().any(|x| x.eq_ignore_ascii_case("WITHSCORES"));
                let mut items = Vec::new();
                for (m, s) in pairs {
                    items.push(bulk(m));
                    if with_scores {
                        items.push(bulk(&s.to_string()));
                    }
                }
                array(&items)
            }
            _ => "*0\r\n".into(),
        },
        "XADD" => {
            let id = a(2);
            let mut fields = Vec::new();
            let mut i = 3;
            while i + 1 < args.len() {
                fields.push((args[i].clone(), args[i + 1].clone()));
                i += 2;
            }
            let entry = db.data.entry(a(1)).or_insert_with(|| Val::Stream(Vec::new()));
            if let Val::Stream(entries) = entry {
                entries.push((id.clone(), fields));
            }
            bulk(&id)
        }
        "XRANGE" => match db.data.get(&a(1)) {
            Some(Val::Stream(entries)) => {
                let count = args
                    .iter()
                    .position(|x| x.eq_ignore_ascii_case("COUNT"))
                    .and_then(|i| args.get(i + 1))
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(usize::MAX);
                let items: Vec<String> = entries
                    .iter()
                    .take(count)
                    .map(|(id, fields)| {
                        let fv: Vec<String> =
                            fields.iter().flat_map(|(f, v)| [bulk(f), bulk(v)]).collect();
                        array(&[bulk(id), array(&fv)])
                    })
                    .collect();
                array(&items)
            }
            _ => "*0\r\n".into(),
        },
        "SCAN" => {
            let pattern = args
                .iter()
                .position(|x| x.eq_ignore_ascii_case("MATCH"))
                .and_then(|i| args.get(i + 1))
                .cloned()
                .unwrap_or_else(|| "*".into());
            let mut keys: Vec<String> = db
                .data
                .keys()
                .filter(|k| glob_match(&pattern, k))
                .cloned()
                .collect();
            keys.sort();
            array(&[bulk("0"), array(&keys.iter().map(|k| bulk(k)).collect::<Vec<_>>())])
        }
        "CONFIG" => array(&[bulk("databases"), bulk("16")]),
        "INFO" => bulk(&format!(
            "# Keyspace\r\ndb0:keys={},expires=0,avg_ttl=0\r\n",
            db.data.len()
        )),
        "FLUSHALL" | "FLUSHDB" => {
            db.data.clear();
            db.ttl.clear();
            "+OK\r\n".into()
        }
        _ => format!("-ERR unknown command '{cmd}'\r\n"),
    }
}

async fn read_command(reader: &mut BufReader<tokio::io::ReadHalf<TcpStream>>) -> Option<Vec<String>> {
    let mut line = String::new();
    if reader.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let line = line.trim_end();
    if let Some(n) = line.strip_prefix('*') {
        let n: usize = n.parse().ok()?;
        let mut args = Vec::with_capacity(n);
        for _ in 0..n {
            let mut len_line = String::new();
            reader.read_line(&mut len_line).await.ok()?;
            let len: i64 = len_line.trim().strip_prefix('$')?.parse().ok()?;
            if len < 0 {
                args.push(String::new());
                continue;
            }
            let mut buf = vec![0u8; len as usize + 2];
            reader.read_exact(&mut buf).await.ok()?;
            args.push(String::from_utf8_lossy(&buf[..len as usize]).into_owned());
        }
        Some(args)
    } else if line.is_empty() {
        Some(Vec::new())
    } else {
        // inline 命令
        Some(line.split_whitespace().map(str::to_string).collect())
    }
}

/// 启动 mock Redis，返回端口与共享状态。
async fn start_mock(password: Option<&str>) -> (u16, Arc<Mutex<Db>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = Arc::new(Mutex::new(Db {
        password: password.map(str::to_string),
        ..Default::default()
    }));
    let state2 = state.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { break };
            let state = state2.clone();
            tokio::spawn(async move {
                // 每连接独立 authed 标记：用克隆状态里的标记位不合适，
                // 这里在连接层维护，handle 前同步进共享 Db。
                let (read_half, mut write_half) = tokio::io::split(stream);
                let mut reader = BufReader::new(read_half);
                let mut authed = false;
                while let Some(args) = read_command(&mut reader).await {
                    if args.is_empty() {
                        continue;
                    }
                    let reply = {
                        let mut db = state.lock().unwrap();
                        db.authed = authed;
                        let r = handle(&mut db, &args);
                        authed = db.authed;
                        r
                    };
                    if write_half.write_all(reply.as_bytes()).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    (port, state)
}

fn params(port: u16) -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".into()),
        port: Some(port),
        ..Default::default()
    }
}

#[tokio::test]
async fn mock_full_paths() {
    let (port, _state) = start_mock(None).await;
    let p = params(port);
    let d = RedisDriver;

    d.test_connection(&p).await.unwrap();

    // 字符串增删改查 + TTL + 类型
    d.set_string(&p, "greeting", "你好").await.unwrap();
    assert_eq!(d.get_string(&p, "greeting").await.unwrap().as_deref(), Some("你好"));
    assert_eq!(d.get_string(&p, "missing").await.unwrap(), None);
    assert_eq!(d.key_type(&p, "greeting").await.unwrap(), "string");
    assert_eq!(d.key_type(&p, "missing").await.unwrap(), "none");
    assert_eq!(d.ttl(&p, "greeting").await.unwrap(), -1);
    assert_eq!(d.ttl(&p, "missing").await.unwrap(), -2);

    // execute 简单命令（含引号参数、多行）
    let results = d
        .execute(&p, "SET city \"Wu Han\"\nGET city\nPING")
        .await
        .unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(results[1].rows[0][0], serde_json::json!("Wu Han"));
    assert_eq!(results[2].rows[0][0], serde_json::json!("PONG"));
    // 错误命令返回 Query 错误
    assert!(matches!(
        d.execute(&p, "NOSUCHCMD x").await,
        Err(DbError::Query(_))
    ));
    assert!(matches!(d.execute(&p, "  \n ").await, Err(DbError::Query(_))));

    // hash / list / set / zset 经 execute 写入、专用 API 读回
    d.execute(&p, "HSET user:1 name 小明 age 30").await.unwrap();
    assert_eq!(
        d.hash_get_all(&p, "user:1").await.unwrap(),
        vec![
            ("age".to_string(), "30".to_string()),
            ("name".to_string(), "小明".to_string())
        ]
    );
    d.execute(&p, "RPUSH queue a b c").await.unwrap();
    assert_eq!(d.list_range(&p, "queue", 0, -1).await.unwrap(), ["a", "b", "c"]);
    assert_eq!(d.list_range(&p, "queue", 1, 2).await.unwrap(), ["b", "c"]);
    d.execute(&p, "SADD tags x y x").await.unwrap();
    assert_eq!(d.set_members(&p, "tags").await.unwrap(), ["x", "y"]);
    d.execute(&p, "ZADD rank 2 bob 1 alice").await.unwrap();
    assert_eq!(
        d.zset_range(&p, "rank", 0, -1).await.unwrap(),
        vec![("alice".to_string(), 1.0), ("bob".to_string(), 2.0)]
    );

    // stream
    d.execute(&p, "XADD events 1700000000000-0 type click user u1")
        .await
        .unwrap();
    d.execute(&p, "XADD events 1700000000001-0 type view user u2")
        .await
        .unwrap();
    let entries = d.stream_range(&p, "events", 0).await.unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].0, "1700000000000-0");
    assert_eq!(entries[0].1[0], ("type".to_string(), "click".to_string()));
    assert_eq!(d.stream_range(&p, "events", 1).await.unwrap().len(), 1);
    assert!(d.stream_range(&p, "", 0).await.is_err());

    // SCAN + 元数据树 + 表分页
    let (cursor, keys) = d.scan_keys(&p, "user:*", 0, 100).await.unwrap();
    assert_eq!(cursor, 0);
    assert_eq!(keys, ["user:1"]);
    let tree = d.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 16);
    assert!(tree[0].name.starts_with("db0 · "), "{}", tree[0].name);
    let page = d.table_page(&p, None, "*", 1, 3).await.unwrap();
    assert!(page.total >= 7, "total={}", page.total);
    assert_eq!(page.rows.len(), 3);
    assert_eq!(page.columns, ["key", "type", "ttl"]);
    let page2 = d.table_page(&p, Some("db0"), "user:*", 1, 10).await.unwrap();
    assert_eq!(page2.total, 1);
    assert_eq!(page2.rows[0][1], serde_json::json!("hash"));

    // 重命名与删除
    d.rename(&p, "greeting", "hello").await.unwrap();
    assert_eq!(d.get_string(&p, "hello").await.unwrap().as_deref(), Some("你好"));
    assert!(d.rename(&p, "missing", "x").await.is_err());
    assert_eq!(d.delete(&p, &["hello", "missing"]).await.unwrap(), 1);
    assert_eq!(d.delete(&p, &[]).await.unwrap(), 0);
}

#[tokio::test]
async fn mock_export_import_roundtrip() {
    let (port, _state) = start_mock(None).await;
    let p = params(port);
    let d = RedisDriver;
    d.execute(
        &p,
        "SET s1 v1\nHSET h1 f1 v1 f2 v2\nRPUSH l1 a b\nSADD set1 m1 m2\nZADD z1 1.5 m1\nXADD st1 1700000000000-0 f v",
    )
    .await
    .unwrap();
    d.execute(&p, "EXPIRE s1 3600").await.unwrap();

    let exported = d.export_keys(&p, "*").await.unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&exported).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 6);

    // 清空后导入，应完整恢复（含 TTL）
    d.execute(&p, "FLUSHALL").await.unwrap();
    assert_eq!(d.get_string(&p, "s1").await.unwrap(), None);
    assert_eq!(d.import_keys(&p, &exported).await.unwrap(), 6);
    assert_eq!(d.get_string(&p, "s1").await.unwrap().as_deref(), Some("v1"));
    assert_eq!(d.ttl(&p, "s1").await.unwrap(), 3600);
    assert_eq!(d.hash_get_all(&p, "h1").await.unwrap().len(), 2);
    assert_eq!(d.list_range(&p, "l1", 0, -1).await.unwrap(), ["a", "b"]);
    assert_eq!(d.stream_range(&p, "st1", 0).await.unwrap().len(), 1);

    // 坏 JSON 导入报错
    assert!(d.import_keys(&p, "不是 JSON").await.is_err());
    assert!(d.import_keys(&p, "[{\"key\":1}]").await.is_err());
}

#[tokio::test]
async fn mock_auth_success_and_failure() {
    let (port, _state) = start_mock(Some("secret-pw")).await;
    let d = RedisDriver;

    // 正确密码
    let mut p = params(port);
    p.password = Some("secret-pw".into());
    d.test_connection(&p).await.unwrap();
    d.set_string(&p, "k", "v").await.unwrap();
    assert_eq!(d.get_string(&p, "k").await.unwrap().as_deref(), Some("v"));

    // 错误密码：连接阶段报错
    let mut bad = params(port);
    bad.password = Some("wrong".into());
    assert!(d.test_connection(&bad).await.is_err());

    // 无密码：NOAUTH
    let no_pw = params(port);
    assert!(d.test_connection(&no_pw).await.is_err());
}
