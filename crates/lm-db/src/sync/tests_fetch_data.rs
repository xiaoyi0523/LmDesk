use super::*;
use super::tests_common::*;

// --- fetch_schema -----------------------------------------------------

/// 按序返回预置结果集的假驱动（验证 PG/SQLite 解析）。
struct CannedDriver {
    kind: &'static str,
    results: Mutex<VecDeque<QueryResult>>,
    calls: Mutex<Vec<String>>,
}

impl CannedDriver {
    fn new(kind: &'static str, results: Vec<QueryResult>) -> Self {
        CannedDriver {
            kind,
            results: Mutex::new(results.into()),
            calls: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait::async_trait]
impl DbDriver for CannedDriver {
    fn kind(&self) -> &'static str {
        self.kind
    }
    async fn test_connection(&self, _p: &ConnectionParams) -> Result<()> {
        Ok(())
    }
    async fn metadata_tree(&self, _p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        Ok(Vec::new())
    }
    async fn table_page(
        &self,
        _p: &ConnectionParams,
        _schema: Option<&str>,
        _table: &str,
        _page: u32,
        _page_size: u32,
    ) -> Result<TablePage> {
        Ok(TablePage::default())
    }
    async fn execute(&self, _p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        self.calls.lock().unwrap().push(sql.to_string());
        Ok(vec![self
            .results
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_default()])
    }
}

fn result(rows: Vec<Vec<Value>>) -> QueryResult {
    QueryResult::new(Vec::new(), rows)
}

#[test]
fn fetch_schema_postgres_parsing() {
    let driver = CannedDriver::new(
        "postgres",
        vec![
            result(vec![vec![json!("public")]]),
            result(vec![
                vec![
                    json!("users"), json!("id"), json!("integer"), json!(true),
                    json!("nextval('users_id_seq'::regclass)"), json!(""),
                    Value::Null, json!("用户表"), json!(true),
                ],
                vec![
                    json!("users"), json!("email"), json!("character varying(255)"),
                    json!(false), json!("'a'::character varying"), json!(""),
                    json!("邮箱"), json!("用户表"), json!(false),
                ],
                vec![
                    json!("users"), json!("org_id"), json!("bigint"), json!(false),
                    Value::Null, json!(""), Value::Null, json!("用户表"), json!(false),
                ],
            ]),
            result(vec![vec![
                json!("users"), json!("idx_email"), json!(false), json!("email"),
            ]]),
            result(vec![vec![
                json!("users"), json!("fk_org"), json!("org_id"), json!("orgs"),
                json!("id"), json!("c"), json!("a"),
            ]]),
        ],
    );
    let params = ConnectionParams {
        database: Some("appdb".to_string()),
        ..Default::default()
    };
    // schema 缺省走 public，不拿 database 当 schema
    let info = block_on(fetch_schema(&driver, &params, "postgres", None)).unwrap();
    assert_eq!(info.database, "public");
    assert!(driver.calls.lock().unwrap()[0].contains("'public'"));
    assert_eq!(info.tables.len(), 1);
    let users = &info.tables[0];
    assert_eq!(users.primary_key_columns(), vec!["id".to_string()]);
    assert!(users.columns[0].auto_increment, "nextval 默认值应识别为自增");
    assert!(!users.columns[0].nullable);
    assert_eq!(users.columns[1].comment.as_deref(), Some("邮箱"));
    assert_eq!(users.comment.as_deref(), Some("用户表"));
    assert_eq!(users.indexes.len(), 1);
    assert!(!users.indexes[0].unique);
    assert_eq!(users.foreign_keys[0].on_delete.as_deref(), Some("CASCADE"));
    assert_eq!(users.foreign_keys[0].on_update.as_deref(), Some("NO ACTION"));
}

#[test]
fn fetch_schema_sqlite_parsing() {
    let create_users =
        "CREATE TABLE users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL)";
    let driver = CannedDriver::new(
        "sqlite",
        vec![
            result(vec![vec![json!(0), json!("main"), json!("/tmp/x.db")]]),
            result(vec![
                vec![
                    json!("users"), json!("id"), json!("INTEGER"), json!(0),
                    Value::Null, json!(1), json!(create_users),
                ],
                vec![
                    json!("users"), json!("name"), json!("TEXT"), json!(1),
                    json!("'anon'"), json!(0), json!(create_users),
                ],
                vec![
                    json!("posts"), json!("id"), json!("INTEGER"), json!(0),
                    Value::Null, json!(1), json!("CREATE TABLE posts (id INTEGER PRIMARY KEY)"),
                ],
                vec![
                    json!("posts"), json!("user_id"), json!("INTEGER"), json!(0),
                    Value::Null, json!(0), json!("CREATE TABLE posts (id INTEGER PRIMARY KEY)"),
                ],
            ]),
            result(vec![vec![
                json!("users"), json!("idx_name"), json!(0), json!("name"),
            ]]),
            result(vec![vec![
                json!("posts"), json!(0), json!("users"), json!("user_id"),
                Value::Null, json!("CASCADE"), json!("NO ACTION"),
            ]]),
        ],
    );
    let info = block_on(fetch_schema(
        &driver,
        &ConnectionParams::default(),
        "sqlite",
        None,
    ))
    .unwrap();
    assert_eq!(info.database, "main");
    let users = info.table("users").unwrap();
    assert!(users.columns[0].primary_key);
    assert!(users.columns[0].auto_increment);
    assert!(!users.columns[0].nullable, "主键列按不可空呈现");
    assert_eq!(users.columns[1].default.as_deref(), Some("'anon'"));
    let posts = info.table("posts").unwrap();
    assert_eq!(posts.foreign_keys.len(), 1);
    assert_eq!(posts.foreign_keys[0].name, "fk_posts_0");
    // "to" 为空时按被引用表主键补齐
    assert_eq!(posts.foreign_keys[0].ref_columns, vec!["id".to_string()]);
    assert_eq!(posts.foreign_keys[0].on_delete.as_deref(), Some("CASCADE"));
}

#[test]
fn fetch_schema_unsupported_and_missing_database() {
    // redis 结构拉取走 SCAN 前缀分组（空结果 = 空结构）
    let driver = CannedDriver::new("redis", vec![result(vec![])]);
    let info = block_on(fetch_schema(
        &driver,
        &ConnectionParams::default(),
        "redis",
        None,
    ))
    .unwrap();
    assert!(info.tables.is_empty());
    // 未知种类仍 Unsupported
    let driver = CannedDriver::new("ssh", vec![]);
    assert!(matches!(
        block_on(fetch_schema(&driver, &ConnectionParams::default(), "ssh", None)),
        Err(DbError::Unsupported(_))
    ));
    // MySQL 库不存在：存在性校验返回空 → Query 错误而非空结构
    let driver = CannedDriver::new("mysql", vec![result(vec![])]);
    let err = block_on(fetch_schema(
        &driver,
        &ConnectionParams::default(),
        "mysql",
        Some("nope"),
    ))
    .unwrap_err();
    assert!(matches!(err, DbError::Query(ref msg) if msg.contains("不存在")), "{err:?}");
}

// --- compare_data -----------------------------------------------------

/// 内存假驱动（MySQL 形状）：按 p.database 区分源/目标，
/// execute 按 SQL 特征合成 information_schema 结果，table_page 分页切片。
struct MockDriver {
    schemas: HashMap<String, Vec<TableSchema>>,
    data: HashMap<(String, String), (Vec<String>, Vec<Vec<Value>>)>,
}

impl MockDriver {
    fn tables(&self, p: &ConnectionParams) -> Vec<TableSchema> {
        self.schemas
            .get(p.database.as_deref().unwrap_or_default())
            .cloned()
            .unwrap_or_default()
    }
}

#[async_trait::async_trait]
impl DbDriver for MockDriver {
    fn kind(&self) -> &'static str {
        "mysql"
    }
    async fn test_connection(&self, _p: &ConnectionParams) -> Result<()> {
        Ok(())
    }
    async fn metadata_tree(&self, _p: &ConnectionParams) -> Result<Vec<TreeNode>> {
        Ok(Vec::new())
    }
    async fn table_page(
        &self,
        p: &ConnectionParams,
        _schema: Option<&str>,
        table: &str,
        page: u32,
        page_size: u32,
    ) -> Result<TablePage> {
        let key = (
            p.database.clone().unwrap_or_default(),
            table.to_string(),
        );
        let (columns, rows) = self.data.get(&key).cloned().unwrap_or_default();
        let start = ((page.max(1) - 1) * page_size) as usize;
        let page_rows: Vec<Vec<Value>> = rows
            .iter()
            .skip(start)
            .take(page_size as usize)
            .cloned()
            .collect();
        Ok(TablePage::new(columns, page_rows, rows.len() as i64))
    }
    async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>> {
        let db = p.database.clone().unwrap_or_default();
        let tables = self.tables(p);
        let rows: Vec<Vec<Value>> = if sql.contains("information_schema.SCHEMATA") {
            if self.schemas.contains_key(&db) {
                vec![vec![json!(db)]]
            } else {
                vec![]
            }
        } else if sql.contains("information_schema.COLUMNS") {
            tables
                .iter()
                .flat_map(|t| {
                    t.columns.iter().map(move |c| {
                        // 模拟真实 MySQL：COLUMN_DEFAULT 是裸字面值
                        let default = match &c.default {
                            None => Value::Null,
                            Some(d)
                                if d.starts_with('\'') && d.ends_with('\'') && d.len() >= 2 =>
                            {
                                json!(d[1..d.len() - 1].replace("''", "'"))
                            }
                            Some(d) => json!(d),
                        };
                        vec![
                            json!(t.name),
                            json!(c.name),
                            json!(c.data_type),
                            json!(if c.nullable { "YES" } else { "NO" }),
                            default,
                            json!(if c.primary_key { "PRI" } else { "" }),
                            json!(if c.auto_increment { "auto_increment" } else { "" }),
                            json!(c.comment.clone().unwrap_or_default()),
                        ]
                    })
                })
                .collect()
        } else if sql.contains("information_schema.STATISTICS") {
            tables
                .iter()
                .flat_map(|t| {
                    t.indexes.iter().flat_map(move |index| {
                        index.columns.iter().map(move |column| {
                            vec![
                                json!(t.name),
                                json!(index.name),
                                json!(if index.unique { 0 } else { 1 }),
                                json!(column),
                            ]
                        })
                    })
                })
                .collect()
        } else if sql.contains("KEY_COLUMN_USAGE") {
            tables
                .iter()
                .flat_map(|t| {
                    t.foreign_keys.iter().flat_map(move |fk| {
                        fk.columns
                            .iter()
                            .zip(&fk.ref_columns)
                            .map(move |(column, ref_column)| {
                                vec![
                                    json!(t.name),
                                    json!(fk.name),
                                    json!(column),
                                    json!(fk.ref_table),
                                    json!(ref_column),
                                    fk.on_delete.clone().map(Value::String).unwrap_or(Value::Null),
                                    fk.on_update.clone().map(Value::String).unwrap_or(Value::Null),
                                ]
                            })
                    })
                })
                .collect()
        } else {
            vec![]
        };
        Ok(vec![result(rows)])
    }
}

