---
name: lmdesk-frontend-ui
description: LmDesk 前端 UI 规范：Vue 3 + Vite + Tauri 2 自写 CSS 的配色变量、共享类、组件与弹窗约定。新增或修改 LmDesk 前端页面、组件、样式时先读本 skill，复用现有类与组件，不要自创一套。
---

# LmDesk 前端 UI 规范

> 本文档从现有代码实测提取，不是设计稿。扫描范围：`frontend/src/` 下 `styles/theme.css`、`styles/mdi-subset.css`、`App.vue`、`main.js`、`registry.js`、`components/shared/`（12 个）、`components/batch1`–`batch10`（共 188 个 `.vue`）、`api/`、`utils/`、`mock/`，合计 201 个 Vue 文件（含 `App.vue`）。
>
> 文中相对路径均以 `frontend/src/` 为根（另有说明除外）。每条规范标注出处文件与类名/变量名；频次类数字为对全部 201 个 Vue 文件的文本统计。新增或修改 UI 时先查本文，找不到对应规范时应复用最接近的现有类/组件，而不是自创一套（见 §11）。

## 0. 技术基线

- Vue 3 + Vite + Tauri 2；Vuetify 3 只全局注册了 `VIcon` 一个组件，其余 Vuetify 组件仅在演示页 `components/batch10/VuetifyDemo.vue` 内局部引入、随懒加载 chunk 下载。全站 UI 是自写 CSS（`lm-*` 共享类 + 各组件 `<style scoped>`），不依赖 Vuetify 样式；`theme.css` 顶部有最小 reset 替代原 `vuetify/styles`。出处：`main.js`、`styles/theme.css` 第 15–22 行注释与 reset、`frontend/package.json`（路径为工程根相对）。
- 全部 188 个 batch 组件都带 `<style scoped>`；仅 `components/batch1/Tooltip.vue` 另有一段全局 `<style>`（tooltip 类，供 App 复用）。
- 视图/弹窗组件经 `registry.js` 用 `import.meta.glob('./components/batch*/*.vue')` 懒加载，文件名即组件名；异步加载有统一 loading/error 组件（见 §5.6），延迟 120ms 才显示 loading、超时 30s。悬停连接行会预取对应视图 chunk（`App.vue` 的 `prefetchView`）。
- 组件普遍接受 `asset` / `preview` props：真环境（Tauri 且连接带 `raw`）走真命令，浏览器预览或模拟连接降级模拟数据。出处：`api/real.js` 的 `isReal`/`rawOf`。新视图应沿用这一约定，不要为预览单独写一套 UI。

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

## 4. 共享类（`styles/theme.css` 的 `lm-*`）

这些是全站控件的默认实现，实测用量：`lm-btn` 约 995 处、`lm-input` 约 833、`lm-icon-btn` 约 283、`lm-tag` 约 178、`lm-card` 约 99。新 UI 优先用它们，不要在 scoped 里重写同款。

