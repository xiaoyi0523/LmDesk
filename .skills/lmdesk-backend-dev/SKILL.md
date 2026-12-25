---
name: lmdesk-backend-dev
description: LmDesk 后端开发规范：Rust workspace 的 crate 分层、依赖规则、Tauri command 接口与错误处理约定。新增或修改 LmDesk Rust 后端、crate、命令层时先读本 skill。
---

# LmDesk 后端开发规范

> 本规范从现有代码与文档实测提取（扫描时点：2026-12-20 工程现状），每节标注出处文件。代码与本文不一致时，以代码为准并同步修订本文；不要凭本文臆测未实现的功能。
>
> 出处缩写：`架构设计.md`、`进度.md`、`功能清单.md`、`性能报告.md`、根 `Cargo.toml`、`crates/*/Cargo.toml`、`crates/*/src/lib.rs`、`src-tauri/src/lib.rs`。

## 1. 工程总览

- 形态：Tauri 2 壳 + Vue 3 前端 + Rust workspace，全部功能免费开放、无需注册登录，连接本地保存，可选主密码加密（Argon2id + AES-256-GCM）。（出处：`README.md`）
- workspace 成员共 21 个：`crates/` 下 20 个 `lm-*` crate + `src-tauri`（包名 `lmdesk-app`）。统一 `version = "0.1.0"`、`edition = "2021"`、`license = "MIT"`，公共依赖（tokio/serde/serde_json/thiserror/anyhow/tracing/uuid/chrono）在根 `Cargo.toml` 的 `[workspace.dependencies]` 声明，子 crate 用 `workspace = true` 引用。（出处：根 `Cargo.toml`、各 crate `Cargo.toml`）
- 前后端接口自定：Tauri command + event，不克隆参考实现 RPC 协议，不用 HTTP 做前后端通信。（出处：`架构设计.md` 分层原则 4、`功能清单.md` 架构草案）

## 2. Crate 分层与依赖规则

### 2.1 分层

| 层 | Crate | 职责 |
|---|---|---|
| 壳/命令层 | `src-tauri`（`lmdesk-app`） | 窗口/托盘/快捷键/命令注册，只做参数转换与转发 |
| 核心层 | `lm-core` | 连接模型、加密存储（SQLite + AES-GCM）、设置、错误类型 |
| 数据库抽象层 | `lm-db` | `DbDriver` trait、元数据树/表数据/查询结果统一模型；子模块 `transfer`（导入导出）、`sync`（结构/数据同步、ER 后端） |
| 驱动层 | `lm-driver-*`（13 个） | mysql/postgres/sqlite/duckdb/sqlserver/mongo/redis/clickhouse/elasticsearch/cassandra/doris/starrocks/tdengine，各自独立 crate |
| 功能层 | `lm-ssh`、`lm-transfer`、`lm-docker`、`lm-remote`、`lm-plugin` | SSH/终端/SFTP/隧道/监控；FTP/SCP/传输队列；Docker/Compose；Telnet/串口；插件 manifest/注册表 |

（出处：`架构设计.md` 目录结构、各 crate `Cargo.toml` 的 `description`）

### 2.2 依赖规则（实测）

1. **核心层不依赖 Tauri**：`lm-core`、`lm-db` 及全部 `lm-*` crate 的 `Cargo.toml` 中均无 `tauri` 依赖；只有 `src-tauri` 依赖 `tauri = { version = "2", features = ["tray-icon", "custom-protocol"] }` 及 `tauri-plugin-shell/dialog/updater`。理由：核心层能单独测试。（出处：`架构设计.md` 分层原则 1、各 `Cargo.toml`）
2. **依赖方向单向向下**：
   - `lm-db` → `lm-core`；
   - 每个 `lm-driver-*` → `lm-db`（部分驱动另直接依赖 `lm-core`：mysql/postgres/sqlite/duckdb）；
   - `lm-docker` → `lm-ssh`（SSH 跳板）；`lm-transfer` → `lm-ssh`（SCP 复用 exec 通道）；
   - `lm-core`、`lm-ssh`、`lm-remote`、`lm-plugin` 不依赖任何其他 `lm-*` crate；
   - `src-tauri` 依赖全部业务 crate（core/db/ssh/transfer/docker/remote + 13 个驱动），但**不依赖 `lm-plugin`**（插件未接进命令层）。
   - 禁止反向依赖与循环依赖；新功能先判断归属层，再加依赖。（出处：各 crate `Cargo.toml`）
