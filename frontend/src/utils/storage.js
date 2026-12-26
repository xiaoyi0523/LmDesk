// 本地存储统一层：所有 localStorage 读写收敛到这里，调用方不再裸用。
// 能力：结构类型校验、版本迁移、写入失败回调（onError，界面接 toast）、
// 损坏数据恢复（原始串备份到 <key>.corrupt-backup，主键重置为 fallback）、
// 连接隔离命名空间（namespace 段拼进 key）、容量管理（配额预检 +
// 先清损坏备份再重试）、敏感信息分类登记（sensitive 键拒绝明文落盘）。
// 兼容旧数据：无信封的旧 JSON 视为 v0，经 migrate/validate 后读出，
// 下次写入自动升级为信封 { v, data }；纯字符串键走 readString/writeString
// 原样存取，不改变既有键的存储形态。
//
// 裸 localStorage 盘点（2026-12-27 第 4 批后）：全仓裸调用清零，
// 只剩本文件 defaultBackend 一处。跨组件信令键（lmdesk-setting-page/
// row）、锁屏哈希（敏感键 allowSensitive 登记，见文件尾助手）、
// ai/安全/监控/更新/反馈/崩溃已读等散键本批全部迁入统一层；
// 旧版明文键（guard-state/safety-runtime 迁移 shim）也经
// readString/remove 读写，不再裸碰。最终剩余：无。
// 第 1 批已迁：主题/强调色/语言/设置镜像、标签、快捷命令、已保存
// 查询、查询草稿、表目录/视图偏好、置顶、收藏路径、关闭行为、
// 快捷键绑定、表格连接覆盖、记住解锁、全局搜索最近记录、空分组、
// 内置终端收藏。第 2 批已迁数据库相关（last-db、pending-fill/db-nav、
// lmdesk-setting:*、同步检查点、查询参数历史）。第 3 批迁 SSH/Docker/
// 终端相关（传输设置/焦点、隧道焦点、Docker 状态时间线）。

const ENVELOPE = '__lmdesk_v'

/** 敏感键登记表：命中即拒绝明文写入（哈希类凭据也登记，防误存明文）。 */
export const SENSITIVE_KEY_PATTERNS = [
  /password/i, /passwd/i, /secret/i, /token/i, /api[-_]?key/i,
  /lock-hash/, /credential/i, /private[-_]?key/i,
]
export const isSensitiveKey = (key) =>
  SENSITIVE_KEY_PATTERNS.some((re) => re.test(String(key || '')))

function defaultBackend() {
  try { return typeof localStorage !== 'undefined' ? localStorage : null }
  catch { return null }
}

const byteLen = (s) => new Blob([String(s)]).size ?? String(s).length * 2

/**
 * 创建存储实例。backend 可注入（单测 fake / 旧调用方传 storage）。
 * opts: { backend, namespace, onError({key,reason,error}), quotaBytes }
 * reason: 'quota' | 'sensitive' | 'corrupt' | 'invalid' | 'unavailable'
 */