| 类 | 规格 | 用法约定 |
|---|---|---|
| `.lm-btn` | inline-flex，gap 5px，内边距 `5px 12px`，圆角 6px，`--surface-2` 底 + `--border-soft` 边，12.5px，不换行；hover 底 `--hover` | 普通按钮。变体：`.primary`（`--primary` 底白字，hover 提亮 `brightness(1.07)`）用于主操作（保存/运行/确定）；`.danger`（`--danger` 底白字）用于删除确认；`.ghost`（透明底边）用于工具栏次级操作；`:disabled` 透明度 .55 + 禁止光标 |
| `.lm-icon-btn` | 28×28px，圆角 6px，图标色 `--muted`，hover 底 `--hover` 字 `--text` | 纯图标按钮，必须带 `title` 说明（全站 `title=` 约 452 处） |
| `.lm-input` | 宽 100%，高 30px，内边距 `0 9px`，圆角 6px，`--surface` 底 + `--border-soft` 边，12.5px；focus 边框 `--primary` + 2px `--primary-soft` 光晕 | 输入/下拉/文本域通用：`select.lm-input` 保留原生箭头，`textarea.lm-input` 高度自适应、内边距 `7px 9px`、可纵向拉伸。工具栏里常以 inline style 改宽高（如 `style="width:auto"`、`height:26px`） |
| `.lm-tag` | 内边距 `1px 7px`，圆角 4px，`--surface-2` 底 + 边框，11.5px `--muted` 字 | 只读小标签（如主机:端口）。带颜色的用户标签用 `App.vue` 的 `.asset-tag` 方式（见 §1.4），不要改 `.lm-tag` |
| `.lm-card` | `--surface` 底 + `--border-soft` 边 + `--radius`(8px) 圆角 | 面板/卡片容器（连接面板、内容区、指标卡、设置卡） |
| `.lm-menu` + `.mi/.sep/.sub` | fixed 定位，z 3000，最小宽 190px，`--menu-bg` 底，圆角 8px，`--shadow`，12.5px；`.mi` 内边距 `6px 14px`，hover 整行 `--primary` 底白字；`.mi.disabled` 透明度 .42 不可点；`.sep` 为 1px 分隔线；`.sub` 为右侧子菜单箭头区 | 右键菜单/下拉菜单的统一实现，见 §7.4 |
| `.lm-toolbar` + `.sp` | flex，gap 6px，内边距 `6px 10px`，底边框，可换行；`.sp` 为弹性占位 | 工具栏。注意：多数 batch 视图用的是本地同名规格 `.toolbar`（约 74 个文件），`.lm-toolbar` 本身用得少（shared 工具组件），新代码二选一但规格必须一致（见 §12） |
| `.lm-vline` | 1×18px 竖分隔 | 同本地 `.vline` |
| `.lm-msg`（`.ok`/`.warn`） | 内边距 `8px 12px`，圆角 6px，12px | 行内提示条（连接失败、操作结果），见 §1.2 |
| `.lm-grid-wrap` + `table.lm-grid` | 容器边框+8px 圆角+`--surface` 底可滚动；表头粘性、`--surface-2` 底、`--muted` 500 字重；行 hover `--hover`，选中行 `.sel` 为 `--primary-soft` | 数据表格。本地等价物是 `.grid-wrap` + `table.grid`（约 47 个文件），规格相同 |
| `.lm-seg` | inline-flex 边框容器圆角 6px；按钮内边距 `4px 11px`、`--surface-2` 底 `--muted` 字，`.on` 为 `--primary` 底白字 | 分段选择（如环境 生产/测试/开发）。本地等价物 `.seg`（约 53 个文件） |
| `.lm-progress` | 高 8px，圆角 4px，内条 `--primary`，宽度过渡 .25s | 进度条（本地 `.bar` 高 7px 为等价物） |
| `.lm-sql` | 内边距 `10px 12px`，`--surface-2` 底，圆角 8px，12px，行高 1.65，自动换行 | SQL/代码只读块 |
| `.lm-checks` | flex 换行，gap `8px 18px`；label 内 gap 6px | 复选框组（本地 `.checks` gap `8px 22px`） |
| `kbd.key` | 最小宽 22px、高 22px，圆角 5px，`--surface` 底 + 边框 + 底部 1px 阴影，11.5px `--muted` | 快捷键按键展示（首页快捷键列表、设置页） |
| `.mono` / `.muted` | 等宽字体 / 次要色 | 文本修饰 |

## 5. 共享组件（`components/shared/`）

### 5.1 LmDialog（弹窗主力）

出处：`components/shared/LmDialog.vue`，batch 中约 83 个文件、348 处引用，配置编辑器与各类操作弹窗都用它。

- Props：`title`（空则无标题栏、右上角悬浮关闭按钮、内容区 `flush` 无内边距）、`width`（默认 560）、`modelValue`、`preview`。事件：`update:modelValue`、`close`；插槽：默认 + `footer`（右对齐、gap 8px、顶边框）。
- 视觉：遮罩 `rgba(15,20,30,.38)`、z 2000、居中；弹窗 `--surface` 底、圆角 10px、`--shadow`、最大 94vw×92vh；标题 14.5px/600，内边距见 §3.1。
- 关闭方式：点遮罩（`@mousedown.self`）、点关闭图标。没有 Esc 关闭、没有拖拽移动——新弹窗不要自行加（与现有行为保持一致；确需 Esc 时先改 LmDialog 本身）。

### 5.2 LmField（表单字段）

出处：`components/shared/LmField.vue`，约 72 个文件、1106 处引用，是表单的默认排版。