3. **驱动独立 crate**：一个数据库一个 crate，编译隔离、按需启用；某家驱动绑 C 库出问题不拖垮全工程。驱动之间互不依赖（Doris/StarRocks 虽走 MySQL 协议，也是独立 crate、各自用 sqlx 实现，不依赖 `lm-driver-mysql`）。（出处：`架构设计.md` 分层原则 2、`crates/lm-driver-doris/Cargo.toml`、`crates/lm-driver-starrocks/Cargo.toml`）
4. **第三方库选型现状**（新增同类功能优先沿用）：sqlx 0.8（MySQL/PG/SQLite/Doris/StarRocks，`default-features = false` + `runtime-tokio-rustls`）、duckdb 1（官方预编译动态库，不用 bundled 源码编译，见 `README.md` DuckDB 一节）、tiberius 0.12（SQLServer）、mongodb 3（官方 crate）、redis 0.32、scylla 1（Cassandra）、reqwest 0.13（ClickHouse/ES/TDengine 的 HTTP/REST，`default-features = false` + rustls）、russh 0.54 + russh-sftp 2、bollard 0.19、suppaftp 8、serialport 4、rusqlite 0.32 bundled（lm-core 连接库）。（出处：各 crate `Cargo.toml`、`进度.md` 批次 3/9）
5. **HTTP 驱动不读代理**：ClickHouse/ES/TDengine 的 reqwest 关默认特性（无 system-proxy）且 builder 显式 `no_proxy()`，本地/内网地址直连；新 HTTP 驱动照此办理。（出处：三个驱动 `src/lib.rs` 头部注释与 builder 代码）
6. 新 crate 必须同时登记进根 `Cargo.toml` 的 `members`；需要进命令层时再加进 `src-tauri/Cargo.toml`。（出处：根 `Cargo.toml`、`src-tauri/Cargo.toml`）

## 3. 命名规范

1. **Crate 名**：一律 `lm-` 前缀 + 小写连字符；驱动为 `lm-driver-<数据库小写名>`（如 `lm-driver-sqlserver`、`lm-driver-starrocks`）。Rust 代码中引用时连字符转下划线（`lm_driver_mysql::MysqlDriver`）。壳包名例外：`lmdesk-app`，lib 名 `lmdesk_app_lib`。（出处：`crates/` 目录、`src-tauri/Cargo.toml`、`进度.md` 改名说明）
2. **驱动结构体**：`<Name>Driver` 的 PascalCase，如 `MysqlDriver`、`PostgresDriver`、`SqliteDriver`、`DuckdbDriver`、`SqlServerDriver`、`ClickhouseDriver`、`ElasticsearchDriver`、`TdengineDriver`；均为无状态单元结构体，上层以 `Box<dyn DbDriver>` 持有。（出处：各驱动 `src/lib.rs`、`src-tauri/src/lib.rs` 的 `driver_for`、`lm-db` trait 注释）
3. **模块名**：snake_case。现状绝大多数 crate 是单文件 `src/lib.rs`；只有 `lm-db` 拆了 `pub mod transfer`、`pub mod sync`，`lm-remote` 有 `pub mod telnet_proto`。新拆模块沿用 snake_case 并在 `lib.rs` 顶部声明。（出处：`crates/lm-db/src/lib.rs`、`crates/lm-remote/src/lib.rs`）
4. **命令名**：snake_case，`<领域>_<动作>` 形式，如 `asset_create`、`db_table_page`、`ssh_terminal_open`、`docker_container_action`、`redis_stream_range`、`tunnel_start`、`history_set_favorite`、`asset_health_check_all`。现状共 105 个 `#[tauri::command]`，全部在 `run()` 的 `tauri::generate_handler![...]` 注册；新增命令必须同步注册，未注册等于不存在。（出处：`src-tauri/src/lib.rs`）
5. **事件名**：kebab-case，`<领域>-<对象/进度>` 形式。现状 5 个：`ssh-terminal-data`、`docker-exec-data`、`transfer-progress`、`db-import-progress`、`sync-progress`。新事件沿用 kebab-case，不用下划线或驼峰。（出处：`src-tauri/src/lib.rs` 的 `app.emit(...)`）
6. **序列化字段**：结构体字段 snake_case；枚举 serde 表示用 `#[serde(rename_all = "snake_case")]`（`AssetKind`、`PluginKind`、Docker/SSH/transfer 的枚举），带标签枚举用 `#[serde(tag = "kind"/"mode", rename_all = "snake_case")]`；`AssetKind::as_str()` 与 serde 表示一致，且与驱动 `kind()` 返回值对应（如 `"mysql"`）。前端 invoke 参数名用 camelCase（Tauri 自动映射到 Rust snake_case 形参，如 `masterPassword` → `master_password`）。（出处：`crates/lm-core/src/lib.rs`、各 crate serde 属性、`frontend/src/api/tauri.js`）
7. **错误类型名**：`<领域>Error`（见 §4）；每个 crate 提供 `pub type Result<T> = std::result::Result<T, XxxError>`。（出处：各 crate `src/lib.rs`）
8. **缓存失效函数名**：驱动统一导出 `evict_cached_connection(&ConnectionParams) -> bool` 与 `clear_connection_cache()`，命令层按此名字逐个调用，新增驱动必须提供同名函数。（出处：13 个驱动 `src/lib.rs`、`src-tauri/src/lib.rs` 的 `evict_asset_caches`/`clear_connection_caches`）