export function createStorage(opts = {}) {
  const backend = opts.backend ?? defaultBackend()
  const namespace = opts.namespace ? String(opts.namespace) : ''
  const onError = typeof opts.onError === 'function' ? opts.onError : null
  const quotaBytes = opts.quotaBytes ?? 4 * 1024 * 1024
  const registry = new Map() // key -> { version, validate, migrate, sensitive }

  const fullKey = (key, ns) => {
    const seg = ns ?? namespace
    return seg ? `${seg}:${key}` : String(key)
  }
  const notify = (key, reason, error) => {
    try { onError?.({ key, reason, error }) } catch { /* 回调异常不阻断存储 */ }
  }

  /** 登记键的版本/校验/迁移/敏感分类；返回 this 链式。 */
  function register(key, def = {}) {
    registry.set(String(key), {
      version: def.version ?? 1,
      validate: def.validate || null,
      migrate: def.migrate || null,
      sensitive: def.sensitive ?? isSensitiveKey(key),
    })
    return api
  }
  const defOf = (key) => registry.get(String(key)) || {
    version: 1, validate: null, migrate: null, sensitive: isSensitiveKey(key),
  }

  function rawGet(k) {
    try { return backend?.getItem(k) ?? null } catch { return null }
  }
  function rawSet(k, v) {
    if (!backend) return false
    try { backend.setItem(k, v); return true } catch { return false }
  }
  function rawRemove(k) {
    try { backend?.removeItem(k) } catch { /* 忽略 */ }
  }

  /** 损坏副本保留：已有不同备份不覆盖，另存带时间戳的副本。 */
  function backupCorrupt(k, raw) {
    const base = k + '.corrupt-backup'
    const existing = rawGet(base)
    if (existing === raw) return base
    const target = existing == null ? base : `${base}-${Date.now()}`
    rawSet(target, raw)
    return target
  }

  /** 容量估算：遍历后端键（fake 后端需提供 length/key 或 map）。 */
  function usageBytes() {
    if (!backend) return 0
    let total = 0
    try {
      if (typeof backend.key === 'function' && typeof backend.length === 'number') {
        for (let i = 0; i < backend.length; i++) {
          const k = backend.key(i)
          if (k) total += byteLen(k) + byteLen(backend.getItem(k) || '')
        }
      } else if (backend.map instanceof Map) {
        for (const [k, v] of backend.map) total += byteLen(k) + byteLen(v)
      }
    } catch { /* 估算失败按 0，不阻断写入 */ }
    return total
  }

  /** 清理策略：先删带时间戳的旧损坏备份，再删主备份（保留最新一份除外）。 */
  function pruneCorruptBackups(keepKey = '') {
    if (!backend) return 0
    const keys = []
    try {
      if (typeof backend.key === 'function' && typeof backend.length === 'number')
        for (let i = 0; i < backend.length; i++) keys.push(backend.key(i))
      else if (backend.map instanceof Map) keys.push(...backend.map.keys())
    } catch { return 0 }
    let removed = 0
    for (const k of keys) {
      if (k && k.includes('.corrupt-backup-') && k !== keepKey) {
        rawRemove(k); removed++
      }
    }
    return removed
  }

  function writeRaw(k, serialized, keyForError) {
    if (!backend) { notify(keyForError, 'unavailable'); return false }
    // 配额预检：超限先清理损坏备份，仍超限则报错不写（防半写损坏）
    if (usageBytes() + byteLen(serialized) > quotaBytes) {
      pruneCorruptBackups()
      if (usageBytes() + byteLen(serialized) > quotaBytes) {
        notify(keyForError, 'quota')
        return false
      }
    }
    if (rawSet(k, serialized)) return true
    // 实际写入失败（配额/隐私模式）：清理后重试一次
    pruneCorruptBackups()
    if (rawSet(k, serialized)) return true
    notify(keyForError, 'quota')
    return false
  }

  /**
   * 读 JSON 值。def 可临时传 { validate, migrate, version, namespace }，
   * 未传则用 register 登记。损坏/校验不过：备份原始串、重置 fallback。
   */
  function read(key, fallback = null, def = {}) {
    const k = fullKey(key, def.namespace)
    const d = { ...defOf(key), ...def }
    const raw = rawGet(k)
    if (raw == null || raw === '') return fallback
    let parsed
    try { parsed = JSON.parse(raw) } catch {
      backupCorrupt(k, raw)
      notify(key, 'corrupt')
      write(key, fallback, def)
      return fallback
    }
    let data = parsed
    let version = 0
    if (parsed && typeof parsed === 'object' && ENVELOPE in parsed) {
      version = Number(parsed[ENVELOPE]) || 0
      data = parsed.data
    }
    if (version < d.version && d.migrate) {
      try { data = d.migrate(data, version) } catch {
        backupCorrupt(k, raw); notify(key, 'corrupt'); return fallback
      }
    }
    if (d.validate && !d.validate(data)) {
      backupCorrupt(k, raw)
      notify(key, 'invalid')
      write(key, fallback, def)
      return fallback
    }
    return data ?? fallback
  }

  /** 写 JSON 值（信封包裹）。敏感键拒绝明文落盘，返回 false 并回调。 */
  function write(key, value, def = {}) {
    const d = { ...defOf(key), ...def }
    if (d.sensitive && !def.allowSensitive) {
      notify(key, 'sensitive')
      return false
    }
    if (d.validate && value != null && !d.validate(value)) {
      notify(key, 'invalid')
      return false
    }
    const serialized = JSON.stringify({ [ENVELOPE]: d.version, data: value })
    return writeRaw(fullKey(key, def.namespace), serialized, key)
  }

  /** 纯字符串键（主题/语言等旧形态）：原样存取，敏感分类同样生效。 */
  function readString(key, fallback = null, def = {}) {
    const raw = rawGet(fullKey(key, def.namespace))
    return raw == null ? fallback : raw
  }
  function writeString(key, value, def = {}) {
    const d = { ...defOf(key), ...def }
    if (d.sensitive && !def.allowSensitive) {
      notify(key, 'sensitive')
      return false
    }
    return writeRaw(fullKey(key, def.namespace), String(value), key)
  }

  function remove(key, def = {}) { rawRemove(fullKey(key, def.namespace)) }
  function has(key, def = {}) { return rawGet(fullKey(key, def.namespace)) != null }

  /** 连接隔离子空间：同一 key 按连接 id 分开存，互不串扰。 */
  function forConnection(assetId) {
    return createStorage({
      backend, onError, quotaBytes,
      namespace: namespace ? `${namespace}:conn:${assetId}` : `conn:${assetId}`,
    })
  }

  /** 枚举全部键（清理缓存类散键用，不裸碰 localStorage） */
  function keys() {
    const out = []
    try {
      if (typeof backend?.key === 'function'
        && typeof backend.length === 'number')
        for (let i = 0; i < backend.length; i++) out.push(backend.key(i))
      else if (backend?.map instanceof Map) out.push(...backend.map.keys())
    } catch { /* 枚举失败返回已收集部分 */ }
    return out.filter(Boolean)
  }
  const api = {
    register, read, write, readString, writeString, remove, has, keys,
    forConnection, usageBytes, pruneCorruptBackups, backupCorrupt,
    fullKey, isSensitive: (key) => defOf(key).sensitive,
  }
  return api
}

