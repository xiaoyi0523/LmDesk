<div align="center">

<img src="docs/images/logo.png" width="112" alt="LmDesk Logo" />

# LmDesk

数据库、SSH、Docker，还有一堆平时要开好几个工具才能干完的活，都在这一个窗口里。

[![Release](https://img.shields.io/github/v/release/xiaoyi0523/LmDesk?label=最新版&color=2f7fc4)](https://github.com/xiaoyi0523/LmDesk/releases)
[![Downloads](https://img.shields.io/github/downloads/xiaoyi0523/LmDesk/total?label=下载量&color=2ea36b)](https://github.com/xiaoyi0523/LmDesk/releases)
[![License](https://img.shields.io/github/license/xiaoyi0523/LmDesk?label=许可证&color=green)](LICENSE)
[![Platform](https://img.shields.io/badge/平台-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey)](#下载)
[![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri&logoColor=white)](https://tauri.app)
[![Rust](https://img.shields.io/badge/Rust-stable-DEA584?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Vue](https://img.shields.io/badge/Vue-3-4FC08D?logo=vuedotjs&logoColor=white)](https://vuejs.org)

不用注册，没有会员。连接信息只存在你自己的电脑上。

[下载](#下载) · [长什么样](#长什么样) · [能干什么](#能干什么) · [自己编译](#自己编译) · [更新日志](CHANGELOG.md)

![智能动态首页](docs/images/home.jpg)

</div>

## 这东西是干嘛的

平时查个库、登个服务器、看一眼容器日志，要在三四个软件之间来回切，连接信息还各存一份。LmDesk 把这些收进一个应用，连接列表只有一份，数据库、服务器、容器共用。

打开先看到的不是连接列表，是智能动态首页。它在本地记每个连接平时什么样：延迟多少、磁盘涨多快、慢查询多不多。偏离了就推一张卡片告诉你，卡片上带数据，点一下直达出问题的地方。磁盘快满了它会算还能撑几天，算的时候把依据和置信度都写在卡片上，预测到期还会回头验证自己准不准，错了就修正下一次的增速。这套学习全在本地跑，不调大模型，也不用联网。

## 长什么样

| 智能动态首页 | 定时任务 |
|:---:|:---:|
| ![智能动态首页](docs/images/home.jpg) | ![定时任务](docs/images/schedule.jpg) |
| **磁盘分析** | **Redis 大 key 分析** |
| ![磁盘分析](docs/images/disk.jpg) | ![Redis 大 key 分析](docs/images/redis.jpg) |
| **数据库** | **SSH 终端** |
| ![数据库](docs/images/database.jpg) | ![SSH 终端](docs/images/ssh.jpg) |
| **资源监控** | **AI 助手** |
| ![资源监控](docs/images/monitor.jpg) | ![AI 助手](docs/images/ai.jpg) |

## 能干什么

### 定时任务

左侧有专门的入口。任务不只是跑一条命令，可以串成流水线：先备份数据库，校验通过再上传，失败了发通知。执行类型包括本地和 SSH 命令、SQL、备份、数据同步、文件传输、磁盘分析、执行 URL、Docker 操作等等，目标可以多选，一台服务器或者十台一起跑。

比如每天 23:30 扫一遍服务器磁盘，只删判定为可放心清的垃圾，谨慎和禁删的一律不动，删之前有单次上限兜底，结果推到首页动态。内置了 14 个模板，改个目标就能用。调度支持 cron、间隔、一次性，也支持文件变化、指标阈值、Webhook 这类触发器。执行历史、日历视图、健康分都有，失败了能从失败那一步继续。

### 磁盘分析

扫完不只是列大小。每一项都告诉你这是什么、谁产生的、能不能清、清了有什么影响：node_modules 和构建缓存标可放心清，数据库数据文件和 Docker overlay 标禁删，认不出来的老实标未识别，不乱判。左边列表右边矩形树图，点一块就下钻。本机和 SSH 服务器都能扫，服务器上不用装任何东西。Windows 整卷扫描优先直读 NTFS 索引，读不了自动退回遍历；Mac 上会提醒 APFS 快照和可清除空间带来的口径偏差。

### AI 助手

接 OpenAI 兼容接口，模型自己配。它不是只能聊天：33 个工具能查表、跑 SQL、执行终端命令、读写文件、画图表、开 SSH 隧道、管 Docker。危险操作会先弹审批，你点头才执行。生成的东西默认只填进编辑器，不会背着你跑。还带 MCP 服务，带鉴权，外部工具可以接进来查你的连接。

### 数据库

MySQL、PostgreSQL、SQLite、Redis、DuckDB、SQLServer、MongoDB、ClickHouse、Elasticsearch、Cassandra、Doris、StarRocks、TDengine，一共 13 种。

表数据分页浏览和编辑、多查询标签、事务手动提交回滚、表设计器（9 种方言，改表前先看 SQL）、ER 图、结构和数据同步、备份恢复、CSV / JSON / SQL / XLSX 导入导出。Redis 有大 key 分析，扫一遍按内存排序，哪个 key 吃内存一目了然。慢 SQL 排名、活跃连接、阻塞链、执行计划也都有。

生产库可以标成生产环境：红色标记，默认只读，想写要临时授权，到期自动收回。改数据之前会预览要动哪张表、影响多少行。

### SSH、文件和 Docker

多页签终端，自带一个默认的本地终端，打开就能用。SFTP / FTP / FTPS 双栏文件管理，传输有队列和进度，支持断点续传。端口转发三种都支持。Docker 能管容器、镜像、网络、卷，远程 Docker 走 SSH 隧道，更新容器前先对比，失败了能恢复。

### 资源监控

本机和 SSH 服务器的 CPU、内存、磁盘、网络、进程、端口，曲线和列表都是 Canvas 画的，刷新不卡。历史能回溯，多台机器放一起看。磁盘分析也挂在这里。

其他零碎的：Telnet、串口、全局搜索、本机服务扫描一键导入（只扫 127.0.0.1）、快捷键自定义、深浅主题、中文和 English 界面、托盘、锁屏、自动备份、CLI。连接密码可以设主密码加密存，Argon2id 加 AES-256-GCM。

## 下载

到 [Releases](https://github.com/xiaoyi0523/LmDesk/releases) 下对应平台的包：

| 平台 | 安装包 |
|---|---|
| macOS（Apple 芯片） | `*_aarch64.dmg` |
| macOS（Intel） | `*_x64.dmg` |
| Windows | `*_x64-setup.exe` 或 `*_x64_en-US.msi` |
| Linux | `*_amd64.AppImage` 或 `*_amd64.deb` |

macOS 版还没签名公证，第一次打开右键点应用图标选「打开」。Windows 弹 SmartScreen 就选「仍要运行」。装好之后应用内能自己检查更新。

第一次用：左侧已经有一条本地终端，点开就能敲命令。新建连接在左下角。本机跑着 MySQL、Redis 之类的，用本机服务扫描直接导入，不用手填。

## 自己编译

需要 Rust（stable）和 Node.js 20+。Linux 还要 WebKitGTK 开发库：

```bash
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libsoup-3.0-dev
```

DuckDB 用的是官方预编译动态库，体积大，没进仓库。先从 [DuckDB 官方 Release](https://github.com/duckdb/duckdb/releases) 下对应平台的 `duckdb-shared-libs-*` 包（当前 v2.0.1，要和 `Cargo.lock` 里的版本对上），把库文件和头文件放进对应目录：

| 平台 | 放置目录 |
|---|---|
| Linux x64 | `vendor/duckdb/linux-x64/` |
| Linux arm64 | `vendor/duckdb/linux-arm64/` |
| macOS arm64 | `vendor/duckdb/macos-arm64/` |
| macOS x64 | `vendor/duckdb/macos-x64/` |
| Windows x64 | `vendor/duckdb/windows-x64/` |

`.cargo/config.toml` 默认指 Linux x64，其他平台改里面的 `DUCKDB_LIB_DIR` / `DUCKDB_INCLUDE_DIR`，或者用同名环境变量覆盖。

然后：

```bash
cd frontend && npm install && npm run build && cd ..
cargo build -p lmdesk-app
./target/debug/lmdesk-app
```

开发模式用 `cargo tauri dev`（要装 tauri-cli），前端端口 18767。测试：

```bash
cargo test --workspace
cd frontend && npm test
```

## 代码结构

前端 Vue 3，壳是 Tauri 2，后端 Rust 分 crate：

```
frontend/          Vue 3 前端
src-tauri/         Tauri 壳与命令层
crates/
  lm-core          连接与加密存储、定时任务逻辑
  lm-db            数据库抽象
  lm-driver-*      各数据库驱动
  lm-ssh           SSH / 终端
  lm-docker        Docker
  lm-transfer      文件传输
  lm-remote        Telnet / 串口等
  lm-ai            AI 助手与工具调用
  lm-monitor       资源监控、磁盘分析、智能动态
  lm-cli           命令行入口
docs/images/       README 截图
```

有个硬规矩：前端单文件不超过 800 行，后端不超过 1000 行，超了就拆。桌面端只显示真数据，模拟数据只在浏览器预览里用。

发版是推 `v*` tag，GitHub Actions 打三端包并发布 Release，更新日志从 `CHANGELOG.md` 对应版本段落提取。自动更新走 GitHub Releases 的 `latest.json`，验签后安装，细节在 [docs/自动更新与崩溃日志.md](docs/自动更新与崩溃日志.md)。

## 参与

Issue 和 PR 都欢迎。提交前跑一遍 `cargo test --workspace` 和前端 `npm test`。界面文案用中文，风格跟现有页面保持一致，新功能先拆模块，别堆大文件。

## 许可证

[MIT](LICENSE)。第三方组件遵循各自许可证，DuckDB 动态库是 DuckDB 官方发行物（MIT）。