## 4. 错误处理

### 4.1 各 crate 的 Error 类型（实测）

全部用 `thiserror` 派生、中文 `#[error("...")]` 文案，驱动层统一用 `lm-db` 的 `DbError`（驱动不自建 Error 类型）：

| Crate | 类型 | 变体要点 |
|---|---|---|
| `lm-core` | `CoreError` | `Sqlite/Json/Io`（`#[from]`）、`WrongPassword`、`DecryptionFailed`、`Encryption`、`NotFound`、`ExportPasswordRequired`、`WrongExportPassword`、`Invalid` |
| `lm-db` + 全部驱动 | `DbError` | `Connection`（连接失败）、`Query`（查询失败）、`Unsupported`（不支持的操作）、`Other`；另有 `From<CoreError>`、`From<serde_json::Error>` |
| `lm-ssh` | `SshError` | `InvalidParams`、`Connect`、`Auth`、`HostKeyMismatch{expected,actual}`、`Channel`、`Sftp`、`Io`、`Timeout` |
| `lm-docker` | `DockerError` | `InvalidParams`、`Connect`、`Api`、`Unsupported`、`Compose{code,stderr}`、`Io`、`Ssh(#[from] SshError)` |
| `lm-transfer` | `TransferError` | `InvalidParams`、`Ftp`、`Scp`、`Ssh(#[from] SshError)`、`Io`、`Queue` |
| `lm-remote` | `RemoteError` | `InvalidParams`、`Connect`、`Unsupported`、`Serial`、`Io`、`Timeout` |
| `lm-plugin` | `PluginError` | `InvalidManifest`、`NotFound`、`Duplicate`、`Unsupported`、`Io` |

（出处：各 crate `src/lib.rs` 头部）

约定：参数校验失败用 `InvalidParams`/`Invalid` 并写明哪个字段；底层库错误转成字符串塞进对应变体（如 `DbError::Connection(e.to_string())`），不把第三方错误类型泄漏到上层签名；跨 crate 错误用 `#[from]` 包装（如 Docker/Transfer 包 `SshError`）。

### 4.2 命令层 friendly 中文友好化

- 命令层统一返回 `Result<T, String>`，所有 crate 错误经 `.map_err(friendly)` 转字符串（现状 146 处）。（出处：`src-tauri/src/lib.rs`）
- `friendly()` 规则：常见英文底层错误（connection refused / timed out / no such file / permission denied / 认证失败类 / DNS / connection reset 等 / TLS 证书 / poisoned / address already in use）前置中文说明，原始错误保留在「（原始错误：…）」括号里；已是中文可读的原样返回。新增常见错误模式时往 `friendly()` 里加分支，并补单测 `friendly_translates_common_errors`。（出处：`src-tauri/src/lib.rs` 的 `friendly` 及 tests）
- 前端另有 `friendlyError`（`frontend/src/utils/errors.js`）做第二层映射，后端已返回中文时原样展示；后端不要因此省略中文文案。

