// 路线图任务 C 前端 API：SSH01-08 / FILE01-06 / DOCKER01-07。
// 后端三个分发命令 ssh_admin / file_roadmap / docker_roadmap（action + payload）。
import { invoke } from './invoke.js'
import { guardedWrite } from './write-guard.js'
import { t as $t } from '../locales/index.js'
import { rawOf } from './real.js'

// 写动作集合：命中才过守卫（evaluateWrite+任务+审计），只读动作直通
const SSH_WRITE = new Set(['systemd_action', 'cron_write', 'tmux_action',
  'recording_save', 'recording_cleanup', 'script_upsert', 'script_run'])
const FILE_WRITE = new Set(['resumable_copy', 'sync_execute_local', 'draft_autosave',
  'draft_restore', 'server_transfer_direct', 'server_transfer_relay'])
const DOCKER_WRITE = new Set(['update_container', 'resources_apply', 'build_image',
  'container_upload', 'volume_backup', 'volume_restore'])
const wrap = (asset, entrypoint, action, run) => guardedWrite(
  { asset: rawOf(asset), entrypoint, action, title: $t('{0} · {1}', [action, asset?.name || '']) }, run)
export const sshAdmin = (asset, action, payload = {}) => {
  const run = () => invoke('ssh_admin', { asset: rawOf(asset), action, payload })
  return SSH_WRITE.has(action) ? wrap(asset, 'terminal', action, run) : run()
}
export const fileRoadmap = (action, payload = {}) => {
  const run = () => invoke('file_roadmap', { action, payload })
  return FILE_WRITE.has(action)
    ? guardedWrite({ asset: {}, entrypoint: 'file', action, title: action }, run) : run()
}
export const dockerRoadmap = (asset, action, payload = {}) => {
  const run = () => invoke('docker_roadmap', { asset: rawOf(asset), action, payload })
  return DOCKER_WRITE.has(action) ? wrap(asset, 'docker', action, run) : run()
}

// 传输设置（FILE02）：重试上限/带宽/并发，localStorage 持久化，面板与传输队列共用口径。
const SETTINGS_KEY = 'lmdesk-transfer-settings'
export function loadTransferSettings() {
  try {
    const raw = JSON.parse(localStorage.getItem(SETTINGS_KEY) || '{}')
    return {
      maxAutoRetries: clampInt(raw.maxAutoRetries, 0, 10, 3),
      bandwidthMbps: clampInt(raw.bandwidthMbps, 0, 10000, 0),
      concurrency: clampInt(raw.concurrency, 1, 16, 2),
    }
  } catch {
    return { maxAutoRetries: 3, bandwidthMbps: 0, concurrency: 2 }
  }
}
export function saveTransferSettings(settings) {
  const clean = {
    maxAutoRetries: clampInt(settings.maxAutoRetries, 0, 10, 3),
    bandwidthMbps: clampInt(settings.bandwidthMbps, 0, 10000, 0),
    concurrency: clampInt(settings.concurrency, 1, 16, 2),
  }
  try { localStorage.setItem(SETTINGS_KEY, JSON.stringify(clean)) } catch { /* 预览环境忽略 */ }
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
