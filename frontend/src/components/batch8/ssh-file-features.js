// SSH 文件第 3 批纯逻辑：同名差异比较、冲突策略判定、远程编辑冲突、
// 多服务器同路径分组。零依赖（不 import tauri/vue），可 node --test 直测。
// 字段口径：大小 bytes、修改时间 mtimeUnix（秒）；后端查不到的字段传
// null，比较结果如实标 unknown，绝不拿 0 冒充。

export const CONFLICT_POLICIES = ['skip', 'overwrite', 'rename', 'newer']
export const normalizePolicy = (p) =>
  CONFLICT_POLICIES.includes(p) ? p : 'overwrite'

const numOrNull = (v) => (v == null || v === '' || !Number.isFinite(Number(v))
  ? null : Number(v))

/** 同名文件差异：source=将写入的一侧，target=已存在的一侧。 */
export function compareSameName(source = {}, target = {}) {
  const sSize = numOrNull(source.bytes ?? source.size)
  const tSize = numOrNull(target.bytes ?? target.size)
  const sMtime = numOrNull(source.mtimeUnix ?? source.mtime_unix
    ?? source.modified_unix)
  const tMtime = numOrNull(target.mtimeUnix ?? target.mtime_unix
    ?? target.modified_unix)
  return {
    sourceSize: sSize, targetSize: tSize,
    sourceMtime: sMtime, targetMtime: tMtime,
    sizeDiff: sSize != null && tSize != null ? sSize - tSize : null,
    // newer: source 更晚 / older: source 更早 / same / unknown
    freshness: sMtime == null || tMtime == null ? 'unknown'
      : sMtime > tMtime ? 'newer' : sMtime < tMtime ? 'older' : 'same',
    identicalMeta: sSize != null && sSize === tSize
      && sMtime != null && sMtime === tMtime,
  }
}

/**
 * 策略判定：返回 { action: 'skip'|'overwrite'|'rename', reason }。
 * newer 仅当源确实更新才覆盖；时间未知无法证明更新，按跳过处理并
 * 在 reason 里说明（不静默覆盖）。
 */
export function decideConflict(policy, cmp) {
  switch (normalizePolicy(policy)) {
    case 'skip': return { action: 'skip', reason: 'policy-skip' }
    case 'rename': return { action: 'rename', reason: 'policy-rename' }
    case 'newer':
      if (cmp?.freshness === 'newer')
        return { action: 'overwrite', reason: 'source-newer' }
      return { action: 'skip',
        reason: cmp?.freshness === 'unknown'
          ? 'mtime-unknown' : 'source-not-newer' }
    default: return { action: 'overwrite', reason: 'policy-overwrite' }
  }
}

/** 自动改名：name (1).ext / name (2).ext…，existing 为已占名集合。 */
export function uniqueSiblingName(name, existing) {
  const taken = existing instanceof Set ? existing : new Set(existing || [])
  if (!taken.has(name)) return name
  const dot = name.lastIndexOf('.')
  const stem = dot > 0 ? name.slice(0, dot) : name
  const ext = dot > 0 ? name.slice(dot) : ''
  for (let i = 1; ; i++) {
    const cand = `${stem} (${i})${ext}`
    if (!taken.has(cand)) return cand
  }
}

/**
 * 远程编辑冲突：打开时记录 {bytes, mtimeUnix}，保存前再查 current。
 * 任一已知字段变化即冲突；两边都查不到时 unknown（不假装无冲突）。
 */
export function editConflict(opened = {}, current = {}) {
  const oSize = numOrNull(opened.bytes ?? opened.size)
  const cSize = numOrNull(current.bytes ?? current.size)
  const oMtime = numOrNull(opened.mtimeUnix ?? opened.mtime_unix)
  const cMtime = numOrNull(current.mtimeUnix ?? current.mtime_unix)
  const sizeChanged = oSize != null && cSize != null && oSize !== cSize
  const mtimeChanged = oMtime != null && cMtime != null && oMtime !== cMtime
  const comparable = (oSize != null && cSize != null)
    || (oMtime != null && cMtime != null)
  return {
    conflict: sizeChanged || mtimeChanged,
    unknown: !comparable,
    sizeChanged, mtimeChanged,
    opened: { bytes: oSize, mtimeUnix: oMtime },
    current: { bytes: cSize, mtimeUnix: cMtime },
  }
}

/** 另存为建议名：原名加 .冲突副本-时间戳 后缀（保留扩展名在后）。 */
export function conflictCopyName(name, at = Date.now()) {
  const d = new Date(at)
  const pad = (n) => String(n).padStart(2, '0')
  const stamp = `${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}`
    + `-${pad(d.getHours())}${pad(d.getMinutes())}${pad(d.getSeconds())}`
  const dot = name.lastIndexOf('.')
  return dot > 0
    ? `${name.slice(0, dot)}${'.冲突副本-'}${stamp}${name.slice(dot)}`
    : `${name}${'.冲突副本-'}${stamp}`
}

/**
 * 多服务器同路径快速切换分组：收藏/最近路径按连接归组，
 * 并给出「当前路径在其它服务器」的候选（同路径一键切）。
 * favByAsset: { assetKey: [paths] }，assets: [{id,name,host,kind/type}]
 */
export function groupPathsByConnection(favByAsset = {}, assets = [],
  currentAssetId = '', currentPath = '') {
  const byId = new Map((assets || []).map((a) => [String(a.id), a]))
  const groups = Object.entries(favByAsset || {})
    .filter(([, paths]) => Array.isArray(paths) && paths.length)
    .map(([key, paths]) => ({
      assetKey: key,
      asset: byId.get(String(key)) || null,
      name: byId.get(String(key))?.name || key,
      paths: [...new Set(paths)],
      current: String(key) === String(currentAssetId),
    }))
    .sort((a, b) => Number(b.current) - Number(a.current)
      || a.name.localeCompare(b.name, 'zh'))
  const samePathTargets = (assets || [])
    .filter((a) => String(a.id) !== String(currentAssetId)
      && ['ssh', 'ftp'].includes(a.kind)
        || (String(a.id) !== String(currentAssetId)
          && ['SSH', 'SFTP'].includes(a.type)))
    .map((a) => ({ asset: a, path: currentPath }))
  return { groups, samePathTargets }
}

/** 失败任务改目标校验：非空、与原目标不同、上传须绝对远程路径。 */
export function validateRetarget(direction, next, prev) {
  const p = String(next || '').trim()
  if (!p) return { ok: false, reason: 'empty' }
  if (p === String(prev || '').trim()) return { ok: false, reason: 'same' }
  if (direction === 'upload' && !p.startsWith('/'))
    return { ok: false, reason: 'remote-absolute' }
  return { ok: true, path: p }
}

/** 断线状态文案要素：原因分类 + 时间，界面据此展示不假装在线。 */
export function disconnectInfo({ reason = '', at = Date.now(),
  manual = false, willReconnect = false } = {}) {
  const kind = manual ? 'manual'
    : /会话已结束|exit|closed/i.test(reason) ? 'remote-closed'
    : /timeout|timed out|超时/i.test(reason) ? 'timeout'
    : reason ? 'error' : 'unknown'
  return { kind, reason: String(reason || ''), at, willReconnect: !!willReconnect }
}
