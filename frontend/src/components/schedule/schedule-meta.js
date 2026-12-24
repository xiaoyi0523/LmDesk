// 自动化元数据：执行类型全集与动态表单字段、触发器、状态口径、
// crontab 互转、变更 diff。文案为中文源串，渲染时走 $t（en 包在 part-11）。
import { t as $t } from '../../locales/index.js'
import { normalizeSchedule, scheduleSummary } from '../../api/schedule.js'

const f = (k, label, type = 'text', extra = {}) => ({ k, label, type, ...extra })
const sel = (k, label, options) => f(k, label, 'select', { options })
const cmdFields = [f('command', '命令', 'area', { mono: true, ph: '如：systemctl status app' }),
  f('workdir', '工作目录（本机）'), f('env', '环境变量', 'area', { ph: '每行 KEY=VALUE' })]

// 执行类型全集（30 类）：group 分组、danger 危险动作默认标红
export const ACTION_TYPES = [
  { v: 'local_command', label: '本地命令', icon: 'mdi-console', group: '命令', fields: cmdFields },
  { v: 'ssh_command', label: 'SSH 远程命令', icon: 'mdi-server-network', group: '命令',
    fields: [...cmdFields, f('sudo', '使用 sudo', 'check')] },
  { v: 'docker_command', label: 'Docker 容器命令', icon: 'mdi-docker', group: '命令',
    fields: [f('container', '容器名/标签匹配'), ...cmdFields] },
  { v: 'terminal_script', label: '交互式终端脚本', icon: 'mdi-console-line', group: '命令',
    fields: [f('script', '脚本（逐行发送）', 'area', { mono: true }), f('stop_on_error', '出错即停', 'check')] },
  { v: 'sql', label: '执行 SQL', icon: 'mdi-database', group: '数据库', danger: true,
    fields: [f('sql', 'SQL 语句', 'area', { mono: true }),
      f('preauthorized', '写 SQL 预授权', 'check')] },
  { v: 'backup_db', label: '备份库/表', icon: 'mdi-backup-restore', group: '数据库',
    fields: [f('schema', '数据库/Schema（空为连接默认）'),
      f('tables', '表（逗号分隔，空为全库）'),
      f('dir', '备份目录'), f('keep', '保留份数', 'num'),
      f('include_structure', '包含结构', 'check'),
      f('include_data', '包含数据', 'check')] },
  { v: 'sync', label: '数据同步', icon: 'mdi-table-sync', group: '数据库',
    fields: [f('items', '同步项 JSON 数组（id/category/table/description/sql）',
      'area', { mono: true,
        ph: '[{"id":"1","category":"data","table":"users","description":"同步用户","sql":"INSERT ..."}]' })] },
  { v: 'cleanup_data', label: '清理旧数据', icon: 'mdi-delete-sweep-outline', group: '数据库', danger: true,
    fields: [f('table', '表'), f('where', '删除条件 where', 'area', { mono: true, ph: '如：created_at < NOW() - INTERVAL 90 DAY' }),
      f('batch_size', '每批行数', 'num'), f('max_rows', '单次删除上限', 'num'),
      f('allow_all', '允许全表清理', 'check')] },
  { v: 'slow_query', label: '慢查询采集', icon: 'mdi-turtle', group: '数据库',
    fields: [f('limit', '采集条数', 'num')] },
  { v: 'transfer', label: '文件上传/下载', icon: 'mdi-swap-horizontal', group: '文件',
    fields: [sel('direction', '方向', [{ v: 'upload', l: '上传' }, { v: 'download', l: '下载' }]),
      f('local_path', '本地路径'), f('remote_path', '远端路径')] },
  { v: 'compress', label: '压缩文件', icon: 'mdi-folder-zip-outline', group: '文件',
    fields: [f('path', '源路径'), f('dest', '压缩包路径'),
      sel('format', '格式', [{ v: 'zip', l: 'zip' }, { v: 'tar.gz', l: 'tar.gz' }])] },
  { v: 'decompress', label: '解压文件', icon: 'mdi-package-variant-closed', group: '文件',
    fields: [f('path', '压缩包路径'), f('dest', '解压目录')] },
  { v: 'cleanup_files', label: '清理日志/缓存', icon: 'mdi-broom', group: '文件', danger: true,
    fields: [f('path', '目录'), f('keep_days', '保留天数', 'num'),
      f('max_delete', '单次删除上限', 'num'),
      f('pattern', '文件名匹配')] },
  { v: 'disk_analysis', label: '磁盘分析', icon: 'mdi-harddisk', group: '文件',
    fields: [f('path', '扫描路径'), f('threshold_percent', '告警阈值（%）', 'num')] },
  { v: 'disk_cleanup_safe', label: '安全磁盘清理', icon: 'mdi-broom', group: '文件', danger: true,
    fields: [f('path', '扫描根目录（空为默认日志/缓存目录）'),
      f('preauthorized', '预授权（免每次确认，只删 safe 级）', 'check'),
      f('max_bytes', '单次上限（字节）', 'num'), f('max_items', '单次上限（项数）', 'num'),
      f('min_age_days', '最小文件年龄（天）', 'num')] },
  { v: 'health', label: '健康检查', icon: 'mdi-pulse', group: '运维',
    fields: [f('threshold_cpu', 'CPU 阈值（%，0 不查）', 'num'),
      f('threshold_memory', '内存阈值（%，0 不查）', 'num'),
      f('threshold_disk', '磁盘阈值（%，0 不查）', 'num')] },
  { v: 'restart_service', label: '服务重启', icon: 'mdi-restart', group: '运维', danger: true,
    fields: [f('service', '服务/容器名'), f('sudo', '使用 sudo（SSH）', 'check'),
      f('command', '本机重启命令（空为 systemctl restart）')] },
  { v: 'cert_check', label: '证书检查', icon: 'mdi-certificate-outline', group: '运维',
    fields: [f('host', '域名/主机'), f('port', '端口', 'num'), f('warn_days', '提前告警天数', 'num')] },
  { v: 'patrol', label: '一键巡检', icon: 'mdi-stethoscope', group: '运维',
    fields: [f('allow_offline', '有连接离线也算成功', 'check')] },
  { v: 'redis_bigkeys', label: 'Redis 大 key 分析', icon: 'mdi-database-search', group: '运维',
    fields: [f('threshold_kb', '大 key 阈值（KB）', 'num'),
      f('pattern', 'key 匹配模式'), f('fail_if_big', '发现大 key 即失败', 'check')] },
  { v: 'port_probe', label: '端口探活', icon: 'mdi-lan-connect', group: '网络',
    fields: [f('host', '主机'), f('port', '端口', 'num'),
      sel('protocol', '协议', [{ v: 'tcp', l: 'TCP' }, { v: 'udp', l: 'UDP' }]),
      f('timeout_secs', '超时（秒）', 'num')] },
  { v: 'url', label: '执行 URL', icon: 'mdi-earth', group: '网络',
    fields: [sel('method', '请求方法', ['GET', 'POST', 'PUT', 'DELETE', 'PATCH'].map(m => ({ v: m, l: m }))),
      f('url', 'URL', 'text', { mono: true, ph: 'https://example.com/health' }),
      f('headers', '请求头', 'area', { ph: '每行 名称: 值' }),
      f('query', 'Query 参数（a=1&b=2 或 JSON）'), f('body', '请求体', 'area', { mono: true }),
      f('bearer_token', 'Bearer 令牌'), f('basic_user', 'Basic 用户名'),
      f('basic_password', 'Basic 密码'),
      f('expect_status', '期望状态码', 'num'), f('contains', '响应包含文本'),
      f('json_path', 'JSON 路径断言'), f('equals', 'JSON 路径期望值'),
      f('allow_private', '允许内网地址', 'check'),
      f('timeout_secs', '超时（秒，0 为默认 30）', 'num'),
      f('max_redirects', '重定向次数上限', 'num')] },
  { v: 'dns', label: '域名解析检查', icon: 'mdi-connection', group: '网络',
    fields: [f('host', '域名'),
      sel('record_type', '记录类型', ['A', 'AAAA', 'CNAME', 'MX', 'TXT'].map(m => ({ v: m, l: m }))),
      f('expect_contains', '期望包含值'),
      f('fail_on_change', '记录变化即失败', 'check')] },
  { v: 'notify', label: '推送通知', icon: 'mdi-bell-alert-outline', group: '通知',
    fields: [f('title', '标题'), f('text', '内容', 'area'),
      sel('level', '等级', [{ v: 'info', l: '普通' }, { v: 'warning', l: '警告' }, { v: 'critical', l: '要紧' }]),
      f('channels', '渠道（逗号分隔 feed/toast/webhook/email/system）'),
      f('webhook_url', 'Webhook 地址（留空用全局默认）'),
      f('email_host', 'SMTP 服务器（旧任务自带，留空用全局）'),
      f('email_to', '通知邮箱（留空用默认收件人）'),
      f('system_sound', '系统通知提示音', 'check'),
      sel('system_target', '系统通知点击跳转', [
        { v: 'run', l: '本次运行日志' }, { v: 'schedule', l: '任务编辑' },
        { v: 'home', l: '智能动态首页' }, { v: 'none', l: '不跳转' }])] },
  { v: 'report', label: '日报/周报', icon: 'mdi-file-chart-outline', group: '通知',
    fields: [f('title', '报告标题'), f('path', '落盘路径（可选）')] },
  { v: 'approval', label: '等待审批', icon: 'mdi-clipboard-check-outline', group: '组合',
    fields: [f('message', '审批说明', 'area')] },
  { v: 'condition', label: '条件分支', icon: 'mdi-sitemap-outline', group: '组合',
    fields: [f('expression', '条件表达式', 'text', { mono: true, ph: '如：disk.percent > 90' })] },
  { v: 'loop', label: '循环执行', icon: 'mdi-repeat', group: '组合',
    fields: [f('items', '循环项 JSON 数组（或留空用次数）', 'area', { mono: true, ph: '["a","b"]' }),
      f('count', '循环次数（items 为空时，上限 100）', 'num'),
      f('inner_action', '内层动作（如 local_command）'),
      f('inner_command', '内层命令', 'area', { mono: true })] },
  { v: 'subtask', label: '调用子任务', icon: 'mdi-layers-outline', group: '组合',
    fields: [f('task_id', '子任务 ID'), f('params', '传入变量', 'area', { ph: '每行 key=value' })] },
  { v: 'js_script', label: 'JavaScript 脚本', icon: 'mdi-language-javascript', group: '脚本',
    fields: [f('code', '脚本代码', 'area', { mono: true }), f('node_path', 'Node 路径')] },
  { v: 'python', label: 'Python 脚本', icon: 'mdi-language-python', group: '脚本',
    fields: [f('code', '脚本代码', 'area', { mono: true }), f('python_path', '解释器路径')] },
]
export const actionOf = (v) => ACTION_TYPES.find(a => a.v === v) ||
  { v, label: v, icon: 'mdi-play', group: '组合', fields: [] }
