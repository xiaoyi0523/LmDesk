//! 传输补充分支测试：格式/编码/CSV/导出写入器/DDL 拼装与拉取/
//! 导入错误路径/NoSQL DDL 与文档导入。

use super::tests_common::*;
use super::*;
use std::io::Write;
use std::str::FromStr;

struct FailWriter {
    remaining: usize,
}
impl Write for FailWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::Other, "disk full"));
        }
        let n = buf.len().min(self.remaining);
        self.remaining -= n;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn answer(driver: &FakeDriver, rows: Vec<Vec<Value>>) {
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::new(
        vec!["c".into()],
        rows,
    )]));
}
fn fail_answer(driver: &FakeDriver) {
    driver
        .answers
        .lock()
        .unwrap()
        .push_back(Err(DbError::Query("boom".into())));
}

// ---------------------------------------------------------------- format

#[test]
fn export_format_and_decode_matrix() {
    assert_eq!(ExportFormat::parse(" .CSV ").unwrap(), ExportFormat::Csv);
    assert_eq!(ExportFormat::parse("json").unwrap(), ExportFormat::Json);
    assert_eq!(ExportFormat::parse("SQL").unwrap(), ExportFormat::Sql);
    assert!(ExportFormat::parse("xml").is_err());
    assert!(ExportFormat::parse("").is_err());
    assert_eq!(ExportFormat::Csv.as_str(), "csv");
    assert_eq!(ExportFormat::Json.to_string(), "json");
    assert_eq!(ExportFormat::from_str("sql").unwrap(), ExportFormat::Sql);
    assert!(ExportFormat::from_str("yaml").is_err());
    for enc in IMPORT_ENCODINGS {
        let _ = decode_import_bytes(b"hello", Some(enc));
    }
    // auto: BOM 变体
    assert_eq!(decode_import_bytes(&[0xEF, 0xBB, 0xBF, b'a'], None).unwrap(), "a");
    assert!(decode_import_bytes(&[0xEF, 0xBB, 0xBF, 0xFF], None).is_err());
    let utf16le: Vec<u8> = [0xFF, 0xFE].into_iter().chain("hi".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
    assert_eq!(decode_import_bytes(&utf16le, None).unwrap(), "hi");
    let utf16be: Vec<u8> = [0xFE, 0xFF].into_iter().chain("hi".encode_utf16().flat_map(|u| u.to_be_bytes())).collect();
    assert_eq!(decode_import_bytes(&utf16be, None).unwrap(), "hi");
    assert_eq!(decode_import_bytes("中文".as_bytes(), Some("AUTO")).unwrap(), "中文");
    assert_eq!(decode_import_bytes(b"hi", Some("")).unwrap(), "hi");
    // GBK 兜底
    let gbk = encoding_rs::GBK.encode("中文").0.into_owned();
    assert_eq!(decode_import_bytes(&gbk, None).unwrap(), "中文");
    // 不可解码
    assert!(decode_import_bytes(&[0x81, 0x20, 0x81], None).is_err());
    // 显式编码
    assert_eq!(decode_import_bytes(&[0xE9], Some("iso-8859-1")).unwrap(), "é");
    assert_eq!(decode_import_bytes(&[0xE9], Some("latin1")).unwrap(), "é");
    assert!(decode_import_bytes(b"hi", Some("not-real-encoding")).is_err());
    assert!(decode_import_bytes(&[0xFF, 0xFE, 0x00], Some("utf-8")).is_err());
    assert_eq!(decode_import_bytes(&utf16le, Some("utf-16le")).unwrap(), "hi");
    assert_eq!(decode_import_bytes(&utf16be, Some("utf-16be")).unwrap(), "hi");
    assert_eq!(
        decode_import_bytes(&[0xEF, 0xBB, 0xBF, b'x'], Some("utf-8")).unwrap(),
        "x"
    );
    let big5 = encoding_rs::BIG5.encode("中文").0.into_owned();
    assert_eq!(decode_import_bytes(&big5, Some("big5")).unwrap(), "中文");
}

// ---------------------------------------------------------------- csv

#[test]
fn csv_parse_write_infer_edges() {
    // 引号/换行/CR/未闭合/字段中引号/尾逗号
    let recs = parse_csv_records("a,\"b\nc\",d\r\n1,2,3\r4,5,");
    assert_eq!(recs.len(), 3);
    assert!(recs[0][1].quoted);
    assert_eq!(parse_csv("\"unclosed"), vec![vec!["unclosed".to_string()]]);
    assert_eq!(parse_csv("a\"b,c"), vec![vec!["a\"b".to_string(), "c".to_string()]]);
    assert_eq!(parse_csv("\u{feff}a,b\n\n1,2\n"), vec![
        vec!["a".to_string(), "b".to_string()],
        vec!["1".to_string(), "2".to_string()],
    ]);
    assert_eq!(parse_csv("\"\""), vec![vec!["".to_string()]]);
    assert!(parse_csv("").is_empty());
    // escape/quote/looks_like_literal
    assert_eq!(csv_escape_field("plain"), "plain");
    assert!(csv_escape_field("a,b").starts_with('"'));
    assert!(csv_escape_field("a\"b").contains("\"\""));
    assert_eq!(csv_quote_field("x"), "\"x\"");
    for lit in ["NULL", "true", "false", "123", "1.5", "", "-3"] {
        assert!(looks_like_literal(lit), "{lit:?}");
    }
    assert!(!looks_like_literal("hello"));
    // value_to_csv_field
    assert_eq!(value_to_csv_field(&Value::Null), "NULL");
    assert_eq!(value_to_csv_field(&json!(true)), "true");
    assert_eq!(value_to_csv_field(&json!(42)), "42");
    assert!(value_to_csv_field(&json!("123")).starts_with('"'));
    assert!(value_to_csv_field(&json!(" padded ")).starts_with('"') || value_to_csv_field(&json!(" padded ")) == " padded ");
    assert!(!value_to_csv_field(&json!({"a": 1})).is_empty());
    assert!(!value_to_csv_field(&json!([1])).is_empty());
    // 写失败
    let mut w = FailWriter { remaining: 0 };
    assert!(write_csv_header(&mut w, &["a".into()]).is_err());
    let mut w = FailWriter { remaining: 0 };
    assert!(write_csv_rows(&mut w, &[vec![json!(1)]]).is_err());
    let mut buf = Vec::new();
    write_csv_header(&mut buf, &["a".into(), "b".into()]).unwrap();
    write_csv_rows(&mut buf, &[vec![json!(1), json!("x,y")]]).unwrap();
    assert!(String::from_utf8(buf).unwrap().contains("\"x,y\""));
    // infer
    assert_eq!(infer_literal("NULL"), Value::Null);
    assert_eq!(infer_literal(""), Value::Null);
    assert_eq!(infer_literal("true"), json!(true));
    assert_eq!(infer_literal("FALSE"), json!(false));
    assert_eq!(infer_literal("42"), json!(42));
    assert_eq!(infer_literal("-7"), json!(-7));
    assert_eq!(infer_literal("+7"), json!(7));
    assert_eq!(infer_literal("007"), json!("007"));
    assert_eq!(infer_literal("1.5"), json!(1.5));
    assert_eq!(infer_literal("1e3"), json!(1000.0));
    assert_eq!(infer_literal("NaN"), json!("NaN"));
    assert_eq!(infer_literal("inf"), json!("inf"));
    assert_eq!(infer_literal("99999999999999999999999"), json!("99999999999999999999999"));
    assert_eq!(infer_csv_field(&CsvField::new("123", true)), json!("123"));
    assert_eq!(infer_csv_field(&CsvField::new("123", false)), json!(123));
    assert!(parse_integer_literal("0").is_some());
    assert!(parse_integer_literal("01").is_none());
    assert!(parse_integer_literal("abc").is_none());
    assert!(parse_float_literal("1.5").is_some());
    assert!(parse_float_literal("abc").is_none());
}

// ---------------------------------------------------------------- export

#[test]
fn sql_literal_and_insert_edges() {
    assert_eq!(ident_quote_style("mysql"), IdentQuote::Backtick);
    assert_eq!(ident_quote_style("clickhouse"), IdentQuote::DoubleQuote);
    assert_eq!(ident_quote_style("cassandra"), IdentQuote::DoubleQuote);
    assert_eq!(ident_quote_style("sql_server"), IdentQuote::Bracket);
    assert_eq!(ident_quote_style("oracle"), IdentQuote::DoubleQuote);
    assert_eq!(sql_value_literal("sql_server", &json!(true)), "1");
    assert_eq!(sql_value_literal("sql_server", &json!(false)), "0");
    assert_eq!(sql_value_literal("mysql", &json!(true)), "true");
    assert_eq!(sql_value_literal("mysql", &Value::Null), "NULL");
    assert_eq!(sql_value_literal("mysql", &json!(1.5)), "1.5");
    assert!(sql_value_literal("mysql", &json!("a\\b'c")).contains("\\\\"));
    assert!(sql_value_literal("postgres", &json!({"a": 1})).contains("a"));
    // base64 blob 还原各方言
    assert!(sql_value_literal("postgres", &json!("base64:aGk=")).contains("\\x"));
    assert!(sql_value_literal("sql_server", &json!("base64:aGk=")).starts_with("0x"));
    assert!(sql_value_literal("mysql", &json!("base64:aGk=")).starts_with("X'"));
    assert!(sql_value_literal("mysql", &json!("base64:")).starts_with("X'"));
    assert!(sql_value_literal("mysql", &json!("base64:aGk")).starts_with("'")); // 长度非法当普通串
    assert!(sql_value_literal("mysql", &json!("base64:####")).starts_with("'"));
    assert!(sql_value_literal("mysql", &json!("base64:YQ==YQ==")).starts_with("X'") || sql_value_literal("mysql", &json!("base64:YQ==YQ==")).starts_with("'"));
    assert!(sql_value_literal("mysql", &json!("base64:Y====")).starts_with("'"));
    assert!(sql_value_literal("mysql", &json!("base64: YQ== ")).starts_with("X'"));
    // build_insert
    assert_eq!(build_insert("mysql", None, "t", &["a".into()], &[]), "");
    let sql = build_insert("mysql", Some("db"), "t", &[], &[vec![json!(1), json!("x")]]);
    assert!(sql.contains("VALUES (1, 'x')"), "{sql}");
    let sql = build_insert("postgres", Some("public"), "t", &["a".into(), "b".into()], &[vec![json!(1)]]);
    assert!(sql.contains("NULL"), "{sql}");
}

#[test]
fn export_writer_formats_and_failures() {
    for format in [ExportFormat::Csv, ExportFormat::Json, ExportFormat::Sql] {
        let mut buf = Vec::new();
        {
            let mut sink = ExportWriter::new(&mut buf, format, "mysql", Some("db"), "t");
            sink.begin(vec!["id".into(), "name".into()]).unwrap();
            sink.write_rows(&[vec![json!(1), json!("a")], vec![json!(2)]]).unwrap();
            sink.finish().unwrap();
        }
        assert!(!buf.is_empty(), "{format:?}");
    }
    // JSON 空
    let mut buf = Vec::new();
    {
        let mut sink = ExportWriter::new(&mut buf, ExportFormat::Json, "mysql", None, "t");
        sink.begin(vec!["id".into()]).unwrap();
        sink.finish().unwrap();
    }
    assert_eq!(String::from_utf8(buf).unwrap().trim(), "[]");
    // SQL 分批 >=100
    let rows: Vec<Vec<Value>> = (0..250).map(|i| vec![json!(i)]).collect();
    let mut buf = Vec::new();
    {
        let mut sink = ExportWriter::new(&mut buf, ExportFormat::Sql, "mysql", None, "t");
        sink.begin(vec!["id".into()]).unwrap();
        sink.write_rows(&rows).unwrap();
        sink.finish().unwrap();
    }
    assert_eq!(String::from_utf8(buf).unwrap().matches("INSERT").count(), 3);
    // 写失败各阶段
    for format in [ExportFormat::Csv, ExportFormat::Json, ExportFormat::Sql] {
        let mut w = FailWriter { remaining: 0 };
        let mut sink = ExportWriter::new(&mut w, format, "mysql", None, "t");
        let _ = sink.begin(vec!["id".into()]);
        let _ = sink.write_rows(&[vec![json!(1)]]);
        let _ = sink.finish();
    }
    // write_insert 空行
    let mut buf = Vec::new();
    {
        let mut sink = ExportWriter::new(&mut buf, ExportFormat::Sql, "mysql", None, "t");
        sink.begin(vec!["id".into()]).unwrap();
        sink.write_insert(&[]).unwrap();
        sink.finish().unwrap();
    }
    assert!(buf.is_empty());
}

#[test]
fn export_table_query_pagination_edges() {
    // 空表
    let driver = FakeDriver::new("mysql");
    let mut buf = Vec::new();
    let n = block_on(export_table(&driver, &params(), None, "t", ExportFormat::Csv, &mut buf)).unwrap();
    assert_eq!(n, 0);
    // 多页（1000+1 行）
    let mut driver = FakeDriver::new("mysql");
    driver.columns = vec!["id".into()];
    driver.rows = (0..1001).map(|i| vec![json!(i)]).collect();
    let mut buf = Vec::new();
    let n = block_on(export_table(&driver, &params(), None, "t", ExportFormat::Json, &mut buf)).unwrap();
    assert_eq!(n, 1001);
    // export_query 无列结果骨架
    for format in [ExportFormat::Csv, ExportFormat::Json, ExportFormat::Sql] {
        let driver = FakeDriver::new("mysql");
        driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::affected(3)]));
        let mut buf = Vec::new();
        let n = block_on(export_query(&driver, &params(), "UPDATE t SET a=1", format, &mut buf)).unwrap();
        assert_eq!(n, 0);
    }
    // export_query 执行失败
    let driver = FakeDriver::new("mysql");
    fail_answer(&driver);
    let mut buf = Vec::new();
    assert!(block_on(export_query(&driver, &params(), "SELECT", ExportFormat::Csv, &mut buf)).is_err());
    // export_table 写失败
    let mut driver = FakeDriver::new("mysql");
    driver.columns = vec!["id".into()];
    driver.rows = vec![vec![json!(1)]];
    let mut w = FailWriter { remaining: 0 };
    assert!(block_on(export_table(&driver, &params(), None, "t", ExportFormat::Csv, &mut w)).is_err());
}

