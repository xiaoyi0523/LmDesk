use super::*;
use super::tests_common::*;

#[test]
fn export_table_paginates_and_streams() {
    let mut driver = FakeDriver::new("mysql");
    driver.columns = vec!["id".to_string(), "name".to_string()];
    driver.rows = (0..2500)
        .map(|i| vec![json!(i), json!(format!("n{i}"))])
        .collect();

    let mut buf: Vec<u8> = Vec::new();
    let rows = block_on(export_table(
        &driver,
        &params(),
        Some("app"),
        "users",
        ExportFormat::Csv,
        &mut buf,
    ))
    .unwrap();
    assert_eq!(rows, 2500);
    let text = String::from_utf8(buf).unwrap();
    assert_eq!(text.matches("\r\n").count(), 2501); // 表头 + 2500 行

    // JSON 对象数组
    let mut buf: Vec<u8> = Vec::new();
    let rows = block_on(export_table(
        &driver,
        &params(),
        Some("app"),
        "users",
        ExportFormat::Json,
        &mut buf,
    ))
    .unwrap();
    assert_eq!(rows, 2500);
    let parsed: Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 2500);
    assert_eq!(parsed[2499]["name"], json!("n2499"));

    // SQL 分批 INSERT（每批 100 行 → 25 条）
    let mut buf: Vec<u8> = Vec::new();
    block_on(export_table(
        &driver,
        &params(),
        Some("app"),
        "users",
        ExportFormat::Sql,
        &mut buf,
    ))
    .unwrap();
    let text = String::from_utf8(buf).unwrap();
    assert_eq!(text.matches("INSERT INTO `app`.`users`").count(), 25);

    // P02：三次导出全走 table_scan（2500 行 = 3 批/次），
    // 从不借交互分页 table_page（无每批 COUNT）
    assert_eq!(*driver.page_calls.lock().unwrap(), 0);
    assert_eq!(*driver.scan_calls.lock().unwrap(), 9);
}

#[test]
fn export_table_progress_reports_written_rows() {
    let mut driver = FakeDriver::new("mysql");
    driver.columns = vec!["id".to_string()];
    driver.rows = (0..2500).map(|i| vec![json!(i)]).collect();
    let progress = Arc::new(Mutex::new(Vec::new()));
    let sink = progress.clone();
    let mut buf: Vec<u8> = Vec::new();
    let rows = block_on(export_table_with_progress(
        &driver,
        &params(),
        Some("app"),
        "users",
        ExportFormat::Csv,
        &mut buf,
        move |written| sink.lock().unwrap().push(written),
    ))
    .unwrap();
    assert_eq!(rows, 2500);
    // 进度按已写行累计，不预查总数
    assert_eq!(*progress.lock().unwrap(), vec![1000, 2000, 2500]);
}

#[test]
fn export_query_picks_first_result_with_columns() {
    let driver = FakeDriver::new("postgres");
    driver.answers.lock().unwrap().push_back(Ok(vec![
        QueryResult::affected(3),
        QueryResult::new(
            vec!["id".to_string()],
            vec![vec![json!(1)], vec![json!(2)]],
        ),
    ]));
    let mut buf: Vec<u8> = Vec::new();
    let rows = block_on(export_query(
        &driver,
        &params(),
        "UPDATE t SET a=1; SELECT id FROM t",
        ExportFormat::Sql,
        &mut buf,
    ))
    .unwrap();
    assert_eq!(rows, 2);
    let text = String::from_utf8(buf).unwrap();
    assert!(text.contains("INSERT INTO \"query_result\" (\"id\") VALUES (1), (2);"), "{text}");

    // 无结果集：写骨架返回 0
    let driver = FakeDriver::new("postgres");
    driver
        .answers
        .lock()
        .unwrap()
        .push_back(Ok(vec![QueryResult::affected(1)]));
    let mut buf: Vec<u8> = Vec::new();
    let rows = block_on(export_query(
        &driver,
        &params(),
        "DELETE FROM t",
        ExportFormat::Json,
        &mut buf,
    ))
    .unwrap();
    assert_eq!(rows, 0);
    assert_eq!(String::from_utf8(buf).unwrap(), "[]\n");
}

