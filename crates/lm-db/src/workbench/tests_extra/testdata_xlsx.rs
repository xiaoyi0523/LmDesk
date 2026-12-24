use super::*;

// ---------------------------------------------------------------- testdata

#[test]
pub(super) fn testdata_all_column_kinds_and_rules() {
    let mut t = table("t", vec![
        pk_col("id", "bigint"),
        col("flag", "boolean"),
        col("tiny", "tinyint(1)"),
        col("amount", "decimal(10,2)"),
        col("score", "double"),
        col("born", "date"),
        col("created", "timestamp"),
        col("at_time", "time"),
        col("meta", "json"),
        col("uid", "uuid"),
        col("email", "varchar(99)"),
        col("phone", "varchar(20)"),
        col("mobile", "varchar(20)"),
        col("name", "varchar(50)"),
    ]);
    let batch = generate_test_data("mysql", Some("db"), &t, 5, 42, &[]).unwrap();
    assert_eq!(batch.rows.len(), 5);
    assert!(batch.cleanup_sql.is_some());
    assert!(batch.insert_sql[0].contains("INSERT INTO"));
    // 确定性
    let again = generate_test_data("mysql", Some("db"), &t, 5, 42, &[]).unwrap();
    assert_eq!(batch.rows, again.rows);
    // 枚举+权重/前缀/范围规则
    let rules = vec![
        TestDataColumnRule {
            column: "name".into(),
            enum_values: vec![json!("a"), json!("b")],
            weights: vec![3, 1],
            prefix: Some("pre".into()),
            ..Default::default()
        },
        TestDataColumnRule {
            column: "amount".into(),
            min: Some(json!(10.0)),
            max: Some(json!(20.0)),
            ..Default::default()
        },
        TestDataColumnRule {
            column: "score".into(),
            min: Some(json!(0)),
            max: Some(json!(1)),
            ..Default::default()
        },
    ];
    assert!(generate_test_data("postgres", None, &t, 20, 7, &rules).is_ok());
    // 权重长度不匹配走均匀；唯一字符串枚举拼序号
    t.indexes.push(crate::sync::IndexSchema { name: "uq".into(), columns: vec!["name".into()], unique: true });
    let rules2 = vec![TestDataColumnRule {
        column: "name".into(),
        enum_values: vec![json!("x")],
        weights: vec![1, 2],
        ..Default::default()
    }];
    let batch = generate_test_data("mysql", None, &t, 3, 1, &rules2).unwrap();
    let name_idx = batch.columns.iter().position(|c| c == "name").unwrap();
    assert!(batch.rows[0][name_idx].as_str().unwrap().contains("-0"));
    // 行数边界
    assert!(generate_test_data("mysql", None, &t, 0, 1, &[]).is_err());
    assert!(generate_test_data("mysql", None, &t, 100_001, 1, &[]).is_err());
    assert!(generate_test_data("oracle", None, &t, 1, 1, &[]).is_err());
    // 超过 100 行分批 INSERT
    let batch = generate_test_data("sqlite", None, &t, 250, 3, &[]).unwrap();
    assert_eq!(batch.insert_sql.len(), 3);
}

#[test]
pub(super) fn testdata_fk_autoincrement_and_cleanup_shapes() {
    // 外键非空无池报错；可空无池填 NULL；有池轮转
    let mut t = table("child", vec![pk_col("id", "int"), col("parent_id", "int")]);
    t.columns[1].nullable = false;
    t.foreign_keys.push(crate::sync::ForeignKeySchema {
        name: "fk".into(), columns: vec!["parent_id".into()], ref_table: "p".into(),
        ref_columns: vec!["id".into()], on_delete: None, on_update: None,
    });
    assert!(generate_test_data("mysql", None, &t, 2, 1, &[]).is_err());
    let rules = vec![TestDataColumnRule {
        column: "parent_id".into(),
        fk_pool: vec![json!(10), json!(20)],
        ..Default::default()
    }];
    let batch = generate_test_data("mysql", None, &t, 3, 1, &rules).unwrap();
    assert_eq!(batch.rows[2][1], json!(10));
    t.columns[1].nullable = true;
    let batch = generate_test_data("mysql", None, &t, 2, 1, &[]).unwrap();
    assert_eq!(batch.rows[0][1], Value::Null);
    // 自增主键不生成 + 无清理
    let mut t2 = table("t2", vec![pk_col("id", "int"), col("name", "varchar(9)")]);
    t2.columns[0].auto_increment = true;
    let batch = generate_test_data("mysql", None, &t2, 2, 1, &[]).unwrap();
    assert_eq!(batch.columns, vec!["name"]);
    assert!(batch.cleanup_sql.is_none());
    assert!(!batch.notes.is_empty());
    // 复合主键清理 OR 条件
    let t3 = table("t3", vec![pk_col("a", "int"), pk_col("b", "varchar(9)"), col("v", "int")]);
    let batch = generate_test_data("postgres", Some("public"), &t3, 2, 1, &[]).unwrap();
    assert!(batch.cleanup_sql.unwrap().contains(" OR "));
    // 无主键无清理
    let t4 = table("t4", vec![col("v", "int")]);
    assert!(generate_test_data("mysql", None, &t4, 1, 1, &[]).unwrap().cleanup_sql.is_none());
    // 整数范围规则 min>max
    let rules = vec![TestDataColumnRule {
        column: "v".into(), min: Some(json!(50)), max: Some(json!(10)), ..Default::default()
    }];
    let batch = generate_test_data("mysql", None, &t4, 2, 1, &rules).unwrap();
    assert_eq!(batch.rows[0][0], json!(50));
}

