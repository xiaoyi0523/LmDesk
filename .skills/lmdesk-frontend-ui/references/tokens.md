# 设计令牌：配色、字体、间距与尺寸

> 本文件是 `lmdesk-frontend-ui` skill 的参考细节，章节号与原规范一致，文中 § 引用跨文件时查 SKILL.md 的 references 索引。
> 内容由原规范逐字拆分，未改写；与代码不一致时以代码为准并同步修订。

## 1. 配色

### 1.1 CSS 变量（唯一颜色来源）

全部语义色定义在 `styles/theme.css` 的 `:root`（浅色）与 `html[data-theme="dark"]`（深色）。组件内一律用 `var(--…)` 引用；实测引用频次最高的是 `--border-soft`（约 1180 次）、`--muted`（约 865）、`--surface-2`（约 548）、`--primary`（约 380）、`--text`（约 338）、`--surface`（约 253）、`--hover`（约 214）。

| 变量 | 浅色 | 深色 | 用途（按代码实际用法） |
|---|---|---|---|
| `--bg` | `#EDEFF2` | `#222427` | 应用底色（`body` 背景）、toast/Logo 反色字 |
| `--surface` | `#FFFFFF` | `#1A1B1D` | 卡片、弹窗、输入框、表格底 |
| `--surface-2` | `#F7F8FA` | `#242629` | 次级面：按钮底、表头、工具栏分区、代码/SQL 块底 |
| `--primary` | `#3671E8` | `#82B1FF` | 主色：主按钮、选中、焦点边框、链接式强调 |
| `--primary-soft` | `rgba(54,113,232,.12)` | `rgba(130,177,255,.16)` | 主色弱底：选中行/页签、焦点光晕、筛选 chip 选中底 |
| `--text` | `#111111` | `#EEEEEE` | 正文 |
| `--muted` | `#666666` | `#999999` | 次要文字、图标默认色、表头字 |
| `--border` | `#CCCCCC` | `#3E3E3E` | 强边框（分隔竖线 `.vline` 等，实际引用较少，约 57 次） |
| `--border-soft` | `rgba(0,0,0,.08)` | `rgba(255,255,255,.09)` | 默认边框：卡片、输入、表格线、分隔线 |
| `--editor` | `#FFFFFF` | `#000000` | 代码编辑区底（CodeMirror、SQL textarea） |
| `--terminal` | `#F3F7FF` | `#202124` | 终端区底 |
| `--menu-bg` | `#EDEEF0` | `#2C2E31` | 右键菜单底（`.lm-menu`） |
| `--hover` | `rgba(0,0,0,.05)` | `rgba(255,255,255,.06)` | 悬停底（行、按钮、图标按钮） |
| `--active` | `#DCE3EE` | `#34383F` | 强选中底（左侧图标栏 `.rail-btn.on`） |
| `--danger` | `#D64545` | 同浅色（深色未覆盖） | 危险/错误/离线 |
| `--success` | `#2E9E5B` | 同浅色（深色未覆盖） | 成功/在线 |
| `--warning` | `#D9930D` | 同浅色（深色未覆盖） | 警告/检测中 |
| `--radius` | `8px` | 同浅色 | 卡片圆角（`.lm-card`） |
| `--shadow` | `0 8px 28px rgba(20,30,50,.16),0 2px 8px rgba(20,30,50,.10)` | `0 8px 28px rgba(0,0,0,.5)` | 弹窗、菜单、下拉浮层、toast |

出处：`styles/theme.css` 第 1–14 行。注意深色主题只覆盖上表标注的变量，`--danger/--success/--warning/--radius` 两主题共用同一值，新增状态色时不要假设深色另有取值。

### 1.2 状态色用法

- 在线/成功用 `--success`，离线/错误/删除用 `--danger`，检测中/暂停用 `--warning`，未知用 `--muted` 降透明度。典型实现：连接健康点 `.health-dot`（8px 圆点，`App.vue` scoped 样式）、Docker 状态 `.state-dot/.st-running/.st-exited/.st-paused`（`components/batch7/DockerView.vue`）、Redis/终端连接点 `.dot/.dot.off`（`components/batch7/RedisView.vue`、`components/batch8/SshTerminal.vue`）。
- 消息条 `.lm-msg.ok` 用 `--success` 字 + `rgba(46,158,91,.4)` 边框；`.lm-msg.warn` 用 `--danger` 字 + `rgba(214,69,69,.4)` 边框 + `rgba(214,69,69,.06)` 底。出处：`styles/theme.css` 的 `.lm-msg` 系列；各数据库视图本地 `.msg/.msg.ok/.msg.warn` 与之同值（见 §12）。
- 表单校验错误在 `App.vue` 里用硬编码 `#d82c20`（`.lm-input.invalid`、`.field-err`、`.lm-err`、`.lm-btn.danger` 的 scoped 覆盖），与 `--danger:#D64545` 不一致，属存量例外（见 §12），新代码不要再引入第三种红色。