// ---------------------------------------------------------------- DDL build

fn cdef(name: &str, ty: &str) -> ColumnDef {
    ColumnDef::new(name, ty)
}

#[test]
fn ddl_build_type_matrix() {
    // pg_type
    for ty in [
        "integer", "bigint", "smallint", "boolean", "text", "date", "timestamp without time zone",
        "timestamp with time zone", "jsonb", "uuid", "bytea", "real", "double precision",
        "interval", "inet", "USER-DEFINED", "ARRAY",
    ] {
        assert!(!pg_type(&cdef("c", ty)).is_empty(), "{ty}");
    }
    let mut c = cdef("c", "character varying");
    c.char_max_length = Some(99);
    assert!(pg_type(&c).contains("99"));
    let mut c = cdef("c", "numeric");
    c.numeric_precision = Some(10);
    c.numeric_scale = Some(2);
    assert!(pg_type(&c).contains("10"));
    let mut c = cdef("c", "bit");
    c.char_max_length = Some(4);
    assert!(!pg_type(&c).is_empty());
    let mut c = cdef("c", "ARRAY");
    c.udt_name = Some("_int4".into());
    assert!(!pg_type(&c).is_empty());
    let mut c = cdef("c", "USER-DEFINED");
    c.udt_name = Some("my_type".into());
    assert!(pg_type(&c).contains("my_type"));
    assert!(!pg_udt_name(&cdef("c", "x"), "pg_catalog").is_empty() || pg_udt_name(&cdef("c", "x"), "").is_empty());
    let _ = pg_udt_name(&cdef("c", "x"), "custom_schema");
    // sqlserver_type
    for ty in ["int", "bigint", "bit", "nvarchar", "varchar", "char", "varbinary", "binary",
               "decimal", "numeric", "datetime2", "datetimeoffset", "time", "float", "uniqueidentifier", "xml"] {
        let mut c = cdef("c", ty);
        c.char_max_length = Some(50);
        c.numeric_precision = Some(18);
        c.numeric_scale = Some(4);
        assert!(!sqlserver_type(&c).is_empty(), "{ty}");
    }
    let mut c = cdef("c", "nvarchar");
    c.char_max_length = Some(-1);
    assert!(sqlserver_type(&c).contains("max"));
    let mut c = cdef("c", "varchar");
    c.char_max_length = Some(-1);
    assert!(sqlserver_type(&c).contains("max"));
}