### 4.3 真实报错，不假成功（硬规则）

- 连接失败、认证失败、参数缺失必须返回真实 `Err`，禁止吞错返回空数据或假装成功。驱动单测普遍有「不可达地址必须返回连接错误（非 Unsupported）」断言。（出处：各驱动 `src/lib.rs` tests、`进度.md` 批次 3）
- 未接通/不支持的功能明确返回 `Unsupported` 并说明原因：如 Mongo `execute`（无 SQL）、SQLite/DuckDB 账号体系、TDengine/ES 索引概念、插件 `load`/`check_for_updates`（注释明写「不假装加载成功」「不假成功」）。（出处：`crates/lm-driver-mongo/src/lib.rs`、`crates/lm-db/src/lib.rs` 检查层、`crates/lm-plugin/src/lib.rs`）
- 批量/逐条执行类操作（同步执行、CSV 导入）逐条收集失败并继续，最终给出失败报告，不因一条失败假装全成功，也不静默丢弃。（出处：`src-tauri/src/lib.rs` 的 `db_sync_execute`、`crates/lm-db/src/transfer.rs`）
- 例外须有注释说明：如 `db_execute` 写查询历史失败时静默跳过（不影响查询本身），代码里已注明。（出处：`src-tauri/src/lib.rs` 的 `db_execute`）

## 5. 命令层约定（src-tauri）

1. **只转发**：`src-tauri/src/lib.rs` 头部定性为「参数转换与转发，业务逻辑在各 lm-* crate」。命令函数只做：取状态/连接 → 转参数（如 `ConnectionParams::from(&asset)`、`ssh_params`、`docker_params`、`ftp_params`）→ 调 crate → `map_err(friendly)`。业务逻辑（协议、SQL、解析、状态机）写进对应 crate，不要堆在命令层；命令层现存的少量编排（健康检查并发探活、查询历史记录、缓存管理）是例外，新功能默认下沉。（出处：`架构设计.md` 分层原则 3、`src-tauri/src/lib.rs`）
2. **参数**：数据库/SSH/Docker/FTP 等命令以完整连接 JSON（`asset: Asset`）为参数，前端传已解密连接；连接库相关命令先经 `with_store` 检查解锁，未解锁返回「连接库未解锁，请先输入主密码」。可选参数用 `Option<T>`（如 `search: Option<String>`、`schema: Option<String>`、`password: Option<String>`）。（出处：`src-tauri/src/lib.rs` 头部注释与各命令签名）
3. **返回值**：统一 `Result<T, String>`；`T` 为可序列化类型（统一模型 `TreeNode`/`TablePage`/`QueryResult`、crate 的结构体、或 `serde_json::Value`——Docker 列表类命令现用 `Value` 透传 bollard 序列化结果）。无数据返回 `Result<(), String>`，计数返回 `usize`/`u64`，是否成功类返回 `bool`。（出处：`src-tauri/src/lib.rs` 各命令签名）
4. **同步/异步**：纯本地同步操作（连接 CRUD、设置、回收站、本地文件）用同步 `fn`；涉及网络/驱动/子进程的用 `async fn`。（出处：`src-tauri/src/lib.rs`）
5. **流式数据走 event**：终端输出、Docker exec 输出、传输/导入/同步进度不走命令返回值，走 Tauri event（事件名见 §3.5）。模式：命令打开会话返回 `session_id: String`，后台 `tauri::async_runtime::spawn` 循环读并 `app.emit(事件名, 载荷)`；载荷结构体含 `session_id`（如 `TerminalData { session_id, data }`）或进度字段（`TransferProgress { transferred, total }`、`DbImportProgress { done, total }`）；会话结束也要 emit 一条结束提示（如「[会话已结束]」）。写/缩放/关闭是独立命令（`ssh_terminal_write/resize/close`、`docker_exec_write/resize/close`），会话不存在返回明确错误「终端会话不存在」。（出处：`src-tauri/src/lib.rs` 终端/exec/传输/导入/同步相关代码）
6. **连接缓存失效**（命令层职责）：
   - SSH/Docker 连接缓存在 `AppState`（连接 id → (参数指纹, 连接)）；指纹含 host/port/username/密码哈希等，密码不以明文进指纹（FNV-1a 哈希）；复用前验活（SSH `is_alive()`、Docker `ping()`），不活则淘汰重连。（出处：`src-tauri/src/lib.rs` 的 `ssh_conn`/`docker_client_cached` 及 tests `cache_key_and_fingerprints`）
   - 连接更新/删除/彻底删除时调 `evict_asset_caches`（失效该连接的 SSH/Docker 缓存 + 对应种类驱动的连接池；种类未知时失效全部 13 个驱动）；解锁/切换连接库、导入连接后调 `clear_connection_caches` 清全部。（出处：`src-tauri/src/lib.rs` 中 `asset_update`/`asset_delete`/`asset_purge`/`unlock_store`/`asset_import`）
   - 新增带缓存的连接类型，必须接入这两条失效路径。
