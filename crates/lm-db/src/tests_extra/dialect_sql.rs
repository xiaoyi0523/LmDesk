use super::*;

// ---------------------------------------------------------------- 方言

#[test]
pub(super) fn dialect_qualified_matrix_and_errors() {
    for kind in ["mysql", "doris", "starrocks", "clickhouse", "tdengine"] {
        assert_eq!(
            qualified_table_name(kind, Some("db"), None, "t").unwrap(),
            "`db`.`t`",
            "{kind}"
        );
        assert!(qualified_table_name(kind, None, None, "t").is_err());
        // schema 兜底
        assert!(qualified_table_name(kind, None, Some("db"), "t").is_ok());
    }
    assert_eq!(
        qualified_table_name("cassandra", Some("ks"), None, "T").unwrap(),
        "\"ks\".\"T\""
    );
    assert_eq!(
        qualified_table_name("sql_server", None, Some("dbo"), "t").unwrap(),
        "[dbo].[t]"
    );
    assert_eq!(
        qualified_table_name("postgres", Some("db"), None, "t").unwrap(),
        "\"db\".\"t\""
    );
    assert_eq!(
        qualified_table_name("duckdb", None, Some("main"), "t").unwrap(),
        "\"main\".\"t\""
    );
    assert_eq!(
        qualified_table_name("sqlite", Some("main"), None, "t").unwrap(),
        "\"t\""
    );
    assert_eq!(
        qualified_table_name("sqlite", Some("aux"), None, "t").unwrap(),
        "\"aux\".\"t\""
    );
    assert_eq!(qualified_table_name("sqlite", None, None, "t").unwrap(), "\"t\"");
    for kind in ["mongo", "elasticsearch", "redis"] {
        assert_eq!(qualified_table_name(kind, None, None, "coll").unwrap(), "coll");
    }
    assert!(qualified_table_name("mysql", Some("db"), None, "  ").is_err());
    assert!(qualified_table_name("oracle", Some("db"), None, "t").is_err());
    assert_eq!(quote_style_for("mysql"), IdentQuote::Backtick);
    assert_eq!(quote_style_for("sql_server"), IdentQuote::Bracket);
    assert_eq!(quote_style_for("postgres"), IdentQuote::DoubleQuote);
    assert_eq!(quote_style_for("unknown"), IdentQuote::DoubleQuote);
    let coords = TableCoords::new(" mysql ", Some(" db "), Some("  "), " t ");
    assert_eq!(coords.database.as_deref(), Some("db"));
    assert_eq!(coords.schema, None);
    assert_eq!(coords.table, "t");
    assert_eq!(coords.qualified().unwrap(), "`db`.`t`");
}

#[test]
pub(super) fn dialect_grid_write_edges() {
    let cols = vec!["id".to_string(), "name".to_string(), "meta".to_string()];
    let coords = TableCoords::new("mysql", Some("db"), None, "t");
    // 无主键全列定位，含 NULL 与对象列过滤
    let row = vec![json!(1), json!(null), json!({"a": 1})];
    let sql = grid_update_sql(&coords, &cols, &row, &[("name".into(), json!("x"))], &[]).unwrap();
    assert!(sql.contains("IS NULL"), "{sql}");
    assert!(!sql.contains("meta"), "{sql}");
    // 主键缺失/为空
    assert!(grid_update_sql(&coords, &cols, &row, &[("name".into(), json!("x"))], &["nope".into()]).is_err());
    let row_null_pk = vec![json!(null), json!("a"), json!(null)];
    assert!(grid_delete_sql(&coords, &cols, &row_null_pk, &["id".into()]).is_err());
    // 无可定位列（全是对象）
    let obj_row = vec![json!([1]), json!({"a": 1}), json!([2])];
    assert!(grid_delete_sql(&coords, &cols, &obj_row, &[]).is_err());
    // 空变更
    assert!(grid_update_sql(&coords, &cols, &row, &[], &["id".into()]).is_err());
    // Mongo/ES/Redis 不支持
    for kind in ["mongo", "elasticsearch", "redis"] {
        let c = TableCoords::new(kind, Some("db"), None, "t");
        assert!(grid_update_sql(&c, &cols, &row, &[("name".into(), json!(1))], &[]).is_err());
        assert!(grid_delete_sql(&c, &cols, &row, &[]).is_err());
        assert!(grid_insert_sql(&c, &cols, &row).is_err());
    }
    let ins = grid_insert_sql(&coords, &cols[..2], &[json!(1), json!("a'b")]).unwrap();
    assert!(ins.starts_with("INSERT INTO `db`.`t`"), "{ins}");
    // CH delete mutation
    let ch = TableCoords::new("clickhouse", Some("db"), None, "t");
    assert!(grid_delete_sql(&ch, &cols, &row, &["id".into()])
        .unwrap()
        .starts_with("ALTER TABLE"));
}