#[test]
fn export_ddl_mysql_and_unsupported() {
    let driver = FakeDriver::new("mysql");
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::new(
        vec!["Table".to_string(), "Create Table".to_string()],
        vec![vec![
            json!("users"),
            json!("CREATE TABLE `users` (`id` int PRIMARY KEY)"),
        ]],
    )]));
    let mut buf: Vec<u8> = Vec::new();
    let tables = block_on(export_ddl(
        &driver,
        &params(),
        Some("app"),
        Some("users"),
        &mut buf,
    ))
    .unwrap();
    assert_eq!(tables, 1);
    assert_eq!(driver.calls(), vec!["SHOW CREATE TABLE `app`.`users`"]);
    let text = String::from_utf8(buf).unwrap();
    assert!(text.contains("CREATE TABLE `users` (`id` int PRIMARY KEY);\n"), "{text}");

    // 未知种类仍明确 Unsupported 且不调用驱动
    let driver = FakeDriver::new("unknown_kind");
    let mut buf: Vec<u8> = Vec::new();
    let err = block_on(export_ddl(&driver, &params(), None, Some("t"), &mut buf)).unwrap_err();
    assert!(matches!(err, DbError::Unsupported(_)), "{err}");
    assert!(driver.calls().is_empty());
}

#[test]
fn export_ddl_nosql_scripts() {
    // Mongo：validator/options + 索引（跳过 _id_）
    let driver = FakeDriver::new("mongo");
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::new(
        vec!["result".into()],
        vec![vec![json!({"cursor":{"firstBatch":[{"name":"users","options":{"validator":{"$jsonSchema":{"bsonType":"object"}}}}]}} )]],
    )]));
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::new(
        vec!["result".into()],
        vec![vec![json!([{"key":{"_id":1},"name":"_id_"},{"key":{"email":1},"name":"email_1","unique":true}])]],
    )]));
    let mut buf: Vec<u8> = Vec::new();
    block_on(export_ddl(&driver, &params(), Some("app"), Some("users"), &mut buf)).unwrap();
    let text = String::from_utf8(buf).unwrap();
    assert!(text.contains("db.createCollection(\"users\""), "{text}");
    assert!(text.contains("validator"), "{text}");
    assert!(text.contains("createIndex({\"email\":1}"), "{text}");
    assert!(!text.contains("_id_"), "{text}");

    // ES：PUT 索引脚本，内部字段剔除
    let driver = FakeDriver::new("elasticsearch");
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::new(
        vec!["result".into()],
        vec![vec![json!({"idx":{"settings":{"index":{"number_of_shards":"1","uuid":"abc","creation_date":"1"}},"mappings":{"properties":{"name":{"type":"keyword"}}},"aliases":{"idx_alias":{}}}})]],
    )]));
    let mut buf: Vec<u8> = Vec::new();
    block_on(export_ddl(&driver, &params(), None, Some("idx"), &mut buf)).unwrap();
    let text = String::from_utf8(buf).unwrap();
    assert!(text.contains("PUT /idx"), "{text}");
    assert!(text.contains("number_of_shards"), "{text}");
    assert!(!text.contains("uuid"), "{text}");
    assert!(text.contains("idx_alias"), "{text}");

    // Redis：SCAN + TYPE/TTL/值 → 恢复命令
    let driver = FakeDriver::new("redis");
    for answer in [
        QueryResult::new(vec!["result".into()], vec![vec![json!("0")], vec![json!(["user:1"])]]),
        QueryResult::new(vec!["result".into()], vec![vec![json!("hash")]]),
        QueryResult::new(vec!["result".into()], vec![vec![json!(3600)]]),
        QueryResult::new(vec!["result".into()], vec![vec![json!(["name", "甲"])]]),
    ] {
        driver.answers.lock().unwrap().push_back(Ok(vec![answer]));
    }
    let mut buf: Vec<u8> = Vec::new();
    block_on(export_ddl(&driver, &params(), Some("db0"), Some("user:"), &mut buf)).unwrap();
    let text = String::from_utf8(buf).unwrap();
    assert!(text.contains("HSET user:1 name"), "{text}");
    assert!(text.contains("EXPIRE user:1 3600"), "{text}");

    // TDengine：SHOW CREATE TABLE
    let driver = FakeDriver::new("tdengine");
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::new(
        vec!["Table".into(), "Create Table".into()],
        vec![vec![json!("meters"), json!("CREATE STABLE `meters` (`ts` TIMESTAMP, `v` FLOAT) TAGS (`loc` BINARY(16))")]],
    )]));
    let mut buf: Vec<u8> = Vec::new();
    block_on(export_ddl(&driver, &params(), Some("power"), Some("meters"), &mut buf)).unwrap();
    let text = String::from_utf8(buf).unwrap();
    assert!(text.contains("CREATE STABLE `meters`"), "{text}");
}

