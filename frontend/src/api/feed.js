// 智能动态首页 API：桌面走后端统计学习引擎（feed_generate），
// 浏览器预览用标注模拟的示例动态（同一字段口径，方便看 UI 与动画）。
import { inTauriEnv, invoke } from './invoke.js'
import { t as $t } from '../locales/index.js'
import { getAppSetting, settingBool } from './app-settings.js'

function parseMin(v, fallback) {
  const m = String(v || '').match(/^(\d{1,2}):(\d{2})$/)
  return m ? Math.min(23, +m[1]) * 60 + Math.min(59, +m[2]) : fallback
}
/** 安静时段设置下发后端（作息学习在后端按活动时间戳算） */
export function quietConfig() {
  return {
    enabled: settingBool('general/基本/安静时段'),
    start_min: parseMin(getAppSetting('general/基本/安静开始'), 23 * 60),
    end_min: parseMin(getAppSetting('general/基本/安静结束'), 7 * 60),
    learn: settingBool('general/基本/作息学习'),
  }
}
function quietActiveNow(q) {
  if (!q.enabled) return false
  const d = new Date()
  const min = d.getHours() * 60 + d.getMinutes()
  return q.start_min <= q.end_min
    ? min >= q.start_min && min < q.end_min
    : min >= q.start_min || min < q.end_min
}

// 后端动态图标（Rust 下发，前端字体子集需收录）
export const FEED_ICONS = ['mdi-crystal-ball','mdi-harddisk-plus','mdi-table-arrow-up','mdi-database-alert-outline','mdi-clipboard-alert-outline','mdi-chart-scatter-plot','mdi-lan-connect','mdi-timer-outline','mdi-console','mdi-folder-outline']

export async function feedGenerate() {
  if (inTauriEnv()) return invoke('feed_generate', { quiet: quietConfig() })
  await new Promise(r => setTimeout(r, 350))
  return mockFeed()
}

export async function feedFeedback(item, action) {
  if (inTauriEnv()) return invoke('feed_feedback', { id: item.id, kind: item.kind, action })
  return null
}