export const ACTION_GROUPS = [...new Set(ACTION_TYPES.map(a => a.group))]

export const TRIGGER_TYPES = [
  { v: 'time', label: '时间触发', icon: 'mdi-clock-outline', fields: [] },
  // 触发器字段以后端为准（conn/memory/duration_secs/on/interval_sec），
  // 存量旧形状由 api/schedule.js triggerFromWire 迁移。
  { v: 'file', label: '文件变化', icon: 'mdi-file-eye-outline',
    fields: [f('path', '监听路径'),
      sel('event', '事件', [{ v: 'create', l: '创建' }, { v: 'modify', l: '修改' },
        { v: 'delete', l: '删除' }, { v: 'size', l: '大小超阈值' }]),
      f('size_threshold_bytes', '大小阈值（字节）', 'num'), f('debounce_sec', '防抖合并（秒）', 'num')] },
  { v: 'conn', label: '连接状态', icon: 'mdi-lan-connect',
    fields: [sel('on', '事件', [{ v: 'online', l: '上线' }, { v: 'offline', l: '离线' },
      { v: 'latency', l: '延迟超阈值' }, { v: 'recovered', l: '恢复' }]),
      f('threshold_ms', '延迟阈值（毫秒）', 'num')] },
  { v: 'metric', label: '指标阈值', icon: 'mdi-gauge',
    fields: [sel('metric', '指标', [{ v: 'cpu', l: 'CPU' }, { v: 'memory', l: '内存' },
      { v: 'disk', l: '磁盘' }]),
      f('threshold', '阈值', 'num'), f('duration_secs', '持续时长（秒）', 'num')] },
  { v: 'feed', label: '动态事件', icon: 'mdi-crystal-ball',
    fields: [sel('event', '事件', [{ v: 'disk_full', l: '预测磁盘写满' },
      { v: 'task_failed', l: '任务失败' },
      { v: 'alert_firing', l: '监控告警触发' },
      { v: 'alert_recovered', l: '监控告警恢复' },
      { v: 'cert_expiring', l: '证书将过期' },
      { v: 'bigkey', l: '大 key 新增' }])] },
  { v: 'webhook', label: 'Webhook 触发', icon: 'mdi-link-variant',
    fields: [f('path', '端点路径', 'text', { mono: true, ph: '/hooks/deploy' }),
      f('token', '访问令牌')] },
  { v: 'heartbeat', label: '心跳监控', icon: 'mdi-heart-pulse',
    fields: [f('interval_sec', '报到间隔（秒）', 'num')] },
  { v: 'manual', label: '手动/快捷键', icon: 'mdi-play-circle-outline', fields: [f('hotkey', '快捷键')] },
]
export const triggerOf = (v) => TRIGGER_TYPES.find(t => t.v === v) || TRIGGER_TYPES[0]

