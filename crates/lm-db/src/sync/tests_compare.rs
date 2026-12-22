use super::*;
use super::tests_common::*;

// --- compare_schema ---------------------------------------------------

#[test]
fn compare_create_table_mysql_full_with_topo_order() {
    let mut users = table(
        "users",
        vec![
            ColumnSchema {
                auto_increment: true,
                ..pk_col("id", "bigint")
            },
            ColumnSchema {
                nullable: false,
                default: Some("'anon'".to_string()),
                comment: Some("昵称".to_string()),
                ..col("name", "varchar(64)")
            },
            col("org_id", "bigint"),
        ],
    );
    users.indexes = vec![
        IndexSchema {
            name: "idx_org".to_string(),
            columns: vec!["org_id".to_string()],
            unique: false,
        },
        IndexSchema {
            name: "uk_name".to_string(),
            columns: vec!["name".to_string()],
            unique: true,
        },
    ];
    users.foreign_keys = vec![ForeignKeySchema {
        name: "fk_users_org".to_string(),
        columns: vec!["org_id".to_string()],
        ref_table: "orgs".to_string(),
        ref_columns: vec!["id".to_string()],
        on_delete: Some("CASCADE".to_string()),
        on_update: Some("NO ACTION".to_string()),
    }];
    let orgs = table("orgs", vec![pk_col("id", "bigint")]);
    // 源顺序 users 在前，但外键依赖 orgs，应先建 orgs
    let src = schema_info("app", vec![users, orgs]);
    let tgt = schema_info("app", vec![]);

    let items = compare_schema(&src, &tgt, "mysql");
    assert_eq!(categories(&items), vec!["create_table", "create_table"]);
    assert_eq!(items[0].table, "orgs");
    assert_eq!(items[1].table, "users");
    let sql = &items[1].sql;
    assert!(sql.contains("CREATE TABLE `users` ("), "{sql}");
    assert!(sql.contains("`id` bigint NOT NULL AUTO_INCREMENT"), "{sql}");
    assert!(sql.contains("`name` varchar(64) DEFAULT 'anon' NOT NULL COMMENT '昵称'"), "{sql}");
    assert!(sql.contains("PRIMARY KEY (`id`)"), "{sql}");
    assert!(
        sql.contains(
            "CONSTRAINT `fk_users_org` FOREIGN KEY (`org_id`) REFERENCES `orgs` (`id`) ON DELETE CASCADE"
        ),
        "{sql}"
    );
    assert!(!sql.contains("ON UPDATE"), "NO ACTION 应省略: {sql}");
    assert!(sql.contains("CREATE INDEX `idx_org` ON `users` (`org_id`);"), "{sql}");
    assert!(sql.contains("CREATE UNIQUE INDEX `uk_name` ON `users` (`name`);"), "{sql}");
}

#[test]
fn compare_add_drop_modify_column_mysql() {
    let src = schema_info(
        "app",
        vec![table(
            "users",
            vec![
                pk_col("id", "bigint"),
                ColumnSchema {
                    default: Some("'a@b.c'".to_string()),
                    ..col("email", "varchar(255)")
                },
                ColumnSchema {
                    nullable: false,
                    default: Some("0".to_string()),
                    ..col("age", "int")
                },
            ],
        )],
    );
    let tgt = schema_info(
        "app",
        vec![table(
            "users",
            vec![
                pk_col("id", "bigint"),
                ColumnSchema {
                    nullable: false,
                    default: Some("'x'".to_string()),
                    ..col("email", "varchar(100)")
                },
                col("old_col", "text"),
            ],
        )],
    );
    let items = compare_schema(&src, &tgt, "mysql");
    assert_eq!(
        categories(&items),
        vec!["add_column", "modify_column", "drop_column"]
    );
    assert_eq!(items[0].id, "add_column:users:age");
    assert_eq!(
        items[0].sql,
        "ALTER TABLE `users` ADD COLUMN `age` int DEFAULT 0 NOT NULL;"
    );
    assert!(items[1].description.contains("类型 varchar(100) → varchar(255)"), "{}", items[1].description);
    assert!(items[1].description.contains("可空 否 → 是"), "{}", items[1].description);
    assert_eq!(
        items[1].sql,
        "ALTER TABLE `users` MODIFY COLUMN `email` varchar(255) DEFAULT 'a@b.c' COMMENT '';"
    );
    assert_eq!(items[2].sql, "ALTER TABLE `users` DROP COLUMN `old_col`;");
    assert!(items[2].description.contains("丢失该列数据"));
}

