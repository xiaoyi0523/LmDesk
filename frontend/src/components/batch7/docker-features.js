// Docker 第 3 批纯逻辑：日志缓冲暂停/续上、时间范围、搜索定位、
// 状态变化时间线、异常退出字段提取、Compose 行级 diff。
// 零依赖，可 node --test 直测。查不到的字段一律 null，界面显 —。

/** 日志缓冲：暂停时新行进 pending 不丢，继续时按序续上。 */
export function createLogBuffer(max = 5000) {
  let lines = []
  let pending = []
  let paused = false
  const trim = (arr) => arr.length > max ? arr.slice(arr.length - max) : arr
  return {
    push(line) {
      if (paused) { pending.push(line); pending = trim(pending) }
      else { lines.push(line); lines = trim(lines) }
    },
    pause() { paused = true },
    resume() {
      paused = false
      const flushed = pending.length
      lines = trim([...lines, ...pending])
      pending = []
      return flushed
    },
    clear() { lines = []; pending = [] },
    setAll(next) { lines = trim([...(next || [])]); pending = [] },
    get lines() { return lines },
    get pendingCount() { return pending.length },
    get paused() { return paused },
  }
}

export const TIME_RANGES = ['5m', '1h', 'today', 'all']
/** 时间范围 -> since Unix 秒（0=全部）。后端 dockerLogsStream 支持 since。 */
export function rangeSince(range, now = Date.now()) {
  const sec = Math.floor(now / 1000)
  switch (range) {
    case '5m': return sec - 300
    case '1h': return sec - 3600
    case 'today': {
      const d = new Date(now); d.setHours(0, 0, 0, 0)
      return Math.floor(d.getTime() / 1000)
    }
    default: return 0
  }
}

/** 解析日志行首时间戳（ISO / yyyy-MM-dd HH:mm:ss / yyyy/MM/dd HH:mm:ss）。 */
export function parseLogTime(line) {
  const s = String(line || '')
  let m = s.match(/(\d{4}-\d{2}-\d{2})[T ](\d{2}:\d{2}:\d{2})/)
  if (m) { const t = Date.parse(`${m[1]}T${m[2]}`); return isNaN(t) ? null : t }
  m = s.match(/(\d{4})\/(\d{2})\/(\d{2}) (\d{2}:\d{2}:\d{2})/)
  if (m) {
    const t = Date.parse(`${m[1]}-${m[2]}-${m[3]}T${m[4]}`)
    return isNaN(t) ? null : t
  }
  return null
}

/**
 * 前端按范围过滤（模拟/已拉取日志用）：无时间戳的行保留并计数，
 * 界面须标注「无时间戳行未过滤」，不假装精确。
 */
export function filterLogsByRange(lines, range, now = Date.now()) {
  const since = rangeSince(range, now) * 1000
  if (!since) return { lines: [...(lines || [])], undated: 0 }
  let undated = 0
  const kept = (lines || []).filter((l) => {
    const t = parseLogTime(l)
    if (t == null) { undated++; return true }
    return t >= since
  })
  return { lines: kept, undated }
}

/** 搜索定位：返回命中行下标数组（大小写不敏感）。 */
export function findLogMatches(lines, keyword) {
  const kw = String(keyword || '').trim().toLowerCase()
  if (!kw) return []
  const out = []
  ;(lines || []).forEach((l, i) => {
    if (String(l).toLowerCase().includes(kw)) out.push(i)
  })
  return out
}

/** 资源采样按共享时间范围过滤：samples=[{at,cpu,mem}]。 */
export function samplesInRange(samples, range, now = Date.now()) {
  const since = rangeSince(range, now) * 1000
  if (!since) return [...(samples || [])]
  return (samples || []).filter((s) => (s.at || 0) >= since)
}

/**
 * 状态变化时间线：record(prevStates, containers, at) 比对生成事件。
 * 首次见到容器记 discovered（标注记录起始），状态变化记 change。
 * 返回 { events, states }，states 供下次比对；事件上限裁剪。
 */