#[test]
fn ddl_build_create_index_fk_unique_cassandra() {
    // PG 建表：identity/generated/default/not null/PK
    let mut id = cdef("id", "integer");
    id.identity_generation = Some("BY DEFAULT".into());
    let mut gen = cdef("total", "integer");
    gen.generated = Some("a + b".into());
    let mut name = cdef("name", "character varying");
    name.char_max_length = Some(9);
    name.nullable = false;
    name.default = Some("'x'".into());
    let sql = build_pg_create_table(Some("public"), "t", &[id, gen, name], &["id".into()]);
    assert!(sql.contains("CREATE TABLE"), "{sql}");
    let sql = build_pg_create_table(None, "t", &[cdef("a", "integer")], &[]);
    assert!(!sql.contains("PRIMARY KEY"));
    // SQLServer 建表
    let mut id = cdef("id", "int");
    id.identity_seed = Some(1); id.identity_increment = Some(1);
    let mut comp = cdef("total", "int");
    comp.generated = Some("a + b".into());
    comp.generated_persisted = true;
    let mut comp2 = cdef("x", "int");
    comp2.generated = Some("a".into());
    let mut name = cdef("name", "nvarchar");
    name.char_max_length = Some(50);
    name.nullable = false;
    name.default = Some("'x'".into());
    name.default_constraint_name = Some("DF_t_name".into());
    let sql = build_sqlserver_create_table(Some("dbo"), "t", &[id, comp, comp2, name], &["id".into()]);
    assert!(sql.contains("CREATE TABLE"), "{sql}");
    // index
    let idx = |type_desc: &str, unique: bool, disabled: bool| SqlServerIndex {
        name: "idx1".into(),
        type_desc: type_desc.into(),
        is_unique: unique,
        is_disabled: disabled,
        filter: Some("a > 0".into()),
        columns: vec![("a".into(), true), ("b".into(), false)],
        included: vec!["c".into()],
    };
    assert!(build_sqlserver_index(Some("dbo"), "t", &idx("CLUSTERED", true, false)).is_some());
    assert!(build_sqlserver_index(Some("dbo"), "t", &idx("NONCLUSTERED", false, true)).is_some());
    assert!(build_sqlserver_index(Some("dbo"), "t", &idx("COLUMNSTORE", false, false)).is_none());
    let mut empty_idx = idx("NONCLUSTERED", false, false);
    empty_idx.columns = vec![];
    assert!(build_sqlserver_index(Some("dbo"), "t", &empty_idx).is_none());
    // referential action
    for desc in ["CASCADE", "SET_NULL", "SET_DEFAULT", "NO_ACTION", "RESTRICT", "bogus"] {
        let _ = sqlserver_referential_action(desc);
    }
    // FK / unique
    let fk = SqlServerForeignKey {
        name: "fk1".into(),
        columns: vec!["uid".into()],
        ref_schema: "dbo".into(),
        ref_table: "users".into(),
        ref_columns: vec!["id".into()],
        on_delete: "CASCADE".into(),
        on_update: "SET_NULL".into(),
        is_disabled: true,
        is_not_trusted: true,
    };
    assert!(build_sqlserver_foreign_key(Some("dbo"), "orders", &fk).contains("FOREIGN KEY"));
    let fk2 = SqlServerForeignKey { is_disabled: false, is_not_trusted: false, ..fk.clone() };
    assert!(!build_sqlserver_foreign_key(None, "orders", &fk2).is_empty());
    assert!(!build_sqlserver_unique_constraint(Some("dbo"), "t", "uq1", true, &["a".into()]).is_empty());
    assert!(!build_sqlserver_unique_constraint(Some("dbo"), "t", "uq1", false, &["a".into()]).is_empty());
    // Cassandra 建表
    let cols = vec![
        CassandraColumn { name: "pk1".into(), kind: "partition_key".into(), position: 1, data_type: "text".into() },
        CassandraColumn { name: "pk2".into(), kind: "partition_key".into(), position: 0, data_type: "int".into() },
        CassandraColumn { name: "ck".into(), kind: "clustering".into(), position: 0, data_type: "timestamp".into() },
        CassandraColumn { name: "v".into(), kind: "regular".into(), position: 0, data_type: "text".into() },
        CassandraColumn { name: "s".into(), kind: "static".into(), position: 0, data_type: "int".into() },
    ];
    let sql = build_cassandra_create_table(Some("ks"), "t", &cols);
    assert!(sql.contains("PRIMARY KEY"), "{sql}");
    let sql = build_cassandra_create_table(None, "t", &[CassandraColumn {
        name: "v".into(), kind: "regular".into(), position: 0, data_type: "text".into(),
    }]);
    assert!(sql.contains("CREATE TABLE"));
}