export const KIND_OPTIONS = [
  { v: 'cron', label: 'Cron 表达式' }, { v: 'interval', label: '固定间隔' },
  { v: 'daily', label: '每天' }, { v: 'weekly', label: '每周' }, { v: 'once', label: '一次性' },
]
export const STATUS_META = {
  completed: { label: '成功', color: 'var(--success)', icon: 'mdi-check-circle' },
  success: { label: '成功', color: 'var(--success)', icon: 'mdi-check-circle' },
  queued: { label: '已入队', color: 'var(--muted)', icon: 'mdi-clock-outline' },
  paused: { label: '已暂停', color: 'var(--warning)', icon: 'mdi-pause-circle-outline' },
  skipped: { label: '已跳过', color: 'var(--muted)', icon: 'mdi-skip-next-circle-outline' },
  unknown: { label: '结果未知', color: 'var(--warning)', icon: 'mdi-help-circle-outline' },
  failed: { label: '失败', color: 'var(--danger)', icon: 'mdi-close-circle' },
  partial: { label: '部分失败', color: 'var(--warning)', icon: 'mdi-alert-circle' },
  timeout: { label: '超时', color: 'var(--warning)', icon: 'mdi-timer-alert-outline' },
  cancelled: { label: '已取消', color: 'var(--muted)', icon: 'mdi-stop-circle-outline' },
  running: { label: '运行中', color: 'var(--primary)', icon: 'mdi-loading' },
  awaiting_approval: { label: '等待审批', color: 'var(--warning)', icon: 'mdi-clipboard-check-outline' },
}
export const statusOf = (v) => STATUS_META[v] || { label: v || '未知', color: 'var(--muted)', icon: 'mdi-help-circle-outline' }
export const TRIGGER_LABEL = { schedule: '定时', manual: '手动', miss: '错过补跑',
  retry: '失败重试', replay: '回放', webhook: 'Webhook', event: '事件' }

