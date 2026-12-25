// 首页与配置共用的公共数据：版本、资产、计数、导航只在这里维护一份。
// 内部链接一律写站内路径（/guide/...），渲染时用 withBase 拼基址，不写死 /LmDesk。

export const SITE_ORIGIN = 'https://xiaoyi0523.github.io'
export const SITE_BASE = '/LmDesk/'
export const SITE_URL = `${SITE_ORIGIN}${SITE_BASE}`
export const REPO_URL = 'https://github.com/xiaoyi0523/LmDesk'
export const RELEASES_URL = `${REPO_URL}/releases`
export const LATEST_RELEASE_URL = `${RELEASES_URL}/latest`
export const CHANGELOG_URL = `${REPO_URL}/blob/main/CHANGELOG.md`
export const LICENSE_URL = `${REPO_URL}/blob/main/LICENSE`
export const ISSUES_URL = `${REPO_URL}/issues`

// 已发布稳定版。CHANGELOG 里的未发布段落不要写进来；发新版时改这里一处。
export const RELEASE = {
  version: '0.1.6',
  tag: 'v0.1.6',
  // 资产名与 v0.1.6 发布页一致；链接走 latest/download，以 latest 实际指向为准。
  assets: [
    { platform: 'macOS', arch: 'Apple 芯片（aarch64）', format: 'dmg', file: 'LmDesk_0.1.6_aarch64.dmg' },
    { platform: 'macOS', arch: 'Intel 芯片（x64）', format: 'dmg', file: 'LmDesk_0.1.6_x64.dmg' },
    { platform: 'Windows', arch: 'x64 安装程序（推荐）', format: 'exe', file: 'LmDesk_0.1.6_x64-setup.exe' },
    { platform: 'Windows', arch: 'x64 MSI 安装包', format: 'msi', file: 'LmDesk_0.1.6_x64_en-US.msi' },
    { platform: 'Linux', arch: 'amd64，Debian / Ubuntu', format: 'deb', file: 'LmDesk_0.1.6_amd64.deb' },
    { platform: 'Linux', arch: 'amd64，免安装', format: 'AppImage', file: 'LmDesk_0.1.6_amd64.AppImage' },
  ],
} as const

export function assetDownloadUrl(file: string): string {
  return `${LATEST_RELEASE_URL}/download/${file}`
}

// 计数口径（改数字时先核对出处）：
// - dataSources：「新建数据库连接」子菜单的数据库类型数，见 guide/connections.md（14 项），
//   不含 SSH、Docker、FTP 等服务器类连接。
// - aiTools：AI 助手工具总数，见 guide/ai.md（36 个，含 3 个只生成建议卡的场景链工具）。
// - automationTemplates：自动化内置模板数，见 guide/schedule.md（14 个）。
// - MCP 暴露工具数随权限开关变化（见 guide/mcp.md），不写固定数字。
export const COUNTS = {
  dataSources: 14,
  aiTools: 36,
  automationTemplates: 14,
  platforms: 3,
} as const

export interface GuideLink {
  label: string
  link: string
  desc: string
}

export interface GuideGroup {
  title: string
  desc: string
  links: GuideLink[]
}

// 六类功能目录 + 其他。智能动态、场景链归「使用情境」，不挂在 AI 下。
export const GUIDE_GROUPS: GuideGroup[] = [
  {
    title: '查询和设计',
    desc: `${COUNTS.dataSources} 种数据库一个连接列表管完，查数据、改表、看 ER 图。`,
    links: [
      { label: '连接数据源', link: '/guide/connections', desc: '建连接、主密码、分组收藏' },
      { label: '查数据', link: '/guide/query', desc: 'SQL 编辑器、结果网格、表设计' },
    ],
  },
  {
    title: '服务器与文件',
    desc: 'SSH 终端、SFTP 文件管理、传输任务在一个窗口。',
    links: [
      { label: 'SSH 和文件传输', link: '/guide/ssh-sftp', desc: '终端、SFTP、隧道、FTP' },
    ],
  },
  {
    title: 'Docker 与监控',
    desc: '容器、镜像、日志和服务器资源一屏看完。',
    links: [
      { label: 'Docker', link: '/guide/docker', desc: '容器、镜像、Compose、日志' },
      { label: '资源监控', link: '/guide/monitor', desc: 'CPU、内存、磁盘、进程' },
      { label: '磁盘分析', link: '/guide/disk', desc: '矩形树图看空间被谁吃了' },
    ],
  },
  {
    title: '自动化与备份',
    desc: `${COUNTS.automationTemplates} 个内置模板，备份、清理、巡检排成任务按时跑。`,
    links: [
      { label: '自动化', link: '/guide/schedule', desc: '流水线、触发器、运行中心' },
      { label: '备份', link: '/guide/backup', desc: '数据库备份任务、校验、保留份数' },
      { label: '无人值守 Worker', link: '/guide/unattended-worker', desc: '关掉应用也能按时执行' },
    ],
  },
  {
    title: '使用情境',
    desc: '不依赖大模型：本地统计提醒，模块之间互相跳转。',
    links: [
      { label: '智能动态首页', link: '/guide/home-feed', desc: '本地学习预测，依据写在卡片上' },
      { label: '场景链互通', link: '/guide/scene-chain', desc: '告警跳终端、表右键建自动化' },
    ],
  },
  {
    title: 'AI 与 MCP（可选）',
    desc: `配自己的模型后可用 ${COUNTS.aiTools} 个工具，危险操作先审批。`,
    links: [
      { label: 'AI 助手', link: '/guide/ai', desc: '配模型、工具调用、审批' },
      { label: 'MCP 服务端', link: '/guide/mcp', desc: '让外部工具借用本机连接' },
    ],
  },
  {
    title: '其他',
    desc: '安装、设置、快捷键和常见问题。',
    links: [
      { label: '安装', link: '/guide/install', desc: '选包、首次打开、更新' },
      { label: '设置', link: '/guide/settings', desc: '外观、编辑器、通知、模型' },
      { label: '快捷键', link: '/guide/shortcuts', desc: '常用操作快捷键一览' },
      { label: '常见问题', link: '/guide/faq', desc: '主密码、数据存放、更新' },
    ],
  },
]
