use super::*;

#[tokio::test]
pub(super) async fn mock_driver_full_paths() {
    let server = spawn_mock(true);
    let p = mock_params(&server, "cov-mongo-1");
    let driver = MongoDriver;
    driver.test_connection(&p).await.unwrap();
    driver.test_connection(&p).await.unwrap(); // 缓存命中

    let tree = driver.metadata_tree(&p).await.unwrap();
    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].name, "app");
    assert_eq!(tree[0].children.len(), 3);
    // 未指定 database：列全部库，errdb 子节点留空
    let mut all = mock_params(&server, "cov-mongo-all");
    all.database = None;
    let tree = driver.metadata_tree(&all).await.unwrap();
    assert_eq!(tree.len(), 3);
    let errdb = tree.iter().find(|n| n.name == "errdb").unwrap();
    assert!(errdb.children.is_empty());
    let dbs = driver.list_databases(&all).await.unwrap();
    assert_eq!(dbs.len(), 3);
    assert!(dbs[0].has_children);
    let dbs = driver.list_databases(&p).await.unwrap();
    assert_eq!(dbs.len(), 1);

    let tables = driver.list_tables(&p, Some("app"), None).await.unwrap();
    assert_eq!(tables.len(), 3);
    assert_eq!(driver.list_tables(&p, None, None).await.unwrap().len(), 3);
    let mut no_db = mock_params(&server, "cov-mongo-nodb");
    no_db.database = None;
    assert!(driver.list_tables(&no_db, None, None).await.is_err());
    assert!(driver.list_tables(&p, Some("errdb"), None).await.is_err());

    let cols = driver.list_columns(&p, Some("app"), None, "users").await.unwrap();
    let names: Vec<&str> = cols.iter().map(|n| n.name.as_str()).collect();
    assert!(names.contains(&"name") && names.contains(&"blob"));
    let name_col = cols.iter().find(|n| n.name == "name").unwrap();
    assert_eq!(name_col.comment.as_deref(), Some("string · 2/2"));
    let age_col = cols.iter().find(|n| n.name == "age").unwrap();
    assert_eq!(age_col.comment.as_deref(), Some("int|string · 2/2"));
    assert!(driver.list_columns(&no_db, None, None, "users").await.is_err());

    // table_page / find_documents
    let page = driver.table_page(&p, Some("app"), "users", 1, 2).await.unwrap();
    assert_eq!(page.rows.len(), 2);
    assert_eq!(page.total, 5);
    let page = driver.table_page(&p, None, "users", 3, 2).await.unwrap();
    assert_eq!(page.rows.len(), 1);
    assert!(driver.table_page(&no_db, None, "users", 1, 2).await.is_err());
    let page = driver
        .find_documents(&p, "app", "users", json!({"age": {"$gt": 20}}), 1, 10)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 5);
    assert!(driver
        .find_documents(&p, "app", "users", json!([1]), 1, 10)
        .await
        .is_err());
    assert!(driver
        .find_documents(&p, "app", "users", json!({"__error": 1}), 1, 10)
        .await
        .is_err());
    // cursor getMore 续读
    let page = driver
        .find_documents(&p, "app", "bigcoll", Value::Null, 1, 10)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 4);
    // getMore 错误
    assert!(driver
        .find_documents(&p, "app", "cursorerr", Value::Null, 1, 10)
        .await
        .is_err());

    // query_documents sort/limit clamp
    let page = driver
        .query_documents(&p, "app", "users", json!({}), Some(json!({"age": -1})), 3)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 3);
    let page = driver
        .query_documents(&p, "app", "users", Value::Null, Some(Value::Null), 0)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert!(driver
        .query_documents(&p, "app", "users", json!([1]), None, 5)
        .await
        .is_err());
    assert!(driver
        .query_documents(&p, "app", "users", json!({}), Some(json!([1])), 5)
        .await
        .is_err());

    // aggregate_documents
    let page = driver
        .aggregate_documents(&p, "app", "users", json!([{"$group": {"_id": "$active"}}]))
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    let page = driver
        .aggregate_documents(&p, "app", "users", json!([{"$match": {"__many": 1}}]))
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 1000);
    assert!(driver
        .aggregate_documents(&p, "app", "users", json!({"$match": {}}))
        .await
        .is_err());
    assert!(driver
        .aggregate_documents(&p, "app", "users", json!([1]))
        .await
        .is_err());
    assert!(driver
        .aggregate_documents(&p, "app", "users", json!([{"$match": {"__error": 1}}]))
        .await
        .is_err());

    // server_status / list_users
    let status = driver.server_status(&p).await.unwrap();
    assert_eq!(status["version"], json!("7.0.0"));
    let users = driver.list_users(&p).await.unwrap();
    assert_eq!(users[0]["user"], json!("alice"));

    // list_indexes 全分支
    let indexes = driver.list_indexes(&p, "app", "users").await.unwrap();
    assert_eq!(indexes.as_array().unwrap().len(), 2);
    let empty = driver.list_indexes(&p, "app", "missingcoll").await.unwrap();
    assert_eq!(empty, json!([]));
    let empty = driver.list_indexes(&p, "app", "cursorerr").await.unwrap();
    assert_eq!(empty, json!([]));
    assert!(driver.list_indexes(&p, "app", "errcoll").await.is_err());
    assert!(driver.list_indexes(&p, "", "users").await.is_err());
    assert!(driver.list_indexes(&p, "app", "").await.is_err());

    // collection_stats（视图 error 项）
    let stats = driver.collection_stats(&p, "app").await.unwrap();
    let arr = stats.as_array().unwrap();
    assert_eq!(arr.len(), 3);
    let users_stat = arr.iter().find(|s| s["name"] == "users").unwrap();
    assert_eq!(users_stat["count"], json!(5));
    assert_eq!(users_stat["size"], json!(100));
    assert_eq!(users_stat["total_index_size"], Value::Null);
    let view_stat = arr.iter().find(|s| s["name"] == "view1").unwrap();
    assert!(view_stat["error"].is_string());
    assert!(driver.collection_stats(&p, "").await.is_err());
    assert!(driver.collection_stats(&p, "errdb").await.is_err());

    // get_validator / set_validator
    let v = driver.get_validator(&p, "app", "users").await.unwrap();
    assert_eq!(v["validation_level"], json!("moderate"));
    assert_eq!(v["validation_action"], json!("warn"));
    assert!(v["validator"].is_object());
    let v = driver.get_validator(&p, "app", "orders").await.unwrap();
    assert_eq!(v["validation_level"], json!("strict"));
    assert_eq!(v["validator"], Value::Null);
    assert!(driver.get_validator(&p, "app", "missing").await.is_err());
    assert!(driver.get_validator(&p, "", "users").await.is_err());
    driver
        .set_validator(&p, "app", "users", json!({"$jsonSchema": {}}), "strict", "error")
        .await
        .unwrap();
    assert!(driver
        .set_validator(&p, "app", "users", json!({}), "bogus", "error")
        .await
        .is_err());
    assert!(driver
        .set_validator(&p, "app", "users", json!({}), "strict", "bogus")
        .await
        .is_err());
    assert!(driver
        .set_validator(&p, "app", "users", json!([1]), "strict", "error")
        .await
        .is_err());
    assert!(driver
        .set_validator(&p, "", "users", json!({}), "strict", "error")
        .await
        .is_err());

    // create/drop/rename collection
    driver.create_collection(&p, "app", "newcoll").await.unwrap();
    assert!(driver.create_collection(&p, "app", "existing").await.is_err());
    assert!(driver.create_collection(&p, "", "x").await.is_err());
    driver.drop_collection(&p, "app", "users").await.unwrap();
    let _ = driver.drop_collection(&p, "app", "missingcoll").await;
    assert!(driver.drop_collection(&p, "app", "").await.is_err());
    driver
        .rename_collection(&p, "app", "users", "users2")
        .await
        .unwrap();
    assert!(driver
        .rename_collection(&p, "app", "users", "existing")
        .await
        .is_err());
    assert!(driver
        .rename_collection(&p, "app", "users", "users")
        .await
        .is_err());
    assert!(driver.rename_collection(&p, "app", "users", "").await.is_err());

    // search_objects
    let hits = driver.search_objects(&p, "user", 10).await.unwrap();
    assert!(hits.iter().any(|h| h.name == "users" && h.kind == "collection"));
    let hits = driver.search_objects(&all, "app", 10).await.unwrap();
    assert!(hits.iter().any(|h| h.name == "app" && h.kind == "database"));
    let hits = driver.search_objects(&all, "err", 1).await.unwrap();
    assert!(hits.len() <= 1);
    assert!(driver.search_objects(&p, "  ", 10).await.is_err());

    // import_documents 落库：成功 + dup writeErrors + errcoll 整批失败
    let report = driver
        .import_documents(
            &p,
            "app",
            "users",
            vec![
                (1, json!({"_id": 101, "name": "x"})),
                (2, json!({"_id": "dup"})),
                (3, json!([1])),
            ],
        )
        .await
        .unwrap();
    assert_eq!(report.inserted, 1);
    assert_eq!(report.failed, 2);
    let report = driver
        .import_documents(&p, "app", "errcoll", vec![(1, json!({"_id": 1}))])
        .await
        .unwrap();
    assert_eq!(report.inserted, 0);
    assert_eq!(report.failed, 1);

    // evict/clear
    assert!(evict_cached_connection(&p));
    assert!(!evict_cached_connection(&p));
    driver.test_connection(&p).await.unwrap();
    clear_connection_cache();
}