#[test]
fn export_ddl_whole_database_enumerates_tree() {
    let mut driver = FakeDriver::new("sqlite");
    driver.tree = vec![TreeNode::new("app.db", "database").with_children(vec![
        TreeNode::new("a", "table"),
        TreeNode::new("b", "table"),
        TreeNode::new("v", "view"),
    ])];
    // a 的建表 + 索引查询、b 的建表 + 索引查询
    for name in ["a", "b"] {
        driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::new(
            vec!["sql".to_string()],
            vec![vec![json!(format!("CREATE TABLE {name} (id INTEGER)"))]],
        )]));
        driver
            .answers
            .lock()
            .unwrap()
            .push_back(Ok(vec![QueryResult::new(vec!["sql".to_string()], vec![])]));
    }
    let mut buf: Vec<u8> = Vec::new();
    let tables = block_on(export_ddl(&driver, &params(), None, None, &mut buf)).unwrap();
    assert_eq!(tables, 2);
    let text = String::from_utf8(buf).unwrap();
    assert!(text.contains("CREATE TABLE a (id INTEGER);"), "{text}");
    assert!(text.contains("CREATE TABLE b (id INTEGER);"), "{text}");
    assert!(!text.contains("CREATE TABLE v"), "{text}");
}

#[test]
fn export_ddl_postgres_assembles_from_information_schema() {
    let driver = FakeDriver::new("postgres");
    // 视图查询无结果 → 列查询 → 主键查询
    driver
        .answers
        .lock()
        .unwrap()
        .push_back(Ok(vec![QueryResult::new(vec!["definition".into()], vec![])]));
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::new(
        vec!["column_name".into()],
        vec![
            vec![json!("id"), json!("integer"), json!("int4"), Value::Null, json!(32), json!(0), json!("NO"), Value::Null],
            vec![json!("name"), json!("character varying"), json!("varchar"), json!(50), Value::Null, Value::Null, json!("YES"), json!("'x'::character varying")],
        ],
    )]));
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::new(
        vec!["column_name".into()],
        vec![vec![json!("id")]],
    )]));
    let mut buf: Vec<u8> = Vec::new();
    let tables = block_on(export_ddl(
        &driver,
        &params(),
        Some("public"),
        Some("users"),
        &mut buf,
    ))
    .unwrap();
    assert_eq!(tables, 1);
    let text = String::from_utf8(buf).unwrap();
    assert!(text.contains("\"id\" integer NOT NULL"), "{text}");
    assert!(text.contains("\"name\" varchar(50) DEFAULT 'x'::character varying"), "{text}");
    assert!(text.contains("PRIMARY KEY (\"id\")"), "{text}");
    let calls = driver.calls();
    assert!(calls[1].contains("information_schema.columns"), "{calls:?}");
    assert!(calls[1].contains("table_schema = 'public'"), "{calls:?}");
}

#[test]
fn import_csv_header_batch_and_fallback() {
    // 整批成功：一条多行 INSERT
    let driver = FakeDriver::new("mysql");
    let report = block_on(import_csv(
        &driver,
        &params(),
        Some("app"),
        "users",
        "id,name,code\n1,中文,007\n2,NULL,NULL\n3,\"42\",x\n",
        true,
    ))
    .unwrap();
    assert_eq!(report.inserted, 3);
    assert_eq!(report.failed, 0);
    let calls = driver.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0],
        "INSERT INTO `app`.`users` (`id`, `name`, `code`) VALUES \
         (1, '中文', '007'), (2, NULL, NULL), (3, '42', 'x');"
    );

    // 整批失败降级逐行，坏行收集（行号含表头）
    let mut driver = FakeDriver::new("postgres");
    driver.fail_batch_insert = true;
    driver.fail_contains = Some("'bad'");
    let report = block_on(import_csv(
        &driver,
        &params(),
        Some("public"),
        "users",
        "id,name\n1,ok\n2,bad\n3,ok2\n",
        true,
    ))
    .unwrap();
    assert_eq!(report.inserted, 2);
    assert_eq!(report.failed, 1);
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.errors[0].row, 3);
    // 1 次整批 + 3 次逐行
    assert_eq!(driver.calls().len(), 4);
}

