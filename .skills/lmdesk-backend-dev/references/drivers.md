# 驱动 trait 实现要求

> 本文件是 `lmdesk-backend-dev` skill 的参考细节，章节号与原规范一致，文中 § 引用跨文件时查 SKILL.md 的 references 索引。
> 内容由原规范逐字拆分，未改写；与代码不一致时以代码为准并同步修订。

## 6. 驱动 trait 实现要求

### 6.1 DbDriver 五方法

`lm-db` 定义（`#[async_trait]`，`Send + Sync`），实现方无状态、连接信息每次由 `ConnectionParams` 传入：（出处：`crates/lm-db/src/lib.rs`）

```rust
fn kind(&self) -> &'static str;  // 与 AssetKind::as_str 对应
async fn test_connection(&self, p: &ConnectionParams) -> Result<()>;
async fn metadata_tree(&self, p: &ConnectionParams) -> Result<Vec<TreeNode>>;
async fn table_page(&self, p: &ConnectionParams, schema: Option<&str>, table: &str,
                    page: u32, page_size: u32) -> Result<TablePage>;
async fn execute(&self, p: &ConnectionParams, sql: &str) -> Result<Vec<QueryResult>>;
```

- 统一模型：`TreeNode { name, kind, children }`（kind 约定 `database/schema/table/view/column/index`，前端据此选图标）；`QueryResult { columns, rows, affected }`（查询填 columns/rows，写语句填 affected）；`TablePage { columns, rows, total }`；单元格一律 `serde_json::Value`。
- `execute` 支持多条语句，每条对应一个 `QueryResult`（用 `lm-db` 的 `split_sql_statements` 切分，`is_read_query` 判断读/写）。
- 无 SQL 的驱动（Mongo/Redis）`execute` 返回 `Unsupported` 说明原因，专用能力另提供真实方法（如 Mongo `find_documents`、Redis scan/值读写/TTL 专用 API），命令层单独暴露。（出处：`进度.md` 批次 3、`crates/lm-driver-mongo/src/lib.rs`、`crates/lm-driver-redis/src/lib.rs`）
- 连接参数校验用 `ConnectionParams` 的现成方法：`require_host()`（缺主机报 `DbError::Connection("未填写主机地址")`）、`port_or(默认端口)`、`extra_str(key)`（种类特有参数透传连接 `extra`）。

### 6.2 连接缓存

- 每个驱动用 `lm-db` 的 `ConnCache<T>`（`static LazyLock`，容量现状均为 16）缓存连接/连接池：sqlx 五驱动缓存 `Pool`，Mongo 缓存 `Client`，Cassandra 缓存 `Arc<Session>`，Redis 缓存 `MultiplexedConnection`，SQLServer/DuckDB 缓存 `Arc<Mutex<连接>>`。HTTP 三驱动（ClickHouse/ES/TDengine）无长连接，`evict_cached_connection` 为空实现返回 `false`，但函数必须存在。（出处：各驱动 `src/lib.rs`、`性能报告.md` 连接复用一节）
- `ConnCache` 键规则：`asset_id` 非空用它，否则用参数指纹；指纹不一致（连接改过 host/密码/extra）视为失效、旧连接被替换；超容量淘汰旧条目；指纹里密码只存 FNV-1a 哈希，不留明文。（出处：`crates/lm-db/src/lib.rs` 的 `ConnCache` 文档注释）
- 连接类错误后驱动内部应 `evict` 该条目，下次操作自动重连（sqlx 等自带池的驱动内部也会回收死连接）。（出处：同上、各驱动连接获取代码）
- 例外：SQLite/DuckDB 内存库不缓存、每次新建。（出处：两个驱动 `src/lib.rs` 头部注释）

### 6.3 标识符引用

- 拼 SQL 时表名/列名等标识符必须引用转义，禁止裸拼：用 `lm-db` 的 `quote_ident(ident, style)` / `quote_mysql_ident`（反引号）/ `quote_ansi_ident`（双引号）/ `quote_sqlserver_ident`（方括号）/ `qualified_name(schema, table, style)`，内部引用符按方言双写转义防注入。（出处：`crates/lm-db/src/lib.rs` 辅助工具一节）
- 方言规则与通用实现不同时在驱动内自写并注释原因（如 ClickHouse 反引号内用反斜杠转义、Cassandra/TDengine 各自的 `quote_ident`）。（出处：三个驱动 `src/lib.rs`）
- 标识符引用只管标识符；值参数仍应走绑定参数，确需拼字面量时用 `lm-db` 的字面量工具（`transfer.rs` 的字面量推断/转义）。（出处：`quote_ident` 文档注释、`crates/lm-db/src/transfer.rs`）

### 6.4 分页上限

- `table_page` 入口必须先 `normalize_page(page, page_size)`：`page` 至少 1，`page_size` 为 0 取默认 `DEFAULT_PAGE_SIZE = 50`，超过 `MAX_PAGE_SIZE = 1000` 截断到 1000；偏移用 `page_offset`。13 个驱动现状全部如此，新驱动不得绕过。（出处：`crates/lm-db/src/lib.rs`、各驱动 `table_page`）
- 全表导出同样分页拉取：`transfer` 导出每批 `EXPORT_PAGE_SIZE = 1000` 行。（出处：`crates/lm-db/src/transfer.rs`）
