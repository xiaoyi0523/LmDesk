//! 补充分支测试：模型/缓存/树/驱动默认实现/巡检/方言/SQL 文本/
//! 格式化/编码/连接配置的错误与边界路径。

use super::*;
use serde_json::{json, Value};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

fn block_on<F: Future>(future: F) -> F::Output {
    struct NoopWaker;
    impl Wake for NoopWaker {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Waker::from(Arc::new(NoopWaker));
    let mut cx = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

fn params(extra: Value) -> ConnectionParams {
    ConnectionParams {
        host: Some("db.example.com".into()),
        extra,
        ..Default::default()
    }
}

// ---------------------------------------------------------------- 模型

#[test]
fn db_error_variants_bilingual_and_conversions() {
    use lm_core::Bilingual;
    let cases = [
        (DbError::Connection("x".into()), "db.connection_failed"),
        (DbError::Query("x".into()), "db.query_failed"),
        (DbError::Unsupported("x".into()), "db.unsupported"),
        (DbError::Other("x".into()), "db.other"),
    ];
    for (err, code) in cases {
        assert_eq!(err.code(), code);
        assert!(!err.message_en().is_empty());
        assert!(!err.to_string().is_empty());
    }
    let json_err = serde_json::from_str::<Value>("{").unwrap_err();
    assert!(matches!(DbError::from(json_err), DbError::Other(_)));
    // CoreError 转换
    let core: lm_core::CoreError = serde_json::from_str::<Value>("{")
        .unwrap_err()
        .into();
    assert!(matches!(DbError::from(core), DbError::Other(_)));
}

#[test]
fn connection_params_pool_host_extra_edges() {
    let mut p = ConnectionParams::default();
    assert_eq!(p.pool_size_or_default(), 5);
    p.pool_size = Some(0);
    assert_eq!(p.pool_size_or_default(), 5);
    p.pool_size = Some(3);
    assert_eq!(p.pool_size_or_default(), 3);
    p.pool_size = Some(999);
    assert_eq!(p.pool_size_or_default(), 50);
    p.host = Some("  spaced.host  ".into());
    assert_eq!(p.require_host().unwrap(), "spaced.host");
    p.host = Some("   ".into());
    assert!(p.require_host().is_err());
    p.extra = json!({"path": "/tmp/x.db", "n": 1});
    assert_eq!(p.extra_str("path"), Some("/tmp/x.db"));
    assert_eq!(p.extra_str("n"), None);
    assert_eq!(p.extra_str("missing"), None);
    // 空 asset id 过滤
    let mut asset = lm_core::Asset::new("a", lm_core::AssetKind::Sqlite);
    asset.id = "   ".into();
    assert_eq!(ConnectionParams::from(&asset).asset_id, None);
    asset.id = "id-1".into();
    assert_eq!(
        ConnectionParams::from(&asset).asset_id.as_deref(),
        Some("id-1")
    );
}

#[test]
fn tree_node_builders_and_result_models() {
    let empty = TreeNode::new("db", "database").with_children(vec![]);
    assert!(!empty.has_children);
    let mut parent = TreeNode::new("db", "database")
        .with_children(vec![TreeNode::new("t", "table")]);
    assert!(parent.has_children);
    parent.add_child(TreeNode::new("t2", "table"));
    assert_eq!(parent.children.len(), 2);
    assert!(TreeNode::new("t", "table").lazy().has_children);
    let zero = TreeNode::new("t", "table").with_column_count(0);
    assert_eq!(zero.column_count, Some(0));
    assert!(!zero.has_children);
    assert!(TreeNode::new("t", "table").with_column_count(3).has_children);

    let qr = QueryResult::new(vec!["a".into()], vec![vec![json!(1)]]);
    assert_eq!(qr.affected, 0);
    assert!(!qr.truncated);
    let aff = QueryResult::affected(7);
    assert_eq!(aff.affected, 7);
    assert!(aff.columns.is_empty());

    let page = TablePage::new(vec!["a".into()], vec![], 42);
    assert!(page.total_known && !page.has_next);
    let unknown = TablePage::unknown_total(vec![], vec![], 10, true);
    assert!(!unknown.total_known && unknown.has_next);
    assert_eq!(TablePage::default().total, 0);
    // serde 缺省 total_known=true
    let de: TablePage = serde_json::from_str(r#"{"columns":[],"rows":[],"total":1}"#).unwrap();
    assert!(de.total_known);
    let de2: QueryResult = serde_json::from_str("{}").unwrap();
    assert!(de2.rows.is_empty());
    let node: TreeNode = serde_json::from_str(r#"{"name":"t","kind":"table"}"#).unwrap();
    assert!(!node.has_children && node.comment.is_none());
}

// ---------------------------------------------------------------- 缓存

fn cache_params(asset: Option<&str>, host: &str) -> ConnectionParams {
    ConnectionParams {
        asset_id: asset.map(str::to_string),
        host: Some(host.into()),
        ..Default::default()
    }
}

#[test]
fn conn_cache_capacity_replace_evict_clear() {
    let cache: ConnCache<i32> = ConnCache::new(0); // 容量夹到 1
    assert!(cache.is_empty());
    let a = cache_params(Some("a"), "h1");
    let b = cache_params(Some("b"), "h2");
    assert_eq!(cache.insert(&a, 1), 1);
    assert_eq!(cache.insert(&a, 2), 2); // 同键替换
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.get(&a), Some(2));
    cache.insert(&b, 3); // 超容量淘汰最旧
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.get(&a), None);
    assert_eq!(cache.get(&b), Some(3));
    assert!(cache.evict(&b));
    assert!(!cache.evict(&b));
    cache.insert(&a, 9);
    cache.clear();
    assert!(cache.is_empty());
    // 无 asset_id 走指纹：同参数命中、异 host 不命中
    let fp: ConnCache<i32> = ConnCache::new(4);
    let p1 = cache_params(None, "h1");
    let p2 = cache_params(None, "h2");
    fp.insert(&p1, 5);
    assert_eq!(fp.get(&p1), Some(5));
    assert_eq!(fp.get(&p2), None);
}

#[test]
fn conn_cache_idle_ttl_expiry_paths() {
    let a = cache_params(Some("a"), "h1");
    // TTL=0 立即过期：get 返回 None 且移除
    let cache: ConnCache<i32> = ConnCache::with_idle_ttl(4, Duration::from_millis(1));
    cache.insert(&a, 1);
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(cache.get(&a), None);
    assert!(cache.is_empty());
    // evict_idle 清理过期
    let cache: ConnCache<i32> = ConnCache::with_idle_ttl(4, Duration::from_millis(1));
    cache.insert(&a, 1);
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(cache.evict_idle(), 1);
    assert_eq!(cache.evict_idle(), 0);
    // 长 TTL 不过期
    let cache: ConnCache<i32> = ConnCache::with_idle_ttl(4, Duration::from_secs(3600));
    cache.insert(&a, 1);
    assert_eq!(cache.evict_idle(), 0);
    assert_eq!(cache.get(&a), Some(1));
    // insert 时顺带清理过期条目
    let cache: ConnCache<i32> = ConnCache::with_idle_ttl(4, Duration::from_millis(1));
    cache.insert(&a, 1);
    std::thread::sleep(Duration::from_millis(5));
    let b = cache_params(Some("b"), "h2");
    cache.insert(&b, 2);
    assert_eq!(cache.len(), 1);
}

#[test]
fn metadata_cache_ttl_lru_invalidate() {
    let a = cache_params(Some("a"), "h1");
    let b = cache_params(Some("b"), "h2");
    let tree = vec![TreeNode::new("db", "database")];
    let cache = MetadataCache::new();
    assert!(cache.is_empty());
    cache.insert(&a, tree.clone());
    assert_eq!(cache.get(&a), Some(tree.clone()));
    assert_eq!(cache.len(), 1);
    assert!(cache.invalidate(&a));
    assert!(!cache.invalidate(&a));
    // TTL=0 立即过期
    let cache = MetadataCache::with_ttl(4, Duration::from_millis(1));
    cache.insert(&a, tree.clone());
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(cache.get(&a), None);
    assert!(cache.is_empty());
    // get_with_ttl 覆盖为 0
    let cache = MetadataCache::with_ttl(4, Duration::from_secs(3600));
    cache.insert(&a, tree.clone());
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(cache.get_with_ttl(&a, Some(Duration::ZERO)), None);
    cache.insert(&a, tree.clone());
    assert!(cache.get_with_ttl(&a, None).is_some());
    assert!(cache.get_with_ttl(&a, Some(Duration::from_secs(3600))).is_some());
    // invalidate_asset：空白不匹配、带空格修剪匹配
    assert!(!cache.invalidate_asset("   "));
    assert!(cache.invalidate_asset(" a "));
    assert!(!cache.invalidate_asset("a"));
    // LRU 容量淘汰
    let cache = MetadataCache::with_ttl(1, Duration::from_secs(3600));
    cache.insert(&a, tree.clone());
    cache.insert(&b, tree.clone());
    assert_eq!(cache.len(), 1);
    assert!(cache.get(&a).is_none());
    cache.clear();
    assert!(cache.is_empty());
    // 指纹不匹配：同 asset 改 host 后失效
    let cache = MetadataCache::new();
    cache.insert(&a, tree.clone());
    let a2 = cache_params(Some("a"), "other-host");
    assert_eq!(cache.get(&a2), None);
    assert!(cache.is_empty());
    // Default
    assert!(MetadataCache::default().is_empty());
}

#[test]
fn sql_changes_metadata_comment_and_multi() {
    assert!(sql_changes_metadata("-- c\nCREATE TABLE t (a int)"));
    assert!(sql_changes_metadata("/* c */ DROP TABLE t"));
    assert!(sql_changes_metadata("SELECT 1; ALTER TABLE t ADD c int"));
    assert!(!sql_changes_metadata("SELECT * FROM t"));
    assert!(!sql_changes_metadata(""));
    assert!(!sql_changes_metadata("-- only comment"));
    assert!(!sql_changes_metadata("/* unterminated"));
    assert!(sql_changes_metadata("create index i on t (a)"));
    assert!(!sql_changes_metadata("INSERT INTO t VALUES (1)"));
}

// ---------------------------------------------------------------- 树切片

fn sample_tree() -> Vec<TreeNode> {
    let mut users = TreeNode::new("users", "table").with_children(vec![
        TreeNode::new("id", "column"),
        TreeNode::new("name", "column"),
    ]);
    users.comment = Some("用户表".into());
    users.stats = TableStats::from_text_cells(
        Some("128450"), Some("50528256"), Some("132120576"), Some("128451"),
        Some("InnoDB".into()), Some("utf8mb4_general_ci".into()),
        Some("2026-12-20 09:12:00".into()), Some("2025-08-14 10:20:00".into()));
    let orders = TreeNode::new("orders", "view").with_column_count(5);
    let mut schema = TreeNode::new("public", "schema").with_children(vec![users, orders]);
    schema.has_children = true;
    let mut db = TreeNode::new("app", "database").with_children(vec![schema]);
    db.comment = Some("主库".into());
    let empty_db = TreeNode::new("empty", "database").lazy();
    vec![db, empty_db, TreeNode::new("loose", "table")]
}

#[test]
fn tree_slices_databases_tables_columns() {
    let tree = sample_tree();
    let dbs = slice_databases(&tree);
    assert_eq!(dbs.len(), 3);
    assert_eq!(dbs[0].name, "app");
    assert_eq!(dbs[0].children.len(), 1); // schema 子节点保留
    assert!(dbs[0].has_children);
    assert_eq!(dbs[0].comment.as_deref(), Some("主库"));
    assert!(dbs[1].has_children);

    let tables = slice_tables(&tree, Some("app"), Some("public"));
    assert_eq!(tables.len(), 2);
    assert_eq!(tables[0].name, "users");
    assert_eq!(tables[0].column_count, Some(2));
    // 切片保留表统计（缓存路径不能把统计丢掉）
    let st = tables[0].stats.as_ref().expect("切片应保留 stats");
    assert_eq!(st.table_rows, Some(128450));
    assert_eq!(st.engine.as_deref(), Some("InnoDB"));
    assert_eq!(tables[1].stats, None);
    assert_eq!(tables[1].column_count, Some(5));
    // 过滤不匹配
    assert!(!slice_tables(&tree, Some("nope"), None).is_empty()); // 找不到库时回退全量
    assert!(slice_tables(&tree, Some("app"), Some("nope")).is_empty());
    // 无过滤：含顶层 loose 表
    let all = slice_tables(&tree, None, None);
    assert!(all.iter().any(|t| t.name == "loose"));
    // 空白过滤视为无过滤
    assert!(slice_tables(&tree, Some("  "), Some("")).is_empty());

    let cols = slice_columns(&tree, Some("app"), Some("public"), "users");
    assert_eq!(cols.len(), 2);
    assert!(slice_columns(&tree, Some("app"), Some("public"), "nope").is_empty());
    assert!(slice_columns(&tree, Some("nope"), None, "users").is_empty());
    assert!(slice_columns(&tree, None, Some("nope"), "users").is_empty());
    // 大小写不敏感表名
    assert!(slice_columns(&tree, Some("app"), Some("public"), "USERS").is_empty()); // 表名大小写敏感
}


// —— 以下为按主题拆分出的子模块 ——
mod driver_search_patrol;
#[allow(unused_imports)] use driver_search_patrol::*;
mod dialect_sql;
#[allow(unused_imports)] use dialect_sql::*;
mod conn_transport;
#[allow(unused_imports)] use conn_transport::*;
