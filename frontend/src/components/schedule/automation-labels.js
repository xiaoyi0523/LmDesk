// AutomationCenter 页签与展示标签/格式化（由 AutomationCenter.vue 内联拆出；
// 标签为中文源串，模板渲染时走 $t，与原内联一致）。
import { t as $t } from '../../locales/index.js'

export const TABS = [
  { v: 'run', label: '运行中心', icon: 'mdi-play-circle-outline' },
  { v: 'registry', label: '动作注册表', icon: 'mdi-format-list-bulleted' },
  { v: 'dag', label: 'DAG 编排', icon: 'mdi-graph-outline' },
  { v: 'backup', label: '备份恢复', icon: 'mdi-backup-restore' },
  { v: 'alert', label: '监控告警', icon: 'mdi-bell-alert-outline' },
  { v: 'ai', label: '任务起草', icon: 'mdi-robot-outline' },
  { v: 'team', label: '团队复用', icon: 'mdi-account-group-outline' },
  { v: 'worker', label: '后台 Worker', icon: 'mdi-cog-outline' },
]

export const fmt = (sec) => sec ? new Date(sec * 1000).toLocaleString() : '—'
export const effectLabel = (e) => ({ read: '只读', write: '写入', mixed: '视参数', control: '流程控制' }[e] || e)
export const targetLabel = (t) => ({ local: '本机', ssh: 'SSH 主机', docker: 'Docker 容器',
  database: '数据库连接', redis: 'Redis 连接', any: '不绑定目标' }[t] || t)
export const alertStateLabel = (s) => ({ ok: '正常', firing: '告警中', recovered: '已恢复' }[s] || s)

// 动态学习展示辅助
export const pct = (v) => v == null || Number.isNaN(Number(v)) ? '—'
  : `${Math.round(Number(v) * 100)}%`
export const dur = (v) => v == null || Number.isNaN(Number(v)) ? '—'
  : Number(v) >= 60 ? `${(Number(v) / 60).toFixed(1)} min` : `${Math.round(Number(v))} s`
export const trendText = (v) => `${Number(v) > 0 ? '+' : ''}${Number(v).toFixed(1)} s/${$t('天')}`
export const riskLabel = (l) => ({ low: '低风险', medium: '中风险', high: '高风险',
  unknown: '风险未知' }[l] || l || '风险未知')
export const riskClass = (l) => ({ low: 'ok', medium: 'warn', high: 'danger' }[l] || '')
export const failureKindLabel = (k) => ({ failed: '执行失败', partial: '部分失败',
  timeout: '超时', unknown: '结果未知', cancelled: '已取消',
  connection: '连接失败', permission: '权限不足' }[k] || k)

export const backupStatusLabel = (st) => ({ verified: '已校验通过', failed: '校验失败',
  unknown: '未知（缺失或无法校验）' }[st] || st || '未知')
export const checkStateLabel = (st) => ({ ok: '通过', failed: '不通过', warn: '警告',
  unknown: '未知' }[st] || st || '未知')
export const targetStatusLabel = (st) => ({ success: '成功', failed: '失败',
  cancelled: '已取消', running: '运行中', queued: '排队中', paused: '已暂停',
  awaiting_approval: '等待审批', partial: '部分成功', unknown: '结果未知',
  unsampled: '未采样' }[st] || st || '未知')
export const modeLabel = (m) => ({ tray_keepalive: '托盘保活',
  standalone_worker: '独立 Worker' }[m] || m)
export const storeLockLabel = (v) => ({ locked: '已锁定（调度等待解锁）',
  unlocked: '已解锁', unknown: '锁定状态未知' }[v] || '锁定状态未知')