const GROUP_COLORS = ['#3671E8', '#2E9E5B', '#D64545', '#D9930D', '#7C4DBE', '#0E9BB5', '#E5639B', '#5B6B7C']
export function groupColor(group) {
  let h = 0
  for (const ch of String(group || '')) h = (h * 31 + ch.codePointAt(0)) >>> 0
  return GROUP_COLORS[h % GROUP_COLORS.length]
}

// ---------- 变更预览 diff（保存前对比关键字段） ----------
export function diffSchedules(beforeRaw, afterRaw) {
  const a = normalizeSchedule(beforeRaw || {}), b = normalizeSchedule(afterRaw || {})
  const rows = []
  const push = (label, va, vb) => { if (String(va ?? '') !== String(vb ?? '')) rows.push({ label, from: va, to: vb }) }
  push('任务名称', a.name, b.name)
  push('分组', a.payload.spec.group, b.payload.spec.group)
  push('调度', scheduleSummary(a), scheduleSummary(b))
  push('启用状态', a.enabled ? '启用' : '停用', b.enabled ? '启用' : '停用')
  push('重要程度', a.payload.spec.important ? '重要' : '普通', b.payload.spec.important ? '重要' : '普通')
  push('危险等级', a.payload.spec.danger_level, b.payload.spec.danger_level)
  push('目标', a.payload.spec.targets.map(t => t.label || t.host).join('、'),
    b.payload.spec.targets.map(t => t.label || t.host).join('、'))
  push('步骤', a.payload.spec.steps.map(s => s.name || actionOf(s.action).label).join(' → '),
    b.payload.spec.steps.map(s => s.name || actionOf(s.action).label).join(' → '))
  push('触发器', a.payload.spec.triggers.map(t => triggerOf(t.type).label).join('、'),
    b.payload.spec.triggers.map(t => triggerOf(t.type).label).join('、'))
  push('并发上限', a.payload.spec.policies.concurrency, b.payload.spec.policies.concurrency)
  push('任务超时（秒）', a.timeout_secs, b.timeout_secs)
  push('变量', a.payload.spec.variables.map(v => v.key).join('、'),
    b.payload.spec.variables.map(v => v.key).join('、'))
  push('依赖', a.payload.spec.dependencies.length, b.payload.spec.dependencies.length)
  return rows
}