#[tokio::test]
pub(super) async fn mock_mongosh_full_paths() {
    let server = spawn_mock(true);
    let p = mock_params(&server, "cov-mongo-shell");
    let driver = MongoDriver;
    let run = |sql: &'static str| {
        let p = p.clone();
        async move { driver.execute(&p, sql).await }
    };
    // find + projection + chain
    let r = run("db.users.find({age: {$gt: 20}}, {name: 1}).sort({age: -1}).skip(1).batchSize(2).limit(3)")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 3);
    let r = run("db.users.findOne({name: 'user1'})").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    assert!(run("db.users.find({}).bogusChain(1)").await.is_err());
    assert!(run("db.users.find({}).limit('x')").await.is_err());
    assert!(run("db.users.find({}).skip(-1)").await.is_err());
    assert!(run("db.users.find({}).batchSize('x')").await.is_err());
    assert!(run("db.errcoll.find({})").await.is_err());
    // execute_limited 截断
    let r = driver
        .execute_limited(&p, "db.users.find({})", 2)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 2);
    assert!(r[0].truncated);
    assert_eq!(r[0].row_limit, Some(2));
    let r = driver
        .execute_limited(&p, "db.users.aggregate([{$match: {}}])", 1)
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 1);
    assert!(r[0].truncated);
    // aggregate
    let r = run("db.users.aggregate([{$group: {_id: '$active', total: {$sum: 1}}}])")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 1);
    assert!(run("db.users.aggregate({})").await.is_err());
    assert!(run("db.errcoll.aggregate([])").await.is_err());
    // insert/update/delete
    let r = run("db.users.insertOne({_id: 201, name: 'new'})").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = run("db.users.insertMany([{_id: 202}, {_id: 203}])").await.unwrap();
    assert_eq!(r[0].affected, 1); // value_result 单行
    assert!(run("db.users.insertMany({})").await.is_err());
    assert!(run("db.errcoll.insertOne({_id: 1})").await.is_err());
    let r = run("db.users.updateOne({_id: 1}, {$set: {name: 'x'}})").await.unwrap();
    assert_eq!(r[0].affected, 1);
    let r = run("db.users.updateMany({}, {$set: {a: 1}}, {upsert: true})")
        .await
        .unwrap();
    assert_eq!(r[0].affected, 1);
    let r = run("db.users.replaceOne({_id: 1}, {name: 'y'}, {upsert: true})")
        .await
        .unwrap();
    assert_eq!(r[0].affected, 1);
    assert!(run("db.errcoll.updateOne({}, {})").await.is_err());
    let r = run("db.users.deleteOne({_id: 1})").await.unwrap();
    assert_eq!(r[0].affected, 2);
    let r = run("db.users.deleteMany({})").await.unwrap();
    assert_eq!(r[0].affected, 2);
    assert!(run("db.errcoll.deleteOne({})").await.is_err());
    // bulkWrite 全形状 + 形状错误 + 单项失败
    let r = run(
        "db.users.bulkWrite([{insertOne: {document: {_id: 301}}}, {updateOne: {filter: {_id: 1}, update: {$set: {a: 1}}, upsert: true}}, {deleteOne: {filter: {_id: 2}}}, {replaceOne: {filter: {_id: 3}, replacement: {name: 'z'}}}, {updateMany: {filter: {}, update: {$set: {b: 2}}}}, {deleteMany: {filter: {}}}])",
    )
    .await
    .unwrap();
    assert!(r[0].affected >= 5);
    assert!(run("db.users.bulkWrite({})").await.is_err());
    assert!(run("db.users.bulkWrite([42])").await.is_err());
    assert!(run("db.errcoll.bulkWrite([{insertOne: {document: {_id: 1}}}])")
        .await
        .is_err());
    // createIndex / getIndexes / dropIndex
    let r = run("db.users.createIndex({name: 1}, {name: 'name_1', unique: true, sparse: true, expireAfterSeconds: 60})")
        .await
        .unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = run("db.users.createIndex({age: -1})").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = run("db.users.getIndexes()").await.unwrap();
    assert_eq!(r[0].rows.len(), 2);
    let r = run("db.missingcoll.getIndexes()").await.unwrap();
    assert!(r[0].rows.is_empty());
    let r = run("db.cursorerr.listIndexes()").await.unwrap();
    assert!(r[0].rows.is_empty());
    assert!(run("db.errcoll.getIndexes()").await.is_err());
    run("db.users.dropIndex('name_1')").await.unwrap();
    assert!(run("db.users.dropIndex()").await.is_err());
    // countDocuments / distinct
    let r = run("db.users.countDocuments({})").await.unwrap();
    assert_eq!(r[0].rows[0][0], json!(5));
    let r = run("db.users.distinct('name')").await.unwrap();
    assert_eq!(r[0].rows.len(), 3);
    assert!(run("db.users.distinct()").await.is_err());
    assert!(run("db.users.distinct('__error')").await.is_err());
    // drop / renameCollection
    run("db.users.drop()").await.unwrap();
    run("db.users.renameCollection('users2', true)").await.unwrap();
    assert!(run("db.users.renameCollection()").await.is_err());
    assert!(run("db.users.renameCollection('existing')").await.is_err());
    // explain 三形态
    let r = run("db.users.explain('queryPlanner').find({age: 1})").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = run("db.users.explain().aggregate([{$match: {}}])").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    let r = run("db.users.explain()").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    assert!(run("db.users.explain().insertOne({})").await.is_err());
    // 未知方法
    assert!(matches!(
        run("db.users.bogusMethod({})").await,
        Err(DbError::Unsupported(_))
    ));
    // runCommand / createCollection / getCollectionNames / use 切库
    let r = run("db.runCommand({ping: 1})").await.unwrap();
    assert_eq!(r[0].rows.len(), 1);
    assert!(run("db.runCommand({bogusCmd: 1})").await.is_err());
    run("db.createCollection('newcoll', {capped: true, size: 1024})")
        .await
        .unwrap();
    assert!(run("db.createCollection('existing')").await.is_err());
    let r = run("db.getCollectionNames()").await.unwrap();
    assert_eq!(r[0].rows.len(), 3);
    let r = run("use zeta; db.getCollectionNames()").await.unwrap();
    assert_eq!(r.len(), 2);
    // 空语句 / readonly
    assert!(driver.execute(&p, " ; ").await.is_err());
    let mut ro = mock_params(&server, "cov-mongo-shell-ro");
    ro.extra = json!({"readonly": true, "config": {"directConnection": true}});
    assert!(driver
        .execute(&ro, "db.users.insertOne({_id: 1})")
        .await
        .is_err());
    assert!(driver.execute(&ro, "db.createCollection('x')").await.is_err());
    assert!(driver.execute(&ro, "db.users.find({})").await.is_ok());
    clear_connection_cache();
}

