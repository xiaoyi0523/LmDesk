// AI 全域融合 34 项模块目录（路线文档第 3 节）。
// 每项都有真实入口：jump 跳对应页面（意图路由器），或问 AI 时带
// 类型化上下文（asset_ids/selection/scene）。jump.action 为中心内部页签
// 或枢纽页签（hub:*）。assetKinds 决定打开时匹配哪类连接。
export const DB_TYPES = ['MySQL', 'MariaDB', 'PostgreSQL', 'SQLite', 'Redis',
  'DuckDB', 'SQLServer', 'MongoDB', 'ClickHouse', 'Elasticsearch',
  'Cassandra', 'Doris', 'StarRocks', 'TDengine']
export const SSH_TYPES = ['SSH', '本地终端', 'Telnet', '串口']
export const FILE_TYPES = ['SFTP', 'SSH', 'FTP']
export const NOSQL_TYPES = ['Redis', 'MongoDB', 'Elasticsearch']

export const FUSION_GROUPS = [
  { key: 'home', label: '首页', icon: 'mdi-home-outline' },
  { key: 'db', label: '数据库', icon: 'mdi-database-outline' },
  { key: 'host', label: '终端主机', icon: 'mdi-console' },
  { key: 'file', label: '文件传输', icon: 'mdi-folder-network' },
  { key: 'docker', label: 'Docker', icon: 'mdi-docker' },
  { key: 'disk', label: '磁盘性能', icon: 'mdi-harddisk' },
  { key: 'auto', label: '自动化', icon: 'mdi-clock-outline' },
  { key: 'eco', label: '生态', icon: 'mdi-puzzle-outline' },
]

// jump: { kind: 意图 kind, monitorTab?, settingPage?, action? }
// kinds: null 表示无对应页面，入口为带上下文问 AI。
const M = (no, group, title, icon, priority, scene, assetKinds, jump, ask) =>
  ({ no, group, title, icon, priority, scene, assetKinds, jump, ask })