7. **驱动分发**：`driver_for(kind)` 按 `AssetKind` 返回 `Box<dyn DbDriver>`，非数据库种类返回「{kind} 不是数据库连接」；新增数据库种类须同步加 `AssetKind` 变体、`driver_for` 分支与单测清单。（出处：`src-tauri/src/lib.rs` 的 `driver_for` 及 tests `driver_for_all_database_kinds`）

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

## 7. 测试要求

1. **单测随代码走**：每个 crate 在 `src/lib.rs`（及 `lm-db` 的 `sync.rs`/`transfer.rs`）内有 `#[cfg(test)] mod tests`；现状全工程约 260 个 `#[test]`/`#[tokio::test]`。纯函数（参数构建、解析、引用、分页、指纹、friendly 映射）必须有单测；改行为先改/加单测。（出处：各 crate `src/*.rs`）
2. **不可达即报错测试**：无真服务器的驱动/功能，至少覆盖 DSN/连接串构建 + 不可达地址返回连接错误（非 Unsupported、非假成功）。（出处：各驱动 tests、`进度.md` 批次 3–6）
3. **本地 mock 真跑协议**：能本地起 mock 的必须真跑——现状有 `crates/lm-docker/tests/mock_daemon.rs`、`lm-driver-clickhouse/elasticsearch/tdengine/tests/mock_server.rs`、`lm-driver-redis/tests/mock_server.rs`、`lm-remote/tests/telnet_mock.rs`，以及 `extra_paths.rs`（lm-core/duckdb/sqlite/transfer）、`transfer_roundtrip.rs`（sqlite/duckdb 临时库往返）、`favorites_tunnels_history.rs`（lm-core）。SQLite/DuckDB 用临时库做真实集成测试。（出处：各 crate `tests/` 目录）
4. **真机联调**：远程功能用 `tools/` 下联调程序对真服务器验证（`remote_test.rs`、`sync_tunnel_test.rs`、`transfer_test.rs`，连接参数走环境变量传密码，不写死凭证），并在 `进度.md` 记录联调范围与结果。未联调的必须在 `进度.md` 遗留清单里明说「服务端行为未实测」，不许把编译+单测说成已实测。（出处：`tools/*.rs` 头部、`进度.md` 遗留清单与远程联调一节）
5. **全量验证**：交付前跑 `cargo test --workspace`（现状基线 204 passed，见 `进度.md` 本地测试一节；此后新增测试只增不减）、`cargo build -p lmdesk-app`、前端 `npm run build`，必要时无头冒烟（xvfb timeout 8 exit 124 为正常存活）。（出处：`进度.md` 最终验证及各批次验证记录）
6. **覆盖率**：工程内未配置覆盖率工具（无 tarpaulin/llvm-cov 配置），也没有覆盖率百分比门槛——不要编造数字。现行口径是按路径覆盖：核心路径（连接/回收站/加密/导入导出/设置/备份、SQLite/DuckDB 全路径、本地文件操作、mock 协议）逐项有测试，新增功能按 §7.1–7.3 补齐对应层级测试后才算完成。（出处：全仓检索无覆盖率配置；`进度.md` 本地测试一节）