// ---------------------------------------------------------------- batchedit

#[test]
pub(super) fn batchedit_changeset_lifecycle() {
    let mut cs = ChangeSet::new();
    assert!(cs.record(vec![], "name", json!("a"), json!("b")).is_err());
    let pk = vec![("id".to_string(), json!(1))];
    // 改回原值不记录
    cs.record(pk.clone(), "name", json!("a"), json!("a")).unwrap();
    assert!(cs.rows.is_empty());
    cs.record(pk.clone(), "name", json!("a"), json!("b")).unwrap();
    cs.record(pk.clone(), "age", json!(1), json!(2)).unwrap();
    assert_eq!(cs.pending_count(), 1);
    // 重复编辑保留最初 old
    cs.record(pk.clone(), "name", json!("b"), json!("c")).unwrap();
    assert_eq!(cs.rows[0].changes[0].old_value, json!("a"));
    assert_eq!(cs.rows[0].changes[0].new_value, json!("c"));
    // 改回原值移除该变更
    cs.record(pk.clone(), "name", json!("c"), json!("a")).unwrap();
    assert_eq!(cs.rows[0].changes.len(), 1);
    // key 类型区分
    let k1 = RowChange { pk: vec![("id".into(), json!(1))], changes: vec![], status: "pending".into(), message: None }.key();
    let k2 = RowChange { pk: vec![("id".into(), json!("1"))], changes: vec![], status: "pending".into(), message: None }.key();
    assert_ne!(k1, k2);
    // apply_outcomes：成功移除/冲突保留/失败保留/未提及保留
    let pk2 = vec![("id".to_string(), json!(2))];
    let pk3 = vec![("id".to_string(), json!(3))];
    cs.record(pk2.clone(), "name", json!("x"), json!("y")).unwrap();
    cs.record(pk3.clone(), "name", json!("x"), json!("y")).unwrap();
    let key_of = |pk: &[(String, Value)]| RowChange {
        pk: pk.to_vec(), changes: vec![], status: "pending".into(), message: None,
    }.key();
    cs.apply_outcomes(&[
        (key_of(&pk), true, None),
        (key_of(&pk2), false, Some("乐观锁冲突".into())),
        (key_of(&pk3), false, Some("连接失败".into())),
    ]);
    assert_eq!(cs.rows.len(), 2);
    assert_eq!(cs.rows[0].status, "conflict");
    assert_eq!(cs.rows[1].status, "failed");
    assert_eq!(cs.pending_count(), 0);
    assert!(cs.revert_row(&pk2));
    assert!(!cs.revert_row(&pk2));
    // serde 缺省 status
    let rc: RowChange = serde_json::from_str(r#"{"pk":[],"changes":[]}"#).unwrap();
    assert_eq!(rc.status, "pending");
}

#[test]
pub(super) fn batchedit_preview_and_paste() {
    let row = RowChange {
        pk: vec![("id".into(), json!(1))],
        changes: vec![
            CellChange { column: "name".into(), old_value: json!("a"), new_value: json!("b") },
            CellChange { column: "note".into(), old_value: Value::Null, new_value: json!("x") },
            CellChange { column: "id".into(), old_value: json!(1), new_value: json!(2) },
        ],
        status: "pending".into(),
        message: None,
    };
    let sql = preview_change_sql("mysql", Some("db"), "t", &row).unwrap();
    assert!(sql.contains("IS NULL"), "{sql}");
    assert_eq!(sql.matches("`id` = 1").count(), 1); // 主键旧值不重复
    let empty_pk = RowChange { pk: vec![], ..row.clone() };
    assert!(preview_change_sql("mysql", None, "t", &empty_pk).is_err());
    let no_change = RowChange { changes: vec![], ..row.clone() };
    assert!(preview_change_sql("mysql", None, "t", &no_change).is_err());
    assert!(preview_change_sql("oracle", None, "t", &row).is_err());

    // parse_paste TSV/CSV/引号/CRLF/尾随空行
    assert_eq!(parse_paste("a\tb\n1\t2\n"), vec![vec!["a", "b"], vec!["1", "2"]]);
    assert_eq!(parse_paste("a,b\n\"x,y\",\"q\"\"z\""), vec![vec!["a", "b"], vec!["x,y", "q\"z"]]);
    assert_eq!(parse_paste("a\r\nb\rc"), vec![vec!["a"], vec!["b"], vec!["c"]]);
    assert_eq!(parse_paste("\"multi\nline\",2"), vec![vec!["multi\nline", "2"]]);
    assert!(parse_paste("").is_empty());
    assert!(parse_paste("\n\n").is_empty());
    assert_eq!(parse_paste("a,"), vec![vec!["a", ""]]);

    // paste_into_changeset 类型推断
    let columns = vec!["id".into(), "name".into(), "age".into(), "flag".into(), "score".into()];
    let page = vec![
        vec![json!(1), json!("a"), json!(10), json!(true), json!(1.5)],
        vec![json!(2), json!("b"), json!(20), json!(false), json!(2.5)],
    ];
    let mut cs = ChangeSet::new();
    let applied = paste_into_changeset(
        &mut cs, &columns, &["id".into()], &page, 0, 1,
        "x\t11\tfalse\t2.5\nNULL\tbad\tmaybe\tnotanum",
    ).unwrap();
    assert_eq!(applied, 8);
    assert_eq!(cs.rows.len(), 2);
    // 主键列粘贴跳过、超页行截断、超列截断
    let mut cs = ChangeSet::new();
    let applied = paste_into_changeset(&mut cs, &columns, &["id".into()], &page, 0, 0, "9\tz\n8\ty\n7\tw").unwrap();
    assert_eq!(applied, 2);
    // 错误：无主键/缺主键列/主键为空
    assert!(paste_into_changeset(&mut ChangeSet::new(), &columns, &[], &page, 0, 0, "x").is_err());
    assert!(paste_into_changeset(&mut ChangeSet::new(), &columns, &["nope".into()], &page, 0, 0, "x").is_err());
    let page_null_pk = vec![vec![Value::Null, json!("a")]];
    assert!(paste_into_changeset(&mut ChangeSet::new(), &columns[..2], &["id".into()], &page_null_pk, 0, 1, "x").is_err());
}

// ---------------------------------------------------------------- xlsx

#[test]
pub(super) fn xlsx_write_read_edges_and_names() {
    assert!(write_xlsx(&[]).is_err());
    assert_eq!(excel_column_name(0), "A");
    assert_eq!(excel_column_name(1), "A");
    assert_eq!(excel_column_name(26), "Z");
    assert_eq!(excel_column_name(27), "AA");
    assert_eq!(excel_column_name(702), "ZZ");
    let sheet = |name: &str| XlsxSheet {
        name: name.into(),
        columns: vec!["id".into(), "when".into(), "note".into()],
        rows: vec![
            vec![json!(1234567890123456789i64), json!("2026-01-02 03:04:05"), json!("")],
            vec![json!(1.5), json!("not-a-date"), Value::Null],
            vec![json!(true), json!("2026-02-03"), json!({"k": 1})],
            vec![json!(false), json!("2026-02-03T04:05"), json!([1, 2])],
        ],
        text_columns: vec!["id".into()],
        date_columns: vec!["when".into()],
    };
    let bytes = write_xlsx(&[
        sheet("数据[]:*?/\\表"),
        sheet("数据[]:*?/\\表"),
        sheet(""),
        sheet(&"长".repeat(40)),
    ]).unwrap();
    let read = read_xlsx(&bytes).unwrap();
    assert_eq!(read.len(), 4);
    assert_ne!(read[0].name, read[1].name); // 重名去重
    assert!(read[0].rows.len() >= 5);
    // 无表头 sheet
    let bytes = write_xlsx(&[XlsxSheet {
        name: "s".into(), columns: vec![], rows: vec![vec![json!(1)]], text_columns: vec![], date_columns: vec![],
    }]).unwrap();
    assert_eq!(read_xlsx(&bytes).unwrap()[0].rows[0][0].value, json!(1));
    // 坏数据
    assert!(read_xlsx(&[]).is_err());
    assert!(read_xlsx(b"not a zip at all, definitely not").is_err());
    assert!(read_xlsx(&bytes[..bytes.len() / 2]).is_err());
}

#[test]
pub(super) fn xlsx_import_mapping_all_types() {
    let cell = |v: Value| XlsxCell { value: v, is_text: false, is_date: false };
    let text_cell = |s: &str| XlsxCell { value: json!(s), is_text: true, is_date: false };
    let sheet = XlsxReadSheet {
        name: "导入".into(),
        rows: vec![
            vec![text_cell("name"), text_cell("age"), text_cell("born"), text_cell("flag")],
            vec![text_cell("alice"), text_cell("30"), text_cell("2026/01/02"), text_cell("是")],
            vec![cell(Value::Null), cell(Value::Null), cell(Value::Null), cell(Value::Null)],
            vec![text_cell("bob"), text_cell("007"), text_cell("bad"), text_cell("maybe")],
            vec![text_cell(""), text_cell("1.5"), text_cell("2026-03-04"), cell(json!(0))],
        ],
    };
    let mapping = |name: &str, target: &str, ty: &str| XlsxColumnMapping {
        source_index: None,
        source_name: Some(name.into()),
        target: target.into(),
        target_type: ty.into(),
        nullable: true,
        keep_empty_string: true,
        null_token: "NULL".into(),
    };
    let result = map_xlsx_import(&sheet, 1, &[
        mapping("name", "name", "text"),
        mapping("age", "age", "number"),
        mapping("born", "born", "date"),
        mapping("flag", "flag", "bool"),
    ]).unwrap();
    assert_eq!(result.skipped_empty, 1);
    assert_eq!(result.rows.len(), 2);
    assert_eq!(result.errors.len(), 3);
    assert_eq!(result.rows[0][1], json!(30));
    assert_eq!(result.rows[1][0], json!("")); // keep_empty_string
    // 无表头 + source_index
    let mut m = mapping("", "name", "text");
    m.source_name = None;
    m.source_index = Some(0);
    let result = map_xlsx_import(&sheet, 0, &[m]).unwrap();
    assert!(!result.rows.is_empty());
    // 错误：空映射/找不到表头/未指定源列
    assert!(map_xlsx_import(&sheet, 1, &[]).is_err());
    assert!(map_xlsx_import(&sheet, 1, &[mapping("nope", "x", "text")]).is_err());
    let mut m = mapping("", "x", "text");
    m.source_name = None;
    m.source_index = None;
    assert!(map_xlsx_import(&sheet, 1, &[m]).is_err());
    // 必填为空 / NULL 标记 / 长 ID / 不支持类型
    let sheet2 = XlsxReadSheet {
        name: "s".into(),
        rows: vec![
            vec![text_cell("a")],
            vec![cell(Value::Null)],
            vec![text_cell("NULL")],
            vec![cell(json!(1234567890123456789i64))],
            vec![text_cell("x")],
        ],
    };
    let mut req = mapping("a", "a", "text");
    req.nullable = false;
    req.keep_empty_string = false;
    let result = map_xlsx_import(&sheet2, 1, &[req]).unwrap();
    assert_eq!(result.errors.len(), 2);
    assert_eq!(result.rows.len(), 1);
    let bad_ty = mapping("a", "a", "blob");
    let result = map_xlsx_import(&sheet2, 1, &[bad_ty]).unwrap();
    assert!(!result.errors.is_empty());
    // date 型单元格直通 / bool 数字 / text 布尔与对象
    let sheet3 = XlsxReadSheet {
        name: "s".into(),
        rows: vec![
            vec![text_cell("d"), text_cell("b"), text_cell("t")],
            vec![
                XlsxCell { value: json!("2026-01-01"), is_text: false, is_date: true },
                cell(json!(true)),
                cell(json!({"a": 1})),
            ],
        ],
    };
    let result = map_xlsx_import(&sheet3, 1, &[
        mapping("d", "d", "date"),
        mapping("b", "b", "text"),
        mapping("t", "t", "text"),
    ]).unwrap();
    assert_eq!(result.rows.len(), 1);
    // XlsxColumnMapping serde 缺省
    let m: XlsxColumnMapping = serde_json::from_str(r#"{"target":"x"}"#).unwrap();
    assert_eq!(m.target_type, "text");
    assert!(m.nullable);
}
