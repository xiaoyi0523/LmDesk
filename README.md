# LmDesk

开源的数据库 / SSH / Docker 一体化桌面客户端（Tauri 2 + Vue 3 + Rust）。全部功能免费开放，无需注册登录。连接保存在本地，可选主密码加密（Argon2id + AES-256-GCM）。

## 功能

- **连接管理**：分组、标签、收藏、搜索、加密存储、导入导出；内置默认本地终端；本机服务扫描（只扫 127.0.0.1，端口协议识别 + 系统服务 + 进程/配置文件）一键导入
- **数据库**：MySQL、PostgreSQL、SQLite、Redis、DuckDB、SQLServer、MongoDB、ClickHouse、Elasticsearch、Cassandra、Doris、StarRocks、TDengine
  - 元数据树、表数据分页浏览与编辑、SQL 查询与历史、执行计划
  - 表设计器（9 种方言建表/改表、SQL 预览）、ER 图、结构与数据同步
  - 数据导入导出（CSV / JSON / SQL）、DDL 导出
  - Redis 键扫描、多种格式查看编辑、TTL、集群/哨兵
  - SSH 隧道、代理、SSL 连接
- **SSH 与文件**：多页签终端、SFTP/FTP/FTPS 双栏文件管理、传输队列与进度、SCP、压缩解压、端口转发隧道（本地/远程/动态）、快捷命令
- **Docker**：容器/镜像/网络/卷管理、日志、exec、Compose、远程 Docker（SSH 隧道）、TLS 连接
- **资源监控**：本机与 SSH 服务器的 CPU / 内存 / 磁盘 / 网络 / 进程 / 连接端口监控，历史回溯、多机总览
- **AI 助手**：OpenAI 兼容接口、多模型配置、流式对话、完整工具调用（查表、执行 SQL、终端命令、文件操作、图表等，危险操作需审批）、MCP 服务（带鉴权）
- **其他**：Telnet、串口、全局搜索、快捷键自定义、深浅主题、简体中文 / English 界面、托盘与关闭窗口策略、锁屏、自动备份、CLI

## 构建运行

前置：Rust（stable）、Node.js 20+。Linux 需 WebKitGTK 开发库：

```bash
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libsoup-3.0-dev
```

DuckDB 动态库不随仓库分发，构建前先按下面「DuckDB 动态库」一节下载放置。

```bash
cd frontend && npm install && npm run build && cd ..
cargo build -p lmdesk-app
./target/debug/lmdesk-app
```

开发模式：`cargo tauri dev`（需安装 tauri-cli），前端 dev server 端口 18767。

测试：`cargo test --workspace`，前端 `cd frontend && npm test`。

## DuckDB 动态库

DuckDB 使用官方预编译动态库（不从源码编译），体积较大，不进 Git 仓库。从 DuckDB 官方 Release 下载对应平台的 `duckdb-shared-libs-*` 包，解压后把动态库与头文件放进下表目录：

https://github.com/duckdb/duckdb/releases （版本须与 `Cargo.lock` 中 duckdb crate 编码版本一致，当前 v2.0.1）

| 平台 | 下载包 | 放置目录 |
|---|---|---|
| Linux x64 | duckdb-shared-libs-linux-amd64.tar.gz | vendor/duckdb/linux-x64/ |
| Linux arm64 | duckdb-shared-libs-linux-arm64.tar.gz | vendor/duckdb/linux-arm64/ |
| macOS arm64 | duckdb-shared-libs-osx-arm64.tar.gz | vendor/duckdb/macos-arm64/ |
| macOS x64 | duckdb-shared-libs-osx-amd64.tar.gz | vendor/duckdb/macos-x64/ |
| Windows x64 | duckdb-shared-libs-windows-amd64.tar.gz | vendor/duckdb/windows-x64/ |

`.cargo/config.toml` 默认指向 `vendor/duckdb/linux-x64`。其他平台把其中 `DUCKDB_LIB_DIR` / `DUCKDB_INCLUDE_DIR` 改为对应目录，或用同名环境变量覆盖；打包时 `src-tauri/tauri.conf.json` 的 `bundle.resources` 默认带 Linux 版动态库，macOS 已有 `src-tauri/tauri.macos.conf.json` 覆盖，其他平台按同样方式调整。

## 目录结构

- `frontend/` Vue 3 前端
- `src-tauri/` Tauri 2 壳与命令层
- `crates/lm-core` 连接与加密存储；`crates/lm-db` 数据库抽象；`crates/lm-driver-*` 各数据库驱动
- `crates/lm-ssh` SSH/终端；`crates/lm-docker` Docker；`crates/lm-transfer` 文件传输；`crates/lm-remote` Telnet/串口等
- `crates/lm-ai` AI 助手；`crates/lm-monitor` 资源监控；`crates/lm-cli` 命令行入口
- `前端UI规范.md` / `后端开发规范.md` 开发规范

## 许可证

MIT，见 `LICENSE`。第三方组件遵循各自许可证；DuckDB 动态库为 DuckDB 官方发行物（MIT）。