## 8. 性能要求

1. **连接复用**：禁止每次操作重新 TCP+TLS+认证握手。数据库走驱动 `ConnCache`（§6.2），SSH/Docker 走命令层缓存+验活（§5.6）；连接改删自动失效。基准参照：连接池缓存后 SQLite `test_connection` 0.177→0.045 ms。（出处：`性能报告.md`、`crates/lm-db/src/lib.rs` 的 `ConnCache` 注释）
2. **分页与流式**：表数据分页上限 1000 行（§6.4）；导入导出分批流式——导出分页拉取逐行写 writer、不拼全表字符串，SQL INSERT 每批 100 行、CSV 导入每批 200 行；文件传输 64 KiB 分块 + 进度回调（`lm-ssh`/`lm-transfer` 的 `copy_with_progress`，回调 `(transferred, total)` 单调不减）。禁止一次性把全表/全文件读进内存。（出处：`crates/lm-db/src/transfer.rs`、`crates/lm-ssh/src/lib.rs`、`crates/lm-transfer/src/lib.rs`）
3. **避免 N+1 与重复 prepare**：元数据树等批量查询合并往返（SQLite metadata_tree 51 表去 N+1 后 2.63→0.86 ms）；lm-core 用 WAL + `synchronous=NORMAL`、cipher 复用、复合索引、`prepare_cached`（连接 1000 条 create -54%、list -26%、搜索 -53%）。新代码涉及批量读写时先想往返次数。（出处：`性能报告.md`）
4. **release profile**（根 `Cargo.toml`，不要擅自改）：`opt-level = 3`、`lto = "thin"`、`codegen-units = 4`、`strip = true`；panic 保持 unwind（Tauri 插件与终端会话依赖栈展开清理，不改 abort）。现状 release 二进制 43 MB、冷启动约 0.67 秒。（出处：根 `Cargo.toml` 注释、`性能报告.md`）
5. **Tauri 必须开 `custom-protocol` feature**，否则 release 二进制连 devUrl 白屏——已踩过坑，删 feature 前先想清楚。（出处：`src-tauri/Cargo.toml`、`性能报告.md` 冷启动一节、`进度.md`）
6. **前端分包**（后端改动涉及前端时遵守）：`frontend/vite.config.js` 的 `manualChunks` 把 vue/vuetify/codemirror/xterm/tauri/vendor 分开，重视图懒加载不进首屏，`chunkSizeWarningLimit = 500`；现状首屏 JS 238 kB（-67%）、CSS 24 kB（-97%）、dist 4.4 MB、无大 chunk 警告。新依赖/新视图不得把重型库拖回首屏。（出处：`frontend/vite.config.js`、`性能报告.md` 前端一节）
7. **基准可重复**：性能改动用现成 example 复测并把数字记进 `性能报告.md`/`进度.md`：`cargo run --release -p lm-core --example bench_assets`、`cargo run --release -p lm-driver-sqlite --example bench_sqlite`（中位数）。（出处：`性能报告.md` 头部）

## 9. 项目规则（用户定版）

以下为用户 2026-12-20 定版规则，后端开发一律遵守：（出处：`架构设计.md` 项目规则、`进度.md` 头部与各移除记录）

