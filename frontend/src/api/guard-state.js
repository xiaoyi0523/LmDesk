// 安全状态后端桥（审计三·持久化总览）：策略/授权/隐私/静默/always/
// 告警/巡检/项目空间等一律加密落连接库（guard_state_get/set，乐观锁），
// 不再明文 localStorage。旧 localStorage 数据首次读取时一次性导入
// 校验后清除；浏览器预览（非 Tauri）降级内存，不落明文。
import { t as $t } from '../locales/index.js'
import { invoke, inTauriEnv } from './invoke.js'

const cache = new Map() // key -> {value, version}
const memory = new Map() // 预览环境

// 旧 localStorage 键 -> guard key（迁移后删除明文）
export const LEGACY_KEYS = {
  safety_policy: 'lmdesk-safety-policy',
  safety_grants: 'lmdesk-safety-grants',
  privacy_policy: 'lmdesk-privacy-policy',
  ai_silent_perms: 'lmdesk-ai-silent-perms',
  alert_state: 'lmdesk-roadmap-alert-v1',
  check_state: 'lmdesk-roadmap-check-history-v1',
  space_state: 'lmdesk-roadmap-space-v1',
  schedule_last_run: 'lmdesk-schedule-last-run',
}

async function migrateLegacy(key) {
  const legacyKey = LEGACY_KEYS[key]
  if (!legacyKey) return null
  let raw
  try { raw = localStorage.getItem(legacyKey) } catch { return null }
  if (raw == null) return null
  let value
  try { value = JSON.parse(raw) } catch {
    // 损坏旧数据不导入，保留原样并报错提示（不静默丢弃）
    throw new Error($t("旧本地数据 {0} 已损坏，未导入也未删除，请手动处理", [legacyKey]))
  }
  if (key === 'check_state' && Array.isArray(value)) value = { history: value }
  const saved = await invoke('guard_state_set', { key, value, expectedVersion: null })
  try { localStorage.removeItem(legacyKey) } catch { /* 清除失败下次再试 */ }
  return saved
}

/** 读取 guard 状态；不存在返回 fallback。Tauri 内失败抛错（不回退明文）。 */
export async function guardGet(key, fallback = null) {
  if (!inTauriEnv()) {
    return memory.has(key) ? memory.get(key).value : fallback
  }
  let state = await invoke('guard_state_get', { key })
  if (!state) state = await migrateLegacy(key)
  if (!state) return fallback
  cache.set(key, { value: state.value, version: state.version })
  return state.value
}

/** 写入 guard 状态（乐观锁：基于上次读到的版本，冲突抛错供 UI 合并/覆盖）。 */
export async function guardSet(key, value, { force = false } = {}) {
  if (!inTauriEnv()) {
    memory.set(key, { value, version: (memory.get(key)?.version || 0) + 1 })
    return value
  }
  const expected = force ? null : (cache.get(key)?.version ?? null)
  const saved = await invoke('guard_state_set',
    { key, value, expectedVersion: expected })
  cache.set(key, { value: saved.value, version: saved.version })
  return saved.value
}

/** 同步读缓存（渲染期用；先 guardGet 预热）。 */
export function guardCached(key, fallback = null) {
  if (!inTauriEnv()) return memory.has(key) ? memory.get(key).value : fallback
  return cache.has(key) ? cache.get(key).value : fallback
}

export async function guardWarm(keys) {
  await Promise.all(keys.map(k => guardGet(k).catch(() => null)))
}