#[test]
fn import_csv_no_header_and_bad_rows() {
    let mut driver = FakeDriver::new("sqlite");
    driver.columns = vec!["id".to_string(), "name".to_string()];
    let report = block_on(import_csv(
        &driver,
        &params(),
        None,
        "users",
        "1,甲\n2\n3,丙,多余\n4,丁\n",
        false,
    ))
    .unwrap();
    assert_eq!(report.inserted, 2);
    assert_eq!(report.failed, 2);
    assert_eq!(report.errors[0].row, 2);
    assert_eq!(report.errors[1].row, 3);
    assert!(report.errors[0].error.contains("字段数"), "{:?}", report.errors);

    // 空内容 / 表头重复明确报错
    let driver = FakeDriver::new("sqlite");
    assert!(block_on(import_csv(&driver, &params(), None, "t", "", true)).is_err());
    assert!(
        block_on(import_csv(&driver, &params(), None, "t", "a,a\n1,2", true)).is_err()
    );
    // mongo CSV 走文档导入（insertMany）
    let driver = FakeDriver::new("mongo");
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::affected(2)]));
    let report = block_on(import_csv(&driver, &params(), Some("app"), "users", "id,name\n1,甲\n2,乙\n", true)).unwrap();
    assert_eq!(report.inserted, 2);
    assert!(driver.calls()[0].contains("insertMany"), "{:?}", driver.calls());

    // ES CSV 走 mapping 推断 + _bulk
    let driver = FakeDriver::new("elasticsearch");
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::affected(0)]));
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::new(
        vec!["result".into()],
        vec![vec![json!({"status":201})], vec![json!({"status":400,"error":{"type":"mapper_parsing_exception"}})]],
    )]));
    let report = block_on(import_csv(&driver, &params(), None, "idx", "id,name\n1,甲\n2,乙\n", true)).unwrap();
    assert_eq!(report.inserted, 1);
    assert_eq!(report.failed, 1);
    assert!(driver.calls()[0].contains("PUT /idx"), "{:?}", driver.calls());
    assert!(driver.calls()[1].contains("_bulk"), "{:?}", driver.calls());

    // Redis CSV 走 HSET（key 列作键后缀）
    let driver = FakeDriver::new("redis");
    let report = block_on(import_csv(&driver, &params(), Some("db0"), "user", "key,name\n1,甲\n", true)).unwrap();
    assert_eq!(report.inserted, 1);
    assert!(driver.calls()[0].contains("HSET user:1"), "{:?}", driver.calls());
}

#[test]
fn import_sql_collects_errors_and_progress() {
    // 逐条执行：含 BAD 时只失败该条，其余继续，错误带序号
    let mut driver = FakeDriver::new("postgres");
    driver.fail_contains = Some("BAD");
    let mut progress: Vec<(usize, usize)> = Vec::new();
    let report = block_on(import_sql(
        &driver,
        &params(),
        "INSERT INTO t VALUES ('a;b');\nBAD STATEMENT;\nINSERT INTO t VALUES (2);",
        &mut |done, total| progress.push((done, total)),
    ))
    .unwrap();
    assert_eq!(report.total, 3);
    assert_eq!(report.succeeded, 2);
    assert_eq!(report.failed, 1);
    assert_eq!(report.errors[0].index, 2);
    assert!(report.errors[0].sql.contains("BAD STATEMENT"));
    assert_eq!(progress, vec![(0, 3), (1, 3), (2, 3), (3, 3)]);
    let executed = driver.executed.lock().unwrap().clone();
    assert!(executed.iter().any(|s| s.contains("BAD STATEMENT")));

    // 空内容零报告
    let driver = FakeDriver::new("postgres");
    let report = block_on(import_sql(&driver, &params(), "  ", &mut |_, _| {})).unwrap();
    assert_eq!(report.total, 0);
}

#[test]
fn import_sql_atomic_rolls_back_and_stops_at_first_error() {
    // DB-08：事务型方言首错即停 + ROLLBACK，后续语句绝不执行
    let mut driver = FakeDriver::new("postgres");
    driver.fail_contains = Some("BAD");
    let report = block_on(import_sql_atomic(
        &driver,
        &params(),
        "INSERT INTO t VALUES (1);\nBAD STATEMENT;\nINSERT INTO t VALUES (2);",
        &mut |_, _| {},
    ))
    .unwrap();
    assert!(report.atomic);
    assert!(report.rolled_back);
    assert_eq!(report.failed, 1);
    assert_eq!(report.errors[0].index, 2);
    let calls = driver.calls();
    assert_eq!(calls.first().map(String::as_str), Some("BEGIN"), "{calls:?}");
    assert_eq!(calls.last().map(String::as_str), Some("ROLLBACK"), "{calls:?}");
    assert!(
        !calls.iter().any(|s| s.contains("VALUES (2)")),
        "首错后不得继续执行: {calls:?}"
    );
    assert!(!calls.iter().any(|s| s == "COMMIT"));

    // 全部成功才 COMMIT
    let driver = FakeDriver::new("sqlite");
    let report = block_on(import_sql_atomic(
        &driver,
        &params(),
        "CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (1);",
        &mut |_, _| {},
    ))
    .unwrap();
    assert_eq!(report.succeeded, 2);
    assert!(report.atomic && !report.rolled_back);
    assert_eq!(driver.calls().last().map(String::as_str), Some("COMMIT"));

    // 脚本自带事务控制语句拒绝执行（不发任何语句）
    let driver = FakeDriver::new("postgres");
    let err = block_on(import_sql_atomic(
        &driver,
        &params(),
        "BEGIN; INSERT INTO t VALUES (1); COMMIT;",
        &mut |_, _| {},
    ))
    .unwrap_err();
    assert!(err.to_string().contains("事务控制"), "{err}");
    assert!(driver.calls().is_empty());
}

