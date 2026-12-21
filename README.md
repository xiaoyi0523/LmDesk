<div align="center">

<img src="docs/images/logo.png" width="112" alt="LmDesk Logo" />

# LmDesk

**数据库、SSH、Docker 一站式桌面工具**

一个应用管全部连接：数据库、服务器、容器在同一窗口操作，数据只存本地。

[![Release](https://img.shields.io/github/v/release/xiaoyi0523/LmDesk?label=最新版&color=2f7fc4)](https://github.com/xiaoyi0523/LmDesk/releases)
[![Downloads](https://img.shields.io/github/downloads/xiaoyi0523/LmDesk/total?label=下载量&color=2ea36b)](https://github.com/xiaoyi0523/LmDesk/releases)
[![License](https://img.shields.io/github/license/xiaoyi0523/LmDesk?label=许可证&color=green)](LICENSE)
[![Platform](https://img.shields.io/badge/平台-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey)](#下载安装)
[![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri&logoColor=white)](https://tauri.app)
[![Rust](https://img.shields.io/badge/Rust-stable-DEA584?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Vue](https://img.shields.io/badge/Vue-3-4FC08D?logo=vuedotjs&logoColor=white)](https://vuejs.org)

**全部功能免费开放 · 无需注册登录 · 本地优先**

[下载安装](#下载安装) · [界面预览](#界面预览) · [功能总览](#功能总览) · [快速开始](#快速开始) · [架构](#架构) · [参与开发](#参与开发) · [更新日志](CHANGELOG.md)

![LmDesk 主界面](docs/images/main.jpg)

</div>

## 为什么用 LmDesk

日常开发要在数据库客户端、SSH 终端、文件传输、Docker 面板、监控工具之间来回切换，连接信息散落各处，生产库和测试库长得一样还容易改错。LmDesk 把这些收进一个应用：

| | |
|---|---|
| 🔒 **本地优先** | 连接与设置只存本机，不上传任何服务器；可选主密码加密（Argon2id + AES-256-GCM） |
| 🆓 **无账号无会员** | 打开就能用，全部功能开放，不锁功能、不弹付费墙 |
| 🛡️ **生产保护** | 生产连接红色标记、默认只读、临时授权写入到期自动回收，变更前预览目标与影响范围 |
| ⚡ **性能** | Rust 后端 + Canvas 数据网格与监控曲线，万行表格滚动流畅，刷新 60 帧不卡 |
| 🧭 **一站式** | 数据库、SSH、文件、Docker、监控、巡检、AI 共用一份连接列表 |

## 界面预览

| 数据库 | SSH 终端 |
|:---:|:---:|
| ![数据库视图](docs/images/database.jpg) | ![SSH 终端](docs/images/ssh.jpg) |
| **资源监控** | **AI 助手** |
| ![资源监控](docs/images/monitor.jpg) | ![AI 助手](docs/images/ai.jpg) |

## 功能总览

### 🗄️ 数据库

支持 **MySQL、PostgreSQL、SQLite、Redis、DuckDB、SQLServer、MongoDB、ClickHouse、Elasticsearch、Cassandra、Doris、StarRocks、TDengine**。

- 元数据树、表数据分页浏览与编辑、多查询标签、查询中止、事务手动提交 / 回滚
- 服务端筛选排序、多结果集、草稿自动保存与崩溃恢复、参数化查询与 SQL 片段
- 表设计器（9 种方言建表 / 改表、SQL 预览）、ER 图、结构与数据同步
- 业务库备份与恢复、CSV / JSON / SQL / XLSX 导入导出、数据字典导出、跨库迁移
- Redis 键扫描、多格式查看编辑、TTL、集群 / 哨兵；SSH 隧道、代理、SSL 连接
- 慢 SQL 排名、活跃连接与阻塞链、可视化执行计划

### 🖥️ SSH 与文件

- 多页签终端（内置默认「本地终端」，真 PTY）、快捷命令、广播输入
- SFTP / FTP / FTPS 双栏文件管理、传输队列与进度、断点续传、完整性校验
- SCP、压缩解压、目录对比同步、远程编辑与冲突检测
- 端口转发隧道（本地 / 远程 / 动态 SOCKS5）
- 服务器概览、systemd 服务管理、Crontab 可视化、日志实时追踪、脚本库批量执行

### 🐳 Docker

- 容器 / 镜像 / 网络 / 卷管理、日志、exec、Compose 项目
- 远程 Docker（SSH 隧道）、TLS 连接、容器更新前对比与失败恢复、数据卷备份

### 📈 资源监控与巡检

- 本机与 SSH 服务器的 CPU / 内存 / 磁盘 / 网络 / GPU / 进程 / 连接端口监控
- 历史回溯、多机总览、阈值告警、统一任务中心
- 项目工作空间：连接按项目与环境（生产 / 测试 / 开发）组织，一键巡检出报告

### 🤖 AI 助手

- OpenAI 兼容接口、多模型配置、流式对话、图片多模态
- 完整工具调用：查表、执行 SQL、终端命令、文件操作、图表、SSH 隧道、Docker 等，危险操作走审批
- 结合表结构、执行计划与监控指标做诊断；MCP 服务（带鉴权）供外部工具接入

### ✨ 其他

Telnet、串口、全局搜索、本机服务扫描一键导入、快捷键自定义、深浅主题、简体中文 / English 界面、托盘与关闭窗口策略、锁屏、自动备份、CLI。

## 下载安装

到 [Releases](https://github.com/xiaoyi0523/LmDesk/releases) 下载对应平台安装包：

| 平台 | 安装包 | 说明 |
|---|---|---|
| macOS（Apple 芯片） | `*_aarch64.dmg` | M 系列芯片 |
| macOS（Intel） | `*_x64.dmg` | Intel 芯片 |
| Windows | `*_x64-setup.exe` / `*_x64_en-US.msi` | 任选其一 |
| Linux | `*_amd64.AppImage` / `*_amd64.deb` | AppImage 免安装 |

> ⚠️ macOS 版暂未签名公证，首次打开请右键应用图标 →「打开」。Windows 若弹出 SmartScreen 提示，选「仍要运行」。

## 快速开始

1. 安装后打开应用，左侧连接列表已有一条默认「本地终端」，点开即可使用
2. 点左下角新建连接，选数据库 / SSH / Docker 等类型，填入地址与凭据
3. 本机已跑着 MySQL、Redis、Docker 等服务时，用「本机服务扫描」一键导入（只扫 127.0.0.1，不扫局域网）
4. 建议在设置里设一个主密码，连接密码会加密存储；生产环境连接记得标为生产环境，自动开启只读保护

## 架构

```mermaid
flowchart TB
    UI["Vue 3 前端<br/>Canvas 数据网格 · 监控曲线 · 中英双语"]
    Shell["Tauri 2 壳<br/>命令层 · 托盘 · 权限"]
    subgraph Core["Rust 核心 crate"]
        Store["lm-core<br/>连接与加密存储"]
        DB["lm-db + lm-driver-*<br/>13 种数据源驱动"]
        SSH["lm-ssh / lm-transfer<br/>终端 · SFTP · 隧道"]
        Docker["lm-docker"]
        AI["lm-ai<br/>工具调用 · MCP"]
        Mon["lm-monitor<br/>资源监控"]
    end
    UI <--> Shell <--> Core
    DB --> Target1["数据库"]
    SSH --> Target2["服务器"]
    Docker --> Target3["容器"]
```

- 前后端单文件行数上限（前端 800 / 后端 1000），新功能先拆模块再写
- 桌面端只显示真数据，模拟数据仅用于浏览器预览

## 参与开发

### 环境要求

- Rust（stable）、Node.js 20+
- Linux 额外需要 WebKitGTK 开发库：

```bash
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libsoup-3.0-dev
```

### 构建运行

DuckDB 使用官方预编译动态库（体积较大，不进 Git 仓库），构建前先按 [DuckDB 动态库](#duckdb-动态库) 下载放置。

```bash
cd frontend && npm install && npm run build && cd ..
cargo build -p lmdesk-app
./target/debug/lmdesk-app
```

开发模式：`cargo tauri dev`（需安装 tauri-cli），前端 dev server 端口 18767。

测试：

```bash
cargo test --workspace
cd frontend && npm test
```

### DuckDB 动态库

从 [DuckDB 官方 Release](https://github.com/duckdb/duckdb/releases) 下载对应平台的 `duckdb-shared-libs-*` 包（版本须与 `Cargo.lock` 中 duckdb crate 编码版本一致，当前 v2.0.1），解压后把动态库与头文件放进下表目录：

| 平台 | 下载包 | 放置目录 |
|---|---|---|
| Linux x64 | duckdb-shared-libs-linux-amd64.tar.gz | `vendor/duckdb/linux-x64/` |
| Linux arm64 | duckdb-shared-libs-linux-arm64.tar.gz | `vendor/duckdb/linux-arm64/` |
| macOS arm64 | duckdb-shared-libs-osx-arm64.tar.gz | `vendor/duckdb/macos-arm64/` |
| macOS x64 | duckdb-shared-libs-osx-amd64.tar.gz | `vendor/duckdb/macos-x64/` |
| Windows x64 | duckdb-shared-libs-windows-amd64.tar.gz | `vendor/duckdb/windows-x64/` |

`.cargo/config.toml` 默认指向 `vendor/duckdb/linux-x64`。其他平台把其中 `DUCKDB_LIB_DIR` / `DUCKDB_INCLUDE_DIR` 改为对应目录，或用同名环境变量覆盖；打包时 `src-tauri/tauri.conf.json` 的 `bundle.resources` 默认带 Linux 版动态库，macOS 已有 `src-tauri/tauri.macos.conf.json` 覆盖，其他平台按同样方式调整。

### 项目结构

```
frontend/          Vue 3 前端
src-tauri/         Tauri 2 壳与命令层
crates/
  lm-core          连接与加密存储
  lm-db            数据库抽象
  lm-driver-*      各数据库驱动（MySQL / PG / Redis / Mongo …）
  lm-ssh           SSH / 终端
  lm-docker        Docker
  lm-transfer      文件传输
  lm-remote        Telnet / 串口等
  lm-ai            AI 助手
  lm-monitor       资源监控
  lm-cli           命令行入口
docs/images/       README 截图
```

开发规范见 `前端UI规范.md` / `后端开发规范.md`。

### 发版

更新 `CHANGELOG.md` 对应版本段落，推送 `v*` tag，GitHub Actions 自动打包 macOS / Windows / Linux 三端并发布 Release，更新日志从 CHANGELOG 提取。应用内自动更新走 GitHub Releases 的 `latest.json`（签名验签后安装），崩溃日志只存本地、设置页可导出；CI 签名 Secret 配置与说明见 [docs/自动更新与崩溃日志.md](docs/自动更新与崩溃日志.md)。

### 贡献

欢迎 Issue 与 Pull Request。提交前请跑通 `cargo test --workspace` 与前端 `npm test`；界面文案保持中文、与现有风格一致；新功能先拆模块，单文件不超行数上限。

## 许可证

[MIT](LICENSE)。第三方组件遵循各自许可证；DuckDB 动态库为 DuckDB 官方发行物（MIT）。