- Props：`label`、`hint`、`required`（标签后红色 `*`，色 `--danger`）、`row`（横排：标签宽 96px 右对齐、控件 flex:1、gap 10px；竖排标签在上、12.5px `--muted`、下边距 5px）。
- 字段下边距 12px；`hint` 为 11.5px `--muted`、上边距 4px。
- 配置类弹窗的标准写法是 `LmField row` + `lm-input`（主机/端口等机器字段再加 `mono`），双列用本地 `.form-grid` 包裹。代表：`components/batch2/MysqlConfigEditor.vue`。

### 5.3 LmTable / MetricCards / ViewShell

- `LmTable`（`components/shared/LmTable.vue`，约 11 个文件）：props `columns[{key,title,width}]`、`rows`、`selectable`（首列 34px 复选框+全选）；事件 `row-click`/`row-dblclick`/`selection`；单元格可用 `cell-<key>` 插槽定制；空数据行显示「暂无数据」。视觉与 `table.lm-grid` 一致（尺寸略大，见 §3.1）。注意多数数据视图并未用它，而是手写本地 `table.grid` 以便加分页/行内编辑；新简单表格优先 LmTable，复杂数据网格沿用本地 grid 规格。
- `MetricCards`（`components/shared/MetricCards.vue`，约 4 个文件）：props `items[{label,value,unit,percent,color,sub}]`，卡片网格见 §3.2，数值 24px/650，百分比条高 6px。实时信息页的指标展示用它或同规格本地实现。
- `ViewShell`（`components/shared/ViewShell.vue`）：标题+副标题+actions 插槽+页签+内容区的视图外壳，标题 14px/600、页签规格与全局一致（见 §7.2）。**实测目前没有任何文件引用它**，各视图是手写 `.root > .toolbar + .tabs + .body`。新视图可采用 ViewShell，但不要假设现有视图都基于它（见 §12）。

### 5.4 业务共享组件

- `TransferDialog`（导入/导出）、`SyncDialog`（数据同步）、`TunnelManager`（SSH 隧道）、`QueryHistory`（查询历史）、`ErDiagram`（ER 图）：均为基于 `LmDialog`/`lm-*` 类的业务弹窗或面板，分别被约 6–7 个视图复用（TunnelManager 仅 App 引用）。新功能涉及导入导出/同步/隧道/历史时应复用，不要在视图里重写。
- 这些组件内部使用 `theme.css` 中「共享工具组件」段的类（`.lm-toolbar/.lm-grid/.lm-seg/.lm-progress/.lm-sql/.lm-checks`），这也是该段样式存在的原因。

### 5.5 Small 系列与演示组件（batch1）

`components/batch1/` 里有一批独立还原/演示组件：`SmallInput`、`SmallSelect`、`SmallRadio`、`SmallRadioGroup`、`SmallTags`、`SmallAutoComplete`、`SimpleAutoComplete`、`SmallDatetimeInput`、`Tooltip`、`ColorsTag`、`DataTable`、`AdvancedTable`、`CodeEditor` 等。实测它们基本不被其他视图 import（靠 registry 注册、可单独打开预览），属于组件库演示而非业务控件。它们的视觉规格与 `lm-*` 不同，是一套「下划线」风格：

- 输入框底 `--surface-2`、圆角 4px、高 32px、无边框，聚焦时底部 2px `--primary` 线从左展开（`transform:scaleX` .2s），标签 14px `--muted`、聚焦变 `--primary`，错误/提示行 12px 行高 25px。出处：`SmallInput.vue`、`SmallSelect.vue`、`SmallTags.vue`（三者同构）。
- SmallSelect 下拉浮层：`--surface` 底、边框、圆角 8px、`--shadow`、z 50、最大高 240px，选项 hover `--hover`、选中 `--primary-soft` 底 `--primary` 字 + 对勾。
- SmallRadio 用 MDI `mdi-radiobox-marked/blank` 图标（19px，选中 `--primary`）替代原生单选框；SmallTags 的 chip 为 `--primary-soft` 底 `--primary` 字、圆角 11px、可拖拽排序、回车添加。
- 业务表单不要混用这套风格；只有在还原/演示这些组件本身时才用。业务侧单选/复选是原生 input + label（本地 `.checks/.radio-row`，gap 分别为 `8px 22px` / 20px）。

### 5.6 异步状态组件

