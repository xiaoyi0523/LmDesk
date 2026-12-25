// 无人值守 Worker 浏览器预览模拟数据：形状与 worker_* 命令对应，
// 仅非 Tauri 环境使用，界面标注「浏览器模拟」，不真安装/不真执行。
import { t as $t } from '../locales/index.js'

const H = 3600e3
let installed = true
const tasks = [
  { task_id: 'task-backup-orders', name: $t('订单库每日备份（模拟）'),
    source: 'schedule', grant_state: 'active',
    published: { version: 3, drifted: false }, secretless: false,
    credential_actions: ['backup_db'], actions: ['backup_db', 'notify'],
    dangerous_actions: [], needs_dangerous_confirm: false,
    asset_ids: [1],
    credential_manifest: [{ type: 'asset_credential', asset_id: 1, name: $t('订单库 MySQL') }],
    grant: { expires_at_ms: Date.now() + 62 * 24 * H } },
  { task_id: 'task-disk-clean', name: $t('日志清理（模拟）'),
    source: 'schedule', grant_state: 'none',
    published: { version: 1, drifted: true }, secretless: true,
    credential_actions: [], actions: ['cleanup_files'],
    dangerous_actions: ['cleanup_files'], needs_dangerous_confirm: true,
    asset_ids: [], credential_manifest: [], grant: null },
  { task_id: 'task-patrol', name: $t('生产巡检（模拟）'),
    source: 'schedule', grant_state: 'expired',
    published: { version: 2, drifted: false }, secretless: false,
    credential_actions: ['patrol'], actions: ['patrol', 'notify'],
    dangerous_actions: [], needs_dangerous_confirm: false,
    asset_ids: [1, 4],
    credential_manifest: [{ type: 'task_secrets', count: 1 }],
    grant: { expires_at_ms: Date.now() - 2 * 24 * H } },
]

export function mockWorkerStatus() {
  const t = Date.now()
  return {
    online: installed, heartbeat_at_ms: installed ? t - 42000 : 0,
    heartbeat_age_ms: 42000,
    learn_status: { state: '后台学习中', samples: 128, feed: { items: 11 },
      new_cards: 2, verified_predictions: 12 },
    learn_at_ms: t - 9 * 60e3,
    active_grant_count: tasks.filter((x) => x.grant_state === 'active').length,
    grant_count: tasks.filter((x) => x.grant).length,
    published_count: 6, revoked_count: 1, outbox_pending: 2,
    worker_dir: '~/Library/Application Support/LmDesk/worker（模拟）',
    task_source: 'schedule',
    install: { installed, install_verified: installed,
      unit_path: '~/Library/LaunchAgents/app.lmdesk.worker.plist（模拟）',
      program: '/Applications/LmDesk.app/Contents/MacOS/lm-worker（模拟）',
      program_error: '', last_error: '' },
    tasks,
    outbox: [
      { id: 'out-1', level: 'warning', title: $t('备份任务失败（模拟通知）'),
        task_id: 'task-backup-orders', created_at_ms: t - 5 * H,
        delivered: false, body: $t('磁盘空间不足，备份未完成（模拟）'), note: '' },
      { id: 'out-2', level: 'info', title: $t('巡检完成（模拟通知）'),
        task_id: 'task-patrol', created_at_ms: t - 2 * H,
        delivered: true, body: $t('3 个连接全部正常（模拟）'), note: '' },
    ],
  }
}

export function mockWorkerResults() {
  const t = Date.now()
  const results = [
    { task_id: 'task-backup-orders', task_name: $t('订单库每日备份（模拟）'),
      version: 3, status: 'partial', finished_at_ms: t - 5 * H,
      reason: $t('需凭证动作暂不执行，已跳过备份步（模拟）'),
      recap: { ok: 1, changed: 0, failed: 0, skipped: 1, unknown: 0, unauthorized: 0 },
      steps: [
        { action: 'backup_db', status: 'skipped', message: $t('B 档凭证动作暂不执行（模拟）') },
        { action: 'notify', status: 'ok', message: $t('通知已入 outbox（模拟）') },
      ] },
    { task_id: 'task-patrol', task_name: $t('生产巡检（模拟）'),
      version: 2, status: 'ok', finished_at_ms: t - 2 * H, reason: '',
      recap: { ok: 2, changed: 0, failed: 0, skipped: 0, unknown: 0, unauthorized: 0 },
      steps: [
        { action: 'patrol', status: 'ok', message: $t('3 个连接正常（模拟）') },
        { action: 'notify', status: 'ok', message: $t('已发送（模拟）') },
      ] },
    { task_id: 'task-disk-clean', task_name: $t('日志清理（模拟）'),
      version: 1, status: 'unauthorized', finished_at_ms: t - 26 * H,
      reason: $t('未授权，Worker 未执行（模拟）'),
      recap: { ok: 0, changed: 0, failed: 0, skipped: 0, unknown: 0, unauthorized: 1 },
      steps: [] },
  ]
  return { total: results.length,
    recap: { ok: 3, changed: 1, failed: 0, skipped: 1, unknown: 0, unauthorized: 1 },
    results }
}

