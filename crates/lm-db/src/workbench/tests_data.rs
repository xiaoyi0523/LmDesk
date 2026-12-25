//! 工作台测试 DB10–DB15：XLSX/数据字典/迁移/执行计划/测试数据/
//! 批量编辑/备份清单。

use super::*;
use serde_json::json;

fn sample_table() -> TableSchema {
    let mut id = ColumnSchema::new("id", "bigint");
    id.primary_key = true;
    id.auto_increment = true;
    id.nullable = false;
    let mut code = ColumnSchema::new("code", "varchar(32)");
    code.nullable = false;
    code.comment = Some("业务编码".into());
    let mut amount = ColumnSchema::new("amount", "decimal(10,2)");
    amount.default = Some("0.00".into());
    let created = ColumnSchema::new("created_at", "datetime");
    let owner = ColumnSchema::new("owner_id", "bigint");
    TableSchema {
        name: "orders".into(),
        columns: vec![id, code, amount, created, owner],
        indexes: vec![crate::sync::IndexSchema {
            name: "uk_code".into(),
            columns: vec!["code".into()],
            unique: true,
        }],
        foreign_keys: vec![crate::sync::ForeignKeySchema {
            name: "fk_owner".into(),
            columns: vec!["owner_id".into()],
            ref_table: "users".into(),
            ref_columns: vec!["id".into()],
            on_delete: Some("CASCADE".into()),
            on_update: None,
        }],
        ..Default::default()
    }
}

#[test]
fn xlsx_roundtrip_preserves_long_id_leading_zero_date_null_empty() {
    let sheet = XlsxSheet {
        name: "订单".into(),
        columns: vec!["id".into(), "code".into(), "created".into(), "note".into()],
        rows: vec![
            vec![
                json!("202612345678901234"),
                json!("007"),
                json!("2026-01-02 03:04:05"),
                Value::Null,
            ],
            vec![json!(42), json!(""), json!("2026-12-31"), json!("NULL")],
        ],
        text_columns: vec!["id".into(), "code".into()],
        date_columns: vec!["created".into()],
    };
    let bytes = write_xlsx(&[sheet]).unwrap();
    assert_eq!(&bytes[0..2], b"PK");
    let read = read_xlsx(&bytes).unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].name, "订单");
    assert_eq!(read[0].rows[0][0].value, json!("id"));
    assert_eq!(read[0].rows[1][0].value, json!("202612345678901234"));
    assert!(read[0].rows[1][0].is_text);
    assert_eq!(read[0].rows[1][1].value, json!("007"));
    assert_eq!(read[0].rows[1][2].value, json!("2026-01-02 03:04:05"));
    assert!(read[0].rows[1][2].is_date);
    assert_eq!(read[0].rows[1][3].value, Value::Null);
    assert_eq!(read[0].rows[2][1].value, json!(""));
    assert_eq!(read[0].rows[2][3].value, json!("NULL"));
}

/// 外部工具（zip deflate + sharedStrings）生成的 xlsx 能读。
#[test]
fn xlsx_reads_external_deflated_shared_strings() {
    const B64: &str = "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";
    let bytes = base64_decode(B64);
    let read = read_xlsx(&bytes).unwrap();
    assert_eq!(read[0].name, "数据");
    assert_eq!(read[0].rows[0][0].value, json!("编号"));
    assert_eq!(read[0].rows[1][0].value, json!("007"));
    assert_eq!(read[0].rows[1][1].value, json!("202612345678901234"));
    assert_eq!(read[0].rows[1][2].value, json!("2026-01-01"));
    assert!(read[0].rows[1][2].is_date);
    assert_eq!(read[0].rows[2][0].value, json!(42));
    assert_eq!(read[0].rows[2][1].value, Value::Null);
    assert_eq!(read[0].rows[2][2].value, json!(""));
}

fn base64_decode(s: &str) -> Vec<u8> {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        if c == b'=' {
            break;
        }
        let v = TABLE.iter().position(|&t| t == c).unwrap() as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    out
}