#[test]
fn collect_tables_tree_filter_dedup() {
    let mut db = TreeNode::new("app", "database");
    let mut schema = TreeNode::new("public", "schema");
    schema.children = vec![
        TreeNode::new("users", "table"),
        TreeNode::new("users", "table"),
        TreeNode::new("v1", "view"),
        TreeNode::new("idx", "index"),
    ];
    db.children = vec![schema, TreeNode::new("loose", "table")];
    let tree = vec![db];
    let all = collect_tables(&tree, None, "mysql");
    assert!(all.iter().any(|(_, t)| t == "users"));
    assert_eq!(all.iter().filter(|(_, t)| t == "users").count(), 1);
    let filtered = collect_tables(&tree, Some("public"), "mysql");
    assert!(!filtered.is_empty());
    assert!(collect_tables(&tree, Some("nope"), "mysql").is_empty());
    assert!(collect_tables(&[], None, "mysql").is_empty());
}

// ---------------------------------------------------------------- DDL fetch helpers

#[test]
fn ddl_fetch_helpers_matrix() {
    for kind in ["mysql", "postgres", "sqlite", "duckdb", "sql_server", "clickhouse",
                 "doris", "starrocks", "tdengine", "cassandra", "mongo", "elasticsearch", "redis"] {
        assert!(ensure_ddl_supported(kind).is_ok(), "{kind}");
    }
    assert!(ensure_ddl_supported("oracle").is_err());
    assert_eq!(cell_string(&json!("x")).as_deref(), Some("x"));
    assert_eq!(cell_string(&json!(42)).as_deref(), Some("42"));
    assert_eq!(cell_string(&Value::Null), None);
    assert_eq!(cell_i64(&json!(5)), Some(5));
    assert_eq!(cell_i64(&json!("6")), Some(6));
    assert_eq!(cell_i64(&json!(true)), None);
    assert!(cell_bool(&json!(true)));
    assert!(cell_bool(&json!(1)));
    assert!(cell_bool(&json!("1")));
    assert!(!cell_bool(&json!(0)));
    // extract_create_sql
    let r = QueryResult::new(vec!["Table".into(), "Create Table".into()],
        vec![vec![json!("t"), json!("CREATE TABLE t (a int)")]]);
    assert!(extract_create_sql(&r).unwrap().contains("CREATE TABLE"));
    let r = QueryResult::new(vec!["x".into()], vec![vec![json!("CREATE VIEW v AS SELECT 1")]]);
    assert!(extract_create_sql(&r).is_some());
    let r = QueryResult::new(vec!["x".into()], vec![vec![json!("")]]);
    assert!(extract_create_sql(&r).is_none());
    let r = QueryResult::new(vec!["x".into()], vec![]);
    assert!(extract_create_sql(&r).is_none());
    let r = QueryResult::new(vec!["x".into()], vec![vec![json!(42)]]);
    assert_eq!(extract_create_sql(&r).as_deref(), Some("42"));
    // default_schema
    let p = params();
    for kind in ["mysql", "postgres", "sqlite", "sql_server", "clickhouse", "cassandra", "mongo"] {
        let _ = default_schema(kind, None, &p);
        let _ = default_schema(kind, Some("given"), &p);
    }
    // information_schema SQL
    assert!(!information_schema_columns_sql("postgres", "public", "t").is_empty());
    assert!(!information_schema_columns_sql("sql_server", "dbo", "t").is_empty());
    assert!(!information_schema_pk_sql("postgres", "public", "t").is_empty());
    assert!(!information_schema_pk_sql("sql_server", "dbo", "t").is_empty());
    // first_column_strings
    let r = QueryResult::new(vec!["x".into()],
        vec![vec![json!(" a; ")], vec![json!("")], vec![json!(null)], vec![json!("b")]]);
    assert_eq!(first_column_strings(&r), vec!["a", "b"]);
}

