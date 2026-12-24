// 自动化 API 基础件：时间换算、策略归一、空 spec/step（由 schedule.js 拆出，
// schedule.js 转出口保持 API 不变；clone/numOf/OVERLAP_OF 仅供同目录子模块共用）。
import { inTauriEnv } from './invoke.js'

export const scheduleMock = !inTauriEnv()
export const clone = (v) => JSON.parse(JSON.stringify(v ?? null))
export const tsOf = (v) => (v == null || v === '' ? null
  : typeof v === 'number' ? v : (Date.parse(v) || null))
/** 毫秒 -> Unix 秒（输入框 getTime() 入草稿/wire 用） */
export const msToSec = (ms) => (ms == null || ms === '' || Number.isNaN(Number(ms))
  ? 0 : Math.floor(Number(ms) / 1000))
/** Unix 秒 -> 毫秒（UI 显示用）；0/空返回 null */
export const secToMs = (sec) => (sec == null || sec === '' || !Number(sec)
  ? null : Number(sec) * 1000)
/** 任意时间值归一为 Unix 秒整数：秒原样、毫秒（>1e11）除 1000、
 *  ISO 字符串解析、null/空/非法 -> 0（wire 时间字段非 null） */
export function secOf(v) {
  if (v == null || v === '') return 0
  const n = typeof v === 'number' ? v : (Date.parse(v) || 0)
  if (!Number.isFinite(n) || n <= 0) return 0
  return Math.floor(Math.abs(n) > 1e11 ? n / 1000 : n)
}
export const MISSED_POLICIES = ['skip', 'run_once', 'run_all']
export const CONCURRENCY_POLICIES = ['skip_if_running', 'queue', 'allow_parallel']
const MISSED_ALIAS = { latest: 'run_once', once: 'run_once', all: 'run_all' }
export const normalizeMissed = (v) =>
  (MISSED_POLICIES.includes(v) ? v : (MISSED_ALIAS[v] || 'run_once'))
export const OVERLAP_OF = { skip_if_running: 'skip', queue: 'queue', allow_parallel: 'parallel' }
const CONCURRENCY_OF = { skip: 'skip_if_running', queue: 'queue',
  parallel: 'allow_parallel', allow_parallel: 'allow_parallel',
  skip_if_running: 'skip_if_running' }
export const normalizeConcurrency = (v, overlap) =>
  (CONCURRENCY_POLICIES.includes(v) ? v : (CONCURRENCY_OF[overlap] || 'skip_if_running'))
/** 运行状态归一：后端 TaskStatus 用 completed，旧 mock/历史用 success */
export const normalizeRunStatus = (v) => (v === 'success' ? 'completed' : (v || ''))
export const numOf = (v, d = 0) => {
  const n = Number(v)
  return v === '' || v == null || Number.isNaN(n) ? d : n
}

// ---------- spec 归一化（编辑器/模拟/导入共用，保证字段齐全） ----------
export function emptySpec() {
  return {
    group: '', important: false, targets: [], steps: [], triggers: [],
    schedule: { cron: '0 3 * * *', run_at: 0, jitter_sec: 0, weekdays: [],
      active_from: 0, active_to: 0, quiet_exempt: false, timezone: '' },
    policies: { overlap: 'skip', miss: 'run_once', concurrency: 4, lock_key: '',
      rate_qps: 0, batch_size: 0, quota_daily: 0,
      maintenance: { enabled: false, from: '02:00', to: '04:00', extra: [] },
      notify: { on_success: false, on_failure: true, consecutive: 1,
        channels: ['feed'], webhook_url: '',
        email: { host: '', to: '', port: 25, from: '' },
        system: { enabled: false, title_template: '', body_template: '',
          only_failure: true, sound: false, target: 'run' } } },
    variables: [], dependencies: [], danger_level: 'normal',
  }
}
export function emptyStep(action = 'local_command') {
  // timeout_secs 0 在后端会被 clamp 成 1 秒（S12），默认明确给 600；
  // 用户填 0 时 toWire 同样落 600，语义为「用默认」而非 1 秒/不限。
  return { id: 's' + Math.random().toString(36).slice(2, 9), name: '',
    action, config: {}, condition: 'success', parallel_group: '',
    timeout_secs: 600, retry_count: 0, extract: { var: '', path: '' }, rollback: '' }
}

