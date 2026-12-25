# 测试与性能要求

> 本文件是 `lmdesk-backend-dev` skill 的参考细节，章节号与原规范一致，文中 § 引用跨文件时查 SKILL.md 的 references 索引。
> 内容由原规范逐字拆分，未改写；与代码不一致时以代码为准并同步修订。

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