#[test]
fn import_sql_atomic_non_transactional_stops_and_reports_not_atomic() {
    // DB-08：MySQL DDL 隐式提交，不冒充原子；但同样首错即停
    assert!(!restore_is_transactional("mysql"));
    assert!(restore_is_transactional("postgres"));
    assert!(restore_is_transactional("sqlite"));
    let mut driver = FakeDriver::new("mysql");
    driver.fail_contains = Some("BAD");
    let report = block_on(import_sql_atomic(
        &driver,
        &params(),
        "CREATE TABLE t (id INT);\nBAD;\nINSERT INTO t VALUES (1);",
        &mut |_, _| {},
    ))
    .unwrap();
    assert!(!report.atomic);
    assert!(!report.rolled_back);
    assert_eq!(report.succeeded, 1);
    assert_eq!(report.failed, 1);
    let calls = driver.calls();
    assert!(!calls.iter().any(|s| s == "BEGIN" || s == "ROLLBACK"), "{calls:?}");
    assert!(!calls.iter().any(|s| s.contains("INSERT INTO t")), "{calls:?}");

    // 原生脚本种类明确拒绝，不执行
    let driver = FakeDriver::new("mongo");
    assert!(block_on(import_sql_atomic(
        &driver,
        &params(),
        "db.a.insertOne({})",
        &mut |_, _| {}
    ))
    .is_err());
    assert!(driver.calls().is_empty());
}

#[test]
fn decode_import_encodings() {
    // UTF-8 / BOM
    assert_eq!(decode_import_bytes("中文".as_bytes(), None).unwrap(), "中文");
    let mut bom = vec![0xEF, 0xBB, 0xBF];
    bom.extend_from_slice("a,b".as_bytes());
    assert_eq!(decode_import_bytes(&bom, None).unwrap(), "a,b");
    // GBK 自动检测（中文 = D6D0 CEC4，非 UTF-8）
    let gbk = [0xD6, 0xD0, 0xCE, 0xC4];
    assert_eq!(decode_import_bytes(&gbk, None).unwrap(), "中文");
    assert_eq!(decode_import_bytes(&gbk, Some("gbk")).unwrap(), "中文");
    assert_eq!(decode_import_bytes(&gbk, Some("GB2312")).unwrap(), "中文");
    assert_eq!(decode_import_bytes(&gbk, Some("gb18030")).unwrap(), "中文");
    // Big5（中文 = A4A4 A4E5）
    assert_eq!(
        decode_import_bytes(&[0xA4, 0xA4, 0xA4, 0xE5], Some("big5")).unwrap(),
        "中文"
    );
    // Shift_JIS（あ = 82A0）
    assert_eq!(
        decode_import_bytes(&[0x82, 0xA0], Some("shift_jis")).unwrap(),
        "あ"
    );
    // UTF-16LE/BE 带 BOM 自动检测、显式标签剥 BOM
    let utf16le: Vec<u8> = [0xFF, 0xFE, 0x2D, 0x4E, 0x87, 0x65].into();
    assert_eq!(decode_import_bytes(&utf16le, None).unwrap(), "中文");
    assert_eq!(
        decode_import_bytes(&utf16le, Some("utf-16le")).unwrap(),
        "中文"
    );
    let utf16be: Vec<u8> = [0xFE, 0xFF, 0x4E, 0x2D, 0x65, 0x87].into();
    assert_eq!(decode_import_bytes(&utf16be, None).unwrap(), "中文");
    // ISO-8859-1 真逐字节（0xE9 = é），windows-1252 的 0x93/0x94 弯引号
    assert_eq!(
        decode_import_bytes(&[0x63, 0x61, 0x66, 0xE9], Some("iso-8859-1")).unwrap(),
        "café"
    );
    assert_eq!(
        decode_import_bytes(&[0x93, 0x94], Some("windows-1252")).unwrap(),
        "\u{201c}\u{201d}"
    );
    // 选错编码/未知编码明确报错，不塞替换字符
    assert!(decode_import_bytes(&[0xFF, 0xFF, 0xFF], Some("utf-8")).is_err());
    assert!(decode_import_bytes(b"abc", Some("koi8-unknown-xyz")).is_err());
    // 非 UTF-8 且 GBK 也解不了（孤立 0xFF）自动模式报错提示手选
    assert!(decode_import_bytes(&[0xFF, 0x41], None).is_err());
}

