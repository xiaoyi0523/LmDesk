# 共享类与共享组件

> 本文件是 `lmdesk-frontend-ui` skill 的参考细节，章节号与原规范一致，文中 § 引用跨文件时查 SKILL.md 的 references 索引。
> 内容由原规范逐字拆分，未改写；与代码不一致时以代码为准并同步修订。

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
