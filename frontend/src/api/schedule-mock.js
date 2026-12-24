// 自动化浏览器模拟数据与模拟执行（由 schedule.js 拆出；仅供 schedule.js
// 命令封装在非 Tauri 环境回退调用，字段与真命令一致）。
import { clone, msToSec, emptySpec, emptyStep } from './schedule-core.js'
import { normalizeSchedule, toWireSchedule, draftToSchedule, newSchedule,
  computeNext, expandRuns } from './schedule-normalize.js'
import { t as $t } from '../locales/index.js'

// ---------- 浏览器模拟数据（同字段，功能可演示） ----------
const H = 3600000, D = 86400000
function seedTask(id, name, kind, group, steps, extra = {}, specExtra = {}) {
  const s = newSchedule({ id, name, kind, ...extra })
  s.payload.spec.group = group
  s.payload.spec.steps = steps.map(([action, stepName, config]) =>
    ({ ...emptyStep(action), name: stepName, config: config || {} }))
  Object.assign(s.payload.spec, specExtra)
  s.next_run_at = msToSec(computeNext(s))
  return s
}
function seedMock() {
  const now = Date.now()
  const nowSec = msToSec(now) // 任务本体时间字段为秒；历史记录为毫秒
  const tasks = [
    seedTask('mock-1', '订单库每日备份', 'daily', '数据库',
      [['backup_db', '备份订单库', { schema: 'orders', keep: 7 }],
       ['notify', '推送结果', { title: '备份完成', text: '订单库备份完成', level: 'info' }]],
      { hour: 3, minute: 0, last_run_at: nowSec - 5 * 3600, last_status: 'failed' },
      { important: true, targets: [{ type: 'db', asset_id: '', label: '订单库 MySQL', host: '127.0.0.1', port: 3306, container: '' }] }),
    seedTask('mock-2', '接口探活', 'interval', '网络',
      [['url', '探活健康接口', { method: 'GET', url: 'https://example.com/health', expect_status: 200 }]],
      { interval_minutes: 5, anchor_at: nowSec - 180, last_run_at: nowSec - 120, last_status: 'completed' },
      { targets: [{ type: 'url', asset_id: '', label: 'example.com', host: 'example.com', port: 443, container: '' }] }),
    seedTask('mock-3', '每晚清理日志', 'cron', '运维',
      [['cleanup_files', '清理 30 天前日志', { path: '/var/log/app', keep_days: 30, max_delete: 500 }]],
      { last_run_at: nowSec - 9 * 3600, last_status: 'failed' },
      { schedule: { ...emptySpec().schedule, cron: '30 23 * * *' },
        targets: [{ type: 'ssh', asset_id: '', label: '生产服务器', host: '192.168.1.10', port: 22, container: '' }] }),
    seedTask('mock-4', '每周磁盘分析', 'weekly', '运维',
      [['disk_analysis', '扫描根目录', { path: '/', threshold_percent: 85 }]],
      { weekday: 1, hour: 9, minute: 0, last_run_at: nowSec - 3 * 86400, last_status: 'completed' }),
    seedTask('mock-5', '证书到期周检', 'weekly', '网络',
      [['cert_check', '检查网关证书', { host: 'example.com', warn_days: 21 }]],
      { weekday: 5, hour: 10, minute: 0, last_run_at: nowSec - 2 * 86400, last_status: 'completed' }),
    seedTask('mock-6', 'Redis 大 key 日检', 'daily', '数据库',
      [['redis_bigkeys', '扫描大 key', { threshold_kb: 1024, top: 50 }]],
      { hour: 4, minute: 30, last_run_at: nowSec - 4 * 3600, last_status: 'partial' },
      { targets: [{ type: 'redis', asset_id: '', label: '缓存 Redis', host: '127.0.0.1', port: 6379, container: '' }] }),
    seedTask('mock-7', '巡检日报', 'daily', '运维',
      [['patrol', '一键巡检', {}], ['report', '生成日报', { title: '巡检日报' }]],
      { hour: 8, minute: 30, last_run_at: nowSec - 26 * 3600, last_status: 'completed', enabled: false }),
    seedTask('mock-8', '凌晨发布检查', 'once', '运维',
      [['approval', '等待人工确认', { message: '确认发布窗口已开启' }],
       ['ssh_command', '执行发布检查', { command: 'systemctl is-active app' }]],
      { last_status: 'awaiting_approval' },
      { schedule: { ...emptySpec().schedule, run_at: nowSec + 2 * 86400 }, danger_level: 'high' }),
  ]
  tasks[7].next_run_at = nowSec + 2 * 86400
  const runs = []
  let rid = 0
  for (const task of tasks) {
    const n = task.id === 'mock-2' ? 24 : 12
    for (let i = 0; i < n; i++) {
      const started = now - (i + 1) * (task.id === 'mock-2' ? 5 * 60000 : 7 * H) - (i * 137 % 50) * 60000
      // mock-1 最近一次必失败：首页备份失败卡按它拉运行记录出四按钮
      const failed = (task.id === 'mock-1' && i === 0)
        || (i * 7 + task.id.charCodeAt(5)) % 6 === 0
      const diskFull = task.id === 'mock-1' && i === 0
      const failErr = diskFull ? $t('磁盘空间不足') : 'connect timeout after 10s'
      const dur = 800 + ((i * 1237 + task.id.charCodeAt(5) * 311) % 9000)
      runs.push({
        id: `run-${++rid}`, task_id: task.id, task_name: task.name,
        trigger: i % 5 === 4 ? 'manual' : 'schedule',
        status: failed ? 'failed' : (i % 9 === 8 ? 'partial' : 'completed'),
        started_at: started, finished_at: started + dur, duration_ms: dur,
        summary: failed ? (diskFull ? $t('模拟：磁盘空间不足')
          : $t('模拟：目标连接超时')) : $t('模拟：执行完成'),
        error: failed ? failErr : '',
        steps: task.payload.spec.steps.map(st => ({
          id: st.id, name: st.name || st.action, action: st.action,
          status: failed ? 'failed' : 'completed', duration_ms: Math.round(dur / 2),
          target_label: task.payload.spec.targets[0]?.label || '',
          output: failed ? '' : $t('模拟输出：ok'), error: failed ? failErr : '',
        })),
      })
    }
  }
  runs.push({
    id: `run-${rid + 1}`, task_id: 'mock-8', task_name: tasks[7].name, trigger: 'manual',
    status: 'awaiting_approval', started_at: now - 12 * 60000, finished_at: null,
    duration_ms: null, summary: $t('模拟：等待审批'), error: '',
    steps: [{ id: 's-approval', name: '等待人工确认', action: 'approval',
      status: 'awaiting_approval', duration_ms: null, target_label: $t('本机'),
      output: '', error: '' }],
  })
  const tpl = (id, name, desc, kind, action, cfg, extra = {}) => {
    const s = seedTask(id, name, kind, '', [[action, name, cfg]], extra)
    s.id = ''
    return { id, name, desc, builtin: true, schedule: s }
  }
  const templates = [
    tpl('tpl-backup', '每日备份数据库', '每天 03:00 备份并保留 7 份', 'daily', 'backup_db', { keep: 7 }, { hour: 3 }),
    tpl('tpl-disk', '每周磁盘分析', '每周一 09:00 扫描磁盘占用', 'weekly', 'disk_analysis', { path: '/', threshold_percent: 85 }, { weekday: 1, hour: 9 }),
    tpl('tpl-health', '每小时健康检查', '每小时探活目标连接', 'interval', 'health', {}, { interval_minutes: 60 }),
    tpl('tpl-clean', '每晚清理日志', '每晚清理 30 天前日志', 'cron', 'cleanup_files', { path: '/var/log', keep_days: 30 }),
    tpl('tpl-cert', '证书到期周检', '每周检查 TLS 证书剩余天数', 'weekly', 'cert_check', { warn_days: 21 }, { weekday: 5, hour: 10 }),
    tpl('tpl-redis', 'Redis 大 key 日检', '每天扫描 Redis 大 key', 'daily', 'redis_bigkeys', { threshold_kb: 1024 }, { hour: 4, minute: 30 }),
    tpl('tpl-url', '接口探活', '每 5 分钟请求健康接口并断言状态码', 'interval', 'url', { method: 'GET', expect_status: 200 }, { interval_minutes: 5 }),
    tpl('tpl-patrol', '巡检日报', '每天巡检并生成日报卡片', 'daily', 'patrol', {}, { hour: 8, minute: 30 }),
  ]
  // 用户例子：每晚磁盘清理（SSH）——每天 23:30、目标选 SSH 服务器、
  // 流水线 disk_analysis → disk_cleanup_safe，创建时只填目标与上限。
  const diskCleanup = seedTask('tpl-disk-cleanup-ssh', '每晚磁盘清理（SSH）', 'daily', '运维',
    [['disk_analysis', '分析磁盘占用', { path: '/', threshold_percent: 85 }],
     ['disk_cleanup_safe', '安全磁盘清理',
       { preauthorized: false, max_bytes: 5368709120, max_items: 1000 }]],
    { hour: 23, minute: 30 },
    { targets: [{ type: 'ssh', asset_id: '', label: 'SSH 服务器', host: '', port: 22, container: '' }] })
  diskCleanup.id = ''
  templates.unshift({ id: 'tpl-disk-cleanup-ssh', name: '每晚磁盘清理（SSH）',
    desc: '每天 23:30 在 SSH 服务器上先分析磁盘再安全清理，创建时只填目标与上限',
    builtin: true, schedule: diskCleanup })
  const combo = (id, name, desc, kind, steps, extra = {}, specExtra = {}) => {
    const s = seedTask(id, name, kind, '运维', steps, extra, specExtra); s.id = ''
    templates.push({ id, name, desc, builtin: true, schedule: s })
  }
  combo('tpl-backup-upload', '备份校验并上传', '备份后校验并上传到服务器', 'daily',
    [['backup_db', '备份库', { keep: 7 }],
     ['local_command', '校验备份文件', { command: 'ls -lh ~/lmdesk-backups | tail -5' }],
     ['transfer', '上传备份', { direction: 'upload', local_path: '~/lmdesk-backups', remote_path: '/data/backup' }]],
    { hour: 3, minute: 30 })
  combo('tpl-disk-forecast', '磁盘预测清理', '预测写满前安全清理', 'daily',
    [['disk_analysis', '磁盘分析', { path: '/', threshold_percent: 85 }],
     ['disk_cleanup_safe', '安全清理', { preauthorized: false, max_bytes: 5368709120, max_items: 1000 }]],
    { hour: 22 }, { targets: [{ type: 'ssh', asset_id: '', label: 'SSH 服务器', host: '', port: 22, container: '' }] })
  combo('tpl-slow-daily', '慢查询日报', '每天汇总慢查询生成日报', 'daily',
    [['slow_query', '慢查询采集', { limit: 50 }], ['report', '生成日报', { title: '慢查询日报' }]], { hour: 9 })
  combo('tpl-cert-remind', '证书到期提醒', '证书将过期提前提醒', 'weekly',
    [['cert_check', '证书检查', { warn_days: 21 }],
     ['notify', '推送提醒', { title: '证书到期提醒', channels: ['feed', 'system'] }]],
    { weekday: 1, hour: 9 })
  combo('tpl-container-rollback', '容器异常回滚', '容器不健康时回滚上一版本', 'interval',
    [['health', '健康检查', {}],
     ['docker_command', '回滚到上一镜像', { command: 'echo 请填写回滚命令' }]],
    { interval_minutes: 10 })
  const versions = {}
  for (const task of tasks) {
    versions[task.id] = [1, 2].map(v => ({
      version: v, at: now - v * D, note: v === 1 ? $t('模拟：创建任务') : $t('模拟：调整调度'),
      schedule: clone(task),
    }))
  }
  return {
    tasks, runs, templates, versions,
    trash: [seedTask('mock-trash-1', '旧版周报推送', 'weekly', '运维',
      [['report', '生成周报', { title: '周报' }]], { weekday: 1, hour: 9 })],
    globalVars: [
      { key: 'backup_dir', value: '/data/backup', secret: false },
      { key: 'notify_token', value: '', secret: true },
    ],
    seq: 100,
  }
}
export const mock = seedMock()
export const mockList = () => clone(mock.tasks.map(t =>
  ({ ...t, next_run_at: t.enabled ? msToSec(computeNext(t)) : 0 })))