#[test]
fn parse_json_documents_shapes() {
    // 数组
    let docs = parse_json_documents(r#"[{"a":1},{"b":"x"}]"#).unwrap();
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0]["a"], json!(1));
    // NDJSON
    let docs = parse_json_documents("{\"a\":1}\n\n{\"a\":2}\n").unwrap();
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[1]["a"], json!(2));
    // 单对象（跨行美化）
    let docs = parse_json_documents("{\n  \"a\": 1\n}").unwrap();
    assert_eq!(docs.len(), 1);
    // Extended JSON 原样保留待驱动转换
    let docs =
        parse_json_documents(r#"[{"_id":{"$oid":"507f1f77bcf86cd799439011"}}]"#).unwrap();
    assert_eq!(docs[0]["_id"]["$oid"], json!("507f1f77bcf86cd799439011"));
    // 非对象元素/空/坏 JSON 报错
    assert!(parse_json_documents("[1,2]").is_err());
    assert!(parse_json_documents("[]").is_err());
    assert!(parse_json_documents("  ").is_err());
    assert!(parse_json_documents("{bad").is_err());
    assert!(parse_json_documents("{\"a\":1}\nnot-json").is_err());
}

#[test]
fn csv_to_documents_mapping() {
    let (docs, errors) =
        csv_to_documents("name,age,code\n中文,30,007\nbad-row\n乙,,NULL\n", true).unwrap();
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0].0, 2); // 行号含表头
    assert_eq!(docs[0].1, json!({"name": "中文", "age": 30, "code": "007"}));
    assert_eq!(docs[1].1, json!({"name": "乙", "age": null, "code": null}));
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].index, 3);
    // 无表头生成 field_N
    let (docs, errors) = csv_to_documents("1,甲\n2,乙\n", false).unwrap();
    assert!(errors.is_empty());
    assert_eq!(docs[0].1, json!({"field_1": 1, "field_2": "甲"}));
    // 表头重复/空内容报错
    assert!(csv_to_documents("a,a\n1,2", true).is_err());
    assert!(csv_to_documents("", true).is_err());
}

#[test]
fn sqlserver_index_and_fk_assembly() {
    let index = SqlServerIndex {
        name: "IX_users_name".into(),
        type_desc: "NONCLUSTERED".into(),
        is_unique: true,
        is_disabled: false,
        filter: Some("([age]>(0))".into()),
        columns: vec![("name".into(), false), ("age".into(), true)],
        included: vec!["email".into()],
    };
    assert_eq!(
        build_sqlserver_index(Some("dbo"), "users", &index).unwrap(),
        "CREATE UNIQUE NONCLUSTERED INDEX [IX_users_name] ON [dbo].[users] \
         ([name] ASC, [age] DESC) INCLUDE ([email]) WHERE ([age]>(0))"
    );
    // 列存储索引不拼（调用方注释标注）
    let columnstore = SqlServerIndex {
        type_desc: "CLUSTERED COLUMNSTORE".into(),
        ..index.clone()
    };
    assert!(build_sqlserver_index(Some("dbo"), "users", &columnstore).is_none());

    let fk = SqlServerForeignKey {
        name: "FK_orders_user".into(),
        columns: vec!["user_id".into()],
        ref_schema: "dbo".into(),
        ref_table: "users".into(),
        ref_columns: vec!["id".into()],
        on_delete: "CASCADE".into(),
        on_update: "SET_NULL".into(),
        is_disabled: true,
        is_not_trusted: false,
    };
    let sql = build_sqlserver_foreign_key(Some("dbo"), "orders", &fk);
    assert!(sql.contains(
        "ALTER TABLE [dbo].[orders] ADD CONSTRAINT [FK_orders_user] \
         FOREIGN KEY ([user_id]) REFERENCES [dbo].[users] ([id]) \
         ON DELETE CASCADE ON UPDATE SET NULL"
    ), "{sql}");
    assert!(sql.contains("NOCHECK CONSTRAINT [FK_orders_user]"), "{sql}");

    assert_eq!(
        build_sqlserver_unique_constraint(
            Some("dbo"),
            "users",
            "UQ_email",
            false,
            &["email".to_string()]
        ),
        "ALTER TABLE [dbo].[users] ADD CONSTRAINT [UQ_email] UNIQUE NONCLUSTERED ([email])"
    );
}