#[test]
fn xlsx_import_mapping_errors_located() {
    let sheet = XlsxReadSheet {
        name: "导入".into(),
        rows: vec![
            vec![
                XlsxCell { value: json!("编号"), is_text: true, is_date: false },
                XlsxCell { value: json!("数量"), is_text: true, is_date: false },
            ],
            vec![
                XlsxCell { value: json!("007"), is_text: true, is_date: false },
                XlsxCell { value: json!("3"), is_text: true, is_date: false },
            ],
            vec![
                XlsxCell { value: json!("008"), is_text: true, is_date: false },
                XlsxCell { value: json!("不是数字"), is_text: true, is_date: false },
            ],
            vec![
                XlsxCell { value: Value::Null, is_text: false, is_date: false },
                XlsxCell { value: Value::Null, is_text: false, is_date: false },
            ],
        ],
    };
    let mappings = vec![
        XlsxColumnMapping {
            source_index: None,
            source_name: Some("编号".into()),
            target: "code".into(),
            target_type: "text".into(),
            nullable: false,
            null_token: "NULL".into(),
            keep_empty_string: false,
        },
        XlsxColumnMapping {
            source_index: None,
            source_name: Some("数量".into()),
            target: "qty".into(),
            target_type: "number".into(),
            nullable: false,
            null_token: "NULL".into(),
            keep_empty_string: false,
        },
    ];
    let mapped = map_xlsx_import(&sheet, 1, &mappings).unwrap();
    assert_eq!(mapped.rows, vec![vec![json!("007"), json!(3)]]);
    assert_eq!(mapped.errors.len(), 1);
    assert_eq!(mapped.errors[0].sheet, "导入");
    assert_eq!(mapped.errors[0].row, 3);
    assert_eq!(mapped.errors[0].column, "B");
    assert_eq!(mapped.skipped_empty, 1);
    // D03 非首行表头 + 旧字段名拒绝
    let mut sheet2 = sheet.clone();
    sheet2.rows.insert(0, vec![
        XlsxCell { value: json!("标题行"), is_text: true, is_date: false },
        XlsxCell { value: Value::Null, is_text: false, is_date: false },
    ]);
    let mapped2 = map_xlsx_import(&sheet2, 2, &mappings).unwrap();
    assert_eq!(mapped2.rows, vec![vec![json!("007"), json!(3)]]);
    assert!(serde_json::from_value::<XlsxColumnMapping>(serde_json::json!({
        "source_column": "编号", "target_column": "code"
    })).is_err());
    let ok: XlsxColumnMapping = serde_json::from_value(serde_json::json!({
        "source_index": 0, "source_name": "编号", "target": "code",
        "target_type": "text", "nullable": true, "null_token": "NULL",
        "keep_empty_string": false
    })).unwrap();
    assert_eq!(ok.target, "code");
}

#[test]
fn dictionary_outputs_contain_comments_relations_indexes() {
    let tables = vec![sample_table()];
    let md = dictionary_markdown("数据字典", Some("shop"), &tables);
    assert!(md.contains("[orders](#table-orders)"));
    assert!(md.contains("业务编码"));
    assert!(md.contains("0.00"));
    assert!(md.contains("uk_code"));
    assert!(md.contains("[users](#table-users)"));
    let html = dictionary_html("数据字典", Some("shop"), &tables);
    assert!(html.contains("id=\"table-orders\""));
    assert!(html.contains("href=\"#table-orders\""));
    let sheets = dictionary_sheets(&tables);
    assert_eq!(sheets.len(), 2);
    assert_eq!(sheets[0].name, "表目录");
    // Excel 字典能写出并读回
    let bytes = write_xlsx(&sheets).unwrap();
    assert_eq!(read_xlsx(&bytes).unwrap().len(), 2);
}

