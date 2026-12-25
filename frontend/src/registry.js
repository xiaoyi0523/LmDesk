// 视图/弹窗组件注册表：显式懒加载映射，只注册确证可达的组件。
// 此前用 import.meta.glob('./components/batch*/*.vue') 全量打包，
// 184 个真实组件中 154 个无任何引用（另有 6 个 *_vue_type_* 构建残留伪组件），
// 已连同死文件一并删除（P1 子任务D）。新增视图/弹窗时在此加一行映射，
// 名称须与 App.vue / mock/data.js viewByType / open-dialog 事件里用的字符串一致。
// 数据库/Docker/Redis/SSH/CodeMirror/xterm 等重视图只在打开时才下载对应 chunk。
import { defineAsyncComponent } from 'vue'
import AsyncLoading from './components/shared/AsyncLoading.vue'
import AsyncError from './components/shared/AsyncError.vue'

export const componentLoaders = {
  AboutDialog: () => import('./components/batch1/AboutDialog.vue'),
  AssetExportDialog: () => import('./components/batch1/AssetExportDialog.vue'),
  AssetImportDialog: () => import('./components/batch1/AssetImportDialog.vue'),
  AssetTrashDialog: () => import('./components/batch1/AssetTrashDialog.vue'),
  CodeEditor: () => import('./components/batch1/CodeEditor.vue'),
  Editor: () => import('./components/batch1/Editor.vue'),
  GlobalSearch: () => import('./components/batch1/GlobalSearch.vue'),
  RecentHistory: () => import('./components/batch1/RecentHistory.vue'),
  Setting: () => import('./components/batch1/Setting.vue'),
  CopyTableDialog: () => import('./components/batch2/CopyTableDialog.vue'),
  DbMixView: () => import('./components/batch2/DbMixView.vue'),
  DbGenericView: () => import('./components/batch2/DbGenericView.vue'),
  DelTableConfirm: () => import('./components/batch2/DelTableConfirm.vue'),
  MysqlView: () => import('./components/batch2/MysqlView.vue'),
  SqliteView: () => import('./components/batch2/SqliteView.vue'),
  SqlserverView: () => import('./components/batch2/SqlserverView.vue'),
  DuckdbView: () => import('./components/batch3/DuckdbView.vue'),
  PostgresqlView: () => import('./components/batch3/PostgresqlView.vue'),
  DockerComposeEditor: () => import('./components/batch7/DockerComposeEditor.vue'),
  DockerView: () => import('./components/batch7/DockerView.vue'),
  RedisView: () => import('./components/batch7/RedisView.vue'),
  FileBrowser: () => import('./components/batch8/FileBrowser.vue'),
  Ftp: () => import('./components/batch8/Ftp.vue'),
  ServerInfoSummary: () => import('./components/batch8/ServerInfoSummary.vue'),
  ShellView: () => import('./components/batch8/ShellView.vue'),
  SshTerminal: () => import('./components/batch8/SshTerminal.vue'),
  LLMWindow: () => import('./components/batch9/LLMWindow.vue'),
  LocalTerminalView: () => import('./components/batch9/LocalTerminalView.vue'),
  SerialView: () => import('./components/batch9/SerialView.vue'),
  TelnetView: () => import('./components/batch9/TelnetView.vue'),
  MonitorView: () => import('./components/monitor/MonitorView.vue'),
  DbAdvancedView: () => import('./components/shared/DbAdvancedView.vue'),
  AiFusionView: () => import('./components/ai-fusion/AiFusionView.vue'),
  // 路线图任务D：诊断/告警/项目空间/巡检/AI 洞察面板
  DiagPanel: () => import('./components/roadmap-d/DiagPanel.vue'),
  AlertPanel: () => import('./components/roadmap-d/AlertPanel.vue'),
  SpacePanel: () => import('./components/roadmap-d/SpacePanel.vue'),
  CheckPanel: () => import('./components/roadmap-d/CheckPanel.vue'),
  AiInsightPanel: () => import('./components/roadmap-d/AiInsightPanel.vue'),
  // 路线图任务A：任务中心/审计/安全徽标 + 集成枢纽
  TaskCenterPanel: () => import('./components/task-center/TaskCenterPanel.vue'),
  AuditLogPanel: () => import('./components/safety/AuditLogPanel.vue'),
  SafetyBadge: () => import('./components/safety/SafetyBadge.vue'),
  RoadmapHub: () => import('./components/roadmap-hub/RoadmapHub.vue'),
}

// 缓存异步组件定义：避免 computed 每次重算都新建 defineAsyncComponent 导致视图反复挂载
const cache = new Map()
export function asyncComponent(name) {
  if (!name || !componentLoaders[name]) return null
  if (!cache.has(name)) {
    cache.set(name, defineAsyncComponent({
      loader: componentLoaders[name],
      loadingComponent: AsyncLoading,
      errorComponent: AsyncError,
      delay: 120, // 快加载不闪 loading
      timeout: 30000,
    }))
  }
  return cache.get(name)
}
// 悬停连接行时预取对应视图 chunk，点击打开时基本零等待
const prefetched = new Set()
export function prefetchComponent(name) {
  if (!name || prefetched.has(name) || !componentLoaders[name]) return
  prefetched.add(name)
  const run = () => componentLoaders[name]().catch(() => prefetched.delete(name))
  if ('requestIdleCallback' in window) requestIdleCallback(run, { timeout: 1500 })
  else setTimeout(run, 60)
}