- `AsyncLoading`：居中 spinner（26px）+「正在加载页面…」，`role="status"`。`AsyncError`：30px `--danger` 警告图标 +「页面加载失败」+ 友好错误详情 + `.lm-btn.primary`「重新加载」，`role="alert"`。出处：`components/shared/AsyncLoading.vue`、`AsyncError.vue`，由 `registry.js` 统一挂到所有懒加载组件。

## 6. 布局

### 6.1 主框架（App.vue）

```
.app（纵向 flex，100% 高）
├─ .topbar（38px）：左 Logo（18px 反色方块标记 + 14.5px/700 名称），右 .top-actions 图标按钮组
└─ .main（flex，gap 6px，内边距 0 6px 6px）
   ├─ .rail（40px 图标栏）：32px 按钮纵排，选中 .on 为 --active 底，底部「新建连接」
   ├─ .asset-panel（248px，.lm-card）：连接列表（可隐藏）
   └─ .content（flex:1，.lm-card）：.tabs-bar 页签栏 + .content-body 视图区
```

出处：`App.vue` 模板与 scoped 样式。整体是桌面应用式固定布局：`body{overflow:hidden}`，滚动只发生在各面板内部；没有响应式断点、没有移动端适配——新页面按桌面宽屏设计，靠内部滚动与 `min-width:0` 收缩，不要加媒体查询另起一套。

顶栏右侧依次为：更新胶囊按钮 `.update-pill`（高 24px）、隧道、查询历史、主题切换、更多、竖分隔、置顶，均为 `.lm-icon-btn`（图标 16–17px）带 `title`。图标栏 9 个入口（AI/文件/连接/终端/数据库/Docker/隧道/历史/消息，图标 19px），行为见 `App.vue` 的 `rail` 与 `railClick`：连接为开关面板，隧道/历史开弹窗，终端/数据库/Docker 打开对应类型第一个连接（无真连接时 toast 提示并打开新建表单）。

### 6.2 连接面板

出处：`App.vue` 的 `.asset-panel` 区块。

- 头部 `.asset-head`：标题「连接列表」13.5px/600 + 新建/编辑/解锁图标按钮，第二行工具图标组（搜索、一键检测、定位、展开折叠、视图、排序、更多，24px 图标按钮）。一键检测进行中图标换 `mdi-loading mdi-spin` 且按钮禁用。
- 搜索框展开时占一行（`.lm-input`，占位「搜索连接名称 / 主机」），输入防抖 250ms 后查后端，本地同时按名称/主机过滤。
- 筛选行 `.asset-filter`：横向滚动（隐藏滚动条）的 chip 行——健康状态（全部/在线/离线/未知，带状态点与计数）、只看收藏（星标）、标签 chip（色点+名称+计数）。chip 规格：圆角 12px、内边距 `3px 9px`、11.5px、`--surface-2` 底，选中 `.on` 为 `--primary` 边框字 + `--primary-soft` 底（标签 chip 选中用标签自身颜色，见 §1.4）。多条件为「与」关系，收藏连接组内始终置顶。
- 连接树 `.asset-tree`：虚拟滚动（只渲染可视区 ±240px 缓冲，行高固定 30/28px，`App.vue` 的 `flatRows/treeWindow`），千条连接不卡。分组行：展开箭头 15px + 黄色文件夹 15px + 名称（550 字重）+ 右侧计数；连接行：左缩进 26px、类型图标 16px（类型色）+ 名称（省略号截断）+ 最多 2 个标签 chip（超出显示 `+N`）+ 延迟 `xxms` + 健康点 + 收藏星（默认透明，hover 行或已收藏时显示）。行 hover `--hover` 底，当前打开连接行 `--primary-soft` 底。
- 空状态：居中 `--muted` 12.5px，区分「筛选无结果」（给「清除筛选」按钮）与「暂无连接」（提示右键创建 + `.lm-btn.primary`「新建连接」）；加载中为 spinner +「正在加载连接…」。

### 6.3 内容区与页签