#[test]
fn migration_plan_maps_types_and_flags_decisions() {
    let plan = plan_migration("mysql", "postgres", &sample_table(), Some("public")).unwrap();
    assert!(plan.executable);
    assert!(plan.create_sql.contains("\"id\" bigint GENERATED BY DEFAULT AS IDENTITY"));
    assert!(plan.create_sql.contains("\"code\" varchar(32) NOT NULL"));
    assert!(plan.create_sql.contains("PRIMARY KEY (\"id\")"));
    assert!(plan.constraint_notes.iter().any(|n| n.contains("uk_code")));
    assert!(plan.constraint_notes.iter().any(|n| n.contains("fk_owner")));
    assert!(plan.columns.iter().any(|c| c.notes.iter().any(|n| n.contains("默认值"))));

    // set 类型需人工决定，计划不可执行
    let mut weird = sample_table();
    weird.columns.push(ColumnSchema::new("tags", "set('a','b')"));
    let plan2 = plan_migration("mysql", "postgres", &weird, None).unwrap();
    assert!(!plan2.executable);
    assert!(plan2.columns.last().unwrap().needs_decision);

    // 同种类拒绝
    assert!(plan_migration("mysql", "mysql", &sample_table(), None).is_err());
    // 核对
    let rows = vec![vec![json!(1), json!("a")], vec![json!(2), json!("b")]];
    assert!(verify_migration(&rows, &rows).matched);
    assert!(!verify_migration(&rows, &[]).matched);
    // D05 指纹核对行序无关；切换语句旧表保留
    let hashes: Vec<String> = rows.iter().map(|r| row_fingerprint(r)).collect();
    let mut reversed = hashes.clone();
    reversed.reverse();
    assert!(verify_migration_fingerprints(&hashes, &reversed).matched);
    assert!(!verify_migration_fingerprints(&hashes, &hashes[..1]).matched);
    let mysql = migration_switch_sql("mysql", Some("shop"), "orders",
        "orders__lm_staging_1", "orders__lm_rollback_1", true);
    assert_eq!(mysql.len(), 1);
    assert!(mysql[0].contains("orders__lm_rollback_1"), "{}", mysql[0]);
    let pg = migration_switch_sql("postgres", Some("public"), "orders",
        "orders__lm_staging_1", "orders__lm_rollback_1", true);
    assert_eq!(pg.len(), 2);
    assert!(pg[0].contains("orders__lm_rollback_1"), "{}", pg[0]);
    assert!(migration_rollback_sql("postgres", Some("public"), "orders",
        "orders__lm_rollback_1").contains("orders"));
    let staging_sql = migration_create_sql(&plan, Some("public"), "orders__lm_staging_1");
    assert!(staging_sql.contains("orders__lm_staging_1"), "{staging_sql}");
    assert!(staging_sql.contains("PRIMARY KEY"));
}

#[test]
fn explain_guards_writes_and_parses_plans() {
    // 估算不运行写入；ANALYZE 拒绝写入
    assert_eq!(
        explain_sql("postgres", "UPDATE t SET a=1", false).unwrap(),
        "EXPLAIN (FORMAT JSON) UPDATE t SET a=1"
    );
    assert!(explain_sql("postgres", "UPDATE t SET a=1", true).is_err());
    assert!(explain_sql("mysql", "DELETE FROM t", true).is_err());
    assert_eq!(
        explain_sql("sqlite", "SELECT * FROM t", false).unwrap(),
        "EXPLAIN QUERY PLAN SELECT * FROM t"
    );

    let pg_result = QueryResult::new(
        vec!["QUERY PLAN".into()],
        vec![vec![json!([{
            "Plan": {
                "Node Type": "Index Scan",
                "Relation Name": "orders",
                "Index Name": "idx_code",
                "Plan Rows": 5,
                "Total Cost": 8.3,
                "Actual Rows": 4,
                "Actual Total Time": 0.12,
                "Plans": [{"Node Type": "Seq Scan", "Relation Name": "users", "Plan Rows": 100, "Total Cost": 20.0}]
            }
        }])]],
    );
    let plan = parse_explain_result("postgres", "SELECT ...", true, &pg_result).unwrap();
    assert_eq!(plan.mode, "actual");
    assert_eq!(plan.roots[0].scan_type, "index_scan");
    assert_eq!(plan.roots[0].index.as_deref(), Some("idx_code"));
    assert_eq!(plan.roots[0].children[0].scan_type, "seq_scan");

    let sqlite_result = QueryResult::new(
        vec!["id".into(), "parent".into(), "notused".into(), "detail".into()],
        vec![
            vec![json!(2), json!(0), json!(0), json!("SCAN orders")],
            vec![json!(3), json!(0), json!(0), json!("SEARCH users USING INDEX idx_id (id=?)")],
        ],
    );
    let plan2 = parse_explain_result("sqlite", "SELECT ...", false, &sqlite_result).unwrap();
    assert_eq!(plan2.mode, "estimate");
    assert_eq!(plan2.roots[0].scan_type, "seq_scan");
    assert_eq!(plan2.roots[1].index.as_deref(), Some("idx_id"));

    // 多结果集：SQLServer SHOWPLAN 三段（计划在中间段）合并解析
    let xml = "<ShowPlanXML><RelOp PhysicalOp=\"Table Scan\" LogicalOp=\"Table Scan\" EstimateRows=\"42\" EstimatedTotalSubtreeCost=\"1.5\"></RelOp></ShowPlanXML>";
    let segments = vec![
        QueryResult::new(vec![], vec![]),
        QueryResult::new(vec!["Microsoft SQL Server 2005 XML Showplan".into()], vec![vec![json!(xml)]]),
        QueryResult::new(vec![], vec![]),
    ];
    let plan3 = parse_explain_results("sql_server", "SELECT * FROM t", false, &segments).unwrap();
    assert_eq!(plan3.roots.len(), 1);
    assert_eq!(plan3.roots[0].label, "Table Scan");
    assert_eq!(plan3.roots[0].estimated_rows, Some(42.0));
    assert!(parse_explain_results("sql_server", "SELECT 1", false, &[]).is_err());
    assert!(parse_explain_results(
        "sql_server",
        "SELECT 1",
        false,
        &[QueryResult::new(vec![], vec![])]
    )
    .is_err());

    let cmp = compare_plans(&plan, &plan2);
    assert_eq!(cmp.before_seq_scans, 1);
    assert!(cmp.summary.iter().any(|s| s.contains("全表扫描")));
}