// ---------- crontab 互转 ----------
export function taskToCronLine(task) {
  const s = normalizeSchedule(task)
  const cmd = s.payload.spec.steps
    .map(st => st.config.command || st.config.sql || st.config.url || actionOf(st.action).label)
    .join(' && ')
  let expr = ''
  if (s.kind === 'cron') expr = s.payload.spec.schedule.cron
  else if (s.kind === 'daily') expr = `${s.minute} ${s.hour} * * *`
  else if (s.kind === 'weekly') expr = `${s.minute} ${s.hour} * * ${s.weekday}`
  else if (s.kind === 'interval' && s.interval_minutes < 60) expr = `*/${s.interval_minutes} * * * *`
  else if (s.kind === 'interval' && s.interval_minutes % 60 === 0) expr = `0 */${s.interval_minutes / 60} * * *`
  if (!expr) return $t("# {0}（{1}，无法用 crontab 表达）", [s.name, scheduleSummary(s)])
  return `${expr} ${cmd} # ${s.name}${s.enabled ? '' : '（已停用）'}`
}
export const tasksToCrontab = (tasks) =>
  ['# LmDesk 自动化导出', ...tasks.map(taskToCronLine)].join('\n')
/** 解析 crontab 文本为任务草稿数组（每行一条，命令作本地命令步骤） */
export function parseCrontab(text) {
  const out = []
  for (const rawLine of String(text || '').split('\n')) {
    const line = rawLine.trim()
    if (!line || line.startsWith('#')) continue
    const m = line.match(/^((?:\S+\s+){4}\S+)\s+(.+)$/)
    if (!m) continue
    const [, expr, rest] = m
    const nameMatch = rest.match(/#\s*(.+)$/)
    const command = rest.replace(/#.*$/, '').trim()
    const s = normalizeSchedule({ name: nameMatch?.[1]?.trim() || command.slice(0, 24), kind: 'cron' })
    s.payload.spec.schedule.cron = expr
    s.payload.spec.targets = [{ type: 'local', asset_id: '', label: '本机', host: '', port: 0, container: '' }]
    s.payload.spec.steps = [{ id: 's' + Math.random().toString(36).slice(2, 9),
      name: '本地命令', action: 'local_command', config: { command },
      condition: 'success', parallel_group: '', timeout_secs: 600, retry_count: 0,
      extract: { var: '', path: '' }, rollback: '' }]
    out.push(s)
  }
  return out
}