export const FUSION_MODULES = [
  M(1, 'home', '首页 AI 早报',
    'mdi-weather-sunny', 'P0', 'briefing', 'any', { action: 'briefing' },
    '根据 AI 早报，哪些连接今天需要优先关注？请区分事实与推测'),
  M(2, 'home', '全局语义搜索',
    'mdi-search-web', 'P1', 'global-search', 'any', null,
    '帮我找最近执行过的相关查询或异常对象，先说明你能检索的范围'),
  M(3, 'home', '资产整理',
    'mdi-folder-outline', 'P1', 'asset-organize', 'any', null,
    '帮我整理现有连接：建议分类、环境标签和可能的重复项，不要改动任何连接'),
  M(4, 'home', '连接失败诊断',
    'mdi-lan-disconnect', 'P0', 'conn-diagnose', 'any', { kind: 'open-conn' },
    '这个连接连不上，请按 DNS、端口、隧道、TLS、鉴权的顺序帮我排查'),

  M(5, 'db', 'SQL 助手',
    'mdi-database-search', 'P0', 'sql-assist', 'db', { kind: 'open-query' },
    '结合当前库的实际表结构，帮我写一条查询，只给 SQL 不要替我执行'),
  M(6, 'db', 'SQL 报错修复',
    'mdi-bug-outline', 'P0', 'sql-fix', 'db', { kind: 'open-query' },
    '这条 SQL 报错了，请给出修复前后的差异和原因，不要替我执行'),
  M(7, 'db', '慢 SQL 优化',
    'mdi-turtle', 'P0', 'sql-optimize', 'db', { kind: 'open-query' },
    '帮我分析慢查询：先看执行计划与现有索引，再给改写或索引建议'),
  M(8, 'db', '数据库建模',
    'mdi-table-cog', 'P1', 'db-modeling', 'db', { kind: 'open-designer' },
    '按我的描述生成建表草稿，先列字段、索引和锁影响，不要直接执行 DDL'),
  M(9, 'db', 'AI 注释与业务词库',
    'mdi-comment-flash-outline', 'P1', 'db-comment', 'db', { kind: 'open-conn' },
    '帮我补全表和字段注释，敏感列单独标出来，拿不准的不要编'),
  M(10, 'db', '结果分析',
    'mdi-chart-bar', 'P1', 'result-analysis', 'db', { kind: 'open-query' },
    '分析我选中的查询结果：分布、异常值和可能的业务含义'),
  M(11, 'db', '可视化查询',
    'mdi-graph-outline', 'P1', 'query-builder', 'db', { kind: 'open-query' },
    '把我的需求转成可视化查询草稿，并展示生成的 SQL 供我审查'),
  M(12, 'db', '数据迁移',
    'mdi-database-export-outline', 'P1', 'data-migration', 'db', { kind: 'open-conn' },
    '帮我评估这次数据迁移的字段映射、类型精度和时区风险'),
  M(13, 'db', 'Redis / Mongo / ES',
    'mdi-leaf', 'P1', 'nosql', 'nosql', { kind: 'open-conn' },
    '帮我检查大 key、TTL 或聚合索引问题，只给建议不要直接执行清理'),

  M(14, 'host', '终端助手',
    'mdi-console-line', 'P0', 'terminal-assist', 'ssh', { kind: 'open-terminal' },
    '解释我选中的终端输出和退出码，并建议下一步命令（只预填不要执行）'),
  M(15, 'host', '主机诊断',
    'mdi-stethoscope', 'P0', 'host-diagnose', 'ssh',
    { kind: 'open-monitor', monitorTab: 'overview' },
    '这台主机变慢了，请结合指标、进程、端口和日志列候选原因'),
  M(16, 'host', 'SSH 隧道',
    'mdi-transit-connection-variant', 'P1', 'ssh-tunnel', 'ssh', { kind: 'open-tunnel' },
    '检查我的 SSH 隧道跳板链和端口冲突，给配置草稿不要直接改'),

  M(17, 'file', '文件助手',
    'mdi-file-search-outline', 'P1', 'file-assist', 'file', { kind: 'open-files' },
    '帮我查找并解释相关配置文件，批量操作先给草稿和差异'),
  M(18, 'file', '传输同步',
    'mdi-swap-horizontal', 'P1', 'transfer-sync', 'file', { kind: 'open-transfer' },
    '这次传输或同步失败了，帮我归因并给冲突处理建议'),

  M(19, 'docker', 'Docker 诊断',
    'mdi-docker', 'P0', 'docker-diagnose', 'docker', { kind: 'open-conn' },
    '容器异常了，结合退出码、健康检查和日志诊断，不要建议盲目重启'),
  M(20, 'docker', 'Compose 助手',
    'mdi-layers-outline', 'P1', 'compose-assist', 'docker', { kind: 'open-conn' },
    '帮我起草或比较 Compose 部署，密钥只用引用不要写明文'),
  M(21, 'docker', 'Docker 成本优化',
    'mdi-package-variant-closed', 'P1', 'docker-cost', 'docker', { kind: 'open-conn' },
    '分析镜像和卷占用与资源上限，未引用的不要直接建议删除'),

  M(22, 'disk', '磁盘增长诊断',
    'mdi-harddisk-plus', 'P0', 'disk-diagnose', 'any',
    { kind: 'open-monitor', monitorTab: 'disk' },
    '磁盘空间突然变少，帮我定位增长来源和可释放候选，不要直接清理'),
  M(23, 'disk', '性能分析',
    'mdi-gauge', 'P0', 'perf-analysis', 'any',
    { kind: 'open-monitor', monitorTab: 'performance' },
    '解释最近的 CPU、内存、网络和 IO 异常，相关性不要说成因果'),
  M(24, 'disk', '告警关联',
    'mdi-bell-alert-outline', 'P0', 'alert-correlate', 'any', { action: 'incidents' },
    '把相关告警合并成事故时间线，并建议排查顺序'),
  M(25, 'disk', '项目巡检',
    'mdi-clipboard-check-outline', 'P1', 'project-check', 'any', { action: 'hub:check' },
    '基于真实连接生成巡检清单，缺采样的数据明确标注'),

  M(26, 'auto', '自然语言自动化',
    'mdi-clock-plus-outline', 'P0', 'automation-design', 'any',
    { kind: 'open-automation-draft' },
    '把我的需求转成自动化任务草稿，先校验动作和目标，不要直接启用'),
  M(27, 'auto', '任务失败助手',
    'mdi-alert-circle-outline', 'P0', 'task-failure', 'any', { kind: 'open-run' },
    '这个任务运行失败了，分析原因并建议重试或补偿方式'),
  M(28, 'auto', '无人值守 AI',
    'mdi-robot-outline', 'P1', 'unattended', 'any', { kind: 'open-run' },
    '说明无人值守能覆盖哪些任务、需要什么授权，不要夸大能力'),
  M(29, 'auto', '智能审计',
    'mdi-history', 'P1', 'smart-audit', 'any', { action: 'hub:audit' },
    '总结最近的变更和事故前后时间线，只引用审计原文'),

  M(30, 'eco', '项目知识库',
    'mdi-book-open-outline', 'P1', 'knowledge', 'any', { action: 'knowledge' },
    '查知识库里相似事故的已验证处理方法，并给出引用'),
  M(31, 'eco', '智能工作区',
    'mdi-view-grid-outline', 'P1', 'smart-workspace', 'any', null,
    '把这次事故涉及的连接、查询、终端和指标整理成工作区清单'),
  M(32, 'eco', 'CLI / MCP',
    'mdi-code-tags', 'P2', 'cli-mcp', 'any',
    { kind: 'open-settings', settingPage: 'ai-mcp' },
    '说明如何用 CLI 或 MCP 复用诊断，外部接入的权限边界是什么'),
  M(33, 'eco', '原生托盘',
    'mdi-tray-full', 'P2', 'tray', 'any',
    { kind: 'open-settings', settingPage: 'general' },
    '托盘里应该显示哪些状态和待审批事项？'),
  M(34, 'eco', '模型控制台',
    'mdi-brain', 'P0', 'model-console', 'any', { action: 'model' },
    '帮我看当前模型分工、用量和数据出站范围是否合理'),
]

export const KIND_TYPES = {
  db: DB_TYPES, ssh: SSH_TYPES, file: FILE_TYPES,
  docker: ['Docker'], nosql: NOSQL_TYPES, any: null,
}

/** 为模块挑选目标连接：优先已选上下文连接（类型匹配时），否则第一个匹配。 */
export function pickAssetForModule(mod, assets, selected) {
  const types = KIND_TYPES[mod.assetKinds]
  const match = (a) => a && (!types || types.includes(a.type))
  if (match(selected)) return selected
  return (assets || []).find(match) || null
}
