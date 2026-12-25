---
name: lmdesk-frontend-ui
description: LmDesk 前端 UI 规范。新增或修改 LmDesk 的 Vue 页面、组件、样式、弹窗、表格、工具栏、页签、右键菜单、主题、图标、快捷键时使用；先按本 skill 的索引读对应 references，再复用现有 lm-* 共享类与 shared 组件，不要自创一套视觉风格。
---

# LmDesk 前端 UI

Vue 3 + Vite + Tauri 2，自写 CSS（`lm-*` 共享类 + 组件 `<style scoped>`），Vuetify 只全局注册 `VIcon`。
文中相对路径以 `frontend/src/` 为根。规范数值来自现有代码实测；与代码不一致时以代码为准并同步修订本 skill。

## 工作流

1. 先判断任务类型，按下方索引只读相关的 references，不要整包加载。
2. 找一个同类现有视图或组件对齐骨架与规格（工具栏/页签/树/表格/状态栏），优先复用 `lm-*` 类和 `components/shared/` 组件；找不到先例时对齐最接近的现有实现。
3. 实现：样式写 `<style scoped>`，颜色只用 CSS 变量，文案全中文（技术名词保留英文原名）。
4. 新增 `mdi-*` 图标后在 `frontend/` 下重跑 `node scripts/gen-mdi-subset.mjs`，否则图标不显示。
5. 自检：浅色/深色两主题都成立；纯图标按钮带 `title`；单文件 `.vue`/`.js` 不超过 800 行；截图与主界面风格对照；跑前端测试与 build 验证。

## 核心规则

1. 不自创风格：不引入渐变、玻璃拟态、大圆角、彩色阴影等全站没有的视觉语言。
2. 不硬编码语义颜色：背景/文字/边框/状态色一律 `var(--…)`；只有类型色、标签色、强调色板、语法高亮、终端主题、tooltip 深色底、白字允许硬编码，且集中定义。尤其不要写死 `#3671E8` 当主色（不跟随强调色与深色主题），不要新造红/绿色。
3. 不手改 `styles/mdi-subset.css`，不引入 `@mdi/font` 全量 CSS；新图标走生成脚本。
4. 不全量引入 Vuetify：业务 UI 用自写类，不用 `v-btn`/`v-card`/`v-text-field` 等（演示页 `VuetifyDemo.vue` 例外）。
5. 不新增全局样式污染：多视图复用的新规格先加进 `styles/theme.css` 的 `lm-*` 段再引用，不要复制粘贴到每个文件。
6. 不自造弹窗/菜单/toast：弹窗用 `LmDialog`，右键菜单用 `.lm-menu`，轻反馈用 toast，危险操作先确认；不用原生 `alert`/`confirm`，z-index 按既有梯队（内容浮层 50、弹窗 2000、菜单/tooltip 3000）。
7. 不绕过快捷键注册表自己监听全局 keydown；新动作登记到 `utils/hotkeys.js` 的 `ACTIONS`。
8. 不把原始异常展示给用户：错误过 `utils/errors.js` 的 `friendlyError`。
9. 不为浏览器预览/模拟态另写一套 UI：同一组件靠 `asset`/`preview` 与 `isReal` 降级，模拟结果文案标注「浏览器模拟」。
10. 不破坏固定布局：桌面宽屏、面板内部滚动、`min-width:0` 收缩、连接树虚拟滚动固定行高 28/30px（改行高同步 `App.vue` 的 `ROW_H`）；不给 body 加滚动，不加响应式断点另起布局。
11. 纯图标按钮必须带 `title`；可点元素要有明确文字或既有图标语义。
12. 不编造规范数值：字号/间距/圆角/尺寸取 references 的实测值，确需新值取相邻层级并说明。
13. 文件大小：单个 `.vue`/`.js` 不超过 800 行，新功能先拆模块再写，发现超限顺手拆。

完整条文与技术基线见 `references/core-constraints.md`。

## References 索引（按需读）

| 任务 | 读 |
|---|---|
| 配色、CSS 变量、状态色、字体、字号、间距、尺寸、圆角、阴影、z-index、动效 | `references/tokens.md`（§1–§3） |
| 用哪个共享类（按钮/输入/标签/卡片/菜单/表格/分段控件）、LmDialog、LmField、LmTable、业务共享组件 | `references/components.md`（§4–§5） |
| 主框架、连接面板、内容区页签、新视图骨架、配置编辑器、设置页布局 | `references/layout.md`（§6） |
| 工具栏、页签、表格交互、右键菜单、弹窗确认、toast、筛选、tooltip、快捷键 | `references/interactions.md`（§7） |
| 新增图标与尺寸、主题切换与持久化、真/模拟数据、文案与格式化约定 | `references/icons-theme-data.md`（§8–§10） |
| 技术基线、禁止事项全文、文件大小规范 | `references/core-constraints.md`（§0、§11） |
| 存量不一致与例外（勿扩散）、各目录文件地图 | `references/exceptions-and-file-map.md`（§12、附录） |

## 完成检查

- [ ] 复用了 `lm-*` 类 / shared 组件 / 同类视图骨架，没有自创风格与硬编码语义色
- [ ] 深浅两主题都看过；纯图标按钮有 `title`；错误走 `friendlyError`
- [ ] 新增图标已重跑子集脚本；文件未超 800 行
- [ ] 前端测试与 build 通过，截图与主界面风格一致