### 1.3 强调色（accent）

设置页提供 8 个强调色，选中后通过内联样式覆盖 `--primary` 与 `--primary-soft`（后者为色值 + `1F` 透明度后缀）：`#3671E8`（默认）、`#2E9E5B`、`#D64545`、`#D9930D`、`#7C4DBE`、`#0E9BB5`、`#E5639B`、`#5B6B7C`。出处：`components/batch1/Setting.vue` 的 `accents`、`applyAccentValue`。这意味着 `--primary` 不是固定蓝，任何写死 `#3671E8` 的地方都不会跟随强调色——新代码必须用变量（存量硬编码见 §12）。

### 1.4 类型色与标签色（数据色，允许硬编码）

以下颜色表达的是「对象类型/用户标签」本身，不随主题变，集中定义、不要在组件里另编：

- 连接类型图标色 `typeColor`：MySQL `#E48E00`、PostgreSQL `#336791`、Redis `#D82C20`、MongoDB `#47A248`、Elasticsearch `#00BFB3`、ClickHouse `#D9B400`、Docker `#2496ED`、SSH `#2E9E5B`、SQLite `#5B8DB8`；未定义类型回退 `#888`。出处：`mock/data.js` 的 `typeColor`，`App.vue` 连接行/页签/子菜单均以 `typeColor[type]||'#888'` 取色。视图标题栏图标也用同一色值（如 `components/batch2/MysqlView.vue` 工具栏 `#E48E00`）。
- 连接标签色板 `TAG_COLORS`：`#3671E8 #2E9E5B #D64545 #D9930D #7C4DBE #0E9BB5 #E5639B #5B6B7C`（与强调色板相同）。出处：`api/tools.js`。标签 chip 的渲染方式是色值拼透明度：底 `color+'26'`、边框 `color+'55'`（筛选区选中时 `+'88'`，编辑弹窗 `+'66'`），文字用原色。出处：`App.vue` 的 `.asset-tag`、`.filter-chip` 绑定与标签编辑弹窗。
- 收藏星/文件夹黄：`#E8B93C`（`App.vue` 分组行文件夹图标、收藏星、筛选「只看收藏」）。
- 颜色标签演示组件另有一套 10 色板（含 `#E8830C #111111` 等），仅用于该演示页，不要当作全局色板。出处：`components/batch1/ColorsTag.vue` 的 `colors`。

### 1.5 代码与终端配色

- SQL/JSON 语法高亮（自写高亮的视图）：关键字 `.k` 浅 `#7C4DBE` / 深 `#C792EA`，字符串 `.s` 浅 `#2E7D32` / 深 `#9CCC65`，数字 `.n` 浅 `#B26A00` / 深 `#FFB74D`，注释 `.c` 用 `--muted`。深色覆盖写成 `html[data-theme="dark"] .k{…}`，在 batch5/batch6/batch9 等约 23 个文件里重复出现（代表：`components/batch5/EsView.vue`）。
- CodeMirror 编辑器不用 one-dark 主题包（依赖里有但未启用），用 `EditorView.theme` 把背景/文字/行号槽/活动行/选区全部映射到 `--editor/--text/--surface-2/--muted/--hover/--primary-soft`，光标 `--primary`。出处：`components/batch1/CodeEditor.vue` 的 `makeState`。
- xterm 终端主题按深浅两套硬编码：浅 `{background:'#F3F7FF',foreground:'#1F2733',cursor:'#3671E8',selectionBackground:'rgba(54,113,232,.28)'}`，深 `{background:'#202124',foreground:'#E8EAED',cursor:'#82B1FF',selectionBackground:'rgba(130,177,255,.35)'}`；背景值与 `--terminal` 一致。出处：`components/batch8/SshTerminal.vue` 的 `Terminal` 构造。
- Tooltip 固定深色底：`rgba(30,32,36,.94)` 底 + `#F2F3F5` 字，不随主题变。出处：`components/batch1/Tooltip.vue` 全局样式、`.tooltip-body`；`App.vue` 健康提示复用同值。

## 2. 字体