fn params(database: &str) -> ConnectionParams {
    ConnectionParams {
        database: Some(database.to_string()),
        ..Default::default()
    }
}

fn users_table() -> TableSchema {
    table(
        "users",
        vec![
            pk_col("id", "bigint"),
            col("name", "varchar(64)"),
            col("age", "int"),
            col("active", "tinyint(1)"),
        ],
    )
}

#[test]
fn compare_data_insert_update_delete_with_escaping() {
    let columns = vec![
        "id".to_string(),
        "name".to_string(),
        "age".to_string(),
        "active".to_string(),
    ];
    let mut schemas = HashMap::new();
    schemas.insert("srcdb".to_string(), vec![users_table()]);
    schemas.insert("tgtdb".to_string(), vec![users_table()]);
    let mut data = HashMap::new();
    data.insert(
        ("srcdb".to_string(), "users".to_string()),
        (
            columns.clone(),
            vec![
                vec![json!(1), json!("O'Brien\\path"), json!(30), json!(true)],
                vec![json!(2), json!("bob"), json!(25), json!(false)],
                vec![json!(3), json!("new"), Value::Null, json!(true)],
            ],
        ),
    );
    data.insert(
        ("tgtdb".to_string(), "users".to_string()),
        (
            columns,
            vec![
                // active 以 1/0 返回，与源 true/false 等值，不产生假更新
                vec![json!(1), json!("old"), json!(30), json!(1)],
                vec![json!(2), json!("bob"), json!(25), json!(0)],
                vec![json!(4), json!("gone"), json!(40), json!(true)],
            ],
        ),
    );
    let driver = MockDriver { schemas, data };
    let diffs = block_on(compare_data(
        &driver,
        &params("srcdb"),
        &driver,
        &params("tgtdb"),
        "mysql",
        None,
        None,
        &["users".to_string()],
        false,
    ))
    .unwrap();
    assert_eq!(diffs.len(), 1);
    let diff = &diffs[0];
    assert_eq!(diff.primary_key, vec!["id".to_string()]);
    assert!(diff.warning.is_none(), "{:?}", diff.warning);
    assert_eq!(
        categories(&diff.items),
        vec!["delete_row", "update_row", "insert_row"]
    );
    assert_eq!(diff.items[0].sql, "DELETE FROM `users` WHERE `id` = 4;");
    // 只 SET 变化列；单引号双写 + 反斜杠双写（MySQL 转义）
    assert_eq!(
        diff.items[1].sql,
        "UPDATE `users` SET `name` = 'O''Brien\\\\path' WHERE `id` = 1;"
    );
    assert!(diff.items[1].description.contains("变化列：name"));
    assert_eq!(
        diff.items[2].sql,
        "INSERT INTO `users` (`id`, `name`, `age`, `active`) VALUES (3, 'new', NULL, true);"
    );
}

