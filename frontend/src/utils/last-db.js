// 打开连接时自动选择上次库（设置 database/连接/打开连接时自动选择上次库）的持久化。
// 选库时写统一存储层（同步、即时）+ 真环境 setting 表键 last-db:<连接id>；
// 打开时设置开启才恢复（本地优先，真库兜底），关闭恒返回 null 不恢复。
// deps 可注入便于 node test；缺省真环境走 tauri settingGet/settingSet（动态 import，避免 node 拉 Tauri API）。

import { storage } from './storage.js'

export const lastDbKey = (asset) =>
  'last-db:' + String(asset?.raw?.id ?? asset?.id ?? asset?.name ?? 'default')

const parse = (raw) => {
  if (raw === null || raw === undefined || raw === '') return null
  try { const v = JSON.parse(raw); return v === '' ? null : v } catch { return raw }
}

async function tauriDeps() {
  try {
    const m = await import('../api/tauri.js')
    return m.inTauriEnv() ? { get: m.settingGet, set: m.settingSet } : {}
  } catch { return {} }
}

// deps.storage 为单测注入的裸后端；缺省走统一存储层（旧裸 JSON 兼容读出）
const storageOf = (deps) => deps?.storage ?? null

// value 为库名字符串，或 { db, schema }（带模式层级的视图）
export async function rememberLastDb(asset, value, deps) {
  if (!value || (typeof value === 'object' && !value.db)) return
  const key = lastDbKey(asset), raw = JSON.stringify(value)
  try { const s = storageOf(deps); if (s) s.setItem(key, raw); else storage.write(key, value) } catch {}
  const { set } = deps?.set ? deps : await tauriDeps()
  try { await set?.(key, raw) } catch {}
}

// available 为当前可选库名列表（空数组表示不校验）；存的库已不存在则不恢复。
// enabled=false（设置关闭）直接返回 null。
export async function restoreLastDb(asset, available = [], enabled = true, deps) {
  if (!enabled) return null
  const key = lastDbKey(asset)
  let value = null
  try { const s = storageOf(deps); value = s ? parse(s.getItem(key)) : storage.read(key, null) } catch {}
  if (value === null) {
    const { get } = deps?.get ? deps : await tauriDeps()
    try { value = parse(await get?.(key)) } catch {}
  }
  if (value === null) return null
  const db = typeof value === 'object' ? value.db : value
  if (available?.length && !available.includes(db)) return null
  return value
}