- 正文字体族：`"NotoSansSC","PingFang SC","Microsoft YaHei",system-ui,sans-serif`，定义在 `styles/theme.css` 的 `:root`。注意代码里没有 `@font-face` 引入 NotoSansSC/JetBrainsMono 字体文件，实际靠系统字体回退；不要假设这两个字体一定存在。
- 等宽字体族：`.mono` 类为 `"JetBrainsMono",ui-monospace,Menlo,Consolas,monospace`（`styles/theme.css`）；各视图本地代码区多写 `ui-monospace,Menlo,monospace` 或带 `Consolas` 的版本，CodeMirror/xterm 用与 `.mono` 相同的完整栈（`components/batch1/CodeEditor.vue`、`components/batch8/SshTerminal.vue`）。主机、端口、SQL、日志、单元格数据等机器文本用等宽（模板里加 `class="mono"` 或本地 `.code/.log` 类）。
- 基础字号：`body` 13px（`styles/theme.css`）。实测全站字号分布（201 个 Vue 文件）：12.5px 约 490 处、12px 约 450 处、11.5px 约 224 处、13px 约 113 处、11px 约 105 处，其余为标题/大数字。约定俗成的层级：
  - 12.5px：控件与正文默认（`.lm-btn`、`.lm-input`、`.lm-menu`、表格 `table.lm-grid`/本地 `table.grid`、视图根 `.root`）。
  - 13px：页签（`.tab`、`.vs-tabs button`）、toast、终端默认字号、CodeMirror 字号。
  - 12px：次要说明、消息条 `.lm-msg`、SQL 块 `.lm-sql`、日志 `.log`、tooltip。
  - 11.5px：标签 `.lm-tag`、筛选 chip、状态栏 `.statusbar`、字段提示 `.hint`、kbd。
  - 11px / 10.5px：计数、延迟、连接小标签等最弱信息。
  - 14–14.5px：视图标题（`.vs-title` 14px、`LmDialog` 标题 14.5px、Logo 14.5px、连接面板标题 13.5px）。
  - 15–16px：配置弹窗头部名称（15px）、演示页标题（16px，如 `Tooltip.vue` 的 `.tt-title`）。
  - 24px：指标大数字（`components/shared/MetricCards.vue` 的 `.val`）。
- 字重实测：600 约 293 处、500 约 91 处、550 约 64 处、650 约 61 处、700 约 41 处、400 约 37 处。约定：标题/选中页签/分组行用 600（分组行 550、面板标题 600、弹窗标题 600）；表头 500；指标数字与配置弹窗名称 650；Logo 700、Logo 标记 800。正文不加粗，强调靠颜色（`--muted` → `--text`）区分。
- 行高：正文未设全局行高；代码/SQL 1.65（`.lm-sql`、本地 `textarea.code`、行号槽 `.gutter`），日志 1.7（`.log`），说明文字 1.6–1.7（如 `.small-note` 1.6、空状态 1.7）。终端行高 1.25（`SshTerminal.vue`）。
- `button/input/select/textarea` 继承字体（`font:inherit`，`styles/theme.css` reset）；按钮默认无背景无边框，样式全靠 `.lm-btn` 等类。

## 3. 间距、尺寸、圆角、阴影

### 3.1 间距

没有间距变量，靠约定数值。实测 `gap` 高频值：6px（约 425 处）、8px（约 301）、2px（约 107，图标按钮组）、7px、5px、10px、12px、4px、16px。约定：

- 工具栏内元素间距 6px（`.lm-toolbar`/本地 `.toolbar` 的 `gap:6px`，内边距 `6px 10px`）。
- 按钮内图标与文字 5px（`.lm-btn` 的 `gap:5px`）；图标按钮组 2px（`App.vue` 的 `.top-actions`、`.asset-head`）。
- 表单字段纵向间距 12px（`LmField` 的 `margin-bottom:12px`）；双列表单列距 16px（本地 `.form-grid{gap:0 16px}`）。
- 卡片内边距常见 `12px 14px` / `14px 16px` / `16px`；弹窗体 `6px 16px 14px`、弹窗头 `12px 16px 8px`、弹窗脚 `10px 16px 14px`（`components/shared/LmDialog.vue`）。
- 表格单元格：表头 `7px 10px`、表体 `6.5px 10px`（`styles/theme.css` 的 `table.lm-grid`，本地 `table.grid` 同值）；`LmTable` 组件略大（表头 `8px 10px`、表体 `7px 10px`）。
- 主框架外边距：`.main` 内边距 `0 6px 6px`、区块间距 6px（`App.vue`）。

### 3.2 固定尺寸

