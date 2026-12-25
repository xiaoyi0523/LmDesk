# 存量例外与文件地图

> 本文件是 `lmdesk-frontend-ui` skill 的参考细节，章节号与原规范一致，文中 § 引用跨文件时查 SKILL.md 的 references 索引。
> 内容由原规范逐字拆分，未改写；与代码不一致时以代码为准并同步修订。

## 12. 已知不一致与存量例外（实测记录，勿当规范扩散）

- **本地复制的同规格样式**：约 44 个数据库类视图各带一份几乎相同的 scoped 样式块（`.toolbar/.tabs/.tree/.node/table.grid/.msg/.seg/.statusbar` 等），与 `theme.css` 中 `.lm-toolbar/table.lm-grid/.lm-msg/.lm-seg` 规格相同但类名不同。改规格时需两边同步；新视图优先用 `lm-*` 版本或整段复制现有视图骨架，不要只改一边造成分叉。
- **红色不统一**：`--danger` 为 `#D64545`，但 `App.vue` 表单校验与删除按钮覆盖为 `#d82c20`，Redis 类型色也是 `#D82C20`。新代码用 `--danger`。
- **主色硬编码残留**：`#3671E8` 在组件中仍出现约 52 处（多为标签色/类型色/演示色板，属数据色；少数为本应跟随主题的强调），`#2E9E5B/#D9930D` 各约 70 处（多为状态色字面量与语法/标签色）。新代码用变量，存量不要求一次性清理。
- **ViewShell 未被使用**（§5.3）；**Small 系列为演示组件**（§5.5），与业务控件风格不同，勿混用。
- **两套弹窗遮罩**：`LmDialog`（z 2000、遮罩 `rgba(15,20,30,.38)`、圆角 10px）与 App 内置 `.lm-mask/.lm-dialog`（z 200、遮罩 `rgba(0,0,0,.45)`、圆角 12px）并存；新弹窗用前者。
- **字体未打包**：`NotoSansSC`、`JetBrainsMono` 只写在字体栈里、无 `@font-face`，实际渲染取决于系统字体（§2）。
- **深色主题未覆盖状态色**（§1.1）；跟随系统不监听系统主题变化（§9）。
- `components/batch1/DataTable.vue` 旁有构建残留的伪组件文件（`*_vue_type_*.vue`），`registry.js` 已跳过注册，不要当作组件引用或修改。

## 附录：文件地图

| 路径（相对 `frontend/src/`） | 内容 |
|---|---|
| `styles/theme.css` | 全部 CSS 变量、reset、`lm-*` 共享类（§1、§4） |
| `styles/mdi-subset.css` | MDI 图标子集（生成文件，勿手改，§8） |
| `main.js` | 入口：只注册 Vuetify `VIcon`，引入两份样式 |
| `App.vue` | 主框架、连接面板、页签、右键菜单、内置弹窗、toast、主题切换（§6.1–6.3、§7.4–7.6） |
| `registry.js` | batch 组件懒加载注册、loading/error 挂载、预取 |
| `components/shared/` | LmDialog、LmField、LmTable、MetricCards、ViewShell、AsyncLoading、AsyncError、TransferDialog、SyncDialog、TunnelManager、QueryHistory、ErDiagram（§5） |
| `components/batch1/`（52） | 基础/演示组件（Small 系列、Tooltip、ColorsTag、CodeEditor、DataTable）、设置、全局搜索、导入导出与连接弹窗等 |
| `components/batch2/`（44） | MySQL/SQLite/SQLServer 视图与配置、通用数据库骨架（TablesView、Base*Editor/List） |
| `components/batch3/`（10） | PostgreSQL、DuckDB |
| `components/batch4/`（5） | ClickHouse |
| `components/batch5/`（9） | Cassandra、Elasticsearch、MongoDB |
| `components/batch6/`（14） | Doris、StarRocks、TDengine |
| `components/batch7/`（16） | Redis、Docker |
| `components/batch8/`（29） | SSH 终端、SFTP/文件、FTP、SCP、快捷命令 |
| `components/batch9/`（7） | Telnet、串口、LLM 窗口、混合配置 |
| `components/batch10/`（2） | 实时信息、Vuetify 演示页 |
| `api/tauri.js` | Tauri 命令封装（invoke） |
| `api/real.js` | 真/模拟判定、单元格格式化、元数据拍平 |
| `api/tools.js` | 标签色板、kind 映射、格式化、模拟 schema/同步/隧道/历史 |
| `api/health.js` | 连接健康状态与巡检 |
| `utils/hotkeys.js` | 快捷键注册表、绑定持久化、全局分发（§7.7） |
| `utils/errors.js` | 错误文案友好化（§7.5） |
| `mock/data.js` | 模拟连接/表/容器数据、类型图标与颜色与视图映射（§1.4、§8） |
