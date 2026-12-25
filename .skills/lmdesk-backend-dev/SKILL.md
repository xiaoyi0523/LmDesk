---
name: lmdesk-backend-dev
description: LmDesk 后端开发规范。新增或修改 LmDesk 的 Rust crate、数据库驱动、Tauri command、事件、连接缓存、导入导出、同步时使用；先按本 skill 的索引读对应 references，业务逻辑进 lm-* crate、命令层只转发，真实报错不假成功。
---

# LmDesk 后端开发

Tauri 2 壳 + Rust workspace：`crates/` 下 `lm-*` crate + `src-tauri`（`lmdesk-app`）。前后端接口为 Tauri command + event，不用 HTTP。
规范由现有代码实测提取；与代码不一致时以代码为准并同步修订本 skill。

## 工作流

1. 先判断功能归属层（核心/数据库抽象/驱动/功能/命令层），按下方索引只读相关的 references。
2. 业务逻辑写进对应 `lm-*` crate；命令层只做参数转换与转发。
3. 新 crate 登记根 `Cargo.toml` 的 `members`；新命令注册进 `tauri::generate_handler!`，未注册等于不存在。
4. 新连接类型接入缓存失效路径（`evict_asset_caches` / `clear_connection_caches`）。
5. 补测试：纯函数单测、不可达地址返回连接错误、能本地 mock 的真跑协议；未真机联调的明说未实测，不把编译+单测说成已实测。
6. 跑 `cargo test`（相关 crate 或 workspace）与 `cargo build -p lmdesk-app` 验证；逐项汇报完成情况与验证结果。

## 核心规则

1. 核心层不依赖 Tauri：只有 `src-tauri` 可以依赖 `tauri`，`lm-*` crate 一律不依赖，保证能单独测试。
2. 依赖单向向下：`lm-db` → `lm-core`，驱动 → `lm-db`，禁止反向与循环依赖；新功能先定归属层再加依赖。
3. 一个数据库一个独立驱动 crate，驱动之间互不依赖（走同协议也不例外）。
4. 命令层只转发：取状态 → 转参数 → 调 crate → `map_err(friendly)`；协议、SQL、解析、状态机下沉 crate。命令统一返回 `Result<T, String>`，流式数据走 kebab-case event。
5. 真实报错，不假成功：连接/认证/参数失败返回真实 `Err`；未接通或不支持明确返回 `Unsupported` 并说明原因；批量操作逐条收集失败并给出报告。
6. 错误用本 crate 的 Error 类型（驱动统一 `DbError`），中文文案；不把第三方错误类型泄漏到上层签名。
7. 拼 SQL 标识符必须引用转义（`lm-db` 的 `quote_ident` 系列），禁止裸拼；值参数走绑定。
8. `table_page` 入口先 `normalize_page`（页大小上限 1000）；导入导出分批流式，禁止全表/全文件一次性读进内存。
9. 连接复用：数据库走驱动 `ConnCache`，SSH/Docker 走命令层缓存+验活；指纹不留明文密码；驱动统一导出 `evict_cached_connection` 与 `clear_connection_cache`。
10. 开发阶段不做旧数据兼容：不写旧库迁移/容错跳过分支，表结构直接按新结构建。
11. 已移除功能不加回（登录/会员、RDP、VNC、Oracle、达梦、金仓等），除非用户重新开口。
12. 数据安全：密码/私钥加密落盘，凭证走环境变量不写死进代码。
13. 文件大小：单个 `.rs` 不超过 1000 行，`lib.rs` 只做导出与组装；新功能先拆模块再写。

完整项目规则与新增功能检查清单见 `references/project-rules.md`（其中「暂不做」条目为定版时状态，以代码现状为准）。

## References 索引（按需读）

| 任务 | 读 |
|---|---|
| 工程总览、crate 分层与依赖规则、第三方库选型、命名（crate/命令/事件/字段/错误类型） | `references/architecture.md`（§1–§3） |
| 各 crate Error 类型、friendly 中文友好化、命令层参数/返回值/同步异步/事件/缓存失效/驱动分发 | `references/errors-and-commands.md`（§4–§5） |
| 新驱动：`DbDriver` 五方法、统一模型、连接缓存、标识符引用、分页上限 | `references/drivers.md`（§6） |
| 测试层级要求、mock 真跑、真机联调口径、连接复用/分页流式/N+1/release profile | `references/testing-and-performance.md`（§7–§8） |
| 项目规则全文、新增功能检查清单、文件大小规范、打包防复发 | `references/project-rules.md`（§9–§10） |

## 完成检查

- [ ] 归属层正确，命令层只转发；新 crate/新命令已登记注册
- [ ] 错误真实、中文文案，未接通返回 `Unsupported`
- [ ] 标识符引用、分页归一化、连接缓存与失效路径齐全
- [ ] 单测 + 不可达报错 + （能 mock 则）mock 真跑；未联调项明说
- [ ] `cargo test` 与 `cargo build -p lmdesk-app` 通过；文件未超 1000 行