#[test]
fn d07_composite_pk_control_char_no_collision() {
    // 报告原例：源 ("a\u{1f}str:b","c") 目标 ("a","b\u{1f}str:c")
    // 旧拼接同键误生成 UPDATE；元组键应生成 delete + insert。
    let schema = || table("kv", vec![
        pk_col("a", "varchar(64)"), pk_col("b", "varchar(64)"), col("v", "int"),
    ]);
    let mut schemas = HashMap::new();
    schemas.insert("srcdb".to_string(), vec![schema()]);
    schemas.insert("tgtdb".to_string(), vec![schema()]);
    let columns = vec!["a".to_string(), "b".to_string(), "v".to_string()];
    let mut data = HashMap::new();
    data.insert(("srcdb".to_string(), "kv".to_string()),
        (columns.clone(), vec![vec![json!("a\u{1f}str:b"), json!("c"), json!(1)]]));
    data.insert(("tgtdb".to_string(), "kv".to_string()),
        (columns, vec![vec![json!("a"), json!("b\u{1f}str:c"), json!(2)]]));
    let driver = MockDriver { schemas, data };
    let diffs = block_on(compare_data(
        &driver, &params("srcdb"), &driver, &params("tgtdb"),
        "mysql", None, None, &["kv".to_string()], false)).unwrap();
    assert_eq!(categories(&diffs[0].items), vec!["delete_row", "insert_row"],
        "{:?}", diffs[0].items.iter().map(|i| &i.sql).collect::<Vec<_>>());
}