#[test]
fn ddl_identity_generated_assembly() {
    // PG identity + 生成列 + 自定义类型 schema 限定
    let mut id = ColumnDef::new("id", "bigint");
    id.nullable = false;
    id.identity_generation = Some("BY DEFAULT".into());
    let mut total = ColumnDef::new("total", "numeric");
    total.numeric_precision = Some(12);
    total.numeric_scale = Some(2);
    total.generated = Some("(price * qty)".into());
    let mut mood = ColumnDef::new("mood", "USER-DEFINED");
    mood.udt_name = Some("mood".into());
    mood.udt_schema = Some("app".into());
    let ddl = build_pg_create_table(Some("public"), "t", &[id, total, mood], &[]);
    assert!(ddl.contains("\"id\" bigint GENERATED BY DEFAULT AS IDENTITY NOT NULL"), "{ddl}");
    assert!(ddl.contains("\"total\" numeric(12,2) GENERATED ALWAYS AS ((price * qty)) STORED"), "{ddl}");
    assert!(ddl.contains("\"mood\" \"app\".\"mood\""), "{ddl}");

    // SQLServer IDENTITY + 计算列 + 命名默认约束
    let mut id = ColumnDef::new("id", "int");
    id.nullable = false;
    id.identity_seed = Some(100);
    id.identity_increment = Some(5);
    let mut full = ColumnDef::new("full_name", "nvarchar");
    full.generated = Some("([first]+' '+[last])".into());
    full.generated_persisted = true;
    let mut created = ColumnDef::new("created_at", "datetime2");
    created.default = Some("(sysdatetime())".into());
    created.default_constraint_name = Some("DF_users_created".into());
    let ddl = build_sqlserver_create_table(Some("dbo"), "users", &[id, full, created], &[]);
    assert!(ddl.contains("[id] int IDENTITY(100,5) NOT NULL"), "{ddl}");
    assert!(ddl.contains("[full_name] AS (([first]+' '+[last])) PERSISTED"), "{ddl}");
    assert!(ddl.contains("CONSTRAINT [DF_users_created] DEFAULT (sysdatetime())"), "{ddl}");
}

#[test]
fn export_ddl_postgres_with_extras() {
    let driver = FakeDriver::new("postgres");
    let mut answers = driver.answers.lock().unwrap();
    // 视图查询无结果
    answers.push_back(Ok(vec![QueryResult::new(vec!["definition".into()], vec![])]));
    // 列查询（id serial 风格默认值）
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["column_name".into()],
        vec![
            vec![json!("id"), json!("integer"), json!("int4"), Value::Null, json!(32), json!(0), json!("NO"), json!("nextval('users_id_seq'::regclass)"), json!("pg_catalog"), Value::Null, Value::Null],
            vec![json!("name"), json!("character varying"), json!("varchar"), json!(50), Value::Null, Value::Null, json!("YES"), Value::Null, json!("pg_catalog"), Value::Null, Value::Null],
        ],
    )]));
    // 主键
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["column_name".into()],
        vec![vec![json!("id")]],
    )]));
    // 序列
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["nspname".into()],
        vec![vec![json!("public"), json!("users_id_seq"), json!("id")]],
    )]));
    // 索引
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["pg_get_indexdef".into()],
        vec![vec![json!("CREATE INDEX idx_users_name ON public.users USING btree (name)")]],
    )]));
    // 唯一/检查约束
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["conname".into()],
        vec![vec![json!("uq_users_name"), json!("UNIQUE (name)")]],
    )]));
    // 外键（deferred）
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["conname".into()],
        vec![vec![json!("fk_users_org"), json!("FOREIGN KEY (org_id) REFERENCES public.orgs(id) ON DELETE CASCADE")]],
    )]));
    // 触发器函数
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["pg_get_functiondef".into()],
        vec![vec![json!("CREATE OR REPLACE FUNCTION public.touch() RETURNS trigger AS $body$ BEGIN RETURN NEW; END; $body$ LANGUAGE plpgsql")]],
    )]));
    // 触发器
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["pg_get_triggerdef".into()],
        vec![vec![json!("CREATE TRIGGER trg_touch BEFORE UPDATE ON public.users FOR EACH ROW EXECUTE FUNCTION public.touch()")]],
    )]));
    // 禁用触发器无
    answers.push_back(Ok(vec![QueryResult::new(vec!["?column?".into()], vec![])]));
    drop(answers);
    let mut buf: Vec<u8> = Vec::new();
    block_on(export_ddl(&driver, &params(), Some("public"), Some("users"), &mut buf))
        .unwrap();
    let text = String::from_utf8(buf).unwrap();
    // 序列在建表前、OWNED BY 在建表后
    let seq_pos = text.find("CREATE SEQUENCE IF NOT EXISTS \"public\".\"users_id_seq\"").unwrap();
    let create_pos = text.find("CREATE TABLE \"public\".\"users\"").unwrap();
    assert!(seq_pos < create_pos, "{text}");
    assert!(text.contains("ALTER SEQUENCE \"public\".\"users_id_seq\" OWNED BY \"public\".\"users\".\"id\""), "{text}");
    assert!(text.contains("CREATE INDEX idx_users_name"), "{text}");
    assert!(text.contains("ADD CONSTRAINT \"uq_users_name\" UNIQUE (name)"), "{text}");
    // 外键/触发器在 deferred 段（建表之后统一添加）
    let deferred_pos = text.find("-- 外键与触发器").unwrap();
    assert!(text.find("ADD CONSTRAINT \"fk_users_org\"").unwrap() > deferred_pos, "{text}");
    assert!(text.contains("CREATE OR REPLACE FUNCTION public.touch()"), "{text}");
    assert!(text.contains("CREATE TRIGGER trg_touch"), "{text}");
}

