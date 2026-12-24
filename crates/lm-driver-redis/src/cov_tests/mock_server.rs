use super::*;

// ---------------------------------------------------------------------------
// RESP mock 服务器（std 线程，二进制安全）
// ---------------------------------------------------------------------------


#[derive(Clone)]
pub(super) enum MVal {
    Str(Vec<u8>),
    Hash(Vec<(String, String)>),
    List(Vec<String>),
    Set(Vec<String>),
    ZSet(Vec<(String, f64)>),
    Stream(Vec<(String, Vec<(String, String)>)>),
}

impl MVal {
    pub(super) fn kind(&self) -> &'static str {
        match self {
            MVal::Str(_) => "string",
            MVal::Hash(_) => "hash",
            MVal::List(_) => "list",
            MVal::Set(_) => "set",
            MVal::ZSet(_) => "zset",
            MVal::Stream(_) => "stream",
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct MockCfg {
    pub(super) password: Option<String>,
    pub(super) ping_reply: Option<String>,
    pub(super) config_databases: Option<i64>,
    pub(super) sentinel_master: Option<(String, u16)>,
}

pub(super) struct MockDb {
    pub(super) data: StdMap<String, MVal>,
    pub(super) ttl: StdMap<String, i64>,
    pub(super) module_types: StdMap<String, String>,
    pub(super) json_docs: StdMap<String, String>,
}

pub(super) fn seed_db() -> MockDb {
    let mut data: StdMap<String, MVal> = StdMap::new();
    let mut ttl: StdMap<String, i64> = StdMap::new();
    data.insert("name".into(), MVal::Str(b"alice".to_vec()));
    data.insert("counter".into(), MVal::Str(b"42".to_vec()));
    data.insert("binval".into(), MVal::Str(vec![0, 255, 65]));
    data.insert("jsonval".into(), MVal::Str(br#"{"a":1}"#.to_vec()));
    data.insert("phpval".into(), MVal::Str(b"a:1:{s:1:\"k\";i:1;}".to_vec()));
    data.insert("oldkeepttl".into(), MVal::Str(b"old".to_vec()));
    ttl.insert("oldkeepttl".into(), 100);
    data.insert("ttlkey".into(), MVal::Str(b"temp".to_vec()));
    ttl.insert("ttlkey".into(), 500);
    data.insert(
        "user:1".into(),
        MVal::Hash(vec![
            ("name".into(), "alice".into()),
            ("age".into(), "30".into()),
            ("raw".into(), "hello".into()),
        ]),
    );
    data.insert(
        "user:2".into(),
        MVal::Hash(vec![("name".into(), "bob".into())]),
    );
    data.insert(
        "list1".into(),
        MVal::List(vec!["a".into(), "b".into(), "c".into(), "d".into()]),
    );
    data.insert(
        "set1".into(),
        MVal::Set(vec!["m2".into(), "m1".into(), "m3".into()]),
    );
    data.insert(
        "zset1".into(),
        MVal::ZSet(vec![("a".into(), 1.0), ("b".into(), 2.5), ("c".into(), 3.0)]),
    );
    data.insert(
        "stream1".into(),
        MVal::Stream(vec![
            ("1-0".into(), vec![("f".into(), "v1".into())]),
            ("2-0".into(), vec![("f".into(), "v2".into()), ("g".into(), "w".into())]),
        ]),
    );
    for i in 0..12 {
        data.insert(format!("prefix:{i:02}"), MVal::Str(format!("v{i}").into_bytes()));
    }
    data.insert("group-x".into(), MVal::Str(b"1".to_vec()));
    data.insert("group_y".into(), MVal::Str(b"2".to_vec()));
    data.insert("plainkey".into(), MVal::Str(b"p".to_vec()));
    let mut module_types: StdMap<String, String> = StdMap::new();
    for (k, t) in [
        ("jsonkey", "ReJSON-RL"),
        ("tskey", "TSDB-TYPE"),
        ("bfkey", "MBbloom--"),
        ("cfkey", "MBbloomCF"),
        ("cmskey", "CMSk-TYPE"),
        ("tdkey", "TDIS-TYPE"),
        ("topkkey", "TopK-TYPE"),
        ("veckey", "vectorset"),
        ("weirdkey", "weirdtype"),
        ("bigdump", "weirdtype"),
        ("nodump", "weirdtype"),
        ("noenc", "weirdtype"),
        ("nomem", "weirdtype"),
        ("nodebug", "weirdtype"),
    ] {
        module_types.insert(k.into(), t.into());
        data.insert(k.into(), MVal::Str(b"module".to_vec()));
    }
    let mut json_docs: StdMap<String, String> = StdMap::new();
    json_docs.insert("jsonkey".into(), r#"{"name":"alice"}"#.into());
    MockDb { data, ttl, module_types, json_docs }
}

pub(super) fn bulk(b: &[u8]) -> Vec<u8> {
    let mut out = format!("${}\r\n", b.len()).into_bytes();
    out.extend_from_slice(b);
    out.extend_from_slice(b"\r\n");
    out
}
pub(super) fn simple(s: &str) -> Vec<u8> {
    format!("+{s}\r\n").into_bytes()
}
pub(super) fn err_reply(s: &str) -> Vec<u8> {
    format!("-{s}\r\n").into_bytes()
}
pub(super) fn int_reply(n: i64) -> Vec<u8> {
    format!(":{n}\r\n").into_bytes()
}
pub(super) fn array_reply(items: Vec<Vec<u8>>) -> Vec<u8> {
    let mut out = format!("*{}\r\n", items.len()).into_bytes();
    for it in items {
        out.extend_from_slice(&it);
    }
    out
}
pub(super) fn glob_match(pattern: &str, key: &str) -> bool {
    fn go(p: &[u8], k: &[u8]) -> bool {
        if p.is_empty() {
            return k.is_empty();
        }
        match p[0] {
            b'*' => (0..=k.len()).any(|i| go(&p[1..], &k[i..])),
            b'?' => !k.is_empty() && go(&p[1..], &k[1..]),
            b'\\' if p.len() > 1 => !k.is_empty() && k[0] == p[1] && go(&p[2..], &k[1..]),
            c => !k.is_empty() && k[0] == c && go(&p[1..], &k[1..]),
        }
    }
    go(pattern.as_bytes(), key.as_bytes())
}

pub(super) struct ConnState {
    pub(super) authed: bool,
    pub(super) in_multi: bool,
    pub(super) queued: Vec<Vec<Vec<u8>>>,
}

pub(super) fn handle(db: &mut MockDb, cfg: &MockCfg, state: &mut ConnState, self_port: u16, args: &[Vec<u8>]) -> Vec<u8> {
    if args.is_empty() {
        return err_reply("ERR empty command");
    }
    let cmd = String::from_utf8_lossy(&args[0]).to_ascii_uppercase();
    if state.in_multi && !matches!(cmd.as_str(), "EXEC" | "DISCARD" | "MULTI") {
        state.queued.push(args.to_vec());
        return simple("QUEUED");
    }
    if cfg.password.is_some()
        && !state.authed
        && !matches!(cmd.as_str(), "AUTH" | "CLIENT" | "HELLO" | "RESET")
    {
        return err_reply("NOAUTH Authentication required.");
    }
    let a = |i: usize| args.get(i).map(|v| String::from_utf8_lossy(v).into_owned()).unwrap_or_default();
    let wrongtype = || err_reply("WRONGTYPE Operation against a key holding the wrong kind of value");
    match cmd.as_str() {
        "PING" => {
            if args.len() > 1 {
                bulk(&args[1])
            } else if let Some(r) = &cfg.ping_reply {
                simple(r)
            } else {
                simple("PONG")
            }
        }
        "ECHO" => bulk(args.get(1).map(|v| v.as_slice()).unwrap_or(b"")),
        "HELLO" => array_reply(vec![
            bulk(b"server"), bulk(b"redis"), bulk(b"version"), bulk(b"7.0.0"),
            bulk(b"proto"), int_reply(2), bulk(b"id"), int_reply(1),
            bulk(b"mode"), bulk(b"standalone"), bulk(b"role"), bulk(b"master"),
            bulk(b"modules"), array_reply(vec![]),
        ]),
        "CLIENT" => match a(1).to_ascii_uppercase().as_str() {
            "ID" => int_reply(42),
            _ => simple("OK"),
        },
        "SELECT" | "RESET" | "READONLY" | "READWRITE" | "ASKING" => simple("OK"),
        "AUTH" => {
            let given = args.last().map(|v| String::from_utf8_lossy(v).into_owned()).unwrap_or_default();
            if cfg.password.as_deref() == Some(given.as_str()) {
                state.authed = true;
                simple("OK")
            } else {
                err_reply("WRONGPASS invalid username-password pair")
            }
        }
        "MULTI" => {
            if state.in_multi {
                err_reply("ERR MULTI calls can not be nested")
            } else {
                state.in_multi = true;
                state.queued.clear();
                simple("OK")
            }
        }
        "DISCARD" => {
            state.in_multi = false;
            state.queued.clear();
            simple("OK")
        }
        "EXEC" => {
            state.in_multi = false;
            let queued = std::mem::take(&mut state.queued);
            let mut replies = Vec::new();
            for q in &queued {
                replies.push(handle(db, cfg, state, self_port, q));
            }
            array_reply(replies)
        }
        "SET" => {
            let key = a(1);
            let upper: Vec<String> = args.iter().map(|v| String::from_utf8_lossy(v).to_ascii_uppercase()).collect();
            if upper.iter().any(|x| x == "KEEPTTL") && key == "oldkeepttl" {
                return err_reply("ERR syntax error");
            }
            db.data.insert(key.clone(), MVal::Str(args.get(2).cloned().unwrap_or_default()));
            if !upper.iter().any(|x| x == "KEEPTTL") {
                db.ttl.remove(&key);
            }
            if let Some(pos) = upper.iter().position(|x| x == "EX") {
                if let Ok(secs) = a(pos + 1).parse::<i64>() {
                    db.ttl.insert(key, secs);
                }
            }
            simple("OK")
        }
        "GET" => match db.data.get(&a(1)) {
            Some(MVal::Str(v)) => bulk(v),
            Some(_) => wrongtype(),
            None => b"$-1\r\n".to_vec(),
        },
        "DEL" => {
            let mut n = 0;
            for k in &args[1..] {
                let k = String::from_utf8_lossy(k).into_owned();
                if db.data.remove(&k).is_some() {
                    db.ttl.remove(&k);
                    n += 1;
                }
            }
            int_reply(n)
        }
        "EXISTS" => int_reply(args[1..].iter().filter(|k| db.data.contains_key(&String::from_utf8_lossy(k).into_owned())).count() as i64),
        "TYPE" => {
            let key = a(1);
            if let Some(t) = db.module_types.get(&key) {
                if db.data.contains_key(&key) {
                    return simple(t);
                }
            }
            simple(db.data.get(&key).map(|v| v.kind()).unwrap_or("none"))
        }
        "TTL" | "PTTL" => {
            let key = a(1);
            if !db.data.contains_key(&key) {
                int_reply(-2)
            } else {
                int_reply(db.ttl.get(&key).copied().unwrap_or(-1))
            }
        }
        "EXPIRE" | "PEXPIRE" => {
            let key = a(1);
            if db.data.contains_key(&key) {
                db.ttl.insert(key, a(2).parse().unwrap_or(0));
                int_reply(1)
            } else {
                int_reply(0)
            }
        }
        "PERSIST" => {
            if db.ttl.remove(&a(1)).is_some() { int_reply(1) } else { int_reply(0) }
        }
        "RENAME" => match db.data.remove(&a(1)) {
            Some(v) => {
                db.data.insert(a(2), v);
                if let Some(t) = db.ttl.remove(&a(1)) {
                    db.ttl.insert(a(2), t);
                }
                if let Some(t) = db.module_types.remove(&a(1)) {
                    db.module_types.insert(a(2), t);
                }
                simple("OK")
            }
            None => err_reply("ERR no such key"),
        },
        "HSET" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| MVal::Hash(Vec::new()));
            match entry {
                MVal::Hash(pairs) => {
                    let mut added = 0;
                    let mut i = 2;
                    while i + 1 < args.len() {
                        let (f, v) = (a(i), a(i + 1));
                        if let Some(slot) = pairs.iter_mut().find(|(k, _)| *k == f) {
                            slot.1 = v;
                        } else {
                            pairs.push((f, v));
                            added += 1;
                        }
                        i += 2;
                    }
                    int_reply(added)
                }
                _ => wrongtype(),
            }
        }
        "HGET" => match db.data.get(&a(1)) {
            Some(MVal::Hash(pairs)) => pairs
                .iter()
                .find(|(k, _)| *k == a(2))
                .map(|(_, v)| bulk(v.as_bytes()))
                .unwrap_or_else(|| b"$-1\r\n".to_vec()),
            Some(_) => wrongtype(),
            None => b"$-1\r\n".to_vec(),
        },
        "HGETALL" => match db.data.get(&a(1)) {
            Some(MVal::Hash(pairs)) => array_reply(
                pairs.iter().flat_map(|(k, v)| [bulk(k.as_bytes()), bulk(v.as_bytes())]).collect(),
            ),
            Some(_) => wrongtype(),
            None => array_reply(vec![]),
        },
        "HDEL" => match db.data.get_mut(&a(1)) {
            Some(MVal::Hash(pairs)) => {
                let before = pairs.len();
                let fields: Vec<String> = args[2..].iter().map(|v| String::from_utf8_lossy(v).into_owned()).collect();
                pairs.retain(|(k, _)| !fields.contains(k));
                int_reply((before - pairs.len()) as i64)
            }
            Some(_) => wrongtype(),
            None => int_reply(0),
        },
        "RPUSH" | "LPUSH" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| MVal::List(Vec::new()));
            match entry {
                MVal::List(items) => {
                    for v in &args[2..] {
                        let v = String::from_utf8_lossy(v).into_owned();
                        if cmd == "RPUSH" { items.push(v) } else { items.insert(0, v) }
                    }
                    int_reply(items.len() as i64)
                }
                _ => wrongtype(),
            }
        }
        "LRANGE" => match db.data.get(&a(1)) {
            Some(MVal::List(items)) => {
                let len = items.len() as i64;
                let mut start: i64 = a(2).parse().unwrap_or(0);
                let mut stop: i64 = a(3).parse().unwrap_or(-1);
                if start < 0 { start += len; }
                if stop < 0 { stop += len; }
                let start = start.max(0) as usize;
                let stop = stop.min(len - 1);
                if stop < start as i64 {
                    array_reply(vec![])
                } else {
                    array_reply(items[start..=stop as usize].iter().map(|v| bulk(v.as_bytes())).collect())
                }
            }
            Some(_) => wrongtype(),
            None => array_reply(vec![]),
        },
        "SADD" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| MVal::Set(Vec::new()));
            match entry {
                MVal::Set(members) => {
                    let mut added = 0;
                    for v in &args[2..] {
                        let v = String::from_utf8_lossy(v).into_owned();
                        if !members.contains(&v) {
                            members.push(v);
                            added += 1;
                        }
                    }
                    int_reply(added)
                }
                _ => wrongtype(),
            }
        }
        "SMEMBERS" => match db.data.get(&a(1)) {
            Some(MVal::Set(members)) => array_reply(members.iter().map(|v| bulk(v.as_bytes())).collect()),
            Some(_) => wrongtype(),
            None => array_reply(vec![]),
        },
        "SREM" => match db.data.get_mut(&a(1)) {
            Some(MVal::Set(members)) => {
                let before = members.len();
                let vals: Vec<String> = args[2..].iter().map(|v| String::from_utf8_lossy(v).into_owned()).collect();
                members.retain(|m| !vals.contains(m));
                int_reply((before - members.len()) as i64)
            }
            Some(_) => wrongtype(),
            None => int_reply(0),
        },
        "ZADD" => {
            let entry = db.data.entry(a(1)).or_insert_with(|| MVal::ZSet(Vec::new()));
            match entry {
                MVal::ZSet(pairs) => {
                    let mut added = 0;
                    let mut i = 2;
                    while i + 1 < args.len() {
                        if a(i).eq_ignore_ascii_case("NX") || a(i).eq_ignore_ascii_case("XX") {
                            i += 1;
                            continue;
                        }
                        let score: f64 = a(i).parse().unwrap_or(0.0);
                        let member = a(i + 1);
                        if let Some(slot) = pairs.iter_mut().find(|(m, _)| *m == member) {
                            slot.1 = score;
                        } else {
                            pairs.push((member, score));
                            added += 1;
                        }
                        i += 2;
                    }
                    pairs.sort_by(|x, y| x.1.partial_cmp(&y.1).unwrap());
                    int_reply(added)
                }
                _ => wrongtype(),
            }
        }
        "ZRANGE" => match db.data.get(&a(1)) {
            Some(MVal::ZSet(pairs)) => {
                let len = pairs.len() as i64;
                let mut start: i64 = a(2).parse().unwrap_or(0);
                let mut stop: i64 = a(3).parse().unwrap_or(-1);
                if start < 0 { start += len; }
                if stop < 0 { stop += len; }
                let with_scores = args.iter().any(|v| String::from_utf8_lossy(v).eq_ignore_ascii_case("WITHSCORES"));
                let start = start.max(0) as usize;
                let stop = stop.min(len - 1);
                if stop < start as i64 {
                    array_reply(vec![])
                } else {
                    let mut items = Vec::new();
                    for (m, s) in &pairs[start..=stop as usize] {
                        items.push(bulk(m.as_bytes()));
                        if with_scores {
                            items.push(bulk(format!("{s}").as_bytes()));
                        }
                    }
                    array_reply(items)
                }
            }
            Some(_) => wrongtype(),
            None => array_reply(vec![]),
        },
        "ZREM" => match db.data.get_mut(&a(1)) {
            Some(MVal::ZSet(pairs)) => {
                let before = pairs.len();
                let vals: Vec<String> = args[2..].iter().map(|v| String::from_utf8_lossy(v).into_owned()).collect();
                pairs.retain(|(m, _)| !vals.contains(m));
                int_reply((before - pairs.len()) as i64)
            }
            Some(_) => wrongtype(),
            None => int_reply(0),
        },
        "XADD" => {
            let key = a(1);
            let mut id = a(2);
            if id == "*" {
                id = "1700000000000-0".into();
            }
            let mut fields = Vec::new();
            let mut i = 3;
            while i + 1 < args.len() {
                fields.push((a(i), a(i + 1)));
                i += 2;
            }
            let entry = db.data.entry(key).or_insert_with(|| MVal::Stream(Vec::new()));
            match entry {
                MVal::Stream(entries) => {
                    entries.push((id.clone(), fields));
                    bulk(id.as_bytes())
                }
                _ => wrongtype(),
            }
        }
        "XRANGE" => match db.data.get(&a(1)) {
            Some(MVal::Stream(entries)) => {
                let count = args
                    .iter()
                    .position(|v| String::from_utf8_lossy(v).eq_ignore_ascii_case("COUNT"))
                    .and_then(|pos| a(pos + 1).parse::<usize>().ok())
                    .unwrap_or(usize::MAX);
                array_reply(
                    entries
                        .iter()
                        .take(count)
                        .map(|(id, fields)| {
                            array_reply(vec![
                                bulk(id.as_bytes()),
                                array_reply(fields.iter().flat_map(|(k, v)| [bulk(k.as_bytes()), bulk(v.as_bytes())]).collect()),
                            ])
                        })
                        .collect(),
                )
            }
            Some(_) => wrongtype(),
            None => array_reply(vec![]),
        },
        "SCAN" | "HSCAN" | "SSCAN" | "ZSCAN" => {
            let (cursor_idx, pattern, count) = {
                let mut pattern = "*".to_string();
                let mut count = 10usize;
                let mut i = if cmd == "SCAN" { 2 } else { 3 };
                while i < args.len() {
                    match a(i).to_ascii_uppercase().as_str() {
                        "MATCH" => pattern = a(i + 1),
                        "COUNT" => count = a(i + 1).parse().unwrap_or(10),
                        _ => {}
                    }
                    i += 2;
                }
                (if cmd == "SCAN" { 1 } else { 2 }, pattern, count.max(1))
            };
            let cursor: usize = a(cursor_idx).parse().unwrap_or(0);
            let items: Vec<String> = match cmd.as_str() {
                "SCAN" => {
                    let mut keys: Vec<String> = db.data.keys().filter(|k| glob_match(&pattern, k)).cloned().collect();
                    keys.sort();
                    keys
                }
                "HSCAN" => match db.data.get(&a(1)) {
                    Some(MVal::Hash(pairs)) => pairs
                        .iter()
                        .filter(|(k, _)| glob_match(&pattern, k))
                        .flat_map(|(k, v)| [k.clone(), v.clone()])
                        .collect(),
                    _ => vec![],
                },
                "SSCAN" => match db.data.get(&a(1)) {
                    Some(MVal::Set(members)) => {
                        let mut m: Vec<String> = members.iter().filter(|x| glob_match(&pattern, x)).cloned().collect();
                        m.sort();
                        m
                    }
                    _ => vec![],
                },
                _ => match db.data.get(&a(1)) {
                    Some(MVal::ZSet(pairs)) => pairs
                        .iter()
                        .filter(|(m, _)| glob_match(&pattern, m))
                        .flat_map(|(m, s)| [m.clone(), format!("{s}")])
                        .collect(),
                    _ => vec![],
                },
            };
            // HSCAN/ZSCAN 按 pair 切批（items 为扁平 kv，count 指 pair 数近似）
            let step = if matches!(cmd.as_str(), "HSCAN" | "ZSCAN") { count * 2 } else { count };
            let end = (cursor + step).min(items.len());
            let batch = if cursor < items.len() { &items[cursor..end] } else { &[][..] };
            let next = if end >= items.len() { 0 } else { end };
            array_reply(vec![
                bulk(next.to_string().as_bytes()),
                array_reply(batch.iter().map(|v| bulk(v.as_bytes())).collect()),
            ])
        }
        "CONFIG" => {
            if a(1).eq_ignore_ascii_case("GET") && a(2).eq_ignore_ascii_case("databases") {
                match cfg.config_databases {
                    Some(n) => array_reply(vec![bulk(b"databases"), bulk(n.to_string().as_bytes())]),
                    None => err_reply("ERR unknown command 'CONFIG'"),
                }
            } else {
                array_reply(vec![])
            }
        }
        "INFO" => {
            let text = format!(
                "# Server\r\nredis_version:7.0.0\r\n# Keyspace\r\ndb0:keys={},expires=1,avg_ttl=0\r\ndb2:keys=3,expires=0\r\nbadline\r\ndbx:keys=9\r\n",
                db.data.len()
            );
            bulk(text.as_bytes())
        }
        "DBSIZE" => int_reply(db.data.len() as i64),
        "FLUSHALL" | "FLUSHDB" => {
            db.data.clear();
            db.ttl.clear();
            simple("OK")
        }
        "OBJECT" => {
            let key = a(2);
            if key == "noenc" || !db.data.contains_key(&key) {
                err_reply("ERR no such key")
            } else {
                bulk(b"embstr")
            }
        }
        "MEMORY" => {
            let key = a(2);
            if key == "nomem" || !db.data.contains_key(&key) {
                err_reply("ERR unknown command 'MEMORY'")
            } else {
                int_reply(100 + key.len() as i64 * 10)
            }
        }
        "DEBUG" => {
            let key = a(2);
            if key == "nodebug" || !db.data.contains_key(&key) {
                err_reply("ERR unknown command 'DEBUG'")
            } else {
                bulk(b"Value at:0x1234 refcount:1 encoding:embstr serializedlength:5 lru:100")
            }
        }
        "DUMP" => {
            let key = a(1);
            if key == "nodump" || !db.data.contains_key(&key) {
                b"$-1\r\n".to_vec()
            } else if key == "bigdump" {
                bulk(&vec![b'x'; 1_100_000])
            } else {
                bulk(format!("DUMPED:{key}").as_bytes())
            }
        }
        "RESTORE" => {
            let key = a(1);
            let ttl_ms: i64 = a(2).parse().unwrap_or(0);
            db.data.insert(key.clone(), MVal::Str(args.get(3).cloned().unwrap_or_default()));
            db.module_types.insert(key.clone(), "restored-type".into());
            if ttl_ms > 0 {
                db.ttl.insert(key, ttl_ms / 1000);
            }
            simple("OK")
        }
        "JSON.GET" => {
            let key = a(1);
            match db.json_docs.get(&key) {
                Some(doc) => bulk(doc.as_bytes()),
                None => b"$-1\r\n".to_vec(),
            }
        }
        "JSON.SET" => {
            let key = a(1);
            db.json_docs.insert(key.clone(), a(3));
            db.data.insert(key.clone(), MVal::Str(b"json".to_vec()));
            db.module_types.insert(key, "ReJSON-RL".into());
            simple("OK")
        }
        "TS.INFO" | "BF.INFO" | "CMS.INFO" | "TDIGEST.INFO" | "TOPK.INFO" => {
            array_reply(vec![bulk(b"totalSamples"), int_reply(10), bulk(b"memoryUsage"), int_reply(1024)])
        }
        "CF.INFO" => err_reply("ERR unknown command 'CF.INFO'"),
        "VCARD" => int_reply(3),
        "STRLEN" => match db.data.get(&a(1)) {
            Some(MVal::Str(v)) => int_reply(v.len() as i64),
            Some(_) => wrongtype(),
            None => int_reply(0),
        },
        "HLEN" => match db.data.get(&a(1)) {
            Some(MVal::Hash(p)) => int_reply(p.len() as i64),
            _ => int_reply(0),
        },
        "LLEN" => match db.data.get(&a(1)) {
            Some(MVal::List(p)) => int_reply(p.len() as i64),
            _ => int_reply(0),
        },
        "SCARD" => match db.data.get(&a(1)) {
            Some(MVal::Set(p)) => int_reply(p.len() as i64),
            _ => int_reply(0),
        },
        "ZCARD" => match db.data.get(&a(1)) {
            Some(MVal::ZSet(p)) => int_reply(p.len() as i64),
            _ => int_reply(0),
        },
        "XLEN" => match db.data.get(&a(1)) {
            Some(MVal::Stream(p)) => int_reply(p.len() as i64),
            _ => int_reply(0),
        },
        "SENTINEL" => {
            if a(1).eq_ignore_ascii_case("get-master-addr-by-name") {
                match a(2).as_str() {
                    "errname" => err_reply("ERR unknown sentinel"),
                    _ => match &cfg.sentinel_master {
                        // 真 Redis 端口也是 bulk 字符串
                        Some((host, port)) => array_reply(vec![
                            bulk(host.as_bytes()),
                            bulk(port.to_string().as_bytes()),
                        ]),
                        None => b"*-1\r\n".to_vec(),
                    },
                }
            } else if a(1).eq_ignore_ascii_case("masters") {
                // redis crate 哨兵客户端走 SENTINEL MASTERS 找主节点
                match &cfg.sentinel_master {
                    Some((host, port)) => array_reply(vec![array_reply(vec![
                        bulk(b"name"), bulk(b"mymaster"),
                        bulk(b"ip"), bulk(host.as_bytes()),
                        bulk(b"port"), bulk(port.to_string().as_bytes()),
                        bulk(b"flags"), bulk(b"master"),
                        bulk(b"num-slaves"), bulk(b"0"),
                        bulk(b"num-other-sentinels"), bulk(b"0"),
                    ])]),
                    None => array_reply(vec![]),
                }
            } else {
                array_reply(vec![])
            }
        }
        "ROLE" => array_reply(vec![bulk(b"master"), int_reply(0), array_reply(vec![])]),
        "CLUSTER" => match a(1).to_ascii_uppercase().as_str() {
            "SLOTS" => array_reply(vec![array_reply(vec![
                int_reply(0),
                int_reply(16383),
                array_reply(vec![
                    bulk(b"127.0.0.1"),
                    int_reply(self_port as i64),
                    bulk(b"node-self-id"),
                ]),
            ])]),
            "NODES" => {
                let text = format!(
                    "node-self-id 127.0.0.1:{self_port}@1 myself,master - 0 0 1 connected 0-16383\n\
                     node-slave 127.0.0.1:7001@2 slave node-self-id 0 0 2 connected\n\
                     node-fail 127.0.0.1:7002@3 master,fail - 0 0 3 disconnected\n\
                     short line\n"
                );
                bulk(text.as_bytes())
            }
            "INFO" => bulk(b"cluster_state:ok\r\ncluster_slots_assigned:16384\r\n"),
            _ => err_reply("ERR unknown CLUSTER subcommand"),
        },
        _ => err_reply(&format!("ERR unknown command '{cmd}'")),
    }
}