/** 全局默认实例（浏览器 localStorage）；写入失败经 lmdesk:toast 事件提示。 */
let toastWired = false
export const storage = createStorage({
  onError: ({ reason }) => {
    if (reason !== 'quota' && reason !== 'sensitive') return
    if (typeof dispatchEvent !== 'function') return
    const msg = reason === 'quota'
      ? '本地存储空间不足，部分偏好未能保存'
      : '敏感信息不保存到本地存储'
    try {
      dispatchEvent(new CustomEvent('lmdesk:toast', { detail: msg }))
    } catch { /* 无 DOM 环境忽略 */ }
    toastWired = true
    void toastWired
  },
})

/** 设置镜像 lmdesk-settings 统一读写（多模块共享同一 blob）。 */
const isPlainObject = (v) => !!v && typeof v === 'object' && !Array.isArray(v)
export const readSettingsBlob = () =>
  storage.read('lmdesk-settings', {}, { validate: isPlainObject })
export const writeSettingsBlob = (blob) =>
  storage.write('lmdesk-settings', blob, { validate: isPlainObject })

/** 锁屏哈希（敏感键登记迁移）：只存 SHA-256 哈希、永不存明文，
 * 写入走 allowSensitive 显式登记，读/删统一入口。 */
export const LOCK_HASH_KEY = 'lmdesk-lock-hash'
storage.register(LOCK_HASH_KEY, { sensitive: true })
export const readLockHash = () => storage.readString(LOCK_HASH_KEY)
export const writeLockHash = (hex) =>
  storage.writeString(LOCK_HASH_KEY, hex, { allowSensitive: true })
export const clearLockHash = () => storage.remove(LOCK_HASH_KEY)
export const hasLockHash = () => storage.has(LOCK_HASH_KEY)
