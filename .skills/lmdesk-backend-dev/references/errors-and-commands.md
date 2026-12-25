# 错误处理与命令层约定

> 本文件是 `lmdesk-backend-dev` skill 的参考细节，章节号与原规范一致，文中 § 引用跨文件时查 SKILL.md 的 references 索引。
> 内容由原规范逐字拆分，未改写；与代码不一致时以代码为准并同步修订。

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