pub(super) fn read_command(reader: &mut BufReader<std::net::TcpStream>) -> Option<Vec<Vec<u8>>> {
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let line = line.trim_end();
    if let Some(n) = line.strip_prefix('*') {
        let n: usize = n.parse().ok()?;
        let mut args = Vec::with_capacity(n);
        for _ in 0..n {
            let mut header = String::new();
            reader.read_line(&mut header).ok()?;
            let len: i64 = header.trim().strip_prefix('$')?.parse().ok()?;
            if len < 0 {
                args.push(Vec::new());
                continue;
            }
            let mut buf = vec![0u8; len as usize + 2];
            reader.read_exact(&mut buf).ok()?;
            buf.truncate(len as usize);
            args.push(buf);
        }
        Some(args)
    } else if line.is_empty() {
        read_command(reader)
    } else {
        Some(line.split_whitespace().map(|s| s.as_bytes().to_vec()).collect())
    }
}

pub(super) fn spawn_mock(cfg: MockCfg) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let db = Arc::new(Mutex::new(seed_db()));
    let cfg = Arc::new(cfg);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let db = db.clone();
            let cfg = cfg.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut writer = stream;
                let mut state = ConnState { authed: false, in_multi: false, queued: Vec::new() };
                while let Some(args) = read_command(&mut reader) {
                    let reply = {
                        let mut db = db.lock().unwrap();
                        handle(&mut db, &cfg, &mut state, port, &args)
                    };
                    if writer.write_all(&reply).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            });
        }
    });
    port
}

pub(super) fn mock_params(port: u16, asset: &str) -> ConnectionParams {
    ConnectionParams {
        asset_id: Some(asset.into()),
        host: Some("127.0.0.1".into()),
        port: Some(port),
        extra: json!({"timeout_ms": 5000}),
        ..Default::default()
    }
}