#[tokio::test]
pub(super) async fn mock_session_true_transaction() {
    let server = spawn_mock(true);
    let p = mock_params(&server, "cov-mongo-session-tx");
    let driver = MongoDriver;
    let mut session = driver.open_session(&p).await.unwrap();
    assert_eq!(session.kind(), "mongo");
    let server_id = session.server_id().unwrap();
    assert!(server_id.starts_with("lmdesk-mongo-"));
    assert_eq!(session.state().database.as_deref(), Some("app"));
    session.ping().await.unwrap();
    let r = session.execute("db.users.find({})").await.unwrap();
    assert_eq!(r[0].rows.len(), 5);
    session.execute("use zeta").await.unwrap();
    assert_eq!(session.state().database.as_deref(), Some("zeta"));
    session.execute("use app").await.unwrap();
    // 真事务
    session.execute("BEGIN").await.unwrap();
    assert!(session.state().in_transaction);
    assert!(session.execute("BEGIN").await.is_err());
    // 事务内写 Unsupported
    assert!(matches!(
        session.execute("db.users.insertOne({_id: 1})").await,
        Err(DbError::Unsupported(_))
    ));
    // 事务内读可执行
    session.execute("db.users.find({})").await.unwrap();
    session.execute("COMMIT").await.unwrap();
    assert!(!session.state().in_transaction);
    // ROLLBACK 真事务
    session.execute("START TRANSACTION").await.unwrap();
    session.execute("ROLLBACK").await.unwrap();
    assert!(!session.state().in_transaction);
    // 无事务 COMMIT/ROLLBACK
    session.execute("COMMIT").await.unwrap();
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 0);
    assert!(session.execute(" ; ").await.is_err());
    // cancel：currentOp 命中 + killOp
    assert!(driver.cancel_server_query(&p, &server_id).await.unwrap());
    assert!(driver.cancel_server_query(&p, "empty").await.is_err());
    assert!(driver.cancel_server_query(&p, "badreply").await.is_err());
    assert!(driver.cancel_server_query(&p, "killfail").await.is_err());
    session.close().await.unwrap();
    assert!(!session.state().connected);
    clear_connection_cache();
}