#[test]
pub(super) fn dialect_rename_optimize_cancel_matrix() {
    let mk = |kind: &str| TableCoords::new(kind, Some("db"), Some("sch"), "t");
    assert!(rename_table_sql(&mk("mysql"), "  ").is_err());
    assert!(rename_table_sql(&mk("clickhouse"), "t2").unwrap()[0].contains("RENAME TABLE"));
    assert!(rename_table_sql(&mk("cassandra"), "t2").is_err());
    assert!(rename_table_sql(&mk("mongo"), "t2").unwrap()[0].contains("renameCollection"));
    assert!(rename_table_sql(&mk("elasticsearch"), "t2").is_err());
    assert!(rename_table_sql(&mk("redis"), "t2").is_err());
    assert!(rename_table_sql(&mk("postgres"), "t2").unwrap()[0].contains("RENAME TO"));
    assert!(rename_table_sql(&mk("sqlite"), "t2").is_ok());
    // 未知 kind：qualified 先报错
    assert!(rename_table_sql(&mk("oracle"), "t2").is_err());
    assert!(optimize_table_sql(&mk("oracle")).is_err());
    for kind in [
        "mysql", "postgres", "sqlite", "duckdb", "sql_server", "clickhouse", "doris",
        "starrocks", "tdengine", "cassandra", "mongo", "elasticsearch", "redis",
    ] {
        assert!(!optimize_table_sql(&mk(kind)).unwrap().is_empty(), "{kind}");
    }
    // cancel 全矩阵
    for (kind, id) in [
        ("mysql", "1"),
        ("postgres", "2"),
        ("sql_server", "3"),
        ("clickhouse", "q-1"),
        ("doris", "q1"),
        ("starrocks", "q2"),
        ("tdengine", "4"),
        ("mongo", "5"),
        ("elasticsearch", "task:1"),
        ("redis", "6"),
    ] {
        assert!(cancel_query_sql(kind, id).unwrap().is_some(), "{kind}");
    }
    for kind in ["cassandra", "duckdb", "sqlite"] {
        assert!(cancel_query_sql(kind, "x").unwrap().is_none(), "{kind}");
    }
    assert!(cancel_query_sql("mysql", "  ").is_err());
    assert!(cancel_query_sql("postgres", "abc").is_err());
    assert!(cancel_query_sql("oracle", "1").is_err());
    // CancelOutcome serde
    for v in ["server_confirmed", "already_finished", "local_only"] {
        let o: CancelOutcome = serde_json::from_str(&format!("\"{v}\"")).unwrap();
        assert_eq!(serde_json::to_string(&o).unwrap(), format!("\"{v}\""));
    }
}

// ---------------------------------------------------------------- SQL 文本

#[test]
pub(super) fn sql_text_read_write_dangerous_edges() {
    for sql in [
        "SELECT * INTO t2 FROM t",
        "EXPLAIN ANALYZE DELETE FROM t",
        "WITH c AS (DELETE FROM t RETURNING *) SELECT * FROM c",
        "PRAGMA foreign_keys = ON",
        "INSERT INTO t VALUES (1)",
        "CREATE TABLE t (a int)",
        "GRANT SELECT ON t TO u",
        "TRUNCATE TABLE t",
        "CALL proc()",
    ] {
        assert!(is_write_statement(sql), "{sql}");
    }
    for sql in ["", "  ", "-- comment", "/* unterminated", "(SELECT 1)"] {
        let _ = is_write_statement(sql);
        let _ = is_read_query(sql);
        let _ = first_keyword(sql);
    }
    assert_eq!(first_keyword("-- c\n/* x */ SELECT 1"), "select");
    assert_eq!(first_keyword("(SELECT 1)"), "select");
    assert_eq!(first_keyword(""), "");
    // dangerous
    assert!(dangerous_statement("DROP TABLE t").is_some());
    assert!(dangerous_statement("TRUNCATE TABLE t").is_some());
    assert!(dangerous_statement("DELETE FROM t").is_some());
    assert!(dangerous_statement("DELETE FROM t WHERE id=1").is_none());
    assert!(dangerous_statement("UPDATE t SET a=1").is_some());
    assert!(dangerous_statement("UPDATE t SET a='where'").is_some());
    assert!(dangerous_statement("SELECT * FROM t").is_none());
    assert!(dangerous_statement("").is_none());
    // strip literals
    let stripped = strip_sql_literals("SELECT 'a''b', \"col\", `x`, [y] FROM t -- note\nWHERE a='z'");
    assert!(!stripped.contains("a''b"));
    let _ = strip_sql_literals("SELECT 'unterminated");
    let _ = strip_sql_literals("SELECT /* unterminated");
    assert!(!sql_words("SELECT a FROM t").is_empty());
}