#[test]
fn ddl_fetch_parse_column_defs_and_sqlserver_parts() {
    // PG 列定义行：name,type,udt,len,prec,scale,nullable,default,identity,generated
    let r = QueryResult::new(vec!["c".into()], vec![
        vec![json!("id"), json!("integer"), json!("int4"), json!(null), json!(32), json!(0), json!("NO"), json!(null), json!("YES"), json!(null)],
        vec![json!("name"), json!("character varying"), json!("varchar"), json!(99), json!(null), json!(null), json!("YES"), json!("'x'"), json!("NO"), json!(null)],
        vec![json!(""), json!("text"), json!("text"), json!(null), json!(null), json!(null), json!("YES"), json!(null), json!("NO"), json!(null)],
    ]);
    let defs = parse_column_defs("postgres", &r);
    assert_eq!(defs.len(), 3);
    let r = QueryResult::new(vec!["c".into()], vec![
        vec![json!("id"), json!("int"), json!(null), json!(null), json!(10), json!(0), json!(0), json!(null), json!(1), json!(null)],
    ]);
    let defs = parse_column_defs("sql_server", &r);
    assert_eq!(defs.len(), 1);
    // parse_sqlserver_indexes / foreign_keys 空与畸形行
    let empty = QueryResult::new(vec!["c".into()], vec![]);
    assert!(parse_sqlserver_indexes(&empty).0.is_empty());
    assert!(parse_sqlserver_foreign_keys(&empty).is_empty());
    let r = QueryResult::new(vec!["c".into()], vec![vec![json!(null)], vec![json!("x")]]);
    let _ = parse_sqlserver_indexes(&r);
    let _ = parse_sqlserver_foreign_keys(&r);
}