#[tokio::test]
pub(super) async fn mock_session_compensation_batch() {
    // hello 不带 logicalSessionTimeoutMinutes → start_session 失败退补偿批
    let server = spawn_mock(false);
    let p = mock_params(&server, "cov-mongo-session-comp");
    let driver = MongoDriver;
    let mut session = driver.open_session(&p).await.unwrap();
    let r = session.execute("BEGIN").await.unwrap();
    assert_eq!(r[0].affected, 0);
    assert!(session.state().in_transaction);
    assert!(session.execute("BEGIN").await.is_err());
    // 写缓冲
    session
        .execute("db.users.insertOne({_id: 401})")
        .await
        .unwrap();
    session
        .execute("db.users.updateOne({_id: 1}, {$set: {a: 1}})")
        .await
        .unwrap();
    // 读直执行
    session.execute("db.users.find({})").await.unwrap();
    let r = session.execute("COMMIT").await.unwrap();
    assert!(r[0].affected >= 1);
    assert!(!session.state().in_transaction);
    // ROLLBACK 丢弃
    session.execute("BEGIN").await.unwrap();
    session
        .execute("db.users.insertOne({_id: 402})")
        .await
        .unwrap();
    let r = session.execute("ROLLBACK").await.unwrap();
    assert_eq!(r[0].affected, 1);
    // 补偿批中途失败定位
    session.execute("BEGIN").await.unwrap();
    session
        .execute("db.users.insertOne({_id: 403})")
        .await
        .unwrap();
    session
        .execute("db.errcoll.insertOne({_id: 404})")
        .await
        .unwrap();
    let err = session.execute("COMMIT").await;
    assert!(err.is_err());
    session.close().await.unwrap();
    // readonly 会话
    let mut ro = mock_params(&server, "cov-mongo-session-ro");
    ro.extra = json!({"readonly": true, "config": {"directConnection": true}});
    let mut session = driver.open_session(&ro).await.unwrap();
    assert!(session
        .execute("db.users.insertOne({_id: 1})")
        .await
        .is_err());
    session.close().await.unwrap();
    clear_connection_cache();
}