function mockFeed() {
  const now = Date.now()
  const wave = (base, amp, n = 24) =>
    Array.from({ length: n }, (_, i) => Math.round(base + Math.sin(i / 3.2) * amp + i * amp / n))
  const items = [
    { id: 'predict:disk-full:/', kind: 'predict', level: 'warning', icon: 'mdi-harddisk-plus',
      title: $t('磁盘 / 预计约 16 天后写满'), body: $t('现在已用 84%，按最近涨势外推'),
      evidence: $t('依据：15 个采样点跨 14 天，每天约 +1.00%，拟合 R²=0.99'),
      prediction: $t('预测：约 16 天后达到 100%（置信度 82%）'), confidence: 0.82, accuracy: $t('历史准确率 88%（已验证 6 次，误差已修正置信度与增速）'),
      score: 84, created_at_ms: now - 30 * 60000, asset_id: '', asset_name: '',
      metric_label: $t('预计写满'), metric_value: $t('16天后'), spark: wave(70, 7),
      action: { kind: 'monitor', target: 'local', tab: 'disk', label: $t('看磁盘分析') },
      quick: { kind: 'disk-scan', label: $t('一键扫描磁盘'), danger: false, payload: 'local' } },
    { id: 'predict:latency:demo', kind: 'predict', level: 'warning', icon: 'mdi-speedometer-slow',
      title: $t('「订单库」延迟预计约 23 天后破 1 秒'), body: $t('现在约 540ms，持续变慢'),
      evidence: $t('依据：42 个采样点跨 21 天，每天约 +20ms，R²=0.87'),
      prediction: $t('预测：约 23 天后延迟达到 1000ms（置信度 76%）'), confidence: 0.76, accuracy: $t('历史准确率 81%（已验证 4 次，误差已修正置信度与增速）'),
      score: 66, created_at_ms: now - 50 * 60000, asset_id: '', asset_name: $t('订单库'),
      metric_label: $t('预计破1秒'), metric_value: $t('23天后'), spark: wave(300, 120),
      action: { kind: 'list', target: '', tab: '', label: $t('打开连接') },
      quick: { kind: 'recheck', label: $t('一键重新检测'), danger: false, payload: '' } },
    { id: 'slow-fp:demo', kind: 'slow', level: 'warning', icon: 'mdi-turtle',
      title: $t('同一类查询在「订单库」反复慢'), body: $t('SELECT 38 次里 9 次超过 3 秒，平均 4.2 秒'),
      evidence: $t('依据：SQL 指纹 a1b2c3d4… 涉及表 orders（不存原文）'),
      prediction: $t('预测：按这增速，约 21 天后平均耗时翻倍（置信度 65%）'), confidence: 0.65,
      score: 72, created_at_ms: now - 70 * 60000, asset_id: '', asset_name: $t('订单库'),
      metric_label: $t('平均耗时'), metric_value: '4.2s', spark: wave(2000, 1500),
      action: { kind: 'list', target: '', tab: '', label: $t('打开连接') } },
    // asset_id 对齐 mock/data.js 订单库 MySQL = 1，离线卡排查四按钮
    // （查看隧道/终端排查/问 AI/编辑连接）与一键重新检测才真渲染
    { id: 'offline:demo', kind: 'offline', level: 'critical', icon: 'mdi-lan-disconnect',
      title: $t('「生产库」连不上了'), body: $t('连接超时，上次成功 2 小时前'),
      score: 98, created_at_ms: now - 12 * 60000, asset_id: '1', asset_name: $t('生产库'),
      metric_label: $t('状态'), metric_value: $t('离线'), spark: [],
      action: { kind: 'conn', target: '1', tab: '', label: $t('打开连接') },
      quick: { kind: 'recheck', label: $t('一键重新检测'), danger: false, payload: '1' } },
    { id: 'disk:/', kind: 'disk', level: 'warning', icon: 'mdi-harddisk',
      title: $t('磁盘 / 已用 86%'), body: $t('剩余 18.2 GB，建议看磁盘分析找出大头'),
      score: 78, created_at_ms: now - 40 * 60000, asset_id: '', asset_name: '',
      metric_label: $t('磁盘已用'), metric_value: '86%', spark: wave(78, 3),
      action: { kind: 'monitor', target: 'local', tab: 'disk', label: $t('看磁盘分析') } },
    { id: 'slow:week', kind: 'slow', level: 'warning', icon: 'mdi-turtle',
      title: $t('近 7 天有 6 条慢查询'), body: $t('最慢一条在「订单库」跑了 8.4 秒'),
      score: 68, created_at_ms: now - 3 * 3600000, asset_id: '', asset_name: $t('订单库'),
      metric_label: $t('最慢'), metric_value: '8.4s', spark: wave(900, 700),
      action: { kind: 'hub', target: 'diag', tab: '', label: $t('看诊断') } },
    { id: 'cpu:anomaly', kind: 'cpu', level: 'warning', icon: 'mdi-chart-line-variant',
      title: $t('本机 CPU 比这个时段平时高'), body: $t('现在 82%，这个时段平时约 35%（偏离 3.1 个标准差）'),
      score: 66, created_at_ms: now - 20 * 60000, asset_id: '', asset_name: '',
      metric_label: $t('现在'), metric_value: '82%', spark: wave(35, 22),
      action: { kind: 'monitor', target: 'local', tab: 'processes', label: $t('看进程') } },
    // quick.payload 对齐 schedule.js mock 任务 mock-1（订单库每日备份，
    // 最近一次运行失败），失败卡四按钮按真运行记录渲染
    { id: 'backup:demo', kind: 'backup', level: 'warning', icon: 'mdi-backup-restore',
      title: $t('备份「订单库每日备份」失败了'), body: $t('磁盘空间不足'),
      score: 88, created_at_ms: now - 5 * 3600000, asset_id: '1', asset_name: $t('订单库'),
      metric_label: $t('状态'), metric_value: $t('失败'), spark: [],
      action: { kind: 'hub', target: 'tasks', tab: '', label: $t('看任务') },
      quick: { kind: 'retry-task', label: $t('一键重试'), danger: true, payload: 'mock-1' } },
    { id: 'cert:demo', kind: 'cert', level: 'info', icon: 'mdi-certificate-outline',
      title: $t('「网关」证书 21 天后到期'), body: $t('到期后连接会直接失败，提前续期'),
      score: 40, created_at_ms: now - 86400000, asset_id: '', asset_name: $t('网关'),
      metric_label: $t('剩余'), metric_value: $t('21天'), spark: [],
      action: { kind: 'list', target: '', tab: '', label: $t('打开连接') } },
    { id: 'growth:queries', kind: 'growth', level: 'info', icon: 'mdi-trending-up',
      title: $t('这周查询量涨了很多'), body: $t('近 7 天 412 条，前一周 198 条'),
      score: 35, created_at_ms: now - 2 * 86400000, asset_id: '', asset_name: '',
      metric_label: $t('查询'), metric_value: $t('412条'), spark: wave(20, 14),
      action: { kind: 'list', target: '', tab: '', label: $t('看连接') } },
    { id: 'memory:local', kind: 'memory', level: 'warning', icon: 'mdi-memory',
      title: $t('本机内存已用 87%'), body: $t('内存接近上限，打开资源监控看哪个进程占得多'),
      score: 74, created_at_ms: now - 15 * 60000, asset_id: '', asset_name: '',
      metric_label: $t('内存'), metric_value: '87%', spark: wave(72, 9),
      action: { kind: 'monitor', target: 'local', tab: 'processes', label: $t('看进程') } },
    { id: 'task-done:demo', kind: 'task', level: 'info', icon: 'mdi-check-circle-outline',
      title: $t('「订单库每日备份」已完成'), body: $t('2 小时前完成'),
      score: 30, created_at_ms: now - 2 * 3600000, asset_id: '1', asset_name: $t('订单库'),
      metric_label: $t('状态'), metric_value: $t('完成'), spark: [],
      action: { kind: 'hub', target: 'tasks', tab: '', label: $t('看任务') } },
    { id: 'habit:demo', kind: 'habit', level: 'habit', icon: 'mdi-star-outline',
      title: $t('常去「订单库」'), body: $t('上次连接 1 小时前 · MySQL 连接'),
      score: 22, created_at_ms: now - 3600000, asset_id: '', asset_name: $t('订单库'),
      metric_label: $t('习惯'), metric_value: $t('第1常去'), spark: [],
      action: { kind: 'list', target: '', tab: '', label: $t('打开') } },
  ]
  const rank = { critical: 4, warning: 3, info: 2, habit: 1 }
  items.sort((a, b) => rank[b.level] - rank[a.level] || b.score - a.score)
  // 安静时段模拟：只推要紧，其余暂缓计数（与后端同口径）
  const q = quietConfig()
  const quiet = quietActiveNow(q)
  const shown = quiet ? items.filter(i => i.level === 'critical') : items
  const held = items.length - shown.length
  const fmt = m => String(Math.floor(m / 60)).padStart(2, '0') + ':' + String(m % 60).padStart(2, '0')
  return {
    items: shown,
    summary: {
      critical: 1, warning: 4, info: 2, habit: 1,
      online: 9, offline: 1, total_assets: 12, learned_metrics: 14,
      headline: quiet && held
        ? $t('安静时段 {0}–{1}，已暂缓 {2} 条不重要动态', [fmt(q.start_min), fmt(q.end_min), held])
        : $t('有 1 件要紧的事，先看最上面'),
      quiet_active: quiet, held_count: held,
      quiet_text: $t('安静时段 {0}–{1}', [fmt(q.start_min), fmt(q.end_min)]),
      accuracy_text: $t('预测历史准确率 86%（已回头验证 12 次）'),
    },
    generated_at_ms: now,
    simulated: true,
  }
}