- 页签栏 `.tabs-bar`：底部边框、横向滚动；首个固定页签「列表」，其后每个打开的连接一个页签（类型图标 15px + 名称 + 关闭叉 13px，叉 hover 有底色，点击叉不触发切换）。页签规格：内边距 `7px 12px`、13px、`--muted` 字、底部 2px 透明边；选中 `.on` 为 `--text` 字 + `--text` 底边 + 600 字重。出处：`App.vue` 的 `.tab`；视图内部页签 `.tabs button`（内边距 `7px 12px`）与 `ViewShell` 的 `.vs-tabs button`（`7px 13px`）同规格，选中态一律是「黑字+黑底边」而非主色。
- 无打开连接时内容区显示首页：居中快捷键列表（标签宽 110px 右对齐 `--muted` + `kbd.key` 按键组，内容随用户绑定实时更新）+ 显示/隐藏连接列表按钮。出处：`App.vue` 的 `.home-empty/.shortcuts`。
- 路由只有三条：`#/` 首页、`#/setting` 设置、`#/editor` 编辑器（hash 路由，`App.vue` 的 `syncRoute`）；设置/编辑器页占满内容区且不显示连接面板。

### 6.4 视图内部结构（数据库类为代表）

绝大多数 batch 视图是同一骨架（本地类名，规格一致）：

```
.root（纵向 flex，100% 高，--surface 底，12.5px）
├─ .toolbar：类型图标 18px（类型色）+ 连接名（加粗）+ .lm-tag 主机:端口 + .vline
│            + 操作按钮组（.lm-btn，图标 15px）+ .sp 占位 + .search 搜索框 + 图标按钮
├─ .tabs：功能页签（表/查询/数据/…）
├─ .body（横向 flex）
│  ├─ .tree（228 或 254px，右边框，独立滚动）：.tree-h 分组标题 + .node 节点行
│  └─ .main（flex:1 纵向）：子工具栏 + .grid-wrap 表格 / .split 编辑器+结果 / 表单
└─ .statusbar：11.5px --muted，顶边框，内边距 5px 12px（SQL、行数、耗时等）
```

出处：`components/batch2/MysqlView.vue` 为代表，batch2–batch6 的数据库视图、batch7 的 Redis/Docker、batch8 的 SSH/文件等均同构（`.toolbar` 约 74 个文件、`.tabs` 约 83、`.tree/.node` 约 71–72、`.statusbar` 约 45）。要点：

- 树节点 `.node`：内边距 `4.5px 8px`、圆角 6px、图标 15px + 名称 + 右侧计数 `.cnt`（11px `--muted`）；hover `--hover`，选中 `.on` 为 `--primary-soft`；子级靠 `padding-left` 缩进（26px/34px）。
- 子工具栏（表/数据页）用 `.lm-btn.ghost` + 14px 图标，删除类操作文字染 `--danger`；右侧放已选对象、分页等信息。
- 查询页 `.split` 上下分栏：编辑器区（`.editor-wrap`，`--editor` 底，行号槽 `.gutter` 宽 44px 右对齐 12px 等宽）+ `.pane-h` 结果头（`--surface-2` 底、550 字重、上下边框）+ 结果表格。
- 连接失败/加载中在页签下以 `.msg.warn/.msg` 条提示，带重试按钮（`.lm-btn.ghost`），不弹窗打断。
- 实时信息页（`*RealtimeInfo.vue`）以指标卡 + 进度条（`.bar`）+ 日志块（`.log`）为主，刷新按钮在工具栏。
- 配置编辑器（`*ConfigEditor.vue`，约 22 个）是弹窗形态：`LmDialog`（宽多为 620–720px）+ 头部（26px 类型图标 + 15px/650 名称 + 12px 说明 + 环境分段控件 + 颜色选择）+ 页签（常规/高级/SSH 隧道/SSL 等）+ `LmField row` 表单（内容区最小高约 330px 防跳动）+ 底部 `.foot`（右对齐 gap 8px：测试连接/取消/保存，保存为 `.primary`）。代表：`components/batch2/MysqlConfigEditor.vue`。
- 设置页为左导航（分组标题 + 菜单项）+ 右内容卡片列，主题选择用预览卡（196×118px 缩略图 + 名称），强调色用 24px 色点行。出处：`components/batch1/Setting.vue`。

## 7. 交互模式

### 7.1 工具栏

- 结构：左侧对象标识（图标+名称+标签），中部操作按钮，`.sp` 弹性占位，右侧搜索/筛选/图标按钮；可换行（`flex-wrap:wrap`），不做溢出折叠菜单。
- 按钮分级：主操作 `.lm-btn.primary`（运行、保存），常规 `.lm-btn`，密集子工具栏 `.lm-btn.ghost`，纯图标 `.lm-icon-btn` + `title`。图标在文字左侧，尺寸：主工具栏 15px、子工具栏 14px、图标按钮内 16–17px。
- 搜索框统一形态：`.search` 容器宽 190px，`mdi-magnify` 15px 绝对定位左侧，输入高 26px、左内边距 26px，占位文案写清范围（如「搜索表 / 对象」）。

