# 工程总览、分层与命名

> 本文件是 `lmdesk-backend-dev` skill 的参考细节，章节号与原规范一致，文中 § 引用跨文件时查 SKILL.md 的 references 索引。
> 内容由原规范逐字拆分，未改写；与代码不一致时以代码为准并同步修订。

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
