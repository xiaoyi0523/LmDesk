# 图标、主题与数据文案

> 本文件是 `lmdesk-frontend-ui` skill 的参考细节，章节号与原规范一致，文中 § 引用跨文件时查 SKILL.md 的 references 索引。
> 内容由原规范逐字拆分，未改写；与代码不一致时以代码为准并同步修订。

## 8. 图标（MDI 子集）

- 图标库为 Material Design Icons 字体（`@mdi/font`），但只打包子集：`styles/mdi-subset.css` 由 `frontend/scripts/gen-mdi-subset.mjs`（工程根相对路径）扫描 `src` 中实际用到的 `mdi-*` 类名 + Vuetify 内部默认图标生成，当前 305 个（全量约 7000），`@font-face` 只引用 woff2。**该文件勿手改**；新增图标后重跑 `node scripts/gen-mdi-subset.mjs`（在 `frontend/` 下），否则新图标不显示。
- 用法：`<v-icon size="15">mdi-refresh</v-icon>`（Vuetify 的 VIcon，全站约 2676 处、182 个文件）；颜色用 `color` prop 传 CSS 变量或类型色（如 `color="var(--primary)"`、`:color="typeColor[type]"`），默认继承文字色。加载态把 `mdi-spin` 拼进图标名：`mdi-loading mdi-spin`。
- 尺寸约定（实测）：15px 最常用（约 606 处，按钮内/菜单项/树节点），14px（子工具栏按钮）、16px（连接行/图标按钮）、13px（页签关闭叉/小标签）、17px（顶栏图标按钮）、18px（视图标题图标）、19px（图标栏/单选框）、26px（配置弹窗头部）、30px（错误页）。新图标按所在控件层级选尺寸，不要用默认 24px。
- 常用图标语义（沿用现有，不要换同义图标）：刷新 `mdi-refresh`、新建 `mdi-plus`、关闭 `mdi-close`、复制 `mdi-content-copy`、删除 `mdi-delete-outline`、搜索 `mdi-magnify`、展开/收起 `mdi-chevron-down/right`、运行 `mdi-play`、保存 `mdi-content-save-outline`、导入/导出 `mdi-import`/`mdi-export`、编辑 `mdi-pencil-outline`、历史 `mdi-history`、同步 `mdi-table-sync`、连接 `mdi-lan-connect`、检测 `mdi-pulse`/`mdi-lan-check`、收藏 `mdi-star`/`mdi-star-outline`、更多 `mdi-dots-vertical`、设置 `mdi-cog-outline`。
- 连接类型图标映射在 `mock/data.js` 的 `typeIcon`（MySQL `mdi-database`、PostgreSQL `mdi-elephant`、Redis `mdi-database-outline`、MongoDB `mdi-leaf`、Elasticsearch `mdi-magnify`、SQLServer `mdi-database-cog`、ClickHouse `mdi-chart-bar`、SQLite `mdi-feather`、Doris `mdi-database-search`、StarRocks `mdi-star-four-points`、DuckDB `mdi-duck`、TDengine `mdi-chart-timeline-variant`、Cassandra `mdi-eye-outline`、SSH `mdi-console`、SFTP `mdi-folder-network`、Docker `mdi-docker`、Telnet `mdi-lan-connect`、串口 `mdi-serial-port`；MariaDB 同 MySQL），未知类型回退 `mdi-database`。新增连接类型时在此登记图标+颜色+视图映射（`viewByType`）。

## 9. 主题切换

- 机制：`document.documentElement.dataset.theme` 取 `light`/`dark`，CSS 变量随 `html[data-theme="dark"]` 切换（§1.1）；没有过渡动画，瞬时切换。
- 入口有二：顶栏图标按钮（`mdi-weather-night`/`mdi-weather-sunny`，title 随状态变「切换深色/切换浅色」）在深浅间二态切换；设置页三选一（浅色/深色/跟随系统，预览卡选择），跟随系统读 `matchMedia('(prefers-color-scheme: dark)')` 当时取值（不监听系统变化实时跟随）。出处：`App.vue` 的 `toggleTheme/applyThemeSetting`、`components/batch1/Setting.vue` 的 `themes/applyThemeValue`。
- 持久化：localStorage 键 `lm-theme` 存解析后的 `light`/`dark`（启动即读、避免闪烁）；Tauri 环境同时写设置键 `theme`（可为 `system`），启动后异步读回覆盖。强调色同理存设置键 `accent`，应用方式见 §1.3。
- 写新样式时必须在两主题下都成立：只用变量取色（§1），需要深色专属值时按语法高亮的先例写 `html[data-theme="dark"] .类名{…}` 覆盖，并同时给出浅色值。

## 10. 数据与文案的 UI 约定

- 真/假数据：`api/real.js` 的 `isReal(asset)`（Tauri 且连接带 `raw`）决定走真命令还是模拟数据；模拟数据集中在 `mock/data.js`（连接分组、类型映射、表/行/容器等样本）。视图在模拟态也要完整可看（预览用途），但操作结果文案要标注模拟（§7.5）。
- 后端调用统一经 `api/tauri.js` 的 `invoke` 封装（命令名 snake_case）；健康状态在 `api/health.js`（状态口径：筛选按 online/offline/unknown，指示点 checking 优先）；标签色板、数据库 kind 列表、时间/字节格式化在 `api/tools.js`。UI 组件不要直接拼 invoke 或自造格式化。
- 数字与时间：延迟显示 `xxms`，行数/计数用阿拉伯数字，时间用 `api/tools.js` 的 `fmtTime`；文件大小用 `fmtBytes`。空值在表格显示 `NULL`、在说明文字显示「—」或「从未成功」等明确文案，不要留空白让人猜。
