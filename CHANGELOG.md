# 更新日志

LmDesk 的版本更新记录。发布新版本时先在这里加对应版本段落，
GitHub Actions 打包后会自动把该段落用作 Release 说明。

## [未发布]

## [0.1.0] - 2026-12-22

首个开源基线版。全部功能免费开放，无需注册登录，连接保存在本地，
可选主密码加密（Argon2id + AES-256-GCM）。

### 新增

- **连接管理**：分组、标签、收藏、搜索、加密存储、导入导出；
  内置默认本地终端（真 PTY，未解锁也能打开）；
  本机服务扫描（只扫 127.0.0.1，端口协议识别 + 系统服务 + 进程/配置文件）一键导入
- **数据库**：MySQL、PostgreSQL、SQLite、Redis、DuckDB、SQLServer、
  MongoDB、ClickHouse、Elasticsearch、Cassandra、Doris、StarRocks、TDengine
  - 元数据树、表数据分页浏览与编辑、SQL 查询与历史、执行计划
  - 表设计器（9 种方言建表/改表、SQL 预览）、ER 图、结构与数据同步
  - 数据导入导出（CSV / JSON / SQL）、DDL 导出
  - Redis 键扫描、多种格式查看编辑、TTL、集群/哨兵
  - SSH 隧道、代理、SSL 连接
- **SSH 与文件**：多页签终端、SFTP/FTP/FTPS 双栏文件管理、
  传输队列与进度、SCP、压缩解压、端口转发隧道（本地/远程/动态）、快捷命令
- **Docker**：容器/镜像/网络/卷管理、日志、exec、Compose、
  远程 Docker（SSH 隧道）、TLS 连接
- **资源监控**：本机与 SSH 服务器的 CPU / 内存 / 磁盘 / 网络 /
  进程 / 连接端口监控，历史回溯、多机总览
- **AI 助手**：OpenAI 兼容接口、多模型配置、流式对话、
  完整工具调用（查表、执行 SQL、终端命令、文件操作、图表等，危险操作需审批）、
  MCP 服务（带鉴权）
- **其他**：Telnet、串口、全局搜索、快捷键自定义、深浅主题、
  简体中文 / English 界面、托盘与关闭窗口策略、锁屏、自动备份、CLI
- **自动打包**：GitHub Actions 三端打包
  （macOS arm64/x64 dmg、Windows msi/nsis、Linux AppImage/deb），
  推送 `v*` tag 自动发布 Release，更新日志从本文件提取