export function mockUpsert(schedule) {
  // 浏览器模拟也走一遍 wire 往返，避免 mock 能存、桌面存不了（S01）
  const s = normalizeSchedule(toWireSchedule(schedule))
  if (!s.id) s.id = 'mock-' + (++mock.seq)
  s.next_run_at = s.enabled ? msToSec(computeNext(s)) : 0
  const i = mock.tasks.findIndex(t => t.id === s.id)
  if (i >= 0) mock.tasks[i] = s; else mock.tasks.push(s)
  const vers = mock.versions[s.id] || (mock.versions[s.id] = [])
  vers.push({ version: vers.length + 1, at: Date.now(), note: $t('模拟：保存'), schedule: clone(s) })
  return clone(s)
}
export function mockDelete(id) {
  const i = mock.tasks.findIndex(t => t.id === id)
  if (i >= 0) mock.trash.unshift(mock.tasks.splice(i, 1)[0])
  return true
}
function mockMakeRun(task, trigger = 'manual') {
  const now = Date.now()
  const needsApproval = task.payload.spec.steps.some(st => st.action === 'approval')
  const run = {
    id: 'run-' + (++mock.seq), task_id: task.id, task_name: task.name, trigger,
    status: needsApproval ? 'awaiting_approval' : 'completed',
    started_at: now, finished_at: needsApproval ? null : now + 1200,
    duration_ms: needsApproval ? null : 1200,
    summary: needsApproval ? $t('模拟：等待审批') : $t('模拟：执行完成'), error: '',
    steps: task.payload.spec.steps.map(st => ({
      id: st.id, name: st.name || st.action, action: st.action,
      status: st.action === 'approval' ? 'awaiting_approval' : 'completed',
      duration_ms: 600, target_label: task.payload.spec.targets[0]?.label || '',
      output: $t('模拟输出：ok'), error: '',
    })),
  }
  mock.runs.unshift(run)
  task.last_run_at = msToSec(now)
  task.last_status = run.status
  return clone(run)
}
export function mockRunNow(id) {
  const task = mock.tasks.find(t => t.id === id)
  if (!task) throw new Error($t('任务不存在'))
  return mockMakeRun(task)
}
export function mockDryRun(schedule) {
  const s = normalizeSchedule(schedule)
  const dangerActions = ['cleanup_files', 'cleanup_data', 'restart_service', 'sql']
  return {
    ok: true,
    targets: s.payload.spec.targets.map(t => t.label || t.host || t.type),
    steps: s.payload.spec.steps.map(st => ({
      name: st.name || st.action, action: st.action,
      preview: $t('模拟：将执行 {0}', [st.config.command || st.config.sql || st.config.url || st.action]),
      danger: dangerActions.includes(st.action) || s.payload.spec.danger_level === 'high',
    })),
    warnings: s.payload.spec.targets.length ? [] : [$t('未选择目标')],
  }
}
export const mockRuns = (taskId, limit) => clone(mock.runs
  .filter(r => !taskId || r.task_id === taskId)
  .sort((a, b) => b.started_at - a.started_at).slice(0, limit || 50))