// ---------------------------------------------------------------- import

#[test]
fn import_csv_and_sql_error_paths() {
    // 未知种类
    let driver = FakeDriver::new("oracle");
    assert!(block_on(import_csv(&driver, &params(), None, "t", "a\n1", true)).is_err());
    assert!(ensure_import_supported("mysql").is_ok());
    assert!(ensure_import_supported("oracle").is_err());
    // 空内容/空表头/重复表头
    let driver = FakeDriver::new("mysql");
    assert!(block_on(import_csv(&driver, &params(), None, "t", "", true)).is_err());
    assert!(block_on(import_csv(&driver, &params(), None, "t", "a,,b\n1,2,3", true)).is_err());
    assert!(block_on(import_csv(&driver, &params(), None, "t", "a,a\n1,2", true)).is_err());
    // 字段数不一致 + 错误上限
    let mut content = String::from("a,b\n");
    for _ in 0..60 {
        content.push_str("1\n");
    }
    let report = block_on(import_csv(&driver, &params(), None, "t", &content, true)).unwrap();
    assert_eq!(report.failed, 60);
    assert_eq!(report.errors.len(), 50);
    // 无表头且取不到列名
    let driver = FakeDriver::new("mysql");
    assert!(block_on(import_csv(&driver, &params(), None, "t", "1,2", false)).is_err());
    // 整批失败逐行降级：一行成功一行失败
    let mut driver = FakeDriver::new("mysql");
    driver.fail_batch_insert = true;
    driver.fail_contains = Some("bad");
    let report = block_on(import_csv(&driver, &params(), None, "t", "name\ngood\nbad", true)).unwrap();
    assert_eq!(report.inserted, 1);
    assert_eq!(report.failed, 1);
    // sql_summary 截断
    let long = format!("SELECT   {}\nFROM t", "x".repeat(300));
    assert!(sql_summary(&long).chars().count() <= 210);
    assert_eq!(sql_summary("SELECT 1"), "SELECT 1");
    // DocumentImportReport 上限
    let mut report = DocumentImportReport::default();
    for i in 0..60 {
        report.push_error(i, "e".into());
    }
    assert_eq!(report.failed, 60);
    assert_eq!(report.errors.len(), 50);
}