### 7.2 页签

- 选中态：`--text` 字 + 2px `--text` 底边 + 600 字重；未选中 `--muted`。点击切换内容，不做动画。连接页签可关闭（叉），功能页签不可关闭。快捷键切页签见 §7.7。

### 7.3 表格与数据网格

- 表头粘性（`position:sticky;top:0;z-index:1`），单元格不换行、横向滚动；行 hover `--hover`，选中行 `--primary-soft`；复选框列宽 34px，勾选不触发行点击（`@click.stop`）。
- 单击选中、双击打开/编辑（全站 `@dblclick` 约 35 处：连接行双击打开、表行双击打开数据、单元格双击行内编辑）。行内编辑：单元格换成高 24px 的 `.lm-input`，回车或失焦保存、Esc 取消（代表：`MysqlView.vue` 数据页）。
- 分页在子工具栏右侧：上一页/下一页 ghost 按钮（边界禁用）+「第 x / y 页 · 共 n 行」`--muted` 文案 + 每页条数下拉（20/50/100/200，`select.lm-input` 宽自适应）。
- 空数据：表格内一行居中 `--muted`「暂无数据」（`LmTable`），或视图空状态文案（「暂无…」全站约 63 处）。数值/ID/时间等机器文本用 `.mono`；NULL 显示为字面 `NULL`（`api/real.js` 的 `fmtCell`）。

### 7.4 右键菜单

- 统一用 `.lm-menu`（§4），`position:fixed` 跟随鼠标，靠边时钳制位置（如 App 连接菜单 `x=min(clientX,innerWidth-220)`、`y=min(clientY,innerHeight-420)`）；点任意处关闭（全局 click 监听 `closeMenus`），菜单自身 `@click.stop`。
- 菜单项结构：`{label, icon, action, disabled, submenu, sep}`；无适用对象时相关项置灰而非隐藏（如未选连接时打开/删除/编辑禁用）；子菜单 hover 展开在右侧（`openSubmenu` 按触发项矩形定位），子项带类型图标与类型色。
- 使用处：App 连接树（分组行/连接行/空白处，空白处右键也可新建）、`components/batch8/FileBrowser.vue`、`components/batch8/SshTerminal.vue`、`components/batch1/AdvancedTable.vue`、`components/batch1/Index.vue`。新右键菜单沿用同一类与钳制逻辑，不要用浏览器原生菜单（`@contextmenu.prevent`）。

### 7.5 弹窗、确认与反馈

- 业务弹窗：`LmDialog`（§5.1）。App 内置小弹窗（解锁、连接表单、标签编辑、删除确认）用 `.lm-mask`（`rgba(0,0,0,.45)`、z 200）+ `.lm-dialog`（圆角 12px、内边距 20px、纵向 gap 10px，宽 340/420px），底部 `.lm-actions` 右对齐 gap 8px，顺序为次要按钮在前、主按钮（`.primary` 或删除时 `.danger`）在后。出处：`App.vue`。新弹窗优先 LmDialog，不要再造第三种遮罩。
- 危险操作先确认：标题 + 说明（写清对象名与不可恢复）+ 取消/确定（`.danger`）。代表：`App.vue` 的 `confirmBox`（删除连接）。
- 轻反馈用 toast：底部居中、距底 28px、`--text` 底 `--bg` 字、圆角 8px、13px、z 300、2.6s 自动消失（`App.vue` 的 `.lm-toast`/`showToast`）。成功/失败都走 toast，文案带对象名（如「已收藏「x」」「检测完成：在线 n · 离线 m」）；浏览器模拟环境的结果要在文案里标注「（浏览器模拟）」。
- 表单校验：字段级错误红字 11.5px 显示在字段下方 + 输入框 `.invalid` 红边，顶部/底部再给一条汇总错误（`.lm-err`，`role="alert"`）；输入时即时清掉该字段错误；提交中按钮禁用并改文案（「保存中…」「解锁中…」）。代表：`App.vue` 连接表单与解锁弹窗。
- 错误文案统一过 `utils/errors.js` 的 `friendlyError`：后端英文报错映射为中文可读提示并保留「（详情：…）」，已是中文则原样展示。UI 层不要直接把原始异常抛给用户。
- 加载态：整页用 `AsyncLoading`；局部用 spinner（连接列表）、`mdi-loading mdi-spin` 图标（检测中）、或「加载中…」`--muted` 文案；按钮忙碌态为禁用 + 文案加「…」。