#[test]
pub(super) fn sql_text_readonly_guards_and_limits() {
    let ro = params(json!({"config": {"readonly": true}}));
    assert!(ro.is_readonly());
    assert!(ensure_readonly_sql(&ro, "SELECT 1").is_ok());
    assert!(ensure_readonly_sql(&ro, "DELETE FROM t").is_err());
    assert!(ensure_writable(&ro, "导入").is_err());
    assert!(ensure_readonly_redis_command(&ro, "GET").is_ok());
    assert!(ensure_readonly_redis_command(&ro, "SET").is_err());
    assert!(ensure_readonly_redis_command(&ro, "DEL").is_err());
    let rw = params(json!({}));
    assert!(!rw.is_readonly());
    assert!(ensure_readonly_sql(&rw, "DELETE FROM t").is_ok());
    assert!(ensure_writable(&rw, "导入").is_ok());
    assert!(ensure_readonly_redis_command(&rw, "SET").is_ok());
    // readonly 的多种写法
    for extra in [
        json!({"readonly": true}),
        json!({"readOnly": "true"}),
        json!({"config": {"read_only": 1}}),
        json!({"config": {"readonly": "yes"}}),
    ] {
        let _ = params(extra).is_readonly();
    }
    assert!(!readonly_blocked_message("导入").is_empty());
    // row limit 解析
    assert_eq!(parse_query_row_limit(None), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("abc")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("0")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("-5")), DEFAULT_QUERY_ROW_LIMIT);
    assert_eq!(parse_query_row_limit(Some("50")), 50);
    assert_eq!(parse_query_row_limit(Some("99999999")), MAX_QUERY_ROW_LIMIT);
    // truncate
    let mut results = vec![
        QueryResult::new(vec!["a".into()], vec![vec![json!(1)], vec![json!(2)], vec![json!(3)]]),
        QueryResult::new(vec!["a".into()], vec![vec![json!(1)]]),
    ];
    let cut = truncate_results(&mut results, 2);
    assert_eq!(cut, 1);
    assert!(results[0].truncated);
    assert_eq!(results[0].row_limit, Some(2));
    assert!(!results[1].truncated);
}

#[test]
pub(super) fn split_statements_tricky_cases() {
    assert_eq!(split_sql_statements("").len(), 0);
    assert_eq!(split_sql_statements(";;;").len(), 0);
    assert_eq!(split_sql_statements("SELECT 1").len(), 1);
    assert_eq!(split_sql_statements("SELECT ';'; SELECT 2;").len(), 2);
    assert_eq!(split_sql_statements("SELECT 'it''s;ok'; SELECT 2").len(), 2);
    assert_eq!(split_sql_statements(r"SELECT 'a\';b'; SELECT 2").len(), 2);
    assert_eq!(split_sql_statements("SELECT [a;b] FROM t; SELECT 2").len(), 2);
    assert_eq!(split_sql_statements("SELECT $$a;b$$; SELECT 2").len(), 2);
    assert_eq!(split_sql_statements("SELECT $tag$a;b$tag$; SELECT 2").len(), 2);
    // $1 占位符不是 dollar quote
    assert_eq!(split_sql_statements("SELECT $1; SELECT $2").len(), 2);
    assert_eq!(split_sql_statements("-- c;\nSELECT 1; /* ; */ SELECT 2").len(), 2);
    assert_eq!(split_sql_statements("SELECT 'unterminated").len(), 1);
    assert_eq!(split_sql_statements("SELECT /* unterminated").len(), 1);
    assert_eq!(split_sql_statements("SELECT \"a;b\"; SELECT 2").len(), 2);
    assert_eq!(split_sql_statements("SELECT `a;b`; SELECT 2").len(), 2);
}