#[test]
fn import_json_documents_shapes_and_errors() {
    assert_eq!(parse_json_documents("[{\"a\":1},{\"b\":2}]").unwrap().len(), 2);
    assert_eq!(parse_json_documents("{\"a\":1}").unwrap().len(), 1);
    assert_eq!(parse_json_documents("{\"a\":1}\n{\"b\":2}").unwrap().len(), 2);
    assert_eq!(parse_json_documents("\u{feff}{\"a\":1}").unwrap().len(), 1);
    assert!(parse_json_documents("").is_err());
    assert!(parse_json_documents("[]").is_err());
    assert!(parse_json_documents("[1,2]").is_err());
    assert!(parse_json_documents("42").is_err());
    assert!(parse_json_documents("{bad").is_err());
    assert!(parse_json_documents("{\"a\":1}\n{bad}").is_err());
    // csv_to_documents
    let (docs, errors) = csv_to_documents("a,b\n1,x\n2", true).unwrap();
    assert_eq!(docs.len(), 1);
    assert_eq!(errors.len(), 1);
    let (docs, _) = csv_to_documents("1,x\n2,y", false).unwrap();
    assert_eq!(docs.len(), 2);
    assert!(csv_to_documents("", true).is_err());
    assert!(csv_to_documents("a,a\n1,2", true).is_err());
    assert!(csv_to_documents("a,\n1,2", true).is_err());
}

#[test]
fn import_sql_native_and_progress() {
    // Mongo 原生成功/失败
    let driver = FakeDriver::new("mongo");
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::affected(1), QueryResult::affected(1)]));
    let mut progress = Vec::new();
    let report = block_on(import_sql(&driver, &params(), "db.a.insertOne({})", &mut |d, t| progress.push((d, t)))).unwrap();
    assert_eq!(report.succeeded, 2);
    let driver = FakeDriver::new("redis");
    fail_answer(&driver);
    let report = block_on(import_sql(&driver, &params(), "SET k v", &mut |_, _| {})).unwrap();
    assert_eq!(report.failed, 1);
    // SQL 空内容
    let driver = FakeDriver::new("mysql");
    let report = block_on(import_sql(&driver, &params(), "-- only comment", &mut |_, _| {})).unwrap();
    assert_eq!(report.total, 1);
    // SQL 逐条失败不中断
    let mut driver = FakeDriver::new("mysql");
    driver.fail_contains = Some("bad");
    let report = block_on(import_sql(&driver, &params(), "SELECT 1; bad; SELECT 2", &mut |_, _| {})).unwrap();
    assert_eq!(report.succeeded, 2);
    assert_eq!(report.failed, 1);
}

// ---------------------------------------------------------------- DDL export dispatch

