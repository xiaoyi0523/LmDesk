// 路线图任务 C 前端 API：SSH01-08 / FILE01-06 / DOCKER01-07。
// 后端三个分发命令 ssh_admin / file_roadmap / docker_roadmap（action + payload）。
import { invoke } from './invoke.js'
import { guardedWrite } from './write-guard.js'
import { t as $t } from '../locales/index.js'
import { rawOf } from './real.js'
import { basePreview } from '../components/safety/safety.js'
import { storage } from '../utils/storage.js'
import { normalizePolicy } from '../components/batch8/ssh-file-features.js'

// 写动作集合：命中才过守卫（evaluateWrite+任务+审计），只读动作直通
const SSH_WRITE = new Set(['systemd_action', 'cron_write', 'tmux_action',
  'recording_save', 'recording_cleanup', 'script_upsert', 'script_run'])
const FILE_WRITE = new Set(['resumable_copy', 'sync_execute_local', 'draft_autosave',
  'draft_restore', 'server_transfer_direct', 'server_transfer_relay'])
const DOCKER_WRITE = new Set(['update_container', 'resources_apply', 'build_image',
  'container_upload', 'volume_backup', 'volume_restore'])
// SAFE02/03/06：写动作统一变更预览；这类动作无通用旧值快照，
// 预览明示不可自动恢复（各面板自有恢复路径除外）
const wrap = (asset, entrypoint, action, run, payload = {}) => guardedWrite(
  { asset: rawOf(asset), entrypoint, action,
    title: $t('{0} · {1}', [action, asset?.name || '']),
    detail: JSON.stringify(payload).slice(0, 300),
    riskAction: entrypoint === 'docker' ? 'docker_delete'
      : entrypoint === 'file' ? 'file_replace' : 'terminal_command',
    preview: basePreview(rawOf(asset) || {}, {
      summary: $t('{0}：{1}', [action, JSON.stringify(payload).slice(0, 200)]),
      changes: [{ field: action, before: null,
        after: JSON.stringify(payload).slice(0, 240) }],
      estimatedRows: null, filter: action + JSON.stringify(payload),
    }),
    recoverySupport: 'unsupported',
    snapshot: { kind: 'unsupported', recoverable: false,
      note: $t('该操作未保存通用快照，不可自动恢复') } }, run)
export const sshAdmin = (asset, action, payload = {}) => {
  const run = () => invoke('ssh_admin', { asset: rawOf(asset), action, payload })
  return SSH_WRITE.has(action) ? wrap(asset, 'terminal', action, run, payload) : run()
}
export const fileRoadmap = (action, payload = {}) => {
  const run = () => invoke('file_roadmap', { action, payload })
  return FILE_WRITE.has(action) ? wrap({}, 'file', action, run, payload) : run()
}
export const dockerRoadmap = (asset, action, payload = {}) => {
  const run = () => invoke('docker_roadmap', { asset: rawOf(asset), action, payload })
  return DOCKER_WRITE.has(action) ? wrap(asset, 'docker', action, run, payload) : run()
}

// 传输设置（FILE02）：重试上限/带宽/并发/默认冲突策略，统一存储层
// 持久化（第 3 批迁裸 localStorage，旧无信封 JSON 自动兼容读出）。
const SETTINGS_KEY = 'lmdesk-transfer-settings'
export function loadTransferSettings() {
  const raw = storage.read(SETTINGS_KEY, {},
    { validate: (v) => !!v && typeof v === 'object' && !Array.isArray(v) })
  return {
    maxAutoRetries: clampInt(raw.maxAutoRetries, 0, 10, 3),
    bandwidthMbps: clampInt(raw.bandwidthMbps, 0, 10000, 0),
    concurrency: clampInt(raw.concurrency, 1, 16, 2),
    conflictPolicy: normalizePolicy(raw.conflictPolicy),
    conflictPolicyRemember: !!raw.conflictPolicyRemember,
  }
}
export function saveTransferSettings(settings) {
  const clean = {
    maxAutoRetries: clampInt(settings.maxAutoRetries, 0, 10, 3),
    bandwidthMbps: clampInt(settings.bandwidthMbps, 0, 10000, 0),
    concurrency: clampInt(settings.concurrency, 1, 16, 2),
    conflictPolicy: normalizePolicy(settings.conflictPolicy),
    conflictPolicyRemember: !!settings.conflictPolicyRemember,
  }
  storage.write(SETTINGS_KEY, clean)
  return clean
}
function clampInt(value, min, max, fallback) {
  const n = Number(value)
  if (!Number.isFinite(n)) return fallback
  return Math.min(max, Math.max(min, Math.round(n)))
}

// 同步计划汇总（FILE03 预览计数）。
export function summarizeSyncPlan(plan) {
  const counts = { add: 0, overwrite: 0, delete: 0, conflict: 0, skip: 0 }
  for (const item of plan?.items || []) {
    if (item.action in counts) counts[item.action]++
  }
  return counts
}

// Docker 拓扑节点分组（DOCKER07）。
export function groupTopology(graph) {
  const groups = {}
  for (const node of graph?.nodes || []) {
    ;(groups[node.kind] ||= []).push(node)
  }
  return groups
}