1. **开发阶段不做旧数据兼容**：禁止为旧历史数据写兼容代码分支（旧库迁移、容错跳过等），可直接丢弃旧数据、用新数据测试；表结构/字段直接按新结构建。（出处：`架构设计.md` 项目规则 1；例：收藏/标签新表结构直建无迁移，见 `进度.md` 检查点 4）
2. **逐项汇报**：每做完一个任务立刻汇报一声，并在 `进度.md` 追加带时间戳的完成记录与检查点说明（完成情况 + 验证结果），不要攒到最后一起写；未接通/未实测项在遗留清单里明说。（出处：`架构设计.md` 项目规则 2、`进度.md` 检查点 1/6–6/6 的格式）
3. **前端风格一致**：前端设计/UI 与当前项目风格保持一致，严格复用现有组件、配色、间距、字体与交互模式，不自创风格；新界面截图自检与主界面风格一致。后端新增命令供前端调用时，配合前端按此验收。（出处：`架构设计.md` 项目规则 3）
4. **壳子定版 Tauri 2，不再换**；核心层不依赖 Tauri 以便单独测试（§2.2.1）。（出处：`架构设计.md` 分层原则 1、`进度.md` 头部）
5. **AI 暂时不做**：后端不留 AI 代码，只在路线图占位；用户说做再做。（出处：`架构设计.md` 定版范围与实施顺序 7、`README.md` 暂未接通）
6. **插件/热更新暂时不做**：`lm-plugin` 只做本地 manifest 解析/目录扫描/注册表，加载执行与热更新返回 `Unsupported`；不接进命令层。`src-tauri` 虽保留 `tauri-plugin-updater` 依赖，但未注册使用，不要据此宣称热更新已接通。（出处：`crates/lm-plugin/src/lib.rs`、`README.md`、`src-tauri/Cargo.toml` 与 `run()` 插件注册）
7. **已移除功能不加回**（除非用户重新开口）：
   - 登录/会员/账号云同步：`lm-account` crate 已删除，全部功能无门控、开源免费；主密码仅为本地加密可选功能。（出处：`进度.md` 批次 9、遗留清单 3）
   - RDP、VNC、Oracle、达梦、金仓：驱动 crate、图形远程模块、连接类型、前端入口已全删。（出处：`进度.md` 移除记录）
   - 组件库预览入口、MCP 客户端/调用记录页：已移除，组件文件保留供业务视图使用。（出处：`进度.md` 剩余项一节）
8. **数据与安全底线**：本地 SQLite 存连接与设置；密码/私钥用主密码派生密钥 AES-256-GCM 加密落盘（Argon2id 派生、每条记录独立 nonce），错主密码拒绝；缓存指纹不留明文密码；联调凭证走环境变量不写死进代码。（出处：`架构设计.md` 数据与安全、`crates/lm-core/src/lib.rs` 头部、`tools/remote_test.rs` 头部）

## 10. 新增功能检查清单

- [ ] 归属层正确：业务逻辑进 `lm-*` crate，命令层只转发（§2、§5.1）
- [ ] 新 crate：`lm-` 前缀、登记 workspace members、不依赖 Tauri（§2、§3.1）
- [ ] 新驱动：独立 crate、实现 `DbDriver` 五方法、`kind()` 与 `AssetKind` 对应、连接缓存 + `evict/clear` 同名函数、标识符引用、分页归一化（§6）
- [ ] 错误：用本 crate Error 类型/ `DbError`，中文文案，真实报错，未接通返回 `Unsupported`（§4）
- [ ] 新命令：snake_case 命名、`Result<T, String>` + `map_err(friendly)`、注册进 `generate_handler!`；流式数据走 kebab-case event（§3、§5）
- [ ] 缓存失效：新连接类型接入 `evict_asset_caches`/`clear_connection_caches`（§5.6）
- [ ] 测试：单测 + 不可达报错 + （能 mock 则）mock 真跑；真机联调或在遗留清单明说未实测（§7）
- [ ] 性能：连接复用、分页/分批流式、无 N+1、不拖首屏（§8）
- [ ] 汇报：`进度.md` 追加带时间戳的完成记录与验证结果（§9.2）
- [ ] 不触碰已移除/暂不做清单（§9.5–9.7），不写旧数据兼容分支（§9.1）

## 文件大小规范（2026-12-22 用户定版）
- 前后端禁止积压超大文件：单个 .rs 文件原则上不超过 1000 行，超过必须按模块拆分（lib.rs 只做导出与组装）。
- 新功能先拆模块再写，不往已有大文件里堆；发现超限文件顺手拆，不等积压。

## 打包防复发（2026-12-22）
- workflow 引用的脚本必须入库，发布前查引用文件存在
- 平台证书 Secrets 为空时不得注入环境变量，避免触发签名
- Windows/macOS cfg 代码靠 CI 提前 cargo check，不等打包才暴露
- 版本守卫脚本路径处理必须跨平台（fileURLToPath）
