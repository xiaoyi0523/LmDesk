// 定时任务元数据：执行类型全集与动态表单字段、触发器、状态口径、
// crontab 互转、变更 diff。文案为中文源串，渲染时走 $t（en 包在 part-11）。
import { normalizeSchedule, scheduleSummary } from '../../api/schedule.js'

const f = (k, label, type = 'text', extra = {}) => ({ k, label, type, ...extra })
const sel = (k, label, options) => f(k, label, 'select', { options })
const cmdFields = [f('command', '命令', 'area', { mono: true, ph: '如：systemctl status app' }),
  f('workdir', '工作目录'), f('env', '环境变量', 'area', { ph: '每行 KEY=VALUE' })]

// 执行类型全集（30 类）：group 分组、danger 危险动作默认标红
export const ACTION_TYPES = [
  { v: 'local_command', label: '本地命令', icon: 'mdi-console', group: '命令', fields: cmdFields },
  { v: 'ssh_command', label: 'SSH 远程命令', icon: 'mdi-server-network', group: '命令',
    fields: [...cmdFields, f('sudo', '使用 sudo', 'check')] },
  { v: 'docker_command', label: 'Docker 容器命令', icon: 'mdi-docker', group: '命令',
    fields: [f('container', '容器名/标签匹配'), ...cmdFields] },
  { v: 'terminal_script', label: '交互式终端脚本', icon: 'mdi-console-line', group: '命令',
    fields: [f('script', '脚本（逐行发送）', 'area', { mono: true }), f('prompt', '等待提示符')] },
  { v: 'sql', label: '执行 SQL', icon: 'mdi-database', group: '数据库', danger: true,
    fields: [f('database', '数据库'), f('sql', 'SQL 语句', 'area', { mono: true }),
      f('transaction', '事务执行', 'check'), f('max_rows', '结果行数上限', 'num')] },
  { v: 'backup_db', label: '备份库/表', icon: 'mdi-backup-restore', group: '数据库',
    fields: [f('database', '数据库'), f('tables', '表（逗号分隔，空为全库）'),
      sel('mode', '备份方式', [{ v: 'full', l: '全量' }, { v: 'incremental', l: '增量' }]),
      f('dest', '备份目录'), f('keep', '保留份数', 'num'), f('compress', '压缩备份', 'check')] },
  { v: 'sync', label: '数据同步', icon: 'mdi-table-sync', group: '数据库',
    fields: [f('source', '源表'), f('target', '目标表'),
      sel('mode', '同步方式', [{ v: 'incremental', l: '增量' }, { v: 'full', l: '全量覆盖' }])] },
  { v: 'cleanup_data', label: '清理旧数据', icon: 'mdi-delete-sweep-outline', group: '数据库', danger: true,
    fields: [f('table', '表'), f('condition', '删除条件', 'area', { mono: true, ph: '如：created_at < NOW() - INTERVAL 90 DAY' }),
      f('batch', '每批行数', 'num'), f('max_rows', '单次删除上限', 'num')] },
  { v: 'slow_query', label: '慢查询采集', icon: 'mdi-turtle', group: '数据库',
    fields: [f('threshold_ms', '慢查询阈值（毫秒）', 'num'), f('top', '采集条数', 'num')] },
  { v: 'transfer', label: '文件上传/下载', icon: 'mdi-swap-horizontal', group: '文件',
    fields: [sel('direction', '方向', [{ v: 'upload', l: '上传' }, { v: 'download', l: '下载' }]),
      f('local_path', '本地路径'), f('remote_path', '远端路径'), f('resume', '断点续传', 'check')] },
  { v: 'compress', label: '压缩文件', icon: 'mdi-folder-zip-outline', group: '文件',
    fields: [f('source', '源路径'), f('dest', '压缩包路径'),
      sel('format', '格式', [{ v: 'zip', l: 'zip' }, { v: 'tar.gz', l: 'tar.gz' }])] },
  { v: 'decompress', label: '解压文件', icon: 'mdi-package-variant-closed', group: '文件',
    fields: [f('source', '压缩包路径'), f('dest', '解压目录')] },
  { v: 'cleanup_files', label: '清理日志/缓存', icon: 'mdi-broom', group: '文件', danger: true,
    fields: [f('path', '目录'), f('keep_days', '保留天数', 'num'),
      f('max_size_mb', '大小上限（MB）', 'num'), f('max_delete', '单次删除上限', 'num'),
      f('pattern', '文件名匹配')] },
  { v: 'disk_analysis', label: '磁盘分析', icon: 'mdi-harddisk', group: '文件',
    fields: [f('path', '扫描路径'), f('threshold', '告警阈值（%）', 'num')] },
  { v: 'disk_cleanup_safe', label: '安全磁盘清理', icon: 'mdi-broom', group: '文件', danger: true,
    fields: [f('safe_only', '只删 safe 级（缓存/日志/临时文件，不碰业务数据）', 'check'),
      f('preauthorized', '预授权（免每次确认）', 'check'),
      f('max_bytes', '单次上限（字节）', 'num'), f('max_items', '单次上限（项数）', 'num'),
      f('feed_result', '结果进智能动态', 'check')] },
  { v: 'health', label: '健康检查', icon: 'mdi-pulse', group: '运维',
    fields: [f('timeout_ms', '超时（毫秒）', 'num')] },
  { v: 'restart_service', label: '服务重启', icon: 'mdi-restart', group: '运维', danger: true,
    fields: [f('service', '服务/容器名'),
      sel('via', '重启方式', [{ v: 'systemd', l: 'systemd' }, { v: 'docker', l: 'Docker 容器' }])] },
  { v: 'cert_check', label: '证书检查', icon: 'mdi-certificate-outline', group: '运维',
    fields: [f('domain', '域名'), f('port', '端口', 'num'), f('warn_days', '提前告警天数', 'num')] },
  { v: 'patrol', label: '一键巡检', icon: 'mdi-stethoscope', group: '运维',
    fields: [sel('scope', '巡检范围', [{ v: 'all', l: '全部连接' }, { v: 'targets', l: '仅所选目标' }])] },
  { v: 'redis_bigkeys', label: 'Redis 大 key 分析', icon: 'mdi-database-search', group: '运维',
    fields: [f('threshold_kb', '大 key 阈值（KB）', 'num'), f('top', '报告条数', 'num')] },
  { v: 'port_probe', label: '端口探活', icon: 'mdi-lan-connect', group: '网络',
    fields: [f('host', '主机'), f('port', '端口', 'num'),
      sel('protocol', '协议', [{ v: 'tcp', l: 'TCP' }, { v: 'udp', l: 'UDP' }]),
      f('timeout_ms', '超时（毫秒）', 'num')] },
  { v: 'url', label: '执行 URL', icon: 'mdi-earth', group: '网络',
    fields: [sel('method', '请求方法', ['GET', 'POST', 'PUT', 'DELETE', 'PATCH'].map(m => ({ v: m, l: m }))),
      f('url', 'URL', 'text', { mono: true, ph: 'https://example.com/health' }),
      f('headers', '请求头', 'area', { ph: '每行 名称: 值' }),
      f('query', 'Query 参数'), f('body', '请求体', 'area', { mono: true }),
      sel('auth', '鉴权方式', [{ v: 'none', l: '无' }, { v: 'bearer', l: 'Bearer' },
        { v: 'basic', l: 'Basic' }, { v: 'header', l: '自定义头' }]),
      f('expect_status', '期望状态码', 'num'), f('expect_text', '响应包含文本'),
      f('json_path', 'JSON 路径断言'), f('allow_private', '允许内网地址', 'check'),
      f('max_redirects', '重定向次数上限', 'num')] },
  { v: 'dns', label: '域名解析检查', icon: 'mdi-connection', group: '网络',
    fields: [f('domain', '域名'),
      sel('record', '记录类型', ['A', 'AAAA', 'CNAME', 'MX', 'TXT'].map(m => ({ v: m, l: m }))),
      f('expect', '期望值（变化告警）')] },
  { v: 'notify', label: '推送通知', icon: 'mdi-bell-alert-outline', group: '通知',
    fields: [f('title', '标题'), f('body', '内容', 'area'),
      sel('level', '等级', [{ v: 'info', l: '普通' }, { v: 'warning', l: '警告' }, { v: 'critical', l: '要紧' }])] },
  { v: 'report', label: '日报/周报', icon: 'mdi-file-chart-outline', group: '通知',
    fields: [sel('kind', '报告类型', [{ v: 'daily', l: '日报' }, { v: 'weekly', l: '周报' },
      { v: 'alerts', l: '告警汇总' }])] },
  { v: 'approval', label: '等待审批', icon: 'mdi-clipboard-check-outline', group: '组合',
    fields: [f('message', '审批说明', 'area'),
      sel('on_timeout', '审批超时', [{ v: 'reject', l: '自动拒绝' }, { v: 'wait', l: '继续等待' },
        { v: 'escalate', l: '升级提醒' }]), f('timeout_hours', '超时（小时）', 'num')] },
  { v: 'condition', label: '条件分支', icon: 'mdi-sitemap-outline', group: '组合',
    fields: [f('expression', '条件表达式', 'text', { mono: true, ph: '如：disk.percent > 90' }),
      f('then_steps', '成立时步骤'), f('else_steps', '不成立时步骤')] },
  { v: 'loop', label: '循环执行', icon: 'mdi-repeat', group: '组合',
    fields: [f('items', '列表变量'), f('max_times', '总次数上限', 'num'),
      f('concurrency', '并发上限', 'num')] },
  { v: 'subtask', label: '调用子任务', icon: 'mdi-layers-outline', group: '组合',
    fields: [f('task_id', '子任务 ID'), f('params', '传入参数', 'area', { ph: '每行 key=value' })] },
  { v: 'js_script', label: 'JavaScript 脚本', icon: 'mdi-language-javascript', group: '脚本',
    fields: [f('code', '脚本代码', 'area', { mono: true })] },
  { v: 'python', label: 'Python 脚本', icon: 'mdi-language-python', group: '脚本',
    fields: [f('code', '脚本代码', 'area', { mono: true }), f('interpreter', '解释器路径')] },
]
export const actionOf = (v) => ACTION_TYPES.find(a => a.v === v) ||
  { v, label: v, icon: 'mdi-play', group: '组合', fields: [] }