export function recordStateChanges(prevStates = {}, containers = [],
  at = Date.now(), maxEvents = 500) {
  const states = { ...prevStates }
  const events = []
  for (const c of containers || []) {
    const id = String(c.id || c.name || '')
    if (!id) continue
    const state = c.state || c.status || ''
    if (!(id in states)) {
      events.push({ at, id, name: c.name || id, from: null, to: state,
        kind: 'discovered' })
    } else if (states[id] !== state) {
      events.push({ at, id, name: c.name || id, from: states[id],
        to: state, kind: 'change' })
    }
    states[id] = state
  }
  return { events: events.slice(-maxEvents), states }
}

export function mergeTimeline(existing = [], added = [], maxEvents = 500) {
  const all = [...(existing || []), ...(added || [])]
  return all.slice(-maxEvents)
}

/**
 * 异常退出字段：优先 inspect 真字段 raw.State.{ExitCode,OOMKilled,
 * Error,FinishedAt,StartedAt} + raw.RestartCount；列表接口只有
 * Status 文本时解析 Exited (code)，其余 null（界面标注未返回）。
 */
export function exitInfo(container = {}) {
  const raw = container.raw || {}
  const st = (raw.State && typeof raw.State === 'object') ? raw.State : {}
  const statusText = container.status || raw.Status || ''
  const m = String(statusText).match(/Exited \((\d+)\)/)
  const state = container.state || st.Status || ''
  const abnormal = ['exited', 'dead', 'restarting'].includes(state)
    || !!m || st.OOMKilled === true
    || (st.ExitCode != null && st.ExitCode !== 0)
  return {
    abnormal,
    exitCode: st.ExitCode ?? (m ? Number(m[1]) : null),
    oomKilled: typeof st.OOMKilled === 'boolean' ? st.OOMKilled : null,
    restartCount: raw.RestartCount ?? container.restartCount ?? null,
    error: st.Error || null,
    startedAt: st.StartedAt && !st.StartedAt.startsWith('0001')
      ? st.StartedAt : null,
    finishedAt: st.FinishedAt && !st.FinishedAt.startsWith('0001')
      ? st.FinishedAt : null,
    fromInspect: st.ExitCode != null || typeof st.OOMKilled === 'boolean'
      || raw.RestartCount != null,
  }
}

/**
 * 行级 diff（LCS）：返回 [{kind:'same'|'add'|'del', text, oldNo, newNo}]
 * 与增删计数。大文件（>2000 行）退化为整段替换标注，避免 O(n²) 卡死。
 */
export function diffLines(before, after) {
  const a = String(before ?? '').split('\n')
  const b = String(after ?? '').split('\n')
  if (a.length > 2000 || b.length > 2000) {
    return {
      rows: [
        ...a.map((text, i) => ({ kind: 'del', text, oldNo: i + 1, newNo: null })),
        ...b.map((text, i) => ({ kind: 'add', text, oldNo: null, newNo: i + 1 })),
      ],
      added: b.length, removed: a.length, truncated: true,
    }
  }
  const dp = Array.from({ length: a.length + 1 },
    () => new Uint32Array(b.length + 1))
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1
        : Math.max(dp[i + 1][j], dp[i][j + 1])
  const rows = []
  let i = 0, j = 0, added = 0, removed = 0
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      rows.push({ kind: 'same', text: a[i], oldNo: i + 1, newNo: j + 1 })
      i++; j++
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      rows.push({ kind: 'del', text: a[i], oldNo: i + 1, newNo: null })
      i++; removed++
    } else {
      rows.push({ kind: 'add', text: b[j], oldNo: null, newNo: j + 1 })
      j++; added++
    }
  }
  while (i < a.length) {
    rows.push({ kind: 'del', text: a[i], oldNo: i + 1, newNo: null })
    i++; removed++
  }
  while (j < b.length) {
    rows.push({ kind: 'add', text: b[j], oldNo: null, newNo: j + 1 })
    j++; added++
  }
  return { rows, added, removed, truncated: false }
}
