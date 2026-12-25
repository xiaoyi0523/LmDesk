use super::*;
use super::tests_common::*;

#[test]
fn export_format_parse() {
    assert_eq!(ExportFormat::parse("csv").unwrap(), ExportFormat::Csv);
    assert_eq!(ExportFormat::parse(" JSON ").unwrap(), ExportFormat::Json);
    assert_eq!(ExportFormat::parse(".sql").unwrap(), ExportFormat::Sql);
    assert!(ExportFormat::parse("xlsx").is_err());
    assert_eq!(ExportFormat::Csv.as_str(), "csv");
    assert_eq!(
        "json".parse::<ExportFormat>().unwrap(),
        ExportFormat::Json
    );
}

#[test]
fn csv_parse_quotes_commas_newlines() {
    let records = parse_csv("a,b,c\r\n1,\"x,y\",\"line1\nline2\"\r\n2,\"say \"\"hi\"\"\",plain");
    assert_eq!(
        records,
        vec![
            vec!["a", "b", "c"],
            vec!["1", "x,y", "line1\nline2"],
            vec!["2", "say \"hi\"", "plain"],
        ]
    );
    // 引号标记保留
    let fields = parse_csv_records("\"123\",123,\"\"");
    assert!(fields[0][0].quoted);
    assert!(!fields[0][1].quoted);
    assert!(fields[0][2].quoted && fields[0][2].value.is_empty());
}

#[test]
fn csv_parse_bom_crlf_blank_lines() {
    assert_eq!(
        parse_csv("\u{feff}a,b\r\n1,2\r\n\r\n3,4\n"),
        vec![vec!["a", "b"], vec!["1", "2"], vec!["3", "4"]]
    );
    assert!(parse_csv("").is_empty());
    assert!(parse_csv("\n\n").is_empty());
    // 孤立 CR 作行分隔
    assert_eq!(parse_csv("a\rb"), vec![vec!["a"], vec!["b"]]);
    // 单列带引号空串是真实记录，不被当空行跳过
    assert_eq!(parse_csv("\"\"\n\"x\""), vec![vec![""], vec!["x"]]);
    // 逗号行是两列空字段
    assert_eq!(parse_csv(",\n"), vec![vec!["", ""]]);
}

#[test]
fn csv_write_escape_and_roundtrip() {
    assert_eq!(csv_escape_field("plain"), "plain");
    assert_eq!(csv_escape_field("a,b"), "\"a,b\"");
    assert_eq!(csv_escape_field("say \"hi\""), "\"say \"\"hi\"\"\"");
    assert_eq!(csv_escape_field("a\nb"), "\"a\nb\"");

    let columns = vec!["id".to_string(), "name".to_string(), "note".to_string()];
    let rows = vec![
        vec![json!(1), json!("中文,名字"), json!("多行\n备注\"引号\"")],
        vec![json!(2), json!("007"), Value::Null],
        vec![json!(3), json!(""), json!("NULL")],
        vec![json!(4), json!("true"), json!(1.5)],
        vec![json!(5), json!(true), json!({"k": "v"})],
    ];
    let mut buf: Vec<u8> = Vec::new();
    write_csv_header(&mut buf, &columns).unwrap();
    write_csv_rows(&mut buf, &rows).unwrap();
    let text = String::from_utf8(buf).unwrap();
    assert!(text.starts_with("id,name,note\r\n"), "{text}");

    // 往返：解析 + 推断后与原值一致（对象列变 JSON 字符串）
    let records = parse_csv_records(&text);
    assert_eq!(records.len(), 6);
    let restored: Vec<Vec<Value>> = records[1..]
        .iter()
        .map(|r| r.iter().map(infer_csv_field).collect())
        .collect();
    assert_eq!(restored[0], rows[0]);
    assert_eq!(restored[1], rows[1]); // 007 保持字符串、NULL 还原
    assert_eq!(restored[2], rows[2]); // 空串与 "NULL" 字符串不混
    assert_eq!(restored[3], rows[3]); // "true" 字符串与浮点
    assert_eq!(restored[4][1], json!(true));
    assert_eq!(restored[4][2], json!("{\"k\":\"v\"}"));
}