#[test]
fn compare_data_no_pk_warning_and_full_replace() {
    let logs = || table("logs", vec![col("msg", "varchar(64)"), col("n", "int")]);
    let mut schemas = HashMap::new();
    schemas.insert("srcdb".to_string(), vec![logs()]);
    schemas.insert("tgtdb".to_string(), vec![logs()]);
    let mut data = HashMap::new();
    data.insert(
        ("srcdb".to_string(), "logs".to_string()),
        (
            vec!["msg".to_string(), "n".to_string()],
            vec![vec![json!("a"), json!(1)], vec![json!("b"), json!(2)]],
        ),
    );
    data.insert(
        ("tgtdb".to_string(), "logs".to_string()),
        (
            vec!["msg".to_string(), "n".to_string()],
            vec![vec![json!("x"), json!(9)]],
        ),
    );
    let driver = MockDriver { schemas, data };

    let diffs = block_on(compare_data(
        &driver,
        &params("srcdb"),
        &driver,
        &params("tgtdb"),
        "mysql",
        None,
        None,
        &[],
        false,
    ))
    .unwrap();
    assert_eq!(diffs.len(), 1, "tables 为空时对比源中全部表");
    assert!(diffs[0].primary_key.is_empty());
    assert!(diffs[0].items.is_empty());
    assert!(diffs[0].warning.as_deref().unwrap().contains("无主键"));

    let diffs = block_on(compare_data(
        &driver,
        &params("srcdb"),
        &driver,
        &params("tgtdb"),
        "mysql",
        None,
        None,
        &[],
        true,
    ))
    .unwrap();
    assert_eq!(categories(&diffs[0].items), vec!["full_replace"]);
    let sql = &diffs[0].items[0].sql;
    // A05: 事务内 DELETE + INSERT
    assert!(
        sql.starts_with("START TRANSACTION;") || sql.starts_with("BEGIN;"),
        "{sql}"
    );
    assert!(sql.contains("DELETE FROM `logs`;"), "{sql}");
    assert!(
        sql.contains("INSERT INTO `logs` (`msg`, `n`) VALUES ('a', 1), ('b', 2);"),
        "{sql}"
    );
    assert!(sql.contains("COMMIT;"), "{sql}");
    assert!(diffs[0].warning.as_deref().unwrap().contains("全量替换"));
}