#[test]
fn compare_identical_and_target_extra_table_no_drop() {
    let users = || table("users", vec![pk_col("id", "bigint"), col("name", "varchar(64)")]);
    let src = schema_info("app", vec![users()]);
    let tgt = schema_info(
        "app",
        vec![users(), table("logs", vec![pk_col("id", "bigint")])],
    );
    // 目标多出的表不生成删表项，完全一致时无任何项
    assert!(compare_schema(&src, &tgt, "mysql").is_empty());
}

#[test]
fn compare_index_fk_add_drop_and_definition_change() {
    let cols = || {
        vec![
            pk_col("id", "bigint"),
            col("a", "int"),
            col("b", "int"),
            col("org_id", "bigint"),
        ]
    };
    let mut src_table = table("users", cols());
    src_table.indexes = vec![IndexSchema {
        name: "idx_a".to_string(),
        columns: vec!["a".to_string()],
        unique: true,
    }];
    src_table.foreign_keys = vec![ForeignKeySchema {
        name: "fk_org".to_string(),
        columns: vec!["org_id".to_string()],
        ref_table: "orgs".to_string(),
        ref_columns: vec!["id".to_string()],
        on_delete: Some("CASCADE".to_string()),
        on_update: None,
    }];
    let mut tgt_table = table("users", cols());
    tgt_table.indexes = vec![
        IndexSchema {
            name: "idx_a".to_string(),
            columns: vec!["b".to_string()],
            unique: false,
        },
        IndexSchema {
            name: "idx_old".to_string(),
            columns: vec!["b".to_string()],
            unique: false,
        },
    ];
    tgt_table.foreign_keys = vec![
        ForeignKeySchema {
            name: "fk_org".to_string(),
            columns: vec!["org_id".to_string()],
            ref_table: "orgs".to_string(),
            ref_columns: vec!["id".to_string()],
            on_delete: Some("SET NULL".to_string()),
            on_update: None,
        },
        ForeignKeySchema {
            name: "fk_old".to_string(),
            columns: vec!["org_id".to_string()],
            ref_table: "orgs".to_string(),
            ref_columns: vec!["id".to_string()],
            on_delete: None,
            on_update: None,
        },
    ];
    let items = compare_schema(
        &schema_info("app", vec![src_table]),
        &schema_info("app", vec![tgt_table]),
        "mysql",
    );
    let cats = categories(&items);
    // 阶段顺序：删外键 → 删索引 → 加索引 → 加外键
    assert_eq!(
        cats,
        vec![
            "drop_fk", "drop_fk", "drop_index", "drop_index", "add_index", "add_fk"
        ]
    );
    let add_index = items.iter().find(|i| i.category == "add_index").unwrap();
    assert_eq!(
        add_index.sql,
        "CREATE UNIQUE INDEX `idx_a` ON `users` (`a`);"
    );
    let add_fk = items.iter().find(|i| i.category == "add_fk").unwrap();
    assert!(add_fk.sql.contains("ON DELETE CASCADE"), "{}", add_fk.sql);
    assert!(items
        .iter()
        .any(|i| i.sql == "ALTER TABLE `users` DROP FOREIGN KEY `fk_old`;"));
    assert!(items
        .iter()
        .any(|i| i.sql == "ALTER TABLE `users` DROP INDEX `idx_old`;"));
}