### 7.6 筛选、状态指示与悬停提示

- 筛选 chip 行见 §6.2；下拉筛选（如 Docker 运行状态）用 `select.lm-input` 宽自适应。筛选无结果必须给空状态 + 一键清除（§6.2），不要只留空白。
- 状态点：8px 圆点，色义见 §1.2；检测中闪烁（0.9s）。连接健康点 hover 出 tooltip：名称·状态、延迟、最近检测、最近成功、失败原因，多行 `pre-line`，定位在点右侧、纵向钳制在视口内。出处：`App.vue` 的 `showHealthTip`。
- Tooltip 规格：深色底（§1.5）、12px、行高 1.6、内边距 `6px 10px`、圆角 6px、最大宽 300px、8px 菱形箭头、z 3000、不响应鼠标；触发为 hover/focus，默认延迟 300ms。出处：`components/batch1/Tooltip.vue`。普通图标按钮的说明用原生 `title` 即可，富文本/多行才用此 tooltip。
- 收藏星默认隐藏、hover 行显示、已收藏常显黄色实心（`App.vue` 的 `.fav-btn`）——行内次要操作用此模式，不要常驻占位。

### 7.7 快捷键

出处：`utils/hotkeys.js`（动作注册表 `ACTIONS`、绑定持久化、全局分发），设置页 `components/batch1/Hotkey.vue`/`Setting.vue` 可改绑。

- 分 5 组：基础、编辑器、SSH/终端、数据库、Docker；`Mod` = macOS 的 Cmd / 其他平台 Ctrl，存储为规范化字符串（如 `Mod+Shift+F`），显示时 mac 用符号（⌘⇧F）、其他平台用文字（Ctrl+Shift+F），按键以 `kbd.key` 逐个渲染（`formatComboKeys`）。
- 默认绑定（节选基础组）：全局搜索 `Mod+Shift+F`、最近历史 `Mod+E`、回到首页 `Alt+Home`、关闭标签 `Mod+W`、切换到列表 `Mod+0`、新建连接 `Mod+N`、下/上一个标签 `Mod+Tab` / `Mod+Shift+Tab`。编辑器组：保存 `Mod+S`、查找 `Mod+F`、替换 `Mod+Alt+F`、格式化 `Alt+Shift+F`、注释行 `Mod+/`、跳转行 `Ctrl+G`。数据库组：执行查询 `Mod+Enter`、执行选中 `Mod+Shift+Enter`、刷新表 `Mod+R`、新建查询 `Mod+Shift+T`、保存查询 `Mod+Shift+S`、导出结果 `Mod+Shift+E`。SSH 组：复制/粘贴 `Mod+C/V`、清屏 `Ctrl+L`、中断 `Ctrl+C`、新建终端 `Mod+T`、分屏 `Mod+D`。Docker 组：刷新 `Mod+R`、终端 `Mod+Enter`、日志 `Mod+L`、启动 `Mod+Shift+S`、停止 `Mod+Shift+X`、删除 `Mod+Backspace`。全表以 `utils/hotkeys.js` 的 `ACTIONS` 为准。
- 冲突规则：同组同键为硬冲突、录制时拒绝保存；跨组同键允许、按当前视图上下文生效（各视图只响应自己关心的动作），设置页给提示。录制期间全局分发暂停。
- 分发细节：捕获阶段监听 keydown（防被 CodeMirror/xterm 吞掉）；输入框内只触发基础动作与保存，不打断输入与原生复制粘贴；有文本选区时 `Ctrl+C` 留给原生复制；复制/粘贴不 `preventDefault`。视图通过 `onHotkey` 或 `CustomEvent('lmdesk:hotkey')` 接收动作——新视图的快捷键应注册进 `ACTIONS` 而不是自己监听 keydown。
- 持久化：localStorage 键 `lmdesk-hotkeys` 立即生效，Tauri 环境双写设置键 `hotkeys`；连接库未解锁时降级 localStorage。