// ---------------------------------------------------------------- 格式化

#[test]
pub(super) fn format_sql_more_branches() {
    assert_eq!(format_sql("mysql", "").unwrap(), "");
    assert_eq!(format_sql("mysql", "   ").unwrap(), "");
    let out = format_sql(
        "postgres",
        "select count(*), sum(a) from t left join u on t.id=u.id where a>=1 and b<>2 group by a order by a desc limit 10 offset 5",
    )
    .unwrap();
    assert!(out.to_uppercase().contains("COUNT("), "{out}");
    assert!(out.to_uppercase().contains("FROM"), "{out}");
    assert!(out.to_uppercase().contains("WHERE"), "{out}");
    let out = format_sql("mysql", "insert into t (a,b) values (1,2),(3,4); update t set a=1; delete from t where id=2").unwrap();
    assert!(out.contains("INSERT"), "{out}");
    let out = format_sql("postgres", "select $1, :name, @var, ? from t where a::int > 1 and b := 2").unwrap();
    assert!(out.contains("$1"), "{out}");
    let out = format_sql("postgres", "select $body$ begin; end $body$").unwrap();
    assert!(out.contains("$body$"), "{out}");
    assert!(format_sql("postgres", "select /* unclosed").is_err());
    assert!(format_sql("postgres", "select $$unclosed").is_err());
    assert!(format_sql("mysql", "select `unclosed").is_err());
    assert!(format_sql("sql_server", "select [unclosed").is_err());
    let out = format_sql("mysql", "-- line comment\nselect 1").unwrap();
    assert!(out.contains("-- line comment"), "{out}");
    let out = format_sql("mysql", "select case when a=1 then 'x' else 'y' end, 1.5, .5, 1e10 from t").unwrap();
    assert!(out.contains("CASE"), "{out}");
    let out = format_sql("mysql", "select a->'b', a||b from t where x!=1 and y<=2").unwrap();
    assert!(!out.is_empty());
    // 未知 kind 不报错（仅词法）
    assert!(format_sql("oracle", "select 1 from dual").is_ok());
}

// ---------------------------------------------------------------- 编码

#[test]
pub(super) fn encoding_labels_and_transcode() {
    for label in SUPPORTED_ENCODINGS {
        assert!(validate_encoding(label).is_ok(), "{label}");
    }
    assert!(validate_encoding("utf-8").is_ok());
    assert!(validate_encoding("GBK").is_ok());
    assert!(validate_encoding("not-a-real-encoding-xyz").is_err());
    assert!(is_utf8("utf-8"));
    assert!(is_utf8("UTF8"));
    assert!(!is_utf8("gbk"));
    // 纯 ASCII/中文原文不转
    assert_eq!(transcode_mojibake("hello", "gbk"), "hello");
    assert_eq!(transcode_mojibake("中文", "gbk"), "中文");
    assert_eq!(transcode_mojibake("hello", "utf-8"), "hello");
    assert_eq!(transcode_mojibake("hello", "unknown-xyz"), "hello");
    // GBK mojibake 还原
    let gbk_bytes = encoding_rs::GBK.encode("中文测试").0.into_owned();
    let mojibake: String = gbk_bytes.iter().map(|b| *b as char).collect();
    assert_eq!(transcode_mojibake(&mojibake, "gbk"), "中文测试");
    // transcode_results：嵌套结构
    let mut results = vec![QueryResult::new(
        vec!["a".into()],
        vec![vec![json!(mojibake)], vec![json!({"k": mojibake})], vec![json!(123)]],
    )];
    transcode_results(&mut results, Some("gbk"));
    assert_eq!(results[0].rows[0][0], json!("中文测试"));
    let mut results2 = vec![QueryResult::new(vec!["a".into()], vec![vec![json!("x")]])];
    transcode_results(&mut results2, None);
    transcode_results(&mut results2, Some(""));
    transcode_results(&mut results2, Some("utf-8"));
    assert_eq!(results2[0].rows[0][0], json!("x"));
}