export function mockCalendar(from, to) {
  const out = []
  for (const task of mock.tasks) {
    for (const at of expandRuns(task, from, to)) {
      out.push({ task_id: task.id, name: task.name, at, kind: task.kind,
        enabled: task.enabled, important: !!task.payload.spec.important,
        group: task.payload.spec.group || '' })
    }
  }
  return out.sort((a, b) => a.at - b.at)
}
export function mockTemplateSave(taskId, name) {
  const task = mock.tasks.find(t => t.id === taskId)
  if (!task) throw new Error($t('任务不存在'))
  const tpl = { id: 'tpl-' + (++mock.seq), name: name || task.name,
    desc: $t('模拟：用户模板'), builtin: false, schedule: clone({ ...task, id: '' }) }
  mock.templates.unshift(tpl)
  return clone(tpl)
}
export const mockExport = (ids) => JSON.stringify({
  app: 'LmDesk', kind: 'schedule-tasks', version: 1,
  tasks: mock.tasks.filter(t => !ids?.length || ids.includes(t.id))
    .map(t => toWireSchedule(t)),
}, null, 2)
export function mockImport(json) {
  const data = JSON.parse(json)
  const list = Array.isArray(data) ? data : (data.tasks || [])
  let imported = 0
  // 与后端 schedule_import 同口径：停用草稿、递归剥预授权（R02）
  for (const item of list) { mockUpsert(draftToSchedule(item)); imported++ }
  return { imported }
}
export function mockRollback(id, version) {
  const v = (mock.versions[id] || []).find(x => x.version === version)
  if (!v) throw new Error($t('版本不存在'))
  return mockUpsert(clone(v.schedule))
}
export function mockTrashRestore(id) {
  const i = mock.trash.findIndex(t => t.id === id)
  if (i < 0) throw new Error($t('回收站中不存在该任务'))
  const task = mock.trash.splice(i, 1)[0]
  mock.tasks.push(task)
  return clone(task)
}
export function mockApprove(runId, approved) {
  const run = mock.runs.find(r => r.id === runId)
  if (!run) throw new Error($t('运行记录不存在'))
  run.status = approved ? 'completed' : 'cancelled'
  run.finished_at = Date.now()
  run.duration_ms = run.finished_at - run.started_at
  run.summary = approved ? $t('模拟：审批通过并执行完成') : $t('模拟：审批已拒绝')
  for (const st of run.steps) if (st.status === 'awaiting_approval') st.status = approved ? 'completed' : 'cancelled'
  const task = mock.tasks.find(t => t.id === run.task_id)
  if (task) task.last_status = run.status
  return clone(run)
}
export function mockRetryFailed(runId) {
  const run = mock.runs.find(r => r.id === runId)
  const task = run && mock.tasks.find(t => t.id === run.task_id)
  if (!run || !task) throw new Error($t('运行记录不存在'))
  const steps = run.run_detail?.steps || []
  const hasFailed = steps.some(st => (st.targets || [])
    .some(t => ['failed', 'timeout'].includes(t.status)))
  if (!hasFailed)
    throw new Error($t('这次运行没有可识别的失败目标，已拒绝整任务重跑'))
  return mockMakeRun(task, 'retry')
}
export function mockReplay(runId) {
  const run = mock.runs.find(r => r.id === runId)
  const task = run && mock.tasks.find(t => t.id === run.task_id)
  if (!task) throw new Error($t('原任务不存在，无法回放'))
  return mockMakeRun(task, 'replay')
}
export function mockHealth() {
  const tasks = mock.tasks.map(task => {
    const rs = mock.runs.filter(r => r.task_id === task.id && r.status !== 'awaiting_approval')
    const ok = rs.filter(r => r.status === 'completed').length
    const rate = rs.length ? ok / rs.length : 1
    const avg = rs.length ? rs.reduce((a, r) => a + (r.duration_ms || 0), 0) / rs.length : 0
    return { id: task.id, name: task.name, enabled: task.enabled,
      score: Math.round(rate * 100), success_rate: rate, avg_ms: Math.round(avg),
      runs: rs.length, last_status: task.last_status || '',
      last_error: rs.find(r => r.error)?.error || '',
      trend: rs.slice(0, 14).reverse().map(r => r.duration_ms || 0) }
  })
  const heatmap = []
  for (let day = 0; day < 7; day++) for (let hour = 0; hour < 24; hour++) {
    const count = mock.tasks.filter(t => t.enabled).reduce((acc, t) => {
      const base = new Date(); base.setDate(base.getDate() + day); base.setHours(hour, 0, 0, 0)
      return acc + expandRuns(t, base.getTime(), base.getTime() + H - 1, 20).length
    }, 0)
    if (count) heatmap.push({ day, hour, count })
  }
  const clusters = [
    { kind: 'timeout', label: $t('连接超时'), count: mock.runs.filter(r => r.error.includes('timeout')).length },
    { kind: 'partial', label: $t('部分目标失败'), count: mock.runs.filter(r => r.status === 'partial').length },
    { kind: 'approval', label: $t('等待审批'), count: mock.runs.filter(r => r.status === 'awaiting_approval').length },
  ].filter(c => c.count > 0)
  const score = tasks.length ? Math.round(tasks.reduce((a, t) => a + t.score, 0) / tasks.length) : 100
  return { score, tasks, heatmap, clusters }
}