#[test]
fn export_ddl_dispatch_and_writer_failure() {
    // 单表 MySQL SHOW CREATE
    let driver = FakeDriver::new("mysql");
    answer(&driver, vec![vec![json!("users"), json!("CREATE TABLE users (id int)")]]);
    let mut buf = Vec::new();
    block_on(export_ddl(&driver, &params(), Some("db"), Some("users"), &mut buf)).unwrap();
    assert!(String::from_utf8(buf).unwrap().contains("CREATE TABLE"));
    // 表不存在
    let driver = FakeDriver::new("mysql");
    answer(&driver, vec![]);
    let mut buf = Vec::new();
    assert!(block_on(export_ddl(&driver, &params(), Some("db"), Some("nope"), &mut buf)).is_err());
    // 未知种类
    let driver = FakeDriver::new("oracle");
    let mut buf = Vec::new();
    assert!(block_on(export_ddl(&driver, &params(), None, Some("t"), &mut buf)).is_err());
    // 整库空树
    let driver = FakeDriver::new("mysql");
    let mut buf = Vec::new();
    let _ = block_on(export_ddl(&driver, &params(), None, None, &mut buf));
    // 写失败
    let driver = FakeDriver::new("mysql");
    answer(&driver, vec![vec![json!("users"), json!("CREATE TABLE users (id int)")]]);
    let mut w = FailWriter { remaining: 0 };
    assert!(block_on(export_ddl(&driver, &params(), Some("db"), Some("users"), &mut w)).is_err());
    // SQLite 表/视图/索引
    let driver = FakeDriver::new("sqlite");
    answer(&driver, vec![vec![json!("table"), json!("CREATE TABLE t (a int)")]]);
    answer(&driver, vec![vec![json!("CREATE INDEX i ON t (a)")]]);
    let mut buf = Vec::new();
    let _ = block_on(export_ddl(&driver, &params(), None, Some("t"), &mut buf));
    // DuckDB
    let driver = FakeDriver::new("duckdb");
    answer(&driver, vec![vec![json!("CREATE TABLE t (a int)")]]);
    fail_answer(&driver);
    let mut buf = Vec::new();
    let _ = block_on(export_ddl(&driver, &params(), None, Some("t"), &mut buf));
    // ClickHouse
    let driver = FakeDriver::new("clickhouse");
    answer(&driver, vec![vec![json!("CREATE TABLE db.t (a Int32) ENGINE = Memory")]]);
    let mut buf = Vec::new();
    let _ = block_on(export_ddl(&driver, &params(), Some("db"), Some("t"), &mut buf));
}

// ---------------------------------------------------------------- NoSQL 文档导入

#[test]
fn import_documents_sql_and_nosql_paths() {
    // SQL 目标文档导入（列并集/缺失填 NULL）
    let driver = FakeDriver::new("mysql");
    let docs = vec![(1, json!({"id": 1, "name": "a"})), (2, json!({"id": 2, "extra": true}))];
    let report = block_on(import_document_values(&driver, &params(), None, "t", docs)).unwrap();
    assert_eq!(report.inserted, 2);
    // 空文档
    let driver = FakeDriver::new("mysql");
    let report = block_on(import_document_values(&driver, &params(), None, "t", vec![])).unwrap();
    assert_eq!(report.inserted, 0);
    // 无字段文档
    let driver = FakeDriver::new("mysql");
    assert!(block_on(import_document_values(&driver, &params(), None, "t", vec![(1, json!({}))])).is_err());
    // Mongo 缺库
    let driver = FakeDriver::new("mongo");
    assert!(block_on(import_document_values(&driver, &params(), None, "coll", vec![(1, json!({"a": 1}))])).is_err());
    // Mongo 有库批量
    let driver = FakeDriver::new("mongo");
    driver.answers.lock().unwrap().push_back(Ok(vec![QueryResult::affected(2)]));
    let report = block_on(import_document_values(&driver, &params(), Some("app"), "coll",
        vec![(1, json!({"a": 1})), (2, json!({"a": 2}))])).unwrap();
    assert_eq!(report.inserted, 2);
    // ES / Redis
    let driver = FakeDriver::new("elasticsearch");
    let _ = block_on(import_document_values(&driver, &params(), None, "idx",
        vec![(1, json!({"id": 1, "name": "a", "when": "2026-01-01", "tags": ["x"], "meta": {"k": 1}, "nothing": null}))]));
    let driver = FakeDriver::new("redis");
    let _ = block_on(import_document_values(&driver, &params(), None, "prefix",
        vec![(1, json!({"id": 1, "name": "a"})), (2, json!({"name": "b"})), (3, json!({})), (4, json!(42))]));
    // import_json_documents 入口
    let driver = FakeDriver::new("mysql");
    let report = block_on(import_json_documents(&driver, &params(), None, "t", "[{\"id\":1}]")).unwrap();
    assert_eq!(report.inserted, 1);
    assert!(block_on(import_json_documents(&driver, &params(), None, "t", "{bad")).is_err());
    // CSV 文档导入入口（mongo）
    let driver = FakeDriver::new("mongo");
    let report = block_on(import_csv(&driver, &params(), Some("app"), "coll", "a,b\n1,x\n2", true)).unwrap();
    assert!(report.failed >= 1);
}