#[test]
fn export_ddl_sqlserver_with_extras() {
    let driver = FakeDriver::new("sql_server");
    let mut answers = driver.answers.lock().unwrap();
    answers.push_back(Ok(vec![QueryResult::new(vec!["VIEW_DEFINITION".into()], vec![])]));
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["COLUMN_NAME".into()],
        vec![
            vec![json!("id"), json!("int"), Value::Null, Value::Null, json!(10), json!(0), json!("NO"), Value::Null, Value::Null],
            vec![json!("org_id"), json!("int"), Value::Null, Value::Null, json!(10), json!(0), json!("YES"), Value::Null, Value::Null],
        ],
    )]));
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["COLUMN_NAME".into()],
        vec![vec![json!("id")]],
    )]));
    // IDENTITY
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["name".into()],
        vec![vec![json!("id"), json!(1), json!(1)]],
    )]));
    // 计算列无、默认约束无
    answers.push_back(Ok(vec![QueryResult::new(vec!["name".into()], vec![])]));
    answers.push_back(Ok(vec![QueryResult::new(vec!["name".into()], vec![])]));
    // 索引（含唯一约束一行）
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["name".into()],
        vec![
            vec![json!("IX_users_org"), json!("NONCLUSTERED"), json!(false), json!(false), Value::Null, json!("org_id"), json!(false), json!(false), json!(false)],
            vec![json!("UQ_users_id"), json!("NONCLUSTERED"), json!(true), json!(false), Value::Null, json!("id"), json!(false), json!(false), json!(true)],
        ],
    )]));
    // 检查约束
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["name".into()],
        vec![vec![json!("CK_users_org"), json!("([org_id]>(0))"), json!(false), json!(false)]],
    )]));
    // 外键
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["name".into()],
        vec![vec![json!("FK_users_org"), json!("org_id"), json!("dbo"), json!("orgs"), json!("id"), json!("CASCADE"), json!("NO_ACTION"), json!(false), json!(false)]],
    )]));
    // 触发器
    answers.push_back(Ok(vec![QueryResult::new(
        vec!["name".into()],
        vec![vec![json!("trg_users"), json!("CREATE TRIGGER dbo.trg_users ON dbo.users AFTER INSERT AS BEGIN SET NOCOUNT ON; END"), json!(false)]],
    )]));
    drop(answers);
    let mut buf: Vec<u8> = Vec::new();
    block_on(export_ddl(&driver, &params(), Some("dbo"), Some("users"), &mut buf)).unwrap();
    let text = String::from_utf8(buf).unwrap();
    assert!(text.contains("[id] int IDENTITY(1,1) NOT NULL"), "{text}");
    assert!(text.contains("CREATE NONCLUSTERED INDEX [IX_users_org] ON [dbo].[users] ([org_id] ASC)"), "{text}");
    assert!(text.contains("ADD CONSTRAINT [UQ_users_id] UNIQUE NONCLUSTERED ([id])"), "{text}");
    assert!(text.contains("ADD CONSTRAINT [CK_users_org] CHECK ([org_id]>(0))"), "{text}");
    let deferred_pos = text.find("-- 外键与触发器").unwrap();
    assert!(text.find("FK_users_org").unwrap() > deferred_pos, "{text}");
    assert!(text.contains("ON DELETE CASCADE"), "{text}");
    assert!(text.contains("CREATE TRIGGER dbo.trg_users"), "{text}");
}

#[test]
fn reports_serialize() {
    let report = ImportCsvReport {
        inserted: 2,
        failed: 1,
        errors: vec![CsvImportError {
            row: 3,
            error: "x".to_string(),
        }],
    };
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["inserted"], json!(2));
    assert_eq!(json["errors"][0]["row"], json!(3));

    let report = ImportSqlReport {
        total: 3,
        succeeded: 2,
        failed: 1,
        errors: vec![SqlImportError {
            index: 2,
            sql: "BAD".to_string(),
            error: "x".to_string(),
        }],
        ..Default::default()
    };
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["errors"][0]["index"], json!(2));
    assert_eq!(json["errors"][0]["sql"], json!("BAD"));
}