| 元素 | 尺寸 | 出处 |
|---|---|---|
| 顶栏 | 高 38px | `App.vue` `.topbar` |
| 左侧图标栏 | 宽 40px，按钮 32×32px | `App.vue` `.rail/.rail-btn` |
| 连接面板 | 宽 248px | `App.vue` `.asset-panel` |
| 连接行 / 分组行 | 高 28px / 30px（虚拟滚动固定行高） | `App.vue` `ROW_H`、`.asset-row/.group-row` |
| 视图内对象树 | 宽 228px（数据库类，约 44 个文件）或 254px（约 23 个文件） | 各视图本地 `.tree`（代表 `components/batch2/MysqlView.vue`） |
| 图标按钮 | 28×28px；连接面板工具区 24×24px | `styles/theme.css` `.lm-icon-btn`；`App.vue` `.asset-tools .lm-icon-btn` |
| 输入框 | 高 30px（工具栏搜索框 26px，表格内编辑 24px，Small 系列 32px） | `.lm-input`；各视图 `.search input`；`components/batch1/SmallInput.vue` |
| 按钮 | 内边距 `5px 12px`（无固定高） | `.lm-btn` |
| 弹窗宽 | 默认 560px；实测常用 420/440/460/520/540/560/600/620/640/660/680/720/760/860/980px，配置类多为 620–720px | `components/shared/LmDialog.vue` 的 `width` prop；各 `*ConfigEditor.vue` |
| App 内置弹窗 | 340px，宽版 420px | `App.vue` `.lm-dialog/.lm-dialog.wide` |
| 右键菜单 | 最小宽 190px，菜单项内边距 `6px 14px` | `styles/theme.css` `.lm-menu/.mi` |
| 搜索框（工具栏） | 宽 190px，图标左 6px、输入左内边距 26px | 各视图本地 `.search` |
| 指标卡 | 网格 `repeat(auto-fit,minmax(150px,1fr))`，间距 12px | `components/shared/MetricCards.vue` |
| 滚动条 | 宽/高 9px，滑块 `rgba(130,140,160,.45)`、圆角 6px、2px 透明边框 | `styles/theme.css` `::-webkit-scrollbar` |

### 3.3 圆角

实测高频：8px（约 218 处）、6px（约 215）、4px（约 152）、3px、50%（圆点/头像）、5px、10px、12px。约定分层：

- 8px：卡片（`--radius`）、菜单、表格容器、SQL/日志块、图标栏按钮、toast。
- 6px：按钮、输入框、图标按钮、行（连接行/树节点/菜单项外）、分段控件、消息条、tooltip。
- 4px：小标签 `.lm-tag`、Small 系列输入框、进度条、Logo 标记。
- 10px：`LmDialog` 弹窗；12px：App 内置弹窗 `.lm-dialog`、筛选 chip（胶囊）；11px：SmallTags 的 chip 胶囊；50%：状态点、色点、spinner。
- 拼接圆角：上下相连的工具栏+编辑器用 `6px 6px 0 0` / `0 0 6px 6px`（`components/batch1/CodeEditor.vue`），面板头+表格用 `8px 8px 0 0` / `0 0 8px 8px`。

### 3.4 阴影与边框

- 浮层阴影统一用 `var(--shadow)`（实测约 27 处，是绝对主力）；例外只有 tooltip 的 `0 6px 20px rgba(0,0,0,.25)`、kbd 的 `0 1px 0 rgba(0,0,0,.12)`、个别卡片的轻阴影。新浮层不要自创阴影。
- 边框默认 `1px solid var(--border-soft)`；焦点态边框变 `--primary` 并加 `0 0 0 2px var(--primary-soft)` 光晕（`.lm-input:focus`）。选中卡片描边用 `border-color:var(--primary)` + `0 0 0 1px var(--primary)`（`components/batch1/Setting.vue` 的 `.theme-card.on`）。
- 分隔线：横向用 `border-bottom/top:1px solid var(--border-soft)`；工具栏竖分隔 `.vline`/`.lm-vline` 为宽 1px、高 18px、`--border` 色、透明度 .55、左右外边距 4px（`styles/theme.css` 与各视图本地 `.vline` 同值）。

### 3.5 层级（z-index）与动效

实测 z-index 取值：1（粘性表头，约 47 处）、50（下拉浮层 `.pop`、shell 提示）、60、200（App 内置弹窗遮罩 `.lm-mask`）、300（toast）、1500、2000（`LmDialog` 遮罩 `.lm-overlay`）、3000（右键菜单 `.lm-menu`、tooltip）。新元素按此梯队选值：内容内浮层 50、弹窗 2000、菜单/tooltip 3000，不要随手写 9999。

动效克制：过渡多为 `.15s–.35s`（如 SmallSelect 箭头 `transform .35s`、下划线 `transform .2s`、进度条 `width .25s`）；spinner 为 0.8s 线性旋转（`AsyncLoading.vue`、`App.vue` 的 `.spinner`，22–26px、3px 边框、`--primary` 顶边）；健康检测中圆点 0.9s 呼吸闪烁（`App.vue` 的 `health-blink`）；加载图标用 `mdi-loading mdi-spin`（2s 旋转，`styles/mdi-subset.css`）。没有入场动画、没有页面转场。