#[test]
fn compare_sqlite_modify_and_fk_rebuild_table() {
    let mut src_table = table(
        "users",
        vec![pk_col("id", "INTEGER"), col("name", "TEXT")],
    );
    src_table.foreign_keys = vec![ForeignKeySchema {
        name: "fk_users_0".to_string(),
        columns: vec!["id".to_string()],
        ref_table: "orgs".to_string(),
        ref_columns: vec!["id".to_string()],
        on_delete: None,
        on_update: None,
    }];
    let tgt_table = table(
        "users",
        vec![pk_col("id", "INTEGER"), col("name", "varchar(10)")],
    );
    let items = compare_schema(
        &schema_info("main", vec![src_table]),
        &schema_info("main", vec![tgt_table]),
        "sqlite",
    );
    let modify = items.iter().find(|i| i.category == "modify_column").unwrap();
    assert!(modify.sql.contains("__lmdesk_new_users"), "{}", modify.sql);
    assert!(modify.sql.contains("INSERT INTO"), "{}", modify.sql);
    assert!(!modify.manual);
    let add_fk = items.iter().find(|i| i.category == "add_fk").unwrap();
    assert!(add_fk.sql.contains("__lmdesk_new_users"), "{}", add_fk.sql);
    assert!(!add_fk.manual);
}

#[test]
fn compare_postgres_serial_create_modify_and_synonyms() {
    let src = schema_info(
        "public",
        vec![table(
            "users",
            vec![
                ColumnSchema {
                    auto_increment: true,
                    default: Some("nextval('users_id_seq'::regclass)".to_string()),
                    ..pk_col("id", "integer")
                },
                ColumnSchema {
                    default: Some("'x'::character varying".to_string()),
                    ..col("email", "character varying(255)")
                },
            ],
        )],
    );
    // 建表：serial 还原，不拼 nextval 默认值
    let items = compare_schema(&src, &schema_info("public", vec![]), "postgres");
    assert_eq!(categories(&items), vec!["create_table"]);
    assert!(items[0].sql.contains("\"id\" serial NOT NULL"), "{}", items[0].sql);
    assert!(!items[0].sql.contains("nextval"), "{}", items[0].sql);

    // 改列：类型/可空/默认值子句组合
    let tgt = schema_info(
        "public",
        vec![table(
            "users",
            vec![
                ColumnSchema {
                    auto_increment: true,
                    default: Some("nextval('users_id_seq'::regclass)".to_string()),
                    ..pk_col("id", "integer")
                },
                ColumnSchema {
                    nullable: false,
                    ..col("email", "character varying(100)")
                },
            ],
        )],
    );
    let items = compare_schema(&src, &tgt, "postgres");
    assert_eq!(categories(&items), vec!["modify_column"]);
    assert_eq!(
        items[0].sql,
        "ALTER TABLE \"users\" ALTER COLUMN \"email\" TYPE character varying(255), \
         ALTER COLUMN \"email\" DROP NOT NULL, \
         ALTER COLUMN \"email\" SET DEFAULT 'x'::character varying;"
    );

    // 同义类型写法不产生假差异
    let src2 = schema_info(
        "public",
        vec![table("t", vec![col("email", "varchar(255)"), col("n", "int")])],
    );
    let tgt2 = schema_info(
        "public",
        vec![table(
            "t",
            vec![col("email", "character varying(255)"), col("n", "integer")],
        )],
    );
    assert!(compare_schema(&src2, &tgt2, "postgres").is_empty());
}

#[test]
fn compare_pk_mismatch_mysql_auto_adjust() {
    let src = schema_info("app", vec![table("users", vec![pk_col("id", "bigint")])]);
    let tgt = schema_info(
        "app",
        vec![table(
            "users",
            vec![ColumnSchema {
                nullable: false,
                ..col("id", "bigint")
            }],
        )],
    );
    let items = compare_schema(&src, &tgt, "mysql");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].category, "modify_column");
    assert_eq!(items[0].id, "modify_column:users:__primary_key__");
    assert!(items[0].sql.contains("ADD PRIMARY KEY"), "{}", items[0].sql);
    assert!(!items[0].manual);
    assert!(items[0].description.contains("主键不一致"));
}