#[test]
fn test_data_deterministic_unique_fk_and_cleanup() {
    let table = sample_table();
    let rules = vec![TestDataColumnRule {
        column: "owner_id".into(),
        fk_pool: vec![json!(11), json!(22)],
        ..Default::default()
    }];
    let batch1 = generate_test_data("mysql", Some("shop"), &table, 5, 42, &rules).unwrap();
    let batch2 = generate_test_data("mysql", Some("shop"), &table, 5, 42, &rules).unwrap();
    assert_eq!(batch1.rows, batch2.rows, "固定种子可重复");
    // 自增主键不生成
    assert!(!batch1.columns.contains(&"id".to_string()));
    // 唯一列 code 不重复
    let code_idx = batch1.columns.iter().position(|c| c == "code").unwrap();
    let codes: std::collections::HashSet<String> = batch1
        .rows
        .iter()
        .map(|r| r[code_idx].as_str().unwrap().to_string())
        .collect();
    assert_eq!(codes.len(), 5);
    // 外键只取池内值
    let owner_idx = batch1.columns.iter().position(|c| c == "owner_id").unwrap();
    assert!(batch1.rows.iter().all(|r| r[owner_idx] == json!(11) || r[owner_idx] == json!(22)));
    assert!(batch1.insert_sql[0].starts_with("INSERT INTO `shop`.`orders`"));
    // 自增主键无生成值时不给假清理语句
    assert!(batch1.cleanup_sql.is_none());

    // 非自增主键可清理
    let mut table2 = sample_table();
    table2.columns[0].auto_increment = false;
    let batch3 = generate_test_data("postgres", Some("public"), &table2, 3, 7, &rules).unwrap();
    assert!(batch3.cleanup_sql.as_deref().unwrap().starts_with("DELETE FROM \"public\".\"orders\" WHERE \"id\" IN ("));

    // 外键必填无池报错
    let mut table3 = sample_table();
    table3.columns[4].nullable = false;
    assert!(generate_test_data("mysql", None, &table3, 3, 1, &[]).is_err());
}

#[test]
fn batch_edit_pk_located_preview_conflict_and_paste() {
    let mut set = ChangeSet::new();
    let pk = vec![("id".to_string(), json!(7))];
    set.record(pk.clone(), "amount", json!(10), json!(12)).unwrap();
    set.record(pk.clone(), "amount", json!(12), json!(15)).unwrap();
    // 保留最初旧值
    assert_eq!(set.rows[0].changes[0].old_value, json!(10));
    assert_eq!(set.rows[0].changes[0].new_value, json!(15));
    let sql = preview_change_sql("mysql", Some("shop"), "orders", &set.rows[0]).unwrap();
    assert_eq!(
        sql,
        "UPDATE `shop`.`orders` SET `amount` = 15 WHERE `id` = 7 AND `amount` = 10"
    );
    // 改回原值移除
    set.record(pk.clone(), "amount", json!(15), json!(10)).unwrap();
    assert!(set.rows.is_empty());

    // 粘贴 TSV 到当前页，按主键定位、跳过主键列
    let columns = vec!["id".to_string(), "code".to_string(), "amount".to_string()];
    let page = vec![
        vec![json!(1), json!("a"), json!(10)],
        vec![json!(2), json!("b"), json!(20)],
    ];
    let applied = paste_into_changeset(
        &mut set,
        &columns,
        &["id".to_string()],
        &page,
        0,
        1,
        "a2\t11\nb2\tNULL",
    )
    .unwrap();
    assert_eq!(applied, 4);
    assert_eq!(set.rows.len(), 2);
    assert_eq!(set.rows[1].changes[1].new_value, Value::Null);
    // 单行撤回
    assert!(set.revert_row(&[("id".to_string(), json!(1))]));
    assert_eq!(set.rows.len(), 1);
    // 失败保留待处理
    let key = set.rows[0].key();
    set.apply_outcomes(&[(key, false, Some("冲突：行已被他人修改".into()))]);
    assert_eq!(set.rows.len(), 1);
    assert_eq!(set.rows[0].status, "conflict");
    // 无主键拒绝
    assert!(set.record(vec![], "x", json!(1), json!(2)).is_err());
}