#[test]
fn infer_literal_rules() {
    assert_eq!(infer_literal(""), Value::Null);
    assert_eq!(infer_literal("NULL"), Value::Null);
    assert_eq!(infer_literal("null"), Value::Null);
    assert_eq!(infer_literal("true"), json!(true));
    assert_eq!(infer_literal("FALSE"), json!(false));
    assert_eq!(infer_literal("42"), json!(42));
    assert_eq!(infer_literal("-7"), json!(-7));
    assert_eq!(infer_literal("+7"), json!(7));
    assert_eq!(infer_literal("0"), json!(0));
    assert_eq!(infer_literal("1.5"), json!(1.5));
    assert_eq!(infer_literal("-0.25"), json!(-0.25));
    assert_eq!(infer_literal(".5"), json!(0.5));
    assert_eq!(infer_literal("1e3"), json!(1000.0));
    assert_eq!(infer_literal("18446744073709551615"), json!({"$lm_bigint": "18446744073709551615"})); // DB-05 超安全范围打标签
    // 前导零保持字符串
    assert_eq!(infer_literal("007"), json!("007"));
    assert_eq!(infer_literal("01.5"), json!("01.5"));
    assert_eq!(infer_literal("-007"), json!("-007"));
    // 非数字外观
    assert_eq!(infer_literal("NaN"), json!("NaN"));
    assert_eq!(infer_literal("inf"), json!("inf"));
    assert_eq!(infer_literal("1.2.3"), json!("1.2.3"));
    assert_eq!(infer_literal("12a"), json!("12a"));
    assert_eq!(infer_literal(" 42"), json!(" 42"));
    assert_eq!(infer_literal("2026-12-20"), json!("2026-12-20"));
    // 超范围整数保精度为字符串
    assert_eq!(
        infer_literal("99999999999999999999999"),
        json!("99999999999999999999999")
    );
    // 带引号一律字符串
    assert_eq!(
        infer_csv_field(&CsvField::new("42", true)),
        json!("42")
    );
    assert_eq!(infer_csv_field(&CsvField::new("", true)), json!(""));
}