// --- ER 编辑 ----------------------------------------------------------

#[test]
fn alter_sql_generation_per_kind() {
    let email = ColumnSchema {
        nullable: false,
        default: Some("'a@b.c'".to_string()),
        ..col("email", "varchar(255)")
    };
    assert_eq!(
        alter_add_column_sql("mysql", "users", &email).unwrap(),
        "ALTER TABLE `users` ADD COLUMN `email` varchar(255) DEFAULT 'a@b.c' NOT NULL;"
    );
    assert_eq!(
        alter_drop_column_sql("mysql", "users", "email").unwrap(),
        "ALTER TABLE `users` DROP COLUMN `email`;"
    );
    assert!(alter_modify_column_sql("mysql", "users", &email)
        .unwrap()
        .starts_with("ALTER TABLE `users` MODIFY COLUMN `email`"));

    // Postgres 加主键列附带 ADD PRIMARY KEY；改列子句组合
    let id = pk_col("id", "integer");
    assert_eq!(
        alter_add_column_sql("postgres", "users", &id).unwrap(),
        "ALTER TABLE \"users\" ADD COLUMN \"id\" integer NOT NULL, ADD PRIMARY KEY (\"id\");"
    );
    let pg_modify = alter_modify_column_sql("postgres", "users", &email).unwrap();
    assert!(pg_modify.contains("ALTER COLUMN \"email\" TYPE varchar(255)"), "{pg_modify}");
    assert!(pg_modify.contains("ALTER COLUMN \"email\" SET NOT NULL"), "{pg_modify}");
    assert!(pg_modify.contains("SET DEFAULT 'a@b.c'"), "{pg_modify}");

    let fk = ForeignKeySchema {
        name: "fk_org".to_string(),
        columns: vec!["org_id".to_string()],
        ref_table: "orgs".to_string(),
        ref_columns: vec!["id".to_string()],
        on_delete: Some("CASCADE".to_string()),
        on_update: None,
    };
    assert_eq!(
        add_foreign_key_sql("mysql", "users", &fk).unwrap(),
        "ALTER TABLE `users` ADD CONSTRAINT `fk_org` FOREIGN KEY (`org_id`) \
         REFERENCES `orgs` (`id`) ON DELETE CASCADE;"
    );
    assert_eq!(
        drop_foreign_key_sql("postgres", "users", "fk_org").unwrap(),
        "ALTER TABLE \"users\" DROP CONSTRAINT \"fk_org\";"
    );
    assert_eq!(
        drop_foreign_key_sql("mysql", "users", "fk_org").unwrap(),
        "ALTER TABLE `users` DROP FOREIGN KEY `fk_org`;"
    );

    // SQLite：加普通列/删列可以，改列/外键/主键列不支持
    assert_eq!(
        alter_add_column_sql("sqlite", "users", &col("nick", "TEXT")).unwrap(),
        "ALTER TABLE \"users\" ADD COLUMN \"nick\" TEXT;"
    );
    assert!(alter_drop_column_sql("sqlite", "users", "nick").is_ok());
    for result in [
        alter_modify_column_sql("sqlite", "users", &email),
        add_foreign_key_sql("sqlite", "users", &fk),
        drop_foreign_key_sql("sqlite", "users", "fk_org"),
        alter_add_column_sql("sqlite", "users", &pk_col("id", "INTEGER")),
        alter_add_column_sql(
            "sqlite",
            "users",
            &ColumnSchema {
                nullable: false,
                ..col("code", "TEXT")
            },
        ),
    ] {
        assert!(
            matches!(result, Err(DbError::Unsupported(_))),
            "sqlite 应为 Unsupported: {result:?}"
        );
    }

    // 未知种类与空名字
    assert!(matches!(
        alter_add_column_sql("redis", "users", &email),
        Err(DbError::Unsupported(_))
    ));
    assert!(alter_drop_column_sql("mysql", "", "email").is_err());
    assert!(drop_foreign_key_sql("mysql", "users", "").is_err());
}