export async function mockWorkerCall(cmd, args = {}) {
  await new Promise((r) => setTimeout(r, 200))
  const task = tasks.find((x) => x.task_id === args.taskId)
  switch (cmd) {
    case 'worker_status': return mockWorkerStatus()
    case 'worker_results': return mockWorkerResults()
    case 'worker_install': installed = true; return { ok: true, mock: true }
    case 'worker_uninstall': installed = false; return { ok: true, mock: true }
    case 'worker_publish': {
      if (!task) return null
      const unchanged = task.published && !task.published.drifted
      task.published = { version: (task.published?.version || 0) + (unchanged ? 0 : 1),
        drifted: false }
      return { version: task.published.version, unchanged, mock: true }
    }
    case 'worker_authorize': {
      if (!task) return null
      task.grant_state = 'active'
      task.grant = { expires_at_ms: Date.now() + (args.expiresDays || 90) * 24 * H }
      return { expires_at_ms: task.grant.expires_at_ms, mock: true }
    }
    case 'worker_revoke': {
      if (!task) return null
      task.grant_state = 'revoked'; task.grant = null
      return { ok: true, mock: true }
    }
    case 'worker_check':
      return { drifted: !!task?.published?.drifted,
        published_version: task?.published?.version || 0,
        current_hash: 'mockhash1234567890',
        note: $t('浏览器模拟差异预览，未真正比对配置'),
        warnings: [], field_diffs: task?.published?.drifted
          ? [{ kind: 'changed', path: 'schedule.cron', before: '0 3 * * *',
              after: '0 2 * * *', secret: false }] : [],
        step_diffs: [], actions_delta: { added: [], removed: [] },
        assets_delta: { added: [], removed: [] },
        declarations: (task?.actions || []).map((a, i) => ({
          step_id: `step-${i + 1}`, action: a, check_support: 'declared',
          predicted: 'ok', dangerous: (task.dangerous_actions || []).includes(a),
          note: $t('模拟预演，零副作用') })) }
    case 'worker_remote_plan':
      return { target: { host: args.host || '192.168.1.20',
          port: args.port || 22, username: args.username || 'deploy',
          remote_dir: args.remoteDir || '~/.lmdesk-worker' },
        unit: { mechanism: 'systemd user（模拟）',
          service_content: '[Unit]\nDescription=LmDesk Worker（模拟）\n',
          cron_line: '# 模拟：由 systemd timer 拉起' },
        deploy_note: $t('浏览器模拟计划，未真部署；桌面端经 SSH 上传并安装单元'),
        tasks: tasks.filter((x) => x.published).map((x) => ({
          task_id: x.task_id, published_version: x.published.version,
          authorized: x.grant_state === 'active',
          diff: x.published.drifted ? $t('内容已变更，部署前先重新发布') : $t('与已发布一致') })),
        files: [
          { local: 'lm-worker（模拟）', remote: '~/.lmdesk-worker/lm-worker',
            mode: '0755', note: $t('Worker 程序') },
          { local: 'grants/（模拟）', remote: '~/.lmdesk-worker/grants/',
            mode: '0600', note: $t('授权包，加密保管') },
        ],
        steps: [$t('上传 Worker 程序与授权包（模拟）'),
          $t('写入 systemd user 单元并启用（模拟）'),
          $t('回读心跳验证（模拟）')],
        warnings: [$t('浏览器模拟：未连接目标主机')] }
    default: return null
  }
}