#[test]
fn sql_literal_and_insert_per_kind() {
    // 标识符风格
    assert_eq!(ident_quote_style("mysql"), IdentQuote::Backtick);
    assert_eq!(ident_quote_style("doris"), IdentQuote::Backtick);
    assert_eq!(ident_quote_style("starrocks"), IdentQuote::Backtick);
    assert_eq!(ident_quote_style("sql_server"), IdentQuote::Bracket);
    assert_eq!(ident_quote_style("postgres"), IdentQuote::DoubleQuote);
    assert_eq!(ident_quote_style("clickhouse"), IdentQuote::DoubleQuote);
    assert_eq!(ident_quote_style("cassandra"), IdentQuote::DoubleQuote);

    let columns = vec!["id".to_string(), "name".to_string()];
    let rows = vec![
        vec![json!(1), json!("it's")],
        vec![json!(2), Value::Null],
    ];
    assert_eq!(
        build_insert("mysql", Some("app"), "users", &columns, &rows),
        "INSERT INTO `app`.`users` (`id`, `name`) VALUES (1, 'it''s'), (2, NULL);"
    );
    assert_eq!(
        build_insert("postgres", Some("public"), "users", &columns, &rows[..1]),
        "INSERT INTO \"public\".\"users\" (\"id\", \"name\") VALUES (1, 'it''s');"
    );
    assert_eq!(
        build_insert("sql_server", Some("dbo"), "users", &columns, &rows[..1]),
        "INSERT INTO [dbo].[users] ([id], [name]) VALUES (1, 'it''s');"
    );
    assert_eq!(build_insert("mysql", None, "t", &columns, &[]), "");

    // 值字面量：布尔/数字/对象/反斜杠
    assert_eq!(sql_value_literal("postgres", &json!(true)), "true");
    assert_eq!(sql_value_literal("sql_server", &json!(true)), "1");
    assert_eq!(sql_value_literal("sql_server", &json!(false)), "0");
    assert_eq!(sql_value_literal("mysql", &json!(1.5)), "1.5");
    assert_eq!(
        sql_value_literal("postgres", &json!({"a": 1})),
        "'{\"a\":1}'"
    );
    // MySQL 系反斜杠双写，PG 不动
    assert_eq!(sql_value_literal("mysql", &json!("a\\b")), "'a\\\\b'");
    assert_eq!(sql_value_literal("postgres", &json!("a\\b")), "'a\\b'");
    assert_eq!(sql_value_literal("clickhouse", &json!("a\\b")), "'a\\\\b'");
    // D06: 普通文本形似 base64: 永不改类型；带 $lm_blob 标记才解码
    assert_eq!(sql_value_literal("sqlite", &json!("base64:SGVsbG8=")), "'base64:SGVsbG8='");
    assert_eq!(sql_value_literal("sqlite", &crate::blob_value("AP8=")), "X'00FF'");
    assert_eq!(sql_value_literal("postgres", &crate::blob_value("AP8=")), "'\\x00FF'");
    assert_eq!(sql_value_literal("mysql", &crate::blob_value("")), "X''");
    assert_eq!(sql_value_literal("sqlite", &json!("base64:not!!")), "'base64:not!!'");
    // 列类型确认后打标记：二进制列展示串 -> 标记，文本列原样
    let tagged = crate::tag_binary_value("blob", json!("base64:AP8="));
    assert_eq!(sql_value_literal("sqlite", &tagged), "X'00FF'");
    let text = crate::tag_binary_value("text", json!("base64:AP8="));
    assert_eq!(sql_value_literal("sqlite", &text), "'base64:AP8='");
    // 无效标记内容不冒充二进制
    assert_eq!(crate::blob_base64(&json!({"$lm_blob": "not!!"})), None);
    // 标识符注入转义
    assert_eq!(
        build_insert("mysql", None, "t`x", &["a`b".to_string()], &[vec![json!(1)]]),
        "INSERT INTO `t``x` (`a``b`) VALUES (1);"
    );
}

#[test]
fn pg_ddl_assembly() {
    let mut id = ColumnDef::new("id", "integer");
    id.nullable = false;
    id.default = Some("nextval('users_id_seq'::regclass)".to_string());
    let mut name = ColumnDef::new("name", "character varying");
    name.char_max_length = Some(50);
    name.nullable = false;
    let mut price = ColumnDef::new("price", "numeric");
    price.numeric_precision = Some(10);
    price.numeric_scale = Some(2);
    let mut tags = ColumnDef::new("tags", "ARRAY");
    tags.udt_name = Some("_text".to_string());
    let mut payload = ColumnDef::new("payload", "USER-DEFINED");
    payload.udt_name = Some("jsonb".to_string());
    let created = ColumnDef::new("created_at", "timestamp without time zone");
    let ddl = build_pg_create_table(
        Some("public"),
        "users",
        &[id, name, price, tags, payload, created],
        &["id".to_string()],
    );
    assert!(ddl.starts_with("CREATE TABLE \"public\".\"users\" ("), "{ddl}");
    assert!(ddl.contains("\"id\" integer DEFAULT nextval('users_id_seq'::regclass) NOT NULL"), "{ddl}");
    assert!(ddl.contains("\"name\" varchar(50) NOT NULL"), "{ddl}");
    assert!(ddl.contains("\"price\" numeric(10,2)"), "{ddl}");
    assert!(ddl.contains("\"tags\" text[]"), "{ddl}");
    assert!(ddl.contains("\"payload\" jsonb"), "{ddl}");
    assert!(ddl.contains("\"created_at\" timestamp without time zone"), "{ddl}");
    assert!(ddl.contains("PRIMARY KEY (\"id\")"), "{ddl}");
}