#[test]
fn backup_manifest_verify_retention_and_due() {
    let content = b"-- backup sql";
    let manifest = BackupManifest {
        id: "b1".into(),
        asset_name: "生产库".into(),
        kind: "mysql".into(),
        server_version: Some("8.0.36".into()),
        schema: Some("shop".into()),
        scope: BackupScope::default(),
        file: "b1.sql".into(),
        bytes: content.len() as u64,
        checksum: fnv1a_hex(content), sha256: String::new(),
        table_rows: vec![("orders".into(), 100)],
        index_count: 3,
        constraint_count: 1,
        trigger_count: 1,
        created_at: 1000,
        plan_id: Some("p1".into()), asset_id: Some("a1".into()), manual: false,
    };
    assert!(verify_backup_file(&manifest, content).is_ok());
    assert!(verify_backup_file(&manifest, b"tampered!").is_err());

    let verify = verify_restore(&manifest, &[("orders".into(), 100)], 3, 1, 1);
    assert!(verify.matched);
    let bad = verify_restore(&manifest, &[("orders".into(), 99)], 2, 1, 0);
    assert!(!bad.matched);
    assert_eq!(bad.notes.len(), 3);

    let mut older = manifest.clone();
    older.id = "b0".into();
    older.created_at = 500;

    let plan = BackupPlan {
        id: "p1".into(),
        asset_id: "a1".into(),
        asset_name: "生产库".into(),
        schema: Some("shop".into()),
        scope: BackupScope::default(),
        dir: "/tmp/backups".into(),
        interval_hours: 24,
        keep: 7,
        last_run_at: Some(0),
        enabled: true,
        version: 0,
    };
    assert!(!backup_plan_due(&plan, 3600));
    assert!(backup_plan_due(&plan, 24 * 3600));
    // D02：只清同计划自动备份；手工/异计划/旧清单受保护
    let mut keep1 = plan.clone();
    keep1.keep = 1;
    let mut manual = older.clone();
    manual.id = "manual".into();
    manual.manual = true;
    manual.plan_id = None;
    let mut other_plan = older.clone();
    other_plan.id = "other".into();
    other_plan.plan_id = Some("p2".into());
    let mut legacy: BackupManifest = serde_json::from_value(serde_json::json!({
        "id": "legacy", "asset_name": "生产库", "kind": "mysql",
        "scope": {"tables": [], "include_structure": true, "include_data": true},
        "file": "legacy.sql", "bytes": 1, "checksum": "x", "created_at": 1
    })).unwrap();
    assert!(legacy.manual && legacy.plan_id.is_none(), "旧清单默认保护");
    legacy.created_at = 1;
    assert_eq!(
        backups_to_prune_for_plan(
            &[manifest.clone(), older, manual, other_plan, legacy], &keep1),
        vec!["b0"]);
    // D01：未知字段拒绝，tables:null 拒绝、[] 为整库
    assert!(serde_json::from_value::<BackupScope>(serde_json::json!(
        {"tables": [], "structure": true, "data": false})).is_err());
    assert!(serde_json::from_value::<BackupScope>(serde_json::json!(
        {"tables": null, "include_structure": true, "include_data": false})).is_err());
    let scope: BackupScope = serde_json::from_value(serde_json::json!(
        {"tables": [], "include_structure": true, "include_data": false})).unwrap();
    assert!(scope.tables.is_empty() && scope.include_structure && !scope.include_data);
    assert!(serde_json::from_value::<BackupPlan>(serde_json::json!({
        "id": "p", "asset_id": "a", "scope": {}, "dir": "/tmp", "retain": 7
    })).is_err(), "retain 误传必须报错而不是静默失效");
}

/// 外部验证用：写出样本 xlsx 供 openpyxl/Excel 打开核对（默认忽略）。
#[test]
#[ignore]
fn xlsx_dump_for_external_check() {
    let sheet = XlsxSheet {
        name: "订单".into(),
        columns: vec!["id".into(), "code".into(), "created".into()],
        rows: vec![vec![json!("202612345678901234"), json!("007"), json!("2026-01-02")]],
        text_columns: vec!["id".into(), "code".into()],
        date_columns: vec!["created".into()],
    };
    std::fs::write("/tmp/lmdesk-workbench-check.xlsx", write_xlsx(&[sheet]).unwrap()).unwrap();
}
