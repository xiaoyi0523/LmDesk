# 交互模式

> 本文件是 `lmdesk-frontend-ui` skill 的参考细节，章节号与原规范一致，文中 § 引用跨文件时查 SKILL.md 的 references 索引。
> 内容由原规范逐字拆分，未改写；与代码不一致时以代码为准并同步修订。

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
- Tooltip 规格：`--tooltip-bg` 底、12px、行高 1.6、内边距 `5px 10px`、圆角 4px、最大宽 300px、8px 菱形箭头、z 3000、不响应鼠标。桌面 WebView 不显示原生 `title`，全站由 `utils/global-tooltip.js` 统一接管：写 `:title="$t('…')"`（纯图标按钮无 title 时退到 `aria-label`）即自动 hover/focus 350ms 后自绘显示、贴目标上方（放不下翻下方）、点击/滚动/Esc 隐藏；不要再自造 tooltip 组件，个别元素可用 `data-no-tip` 豁免。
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