#[test]
fn sqlserver_ddl_assembly() {
    let mut id = ColumnDef::new("id", "int");
    id.nullable = false;
    let mut name = ColumnDef::new("name", "nvarchar");
    name.char_max_length = Some(100);
    let mut bio = ColumnDef::new("bio", "nvarchar");
    bio.char_max_length = Some(-1);
    let mut amount = ColumnDef::new("amount", "decimal");
    amount.numeric_precision = Some(18);
    amount.numeric_scale = Some(4);
    amount.default = Some("((0))".to_string());
    let mut created = ColumnDef::new("created_at", "datetime2");
    created.datetime_precision = Some(7);
    let ddl = build_sqlserver_create_table(
        Some("dbo"),
        "users",
        &[id, name, bio, amount, created],
        &["id".to_string()],
    );
    assert!(ddl.starts_with("CREATE TABLE [dbo].[users] ("), "{ddl}");
    assert!(ddl.contains("[name] nvarchar(100)"), "{ddl}");
    assert!(ddl.contains("[bio] nvarchar(max)"), "{ddl}");
    assert!(ddl.contains("[amount] decimal(18,4) DEFAULT ((0))"), "{ddl}");
    assert!(ddl.contains("[created_at] datetime2(7)"), "{ddl}");
    assert!(ddl.contains("PRIMARY KEY ([id])"), "{ddl}");
}

#[test]
fn cassandra_ddl_assembly() {
    let columns = vec![
        CassandraColumn { name: "tenant".into(), kind: "partition_key".into(), position: 0, data_type: "text".into() },
        CassandraColumn { name: "bucket".into(), kind: "partition_key".into(), position: 1, data_type: "int".into() },
        CassandraColumn { name: "ts".into(), kind: "clustering".into(), position: 0, data_type: "timestamp".into() },
        CassandraColumn { name: "val".into(), kind: "regular".into(), position: -1, data_type: "double".into() },
    ];
    let ddl = build_cassandra_create_table(Some("ks"), "events", &columns);
    assert!(ddl.contains("PRIMARY KEY ((\"tenant\", \"bucket\"), \"ts\")"), "{ddl}");
    assert!(ddl.contains("\"val\" double"), "{ddl}");
}

#[test]
fn collect_tables_from_tree() {
    // PG 形状：schema -> table/view -> column
    let tree = vec![
        TreeNode::new("public", "schema").with_children(vec![
            TreeNode::new("users", "table")
                .with_children(vec![TreeNode::new("id", "column")]),
            TreeNode::new("v_users", "view"),
        ]),
        TreeNode::new("audit", "schema")
            .with_children(vec![TreeNode::new("logs", "table")]),
    ];
    assert_eq!(
        collect_tables(&tree, None, "postgres"),
        vec![
            (Some("public".to_string()), "users".to_string()),
            (Some("audit".to_string()), "logs".to_string()),
        ]
    );
    assert_eq!(
        collect_tables(&tree, Some("audit"), "postgres"),
        vec![(Some("audit".to_string()), "logs".to_string())]
    );
    assert!(collect_tables(&tree, Some("nope"), "postgres").is_empty());

    // SQLServer 形状：database -> schema -> table，有效 schema 取父级
    let tree = vec![TreeNode::new("appdb", "database").with_children(vec![
        TreeNode::new("dbo", "schema")
            .with_children(vec![TreeNode::new("users", "table")]),
    ])];
    assert_eq!(
        collect_tables(&tree, Some("appdb"), "sql_server"),
        vec![(Some("dbo".to_string()), "users".to_string())]
    );

    // SQLite 形状：文件名 -> table，有效 schema 为 None
    let tree = vec![TreeNode::new("app.db", "database")
        .with_children(vec![TreeNode::new("users", "table")])];
    assert_eq!(
        collect_tables(&tree, Some("app.db"), "sqlite"),
        vec![(None, "users".to_string())]
    );
}
