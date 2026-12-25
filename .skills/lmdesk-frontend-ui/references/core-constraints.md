# 技术基线、禁止事项与文件大小规范

> 本文件是 `lmdesk-frontend-ui` skill 的参考细节，章节号与原规范一致，文中 § 引用跨文件时查 SKILL.md 的 references 索引。
> 内容由原规范逐字拆分，未改写；与代码不一致时以代码为准并同步修订。

## 0. 技术基线

- Vue 3 + Vite + Tauri 2；Vuetify 3 只全局注册了 `VIcon` 一个组件，其余 Vuetify 组件仅在演示页 `components/batch10/VuetifyDemo.vue` 内局部引入、随懒加载 chunk 下载。全站 UI 是自写 CSS（`lm-*` 共享类 + 各组件 `<style scoped>`），不依赖 Vuetify 样式；`theme.css` 顶部有最小 reset 替代原 `vuetify/styles`。出处：`main.js`、`styles/theme.css` 第 15–22 行注释与 reset、`frontend/package.json`（路径为工程根相对）。
- 全部 188 个 batch 组件都带 `<style scoped>`；仅 `components/batch1/Tooltip.vue` 另有一段全局 `<style>`（tooltip 类，供 App 复用）。
- 视图/弹窗组件经 `registry.js` 用 `import.meta.glob('./components/batch*/*.vue')` 懒加载，文件名即组件名；异步加载有统一 loading/error 组件（见 §5.6），延迟 120ms 才显示 loading、超时 30s。悬停连接行会预取对应视图 chunk（`App.vue` 的 `prefetchView`）。
- 组件普遍接受 `asset` / `preview` props：真环境（Tauri 且连接带 `raw`）走真命令，浏览器预览或模拟连接降级模拟数据。出处：`api/real.js` 的 `isReal`/`rawOf`。新视图应沿用这一约定，不要为预览单独写一套 UI。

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

## 文件大小规范（2026-12-22 用户定版）
- 前后端禁止积压超大文件：单个 .vue/.js 文件原则上不超过 800 行，超过必须按组件/功能拆分。
- 新功能先拆模块再写，不往已有大文件里堆；发现超限文件顺手拆，不等积压。
