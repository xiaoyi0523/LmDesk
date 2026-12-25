# 布局

> 本文件是 `lmdesk-frontend-ui` skill 的参考细节，章节号与原规范一致，文中 § 引用跨文件时查 SKILL.md 的 references 索引。
> 内容由原规范逐字拆分，未改写；与代码不一致时以代码为准并同步修订。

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
