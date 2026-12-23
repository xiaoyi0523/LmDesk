// R08 目标身份指纹：连接配置被改指向另一台机器时，旧传输任务/恢复快照
// 不能只凭 asset ID 静默落到新目标。指纹只含非敏感端点信息
// （kind/host/port/username/database/env + extra 里的非敏感配置），
// 绝不含密码/令牌/私钥内容；改名、收藏、标签等不影响指纹。

const SECRET_KEY = /pass(word)?|token|secret|credential|private_?key|api_?key|access_?key|mfa|otp|totp|cookie|session|auth_?code/i
// extra 只取与「连到哪里」有关的端点字段（白名单）：UI 偏好、
// 最近使用库等易变字段变化不能误报目标已更换。
const ENDPOINT_KEY = /host|port|user|database|schema|env|ssl|tls|jump|proxy|tunnel|endpoint|region|bucket|auth_?mode|protocol|db_?index|file_?path|^path$|^url$|dsn|service|sid|instance|cluster|namespace|vhost|exchange/i

function sanitize(value, depth = 0) {
  if (value === null || value === undefined) return null
  if (typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean')
    return value
  if (depth > 4) return null
  if (Array.isArray(value)) return value.map(v => sanitize(v, depth + 1))
  if (typeof value === 'object') {
    const out = {}
    for (const k of Object.keys(value).sort()) {
      if (SECRET_KEY.test(k)) continue
      const isObj = value[k] && typeof value[k] === 'object'
      if (!isObj && !ENDPOINT_KEY.test(k)) continue
      const v = sanitize(value[k], depth + 1)
      const empty = v !== null && typeof v === 'object' && !Object.keys(v).length
      if (v !== null && v !== '' && !empty) out[k] = v
    }
    return out
  }
  return null
}

function fnv1a(text) {
  let h = 0xcbf29ce484222325n
  for (const b of new TextEncoder().encode(text)) {
    h ^= BigInt(b); h = (h * 0x100000001b3n) & 0xffffffffffffffffn
  }
  return h.toString(16).padStart(16, '0')
}

/** 连接的非敏感身份描述（可落盘展示核对）。asset 可为包装层（含 raw）。 */
export function targetDescriptor(asset, extra = {}) {
  const a = asset?.raw || asset || {}
  const cfg = a.extra?.config || asset?.extra?.config || {}
  const desc = {
    kind: String(extra.kind || a.kind || a.type || asset?.kind || asset?.type || '').toLowerCase(),
    host: String(a.host || asset?.host || '').trim().toLowerCase(),
    port: Number(a.port || asset?.port || 0) || 0,
    username: String(a.username || a.user || asset?.username || ''),
    database: String(extra.database ?? a.database ?? asset?.database ?? ''),
    env: String(cfg.env || a.extra?.env || a.env || asset?.env || ''),
    protocol: String(extra.protocol || '').toLowerCase(),
    extra: sanitize(a.extra ?? asset?.extra ?? null),
  }
  if (extra.schema) desc.schema = String(extra.schema)
  return desc
}

export function targetFingerprint(asset, extra = {}) {
  return 'tf1-' + fnv1a(JSON.stringify(targetDescriptor(asset, extra)))
}

export function targetLabelOf(desc) {
  if (!desc) return ''
  const host = desc.host ? desc.host + (desc.port ? ':' + desc.port : '') : ''
  return [desc.kind, host, desc.username ? '@' + desc.username : '',
    desc.database ? '/' + desc.database : '', desc.env ? '[' + desc.env + ']' : '']
    .filter(Boolean).join(' ')
}

/**
 * 校验当前连接与保存时指纹是否同一目标。
 * saved 为空（旧记录无指纹）=> { ok:false, legacy:true }，调用方必须
 * 显式向用户核对当前目标后才能继续，不能默认放行。
 */
export function verifyTargetIdentity(savedFingerprint, asset, extra = {}) {
  const current = targetFingerprint(asset, extra)
  const descriptor = targetDescriptor(asset, extra)
  if (!savedFingerprint) return { ok: false, legacy: true, current, descriptor }
  return { ok: savedFingerprint === current, legacy: false, current, descriptor }
}