export const ACTION_GROUPS = [...new Set(ACTION_TYPES.map(a => a.group))]

export const TRIGGER_TYPES = [
  { v: 'time', label: '时间触发', icon: 'mdi-clock-outline', fields: [] },
  { v: 'file', label: '文件变化', icon: 'mdi-file-eye-outline',
    fields: [f('path', '监听路径'),
      sel('event', '事件', [{ v: 'create', l: '创建' }, { v: 'modify', l: '修改' },
        { v: 'delete', l: '删除' }, { v: 'size', l: '大小超阈值' }]),
      f('threshold_mb', '大小阈值（MB）', 'num'), f('debounce_sec', '防抖合并（秒）', 'num')] },
  { v: 'connection', label: '连接状态', icon: 'mdi-lan-connect',
    fields: [sel('event', '事件', [{ v: 'online', l: '上线' }, { v: 'offline', l: '离线' },
      { v: 'latency', l: '延迟超阈值' }, { v: 'recovered', l: '恢复' }]),
      f('threshold_ms', '延迟阈值（毫秒）', 'num')] },
  { v: 'metric', label: '指标阈值', icon: 'mdi-gauge',
    fields: [sel('metric', '指标', [{ v: 'cpu', l: 'CPU' }, { v: 'mem', l: '内存' },
      { v: 'disk', l: '磁盘' }, { v: 'connections', l: '连接数' }, { v: 'slow', l: '慢查询数' }]),
      f('threshold', '阈值', 'num'), f('duration_sec', '持续时长（秒）', 'num')] },
  { v: 'feed', label: '动态事件', icon: 'mdi-crystal-ball',
    fields: [sel('event', '事件', [{ v: 'disk_full', l: '预测磁盘写满' },
      { v: 'task_failed', l: '任务失败' }, { v: 'cert_expiring', l: '证书将过期' },
      { v: 'bigkey', l: '大 key 新增' }])] },
  { v: 'webhook', label: 'Webhook 触发', icon: 'mdi-link-variant',
    fields: [f('path', '端点路径', 'text', { mono: true, ph: '/hooks/deploy' }),
      f('token', '访问令牌')] },
  { v: 'heartbeat', label: '心跳监控', icon: 'mdi-heart-pulse',
    fields: [f('interval_min', '报到间隔（分钟）', 'num'), f('grace_min', '宽限（分钟）', 'num')] },
  { v: 'manual', label: '手动/快捷键', icon: 'mdi-play-circle-outline', fields: [f('hotkey', '快捷键')] },
]
export const triggerOf = (v) => TRIGGER_TYPES.find(t => t.v === v) || TRIGGER_TYPES[0]

export const KIND_OPTIONS = [
  { v: 'cron', label: 'Cron 表达式' }, { v: 'interval', label: '固定间隔' },
  { v: 'daily', label: '每天' }, { v: 'weekly', label: '每周' }, { v: 'once', label: '一次性' },
]
export const STATUS_META = {
  success: { label: '成功', color: 'var(--success)', icon: 'mdi-check-circle' },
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
  if (!expr) return `# ${s.name}（${scheduleSummary(s)}，无法用 crontab 表达）`
  return `${expr} ${cmd} # ${s.name}${s.enabled ? '' : '（已停用）'}`
}
export const tasksToCrontab = (tasks) =>
  ['# LmDesk 定时任务导出', ...tasks.map(taskToCronLine)].join('\n')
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
      condition: 'success', parallel_group: '', timeout_secs: 0, retry_count: 0,
      extract: { var: '', path: '' }, rollback: '' }]
    out.push(s)
  }
  return out
}