### 7.8 其他约定

- 回车提交：搜索/表单/标签添加等单行输入支持回车（`@keyup.enter` 约 29 处）；Esc 取消行内编辑（约 6 处）。
- 密码框带显隐切换眼睛图标（`mdi-eye-outline`/`mdi-eye-off-outline`，16px 图标按钮），代表：配置编辑器密码字段、`SmallInput`。
- 占位文案写具体示例（如「如：订单库 MySQL」「主机名或 IP，如 192.168.1.10」），必填字段标签后标 `*` 并在校验时给出字段级错误。
- 文案全中文；技术名词保留英文原名（MySQL、SSH、Docker 等）；模拟数据与真数据的区别要在 UI 上可辨（toast/提示标注「浏览器模拟」）。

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

## 11. 禁止事项

以下为从现有代码归纳的硬约束，违反即与全站不一致：

1. **禁止自创风格**：新页面/弹窗/控件必须复用 `lm-*` 共享类、shared 组件或同类视图的本地规格（工具栏/页签/树/表格/状态栏骨架见 §6.4）。找不到先例时先找最接近的现有实现对齐，不要引入新的视觉语言（渐变、玻璃拟态、大圆角、彩色阴影等全站均无）。
2. **禁止硬编码语义颜色**：背景/文字/边框/状态色一律 `var(--…)`。允许硬编码的只有：类型色/标签色/强调色板（集中定义，§1.4）、语法高亮与终端主题（§1.5）、tooltip 深色底、白色字 `#fff`（主色/危险底上的文字）。尤其不要写死 `#3671E8` 当主色（不跟随强调色与深色主题），不要新造红色/绿色。
3. **禁止手改 `styles/mdi-subset.css`**，禁止直接引入 `@mdi/font` 全量 CSS；新增图标走生成脚本（§8）。
4. **禁止全量引入 Vuetify 样式/组件**：全局只注册 `VIcon`（`main.js`）；业务 UI 用自写类，不要用 `v-btn/v-card/v-text-field` 等（仅演示页 `VuetifyDemo.vue` 例外）。
5. **禁止新增全局样式污染**：组件样式写 `<style scoped>`；全局只允许 `styles/theme.css` 与 Tooltip 的 tooltip 类。需要在多视图复用的新规格，应先加进 `theme.css` 的 `lm-*` 段再引用，而不是复制粘贴到每个文件（存量复制见 §12，不要再扩大）。
6. **禁止自造弹窗/菜单/toast 机制**：弹窗用 `LmDialog`（或 App 内置 `.lm-dialog` 仅限 App 自身），右键菜单用 `.lm-menu`，轻反馈用 toast，确认用 confirm 模式；不要用浏览器原生 `alert/confirm`，不要新造遮罩层级（z-index 按 §3.5 梯队）。
7. **禁止绕过快捷键注册表**自己监听全局 keydown；新动作登记到 `utils/hotkeys.js` 的 `ACTIONS`（含分组与默认键），并考虑同组冲突（§7.7）。
8. **禁止把原始异常直接展示给用户**：错误过 `friendlyError`（`utils/errors.js`）；禁止在 UI 文案里混入英文报错或堆栈。
9. **禁止为预览/模拟态另写一套 UI**：同一组件靠 `asset/preview` 与 `isReal` 降级（§0、§10）；模拟结果必须标注。
10. **禁止破坏固定布局假设**：主框架与视图内部滚动、`min-width:0` 收缩、连接树虚拟滚动固定行高（28/30px）是性能与版式前提；改行高必须同步改 `App.vue` 的 `ROW_H`，不要给 body 加滚动、不要加响应式断点另起布局。
11. **禁止无说明的纯图标按钮**：`.lm-icon-btn` 必须带 `title`；菜单项、页签等可点元素要有明确文字或图标语义（§8 常用映射）。
12. **禁止编造不存在的规范数值**：字号/间距/圆角/尺寸优先取本文实测值；确需新值时取相邻层级（如字号在 11/11.5/12/12.5/13/14 间选），并在代码评审时说明。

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

## 文件大小规范（2026-12-22 用户定版）
- 前后端禁止积压超大文件：单个 .vue/.js 文件原则上不超过 800 行，超过必须按组件/功能拆分。
- 新功能先拆模块再写，不往已有大文件里堆；发现超限文件顺手拆，不等积压。