#[test]
fn compare_data_missing_table_and_column_warnings() {
    let mut schemas = HashMap::new();
    schemas.insert(
        "srcdb".to_string(),
        vec![
            table("users", vec![pk_col("id", "bigint"), col("email", "varchar(64)")]),
            table("ghost", vec![pk_col("id", "bigint")]),
        ],
    );
    schemas.insert(
        "tgtdb".to_string(),
        vec![table("users", vec![pk_col("id", "bigint")])],
    );
    let mut data = HashMap::new();
    data.insert(
        ("srcdb".to_string(), "users".to_string()),
        (
            vec!["id".to_string(), "email".to_string()],
            vec![vec![json!(1), json!("a@b.c")]],
        ),
    );
    data.insert(
        ("tgtdb".to_string(), "users".to_string()),
        (vec!["id".to_string()], vec![vec![json!(1)]]),
    );
    let driver = MockDriver { schemas, data };
    let diffs = block_on(compare_data(
        &driver,
        &params("srcdb"),
        &driver,
        &params("tgtdb"),
        "mysql",
        None,
        None,
        &["users".to_string(), "ghost".to_string()],
        false,
    ))
    .unwrap();
    assert_eq!(diffs.len(), 2);
    assert!(diffs[0].items.is_empty(), "共有列 id 相同，无行差异");
    assert!(diffs[0].warning.as_deref().unwrap().contains("缺少列 email"));
    assert!(diffs[1].items.is_empty());
    assert!(diffs[1]
        .warning
        .as_deref()
        .unwrap()
        .contains("目标中不存在表 ghost"));
}

#[test]
fn compare_data_pagination_over_1000_rows() {
    let big = || table("big", vec![pk_col("id", "bigint"), col("v", "int")]);
    let mut schemas = HashMap::new();
    schemas.insert("srcdb".to_string(), vec![big()]);
    schemas.insert("tgtdb".to_string(), vec![big()]);
    let src_rows: Vec<Vec<Value>> = (1..=1005).map(|i| vec![json!(i), json!(i * 10)]).collect();
    let mut data = HashMap::new();
    data.insert(
        ("srcdb".to_string(), "big".to_string()),
        (vec!["id".to_string(), "v".to_string()], src_rows),
    );
    data.insert(
        ("tgtdb".to_string(), "big".to_string()),
        (vec!["id".to_string(), "v".to_string()], vec![]),
    );
    let driver = MockDriver { schemas, data };
    let diffs = block_on(compare_data(
        &driver,
        &params("srcdb"),
        &driver,
        &params("tgtdb"),
        "mysql",
        None,
        None,
        &["big".to_string()],
        false,
    ))
    .unwrap();
    assert_eq!(diffs[0].items.len(), 1005);
    assert!(diffs[0].items.iter().all(|i| i.category == "insert_row"));
}

#[test]
fn compare_data_unknown_kind_unsupported() {
    let driver = MockDriver {
        schemas: HashMap::new(),
        data: HashMap::new(),
    };
    assert!(matches!(
        block_on(compare_data(
            &driver,
            &params("a"),
            &driver,
            &params("b"),
            "ssh",
            None,
            None,
            &[],
            false,
        )),
        Err(DbError::Unsupported(_))
    ));
}

#[test]
fn value_key_normalization() {
    // 数值列：1 / 1.0 / "1.00" 同键
    assert_eq!(value_key(&json!(1), "decimal(10,2)"), value_key(&json!(1.0), "decimal(10,2)"));
    assert_eq!(
        value_key(&json!("1.00"), "decimal(10,2)"),
        value_key(&json!(1), "decimal(10,2)")
    );
    // 字符串列严格原文："001" 与 "1" 不同
    assert_ne!(value_key(&json!("001"), "varchar(8)"), value_key(&json!("1"), "varchar(8)"));
    // 布尔列：true / 1 / "true" 同键
    assert_eq!(value_key(&json!(true), "boolean"), value_key(&json!(1), "boolean"));
    assert_eq!(value_key(&json!("true"), "tinyint(1)"), value_key(&json!(true), "tinyint(1)"));
    assert_eq!(value_key(&Value::Null, "int"), "null");
}

#[test]
fn models_serde_roundtrip() {
    let info = schema_info("app", vec![users_table()]);
    let json_text = serde_json::to_string(&info).unwrap();
    assert_eq!(serde_json::from_str::<SchemaInfo>(&json_text).unwrap(), info);

    let diff = TableDataDiff {
        table: "users".to_string(),
        primary_key: vec!["id".to_string()],
        items: vec![sync_item(
            "insert_row",
            "users",
            "id=1",
            "插入行".to_string(),
            "INSERT INTO `users` (`id`) VALUES (1);".to_string(),
        )],
        warning: Some("示例".to_string()),
    };
    let json_text = serde_json::to_string(&diff).unwrap();
    assert_eq!(serde_json::from_str::<TableDataDiff>(&json_text).unwrap(), diff);
}
