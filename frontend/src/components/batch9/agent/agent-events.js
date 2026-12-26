// Agent 工具调用事件适配层（纯逻辑，无 DOM 依赖，可单测）。
//
// 后端确切契约（lm-ai AgentEvent 经 ai-agent-data 通道，见 api/ai.js）：
//   { request_id, kind: 'thinking'|'content'|'step'|'tool_args'|'tool_start'|
//     'tool_result'|'approval_request'|'approval_resolved'|'chart'|
//     'fileChanges'|'diff'|'ssh-tunnel'|'todo'|'done'|'error', ... }
//   审批：approval_request { approval_id, tool_call_id, name, arguments,
//     reason, timeout_secs }，回传 ai_tool_approve(approvalId, approved)。
// mock 剧本与旧形态（type/event 判别、snake/camel 混排、payload 嵌套在
// data/payload/tool/approval 里）也经本层归一化，组件只认归一化后的卡片。
// 卡片类型：text / thinking / command / diff / fileChanges / chart /
// ssh-tunnel / generic。fileChanges 与 chart 为独立卡（过程折叠时仍可见）。

export const STANDALONE_TYPES = new Set(['fileChanges', 'chart', 'suggestion'])
export const TOOL_CARD_TYPES = new Set(['command', 'diff', 'ssh-tunnel', 'generic'])

const KIND_ALIASES = {
  thinking: 'thinking', reasoning: 'thinking', reasoning_delta: 'thinking',
  think: 'thinking', thought: 'thinking',
  text: 'text', content: 'text', delta: 'text', message: 'text', answer: 'text',
  tool_start: 'tool_start', tool_call: 'tool_start', tool_begin: 'tool_start',
  toolcall: 'tool_start', tool_use: 'tool_start', tool: 'tool_start',
  tool_update: 'tool_update', tool_progress: 'tool_update', tool_args: 'tool_args',
  tool_result: 'tool_result', tool_end: 'tool_result', tool_output: 'tool_result',
  tool_done: 'tool_result', tool_error: 'tool_result',
  chart: 'chart', filechanges: 'fileChanges', file_changes: 'fileChanges',
  files_changed: 'fileChanges', file_change: 'fileChanges',
  diff: 'diff', 'ssh-tunnel': 'ssh-tunnel', ssh_tunnel: 'ssh-tunnel', todo: 'todo',
  approval: 'approval', approval_request: 'approval',
  confirm: 'approval', permission: 'approval', permission_request: 'approval',
  approval_resolved: 'approval_resolved', approval_result: 'approval_resolved',
  context: 'context', context_inject: 'context', skill: 'skill', skills: 'skill',
  done: 'done', finish: 'done', complete: 'done', completed: 'done',
  error: 'error', cancelled: 'cancelled', canceled: 'cancelled', step: 'step',
}

const pick = (obj, keys) => {
  for (const k of keys) if (obj && obj[k] !== undefined && obj[k] !== null && obj[k] !== '') return obj[k]
  return undefined
}
const asObject = (v) => {
  if (v && typeof v === 'object') return v
  if (typeof v === 'string') { try { const p = JSON.parse(v); return p && typeof p === 'object' ? p : {} } catch { return {} } }
  return {}
}
const asText = (v) => {
  if (v === undefined || v === null) return ''
  if (typeof v === 'string') return v
  try { return JSON.stringify(v, null, 2) } catch { return String(v) }
}
const fmt = (t, key, params) => (t ? t(key, params) : key.replace(/\{(\d+)\}/g, (_, i) => params?.[i] ?? ''))

export function createAgentState(startedAt = Date.now()) {
  // status: running/done/partial/step_limit/cancelled/error（A07：终局不冒充成功）
  // stoppedReason: stop/step_limit/cancelled/error/…（后端 stopped_reason 原样保留）
  // usage 为全轮累计（后端 add_usage），lastUsage 为最后一轮（后端补字段后才有）
  return { status: 'running', stoppedReason: '', startedAt, endedAt: null,
    blocks: [], approvals: [], error: '', usage: null, lastUsage: null, currentStep: null, savedChars: 0 }
}

/** 工具名 → 卡片类型。explicit（后端给的 card_type/type）优先。 */
export function classifyTool(tool, explicit) {
  const ex = String(explicit || '').trim()
  if (['command', 'diff', 'fileChanges', 'chart', 'ssh-tunnel', 'generic', 'text', 'thinking'].includes(ex)) return ex
  if (ex === 'ssh_tunnel' || ex === 'tunnel') return 'ssh-tunnel'
  if (ex === 'file_changes' || ex === 'files_changed') return 'fileChanges'
  const n = String(tool || '').toLowerCase()
  if (/chart|plot|graph/.test(n)) return 'chart'
  if (/tunnel/.test(n)) return 'ssh-tunnel'
  if (/sql|query|redis_command|mongo/.test(n)) return 'generic'
  if (/^(shell|exec_|exec$|command|run_command|terminal|bash|bashoutput|killshell|ssh_exec)/.test(n) || /_exec$/.test(n)) return 'command'
  if (/^(edit|write)$|edit_file|write_file|patch|apply_diff|create_file/.test(n)) return 'diff'
  return 'generic'
}

const isSqlTool = (tool, args) => {
  const n = String(tool || '').toLowerCase()
  if (/ddl|create_table|describe|list_db|list_table|schema/.test(n)) return false
  return /sql|query|execute_sql|run_query/.test(n) || !!(args && (args.sql || args.query || args.statement))
}

/** 参考实现行首灰字前缀：Tool / Shell / Search / Edit / SQL / Table DDL / SSH Tunnel。 */
export function toolPrefix(tool, cardType, status, explicit) {
  if (explicit) return explicit
  const n = String(tool || '').toLowerCase()
  if (cardType === 'ssh-tunnel') return 'SSH Tunnel'
  if (cardType === 'command') return 'Shell'
  if (/ddl|create_table|describe_table|table_ddl/.test(n)) return 'Table DDL'
  if (/search|grep|find_|glob|websearch/.test(n)) return 'Search'
  if (cardType === 'diff' || /edit|write|patch/.test(n)) return 'Edit'
  if (isSqlTool(tool, null) && (status === 'running' || status === 'awaiting')) return 'SQL'
  return 'Tool'
}

export function diffStats(diff) {
  let additions = 0, deletions = 0
  for (const line of String(diff || '').split('\n')) {
    if (line.startsWith('+') && !line.startsWith('+++')) additions++
    else if (line.startsWith('-') && !line.startsWith('---')) deletions++
  }
  return { additions, deletions }
}

/** diff 文本 → 带类型行（add/del/ctx/hunk/meta），供详情代码块着色。 */
export function parseDiffLines(diff) {
  return String(diff || '').split('\n').map((text) => ({
    text,
    kind: text.startsWith('@@') ? 'hunk'
      : text.startsWith('+++') || text.startsWith('---') || text.startsWith('diff ') || text.startsWith('index ') ? 'meta'
      : text.startsWith('+') ? 'add' : text.startsWith('-') ? 'del' : 'ctx',
  }))
}


/** 过程卡展示形态：数据库/数据表文件卡、日志卡、命令终端框、文件卡、进度条。 */
export function toolDisplayKind(card) {
  const n = String(card?.tool || '').toLowerCase()
  if (card?.progress != null) return 'progress'
  if (/docker_logs|_logs$|log_tail|tail_log|journal/.test(n)) return 'logs'
  if (/execute_sql|db_table_ddl|list_db_objects|redis_command|mongo_query|^db_|get_table_ddl/.test(n)) return 'database'
  if (card?.type === 'command' || /^(bash|shell|docker_exec|ssh_exec)$/.test(n)) return 'command'
  if (card?.type === 'diff' || /^(read|write|edit|delete|move|copy|scp_upload|scp_download)$|_file$/.test(n)) return 'file'
  return 'generic'
}
export function parseTableName(card) {
  const args = card?.args || {}
  const direct = pick(args, ['table', 'table_name', 'collection', 'key'])
  if (direct) return String(direct)
  const sql = String(pick(args, ['sql', 'query', 'statement']) || '')
  return (sql.match(/\bfrom\s+[`"[]?([\w.]+)/i) || sql.match(/\b(?:into|update|table)\s+[`"[]?([\w.]+)/i) || [])[1] || ''
}
export function parseRowCount(card) {
  if (card?.rowCount != null) return Number(card.rowCount)
  const m = String(card?.output || '').match(/\((\d+) rows?\)|影响\s*(\d+)\s*行|(\d+)\s*rows? affected/i)
  const v = m && (m[1] ?? m[2] ?? m[3])
  return v == null ? null : Number(v)
}
export function countLogErrors(output) {
  return String(output || '').split('\n').filter(l => /\b(error|exception|failed|fatal)\b|错误|失败/i.test(l)).length
}
export function countLogLines(output) {
  const t = String(output || '').trim()
  return t ? t.split('\n').length : 0
}
// 来源/标签短文本：整段命令、Lua 脚本、长 SQL 绝不原样进胶囊——
// 命令类压成「命令名 ×次数」摘要，EVAL 只留脚本字数，其余超长截断；
// 全文保留在 detail 里供悬停查看（历史长来源渲染时同样收敛）。
const REDIS_COMMANDS = new Set(('GET SET MGET MSET HGET HSET HGETALL HMGET HDEL HEXISTS HLEN '
  + 'LPUSH RPUSH LPOP RPOP LLEN LRANGE LTRIM SADD SREM SMEMBERS SCARD SISMEMBER '
  + 'ZADD ZREM ZRANGE ZREVRANGE ZCARD ZSCORE ZRANGEBYSCORE XADD XLEN XRANGE XREAD '
  + 'SCAN TYPE TTL PTTL EXPIRE PERSIST EXISTS DEL KEYS DBSIZE INFO EVAL EVALSHA '
  + 'PING SELECT AUTH FLUSHDB FLUSHALL CONFIG SLOWLOG MONITOR '
  + 'SUBSCRIBE PUBLISH INCR DECR INCRBY APPEND STRLEN GETRANGE SETEX SETNX').split(' '))
export function truncateLabel(text, max = 42) {
  const t = String(text || '').replace(/\s+/g, ' ').trim()
  return t.length > max ? t.slice(0, max - 1) + '…' : t
}
/** 命令文本 → 短摘要：单条短命令原样；多条按命令名计数；EVAL 不带脚本正文。 */
export function summarizeCommandLabel(command, t) {
  const raw = String(command || '').trim()
  if (!raw) return ''
  // 脚本内含引号：贪婪匹配到「引号 + numkeys」为止，后面才是后续命令
  const evalMatch = raw.match(/^EVAL(?:SHA)?\s+["']([\s\S]*)["']\s+\d+(?:\s+([\s\S]*))?$/i)
    || raw.match(/^EVAL(?:SHA)?\s+["']([\s\S]*)["']\s*$/i)
  if (evalMatch) {
    const rest = String(evalMatch[2] || '').trim()
    const tail = rest ? ' · ' + summarizeCommandLabel(rest, t) : ''
    return fmt(t, 'EVAL · Lua 脚本 {0} 字', [evalMatch[1].length]) + tail
  }
  // 按行/分号拆多条；单行里连写多条时靠已知命令名识别
  const segments = raw.split(/[\n;]+/).map(x => x.trim()).filter(Boolean)
  const names = []
  for (const seg of segments) {
    const tokens = seg.split(/\s+/)
    const hitIdx = tokens.map((tok, i) => (REDIS_COMMANDS.has(tok.toUpperCase()) ? i : -1))
      .filter(i => i >= 0)
    // 单行连写多条：命令名出现 ≥3 次，或第 2 个命令名不在参数位（>1）
    if (hitIdx.length >= 3 || (hitIdx.length === 2 && hitIdx[1] > 1))
      names.push(...hitIdx.map(i => tokens[i].toUpperCase()))
    else if (hitIdx.length) names.push(tokens[hitIdx[0]].toUpperCase())
  }
  const single = segments.length === 1 && names.length <= 1
  if (single) return truncateLabel(raw)
  if (!names.length) return truncateLabel(raw)
  const counts = new Map()
  for (const n of names) counts.set(n, (counts.get(n) || 0) + 1)
  const parts = [...counts].map(([n, c]) => (c > 1 ? `${n} ×${c}` : n))
  const shown = parts.slice(0, 4).join(' · ')
  return parts.length > 4 ? shown + ' · ' + fmt(t, '等 {0} 条', [names.length]) : shown
}
const isCommandTool = (tool) => /redis_command|mongo_query/.test(String(tool || '').toLowerCase())

/** 引用来源：上下文注入项 + 已完成工具实际碰到的表/日志/文件，去重。
 *  label 恒为短标签，detail 保留全文供悬停。 */
export function deriveSources(state, t) {
  const out = [], seen = new Set()
  const push = (kind, label, detail) => {
    const full = String(detail || label || '').trim()
    const text = truncateLabel(label)
    if (!text || seen.has(kind + ':' + text)) return
    seen.add(kind + ':' + text)
    out.push({ kind, label: text, detail: full !== text ? full : '' })
  }
  for (const b of (Array.isArray(state?.blocks) ? state.blocks : [])) {
    if (!b || typeof b !== 'object') continue
    if (b.type === 'context' && b.status === 'done')
      for (const it of (Array.isArray(b.items) ? b.items : [])) if (it?.source) push(it.kind || 'context', it.source)
    if (!TOOL_CARD_TYPES.has(b.type) || b.status !== 'done') continue
    const kind = toolDisplayKind(b)
    if (kind === 'database') {
      const table = parseTableName(b)
      if (table) push('database', table + ' 表')
      else if (isCommandTool(b.tool)) {
        const cmd = String(pick(b.args, ['command', 'query', 'filter']) || b.summary || '')
        push('database', summarizeCommandLabel(cmd, t), cmd)
      } else push('database', b.args?.database || b.args?.schema || b.summary)
    }
    else if (kind === 'logs') push('logs', (b.args?.container || b.args?.container_id || b.args?.name || '') + ' 日志')
    else if (kind === 'file') push('file', String(b.args?.path || b.args?.file_path || b.summary || '').split('/').pop())
  }
  return out.slice(0, 8)
}

function deriveSummary(tool, cardType, args, raw, t) {
  const explicit = pick(raw, ['summary', 'title', 'label', 'description', 'desc'])
  if (explicit) return isCommandTool(tool) ? summarizeCommandLabel(explicit, t) : String(explicit)
  const sql = pick(args, ['sql', 'query', 'statement'])
  const n = String(tool || '').toLowerCase()
  if (/ddl|create_table|describe/.test(n)) {
    if (sql) return String(sql)
    const table = pick(args, ['table', 'table_name', 'name'])
    return table ? `SHOW CREATE TABLE ${table}` : tool
  }
  if (cardType === 'ssh-tunnel') {
    const local = pick(args, ['local', 'local_addr', 'bind', 'listen', 'local_host'])
      || (args.local_port ? `127.0.0.1:${args.local_port}` : '')
    const remote = pick(args, ['remote', 'target', 'remote_addr', 'destination'])
      || (args.remote_host ? `${args.remote_host}:${args.remote_port || ''}` : '')
    if (local && remote) return `${local} → ${remote}`
    return String(pick(args, ['name']) || tool)
  }
  if (cardType === 'command') return String(pick(args, ['command', 'cmd', 'script']) || tool)
  if (/search|grep|find_|glob/.test(n)) return String(pick(args, ['path', 'pattern', 'query', 'keyword']) || tool)
  if (cardType === 'diff') return String(pick(args, ['path', 'file', 'file_path', 'filename']) || tool)
  if (sql) return String(sql).replace(/\s+/g, ' ').trim()
  if (n === 'scp_upload') return `${args.local_path || ''} → ${args.remote_path || ''}`.trim()
  if (n === 'scp_download') return `${args.remote_path || ''} → ${args.local_path || ''}`.trim()
  if (n === 'list_db_objects') {
    const schema = pick(args, ['schema', 'database', 'db'])
    const table = pick(args, ['table', 'table_name'])
    if (schema && table) return `${tool} ${schema}.${table}`
    return schema ? `${tool} ${schema}` : tool
  }
  if (n === 'redis_command' || n === 'mongo_query')
    return summarizeCommandLabel(pick(args, ['command', 'query', 'filter']) || tool, t)
  if (n === 'webfetch') return String(pick(args, ['url']) || tool)
  if (n === 'websearch') return String(pick(args, ['query', 'keyword']) || tool)
  const hint = pick(args, ['path', 'table', 'database', 'schema', 'name', 'file', 'target', 'host', 'url', 'tunnel_id', 'pattern'])
  const hint2 = pick(args, ['destination', 'dest', 'remote_path', 'to'])
  if (hint && hint2) return `${tool} ${hint} → ${hint2}`
  if (hint) {
    const db = pick(args, ['database', 'db', 'schema'])
    const table = pick(args, ['table', 'table_name'])
    if (db && table) return `${tool} ${db}.${table}`
    return `${tool} ${hint}`
  }
  return String(tool || '')
}

function deriveRunningSummary(tool, args, raw, t) {
  const explicit = pick(raw, ['running_summary', 'runningSummary', 'progress', 'status_text', 'statusText'])
  if (explicit) return String(explicit)
  const sql = String(pick(args, ['sql', 'query', 'statement']) || '')
  if (sql) {
    const table = (sql.match(/\bfrom\s+[`"[]?([\w.]+)/i) || [])[1]
    const limit = (sql.match(/\blimit\s+(\d+)/i) || [])[1]
    if (table && limit) return fmt(t, '正在查询 {0} 表最近 {1} 行', [table, limit])
    if (table) return fmt(t, '正在查询 {0} 表', [table])
    return fmt(t, '正在执行 SQL')
  }
  const n = String(tool || '').toLowerCase()
  if (/ddl|create_table|describe/.test(n)) {
    const table = pick(args, ['table', 'table_name', 'name'])
    return table ? fmt(t, '正在查看 {0} 表结构', [table]) : fmt(t, '正在查看表结构')
  }
  if (/search|grep/.test(n)) return fmt(t, '正在搜索 {0}', [pick(args, ['path', 'pattern', 'query']) || ''])
  if (/edit|write|patch/.test(n)) return fmt(t, '正在修改 {0}', [pick(args, ['path', 'file']) || ''])
  if (/tunnel/.test(n)) return fmt(t, '正在建立 SSH 隧道')
  if (/shell|exec|command/.test(n)) return fmt(t, '正在执行命令')
  return fmt(t, '正在调用 {0}', [tool || ''])
}

/** 图表数值：无效/空值保留 null（A09：不以 0 伪造），真 0 保留 0。 */
const chartNum = (v) => {
  const raw = v && typeof v === 'object' ? pick(v, ['value', 'y', 'count']) : v
  if (raw === undefined || raw === null || raw === '') return null
  const n = Number(raw)
  return Number.isFinite(n) ? n : null
}

/** 图表数据归一化：兼容 {labels,values} / {categories,series} /
 *  [{label,value}] / ECharts option 形态。pie 保留（A09），未知类型原样
 *  保留由组件明示不支持，不静默变柱状图。 */
export function normalizeChart(rawChart, raw = {}) {
  const c = Array.isArray(rawChart) ? { data: rawChart } : asObject(rawChart)
  const option = asObject(c.option || raw.option)
  const src = Object.keys(option).length ? option : c
  let labels = pick(src, ['labels', 'categories', 'x', 'xAxisData'])
    || asObject(src.xAxis).data || []
  let series = []
  const rawSeries = pick(src, ['series', 'datasets'])
  if (Array.isArray(rawSeries)) {
    series = rawSeries.map((s) => {
      const o = asObject(s)
      return {
        name: String(pick(o, ['name', 'label']) || ''),
        type: String(pick(o, ['type']) || ''),
        data: (Array.isArray(o.data) ? o.data : Array.isArray(o.values) ? o.values : [])
          .map(chartNum),
      }
    })
    // ECharts pie 形态：series.data=[{name,value}] 且无 labels 时取 name 作标签
    if ((!Array.isArray(labels) || !labels.length) && Array.isArray(rawSeries[0]?.data)
      && rawSeries[0].data.some((v) => v && typeof v === 'object')) {
      labels = rawSeries[0].data.map((v) => String(pick(asObject(v), ['name', 'label']) ?? ''))
    }
  }
  const points = pick(src, ['data', 'points', 'rows', 'values'])
  if (!series.length && Array.isArray(points)) {
    if (points.length && points[0] && typeof points[0] === 'object' && !Array.isArray(points[0])) {
      labels = points.map((p) => String(pick(p, ['label', 'name', 'x', 'category']) ?? ''))
      series = [{ name: String(pick(src, ['series_name', 'seriesName', 'name']) || ''),
        type: '', data: points.map(chartNum) }]
    } else {
      series = [{ name: String(pick(src, ['series_name', 'seriesName', 'name']) || ''),
        type: '', data: points.map(chartNum) }]
    }
  }
  const titleObj = asObject(src.title)
  const chartType = String(pick(src, ['chart_type', 'chartType', 'type']) || series[0]?.type || 'bar').toLowerCase()
  return {
    title: String(pick(raw, ['title']) || pick(c, ['title']) || titleObj.text || ''),
    subtitle: String(pick(raw, ['subtitle', 'sub_title']) || pick(c, ['subtitle']) || titleObj.subtext || ''),
    chartType,
    labels: (Array.isArray(labels) ? labels : []).map(String),
    series,
    xName: String(pick(src, ['x_name', 'xName']) || asObject(src.xAxis).name || ''),
    yName: String(pick(src, ['y_name', 'yName']) || asObject(src.yAxis).name || ''),
  }
}

/** 文件变更身份键（A10）：operation/ledger 优先，其次 asset+scope+remote+path；
 *  同路径不同 asset/ledger 绝不合并。 */
export function fileChangeKey(f) {
  const path = String(f?.path || '')
  const asset = String(f?.asset_id ?? f?.assetId ?? '')
  if (f?.operation_id || f?.operationId)
    return `op:${f.operation_id || f.operationId}:${asset}:${path}`
  if (f?.ledger_id || f?.ledgerId)
    return `ledger:${f.ledger_id || f.ledgerId}:${asset}:${path}`
  return `path:${asset}:${String(f?.scope || '')}:${f?.remote ? 'remote' : 'local'}:${path}`
}
/** 是否可撤销：远端无账本记录不可撤销（禁用按钮，不得拿 path 去撤本机记录）。 */
export const fileChangeRevertable = (f) => !(f?.remote && !f?.ledger_id && !f?.ledgerId)

function normalizeFiles(raw) {
  const list = pick(raw, ['files', 'file_changes', 'fileChanges', 'changes']) || []
  return (Array.isArray(list) ? list : []).map((f) => {
    const o = asObject(f)
    const diff = String(pick(o, ['diff', 'patch']) || '')
    const stats = diff ? diffStats(diff) : null
    const file = {
      path: String(pick(o, ['path', 'file', 'file_path', 'name']) || ''),
      additions: pick(o, ['additions', 'add', 'added', 'insertions']) ?? stats?.additions ?? null,
      deletions: pick(o, ['deletions', 'del', 'deleted', 'removals']) ?? stats?.deletions ?? null,
      action: String(o.action || ''),
      diff,
      reverted: !!o.reverted,
      // A10 身份字段原样保留，撤销按 ledger_id 指向确切变更
      operation_id: String(pick(o, ['operation_id', 'operationId']) || ''),
      ledger_id: String(pick(o, ['ledger_id', 'ledgerId']) || ''),
      asset_id: String(pick(o, ['asset_id', 'assetId']) || ''),
      run_id: String(pick(o, ['run_id', 'runId']) || ''),
      remote: !!o.remote,
      scope: String(pick(o, ['scope']) || (o.remote ? 'remote' : 'local')),
      recoverable: o.recoverable ?? o.recoverability ?? null,
      bytes: o.bytes ?? null,
    }
    file.key = fileChangeKey(file)
    return file
  }).map((f) => ({ ...f,
    additions: f.additions == null ? null : Number(f.additions),
    deletions: f.deletions == null ? null : Number(f.deletions) })).filter((f) => f.path)
}

/** 原始事件 → 归一化事件（不改状态）。无法识别返回 null。 */
export function normalizeAgentEvent(raw) {
  if (!raw || typeof raw !== 'object') return null
  const nested = asObject(raw.data || raw.payload)
  const src = { ...nested, ...raw }
  let kindRaw = String(pick(src, ['kind', 'type', 'event', 'name']) || '').toLowerCase()
  // ai-chat-data 旧形态：只有 delta / reasoning_delta / done / error
  if (!kindRaw) {
    if (src.reasoning_delta) kindRaw = 'thinking'
    else if (src.delta) kindRaw = 'text'
    else if (src.error) kindRaw = 'error'
    else if (src.done) kindRaw = 'done'
  }
  if (kindRaw === 'tool' && /result|end|done|output/.test(String(src.phase || src.status || ''))) kindRaw = 'tool_result'
  const kind = KIND_ALIASES[kindRaw]
  if (!kind) return null
  const toolObj = asObject(src.tool && typeof src.tool === 'object' ? src.tool : src.call)
  const tool = String(pick(src, ['tool_name', 'toolName']) || (typeof src.tool === 'string' ? src.tool : '')
    || pick(toolObj, ['name', 'tool'])
    || (/^(tool_|approval)/.test(kind) ? pick(src, ['name']) : '') || '')
  const args = asObject(pick(src, ['args', 'arguments', 'input', 'params', 'parameters'])
    ?? pick(toolObj, ['args', 'arguments', 'input', 'params']))
  const id = String(pick(src, ['id', 'tool_call_id', 'toolCallId', 'call_id', 'callId', 'approval_id', 'approvalId'])
    || pick(toolObj, ['id']) || '')
  const indexRaw = pick(src, ['index', 'tool_index', 'toolIndex'])
  return { kind, src, tool, args, id,
    // tool_args 带 index（后端 AgentEvent::ToolArgs），tool_start/result 不带
    index: indexRaw === undefined || indexRaw === null || indexRaw === '' ? null : Number(indexRaw),
    requestId: String(pick(src, ['request_id', 'requestId', 'run_id', 'runId']) || ''),
    text: String(pick(src, ['text', 'delta', 'content', 'reasoning_delta', 'thinking']) || ''),
    output: asText(pick(src, ['output', 'result', 'detail', 'stdout', 'content_text'])
      ?? (kind === 'tool_result' ? src.content : undefined)),
    error: String(pick(src, ['error', 'error_message', 'message']) || ''),
  }
}

const sumOrNull = (files, key) => files.some((f) => f[key] != null)
  ? files.reduce((sum, f) => sum + (f[key] || 0), 0) : null

let seq = 0
const nextId = (p) => `${p}-${++seq}`

const TERMINAL_CARD = new Set(['done', 'error', 'denied', 'cancelled', 'unknown'])
const uniqueCardId = (state, base) => {
  if (!state.blocks.some((b) => b.id === base)) return base
  let n = 2
  while (state.blocks.some((b) => b.id === `${base}#${n}`)) n++
  return `${base}#${n}`
}

/**
 * 工具卡身份映射（A08）：
 * - tool_args 无 id：按 index 复用同一张 pending 卡（key=pending-index-N），
 *   不再每片新建一张虚假卡；跨 step 同 index 且旧卡已绑定/终局则新建。
 * - 后端补 id 的 tool_start/tool_result/approval：tool_start/result 不带
 *   index，按「最早未绑定 id 的 pending 卡」（同 step、工具名优先匹配）
 *   映射并更新其 id，不新建。
 * - 重复 provider call id：旧卡已终局时产生第二张独立卡（id 加 #N 后缀），
 *   不合并进已完成卡。
 * opts: { providerId, cardKey, reuseTerminal }（审批无 tool_call_id 时
 * providerId=''、cardKey=approval_id，之后 tool_start 仍可绑定该卡）。
 */
function upsertToolCard(state, ev, t, now, opts = {}) {
  const { src, tool, args } = ev
  const cardType = classifyTool(tool, pick(src, ['card_type', 'cardType', 'card']))
  const providerId = opts.providerId !== undefined ? String(opts.providerId || '') : String(ev.id || '')
  const sameStep = (b) => b.step == null || state.currentStep == null || b.step === state.currentStep
  const unboundPending = () => state.blocks.filter((b) => TOOL_CARD_TYPES.has(b.type)
    && !b.providerId && !TERMINAL_CARD.has(b.status) && sameStep(b))
  let card = null
  if (providerId) {
    card = state.blocks.find((b) => b.providerId === providerId
      && (opts.reuseTerminal || !TERMINAL_CARD.has(b.status))) || null
    if (!card && !opts.reuseTerminal) {
      // 补 id 绑定 pending：index 精确优先，其次工具名匹配的最早一张
      const pending = unboundPending()
      card = (ev.index != null && pending.find((b) => b.pendingIndex === ev.index))
        || pending.find((b) => tool && b.tool === tool)
        || pending.find((b) => !b.tool)
        || pending[0] || null
      if (card) {
        card.providerId = providerId
        // 更新 id 为 provider id（被占则加后缀）；approvalId 保留供审批回写
        if (!state.blocks.some((b) => b !== card && b.id === providerId)) card.id = providerId
      }
    }
  } else if (ev.index != null) {
    card = unboundPending().find((b) => b.pendingIndex === ev.index) || null
  } else if (opts.cardKey) {
    card = state.blocks.find((b) => b.id === opts.cardKey
      && (opts.reuseTerminal || !TERMINAL_CARD.has(b.status))) || null
  }
  if (!card) {
    const base = opts.cardKey || providerId
      || (ev.index != null ? `pending-index-${ev.index}` : nextId('tool'))
    card = { id: uniqueCardId(state, base), providerId, pendingIndex: ev.index ?? null,
      step: state.currentStep ?? null, type: cardType, tool, args,
      summary: '', runningSummary: '', status: 'running',
      detail: '', input: '', output: '', error: '', endReason: '',
      additions: null, deletions: null, diff: '', progress: null, rowCount: null, startedAt: now, endedAt: null }
    state.blocks.push(card)
  }
  if (ev.index != null && card.pendingIndex == null) card.pendingIndex = ev.index
  if (tool) card.tool = tool
  if (Object.keys(args).length) card.args = args
  if (cardType !== 'generic' || card.type === 'generic') card.type = cardType
  card.summary = deriveSummary(card.tool, card.type, card.args, src, t) || card.summary
  card.runningSummary = deriveRunningSummary(card.tool, card.args, src, t)
  card.prefix = toolPrefix(card.tool, card.type, card.status, pick(src, ['prefix']))
  card.isSql = isSqlTool(card.tool, card.args)
  const diff = String(pick(src, ['diff', 'patch']) || pick(args, ['diff', 'patch']) || '')
  if (diff) card.diff = diff
  const stats = card.diff ? diffStats(card.diff) : null
  const add = pick(src, ['additions', 'add']) ?? pick(args, ['additions', 'add'])
  const del = pick(src, ['deletions', 'del']) ?? pick(args, ['deletions', 'del'])
  card.additions = add !== undefined ? Number(add) : (stats ? stats.additions : card.additions)
  card.deletions = del !== undefined ? Number(del) : (stats ? stats.deletions : card.deletions)
  const input = pick(src, ['input_text', 'command', 'sql']) || pick(args, ['command', 'cmd', 'sql', 'query'])
  if (input && String(input) !== card.summary) card.input = String(input)
  return card
}

function appendTextBlock(state, type, text, now = Date.now()) {
  if (!text) return
  const last = state.blocks[state.blocks.length - 1]
  if (last && last.type === type) { last.text += text; last.endedAt = now }
  else state.blocks.push({ id: nextId(type), type, text, startedAt: now, endedAt: now })
}

/**
 * 把一个原始事件应用到状态（原地修改，Vue 响应式可直接用）。
 * opts: { now, t } t 为 i18n 翻译函数（缺省中文恒等）。
 * 返回归一化事件（approval 时含 .approval），无法识别返回 null。
 */
export function applyAgentEvent(state, raw, opts = {}) {
  // 历史恢复的 state 可能缺 blocks/approvals，后续 .some/.find/.push 会崩，先补齐
  if (!Array.isArray(state.blocks)) state.blocks = []
  if (!Array.isArray(state.approvals)) state.approvals = []
  const ev = normalizeAgentEvent(raw)
  if (!ev) return null
  const now = opts.now ?? Date.now()
  const t = opts.t
  const { src } = ev
  switch (ev.kind) {
    case 'thinking': appendTextBlock(state, 'thinking', ev.text, now); break
    case 'text': appendTextBlock(state, 'text', ev.text, now); break
    case 'step': {
      const step = Number(pick(src, ['step']))
      if (Number.isFinite(step)) state.currentStep = step
      if (src.usage) state.lastUsage = src.usage
      break
    }
    case 'tool_start': {
      const card = upsertToolCard(state, ev, t, now)
      card.status = 'running'
      card.awaitingResult = true
      card.prefix = toolPrefix(card.tool, card.type, card.status, pick(src, ['prefix']))
      break
    }
    case 'tool_args': {
      // 参数分片阶段先出运行行（无 id 按 index 复用），tool_start 补 id 绑定同卡
      const card = upsertToolCard(state, ev, t, now)
      if (!TERMINAL_CARD.has(card.status)) card.status = 'running'
      card.awaitingResult = true
      card.argsText = (card.argsText || '') + String(src.arguments_delta || '')
      break
    }
    case 'tool_update': {
      const card = upsertToolCard(state, ev, t, now, { reuseTerminal: true })
      if (ev.output) card.output = ev.output
      const prog = pick(src, ['progress', 'percent', 'percentage']) ?? asObject(src.card).progress
      if (prog != null && Number.isFinite(Number(prog)))
        card.progress = Math.max(0, Math.min(100, Math.round(Number(prog))))
      if (src.status === 'running' && !TERMINAL_CARD.has(card.status)) card.status = 'running'
      break
    }
    case 'tool_result': {
      const card = upsertToolCard(state, ev, t, now)
      card.awaitingResult = false
      card.status = ev.error || src.is_error || src.ok === false || src.success === false ? 'error' : 'done'
      if (src.duration_ms != null) card.durationMs = Number(src.duration_ms)
      const cardData = asObject(src.card)
      if (cardData.command && !card.input) card.input = String(cardData.command)
      if (cardData.exit_code != null) card.exitCode = cardData.exit_code
      const rc = pick(src, ['row_count', 'rows']) ?? pick(cardData, ['row_count', 'rows'])
      if (rc != null && Number.isFinite(Number(rc))) card.rowCount = Number(rc)
      if (card.progress != null && card.status === 'done') card.progress = 100
      card.error = ev.error || card.error
      if (ev.output) card.output = ev.output
      card.detail = String(pick(src, ['detail']) || card.detail || '')
      card.endedAt = now
      card.prefix = toolPrefix(card.tool, card.type, card.status, pick(src, ['prefix']))
      // 场景链建议卡：独立卡常驻可见（折叠过程也不藏），点卡才预填
      if (cardData.suggestion && card.status === 'done') {
        const sid = 'suggestion-' + card.id
        if (!state.blocks.some((b) => b.id === sid))
          state.blocks.push({ id: sid, type: 'suggestion',
            standalone: true, suggestion: cardData.suggestion })
      }
      break
    }
    case 'diff': {
      const card = upsertToolCard(state, { ...ev, tool: ev.tool || 'edit',
        args: { path: src.path || ev.args.path } }, t, now)
      card.type = 'diff'
      if (ev.output) card.output = ev.output
      card.status = src.status === 'running' ? 'running' : 'done'
      if (card.status === 'done') card.endedAt = now
      // diff 统计同步进文件变更卡对应行（后端 changes 本身不带增删数）；
      // A10：带身份字段按身份匹配，仅 path 时同路径多行不猜（避免串行）
      const filesBlock = state.blocks.find((b) => b.type === 'fileChanges')
      const diffKey = fileChangeKey({ path: src.path,
        operation_id: src.operation_id, ledger_id: src.ledger_id,
        asset_id: src.asset_id, remote: src.remote, scope: src.scope })
      const samePath = filesBlock?.files.filter((f) => f.path === src.path) || []
      const file = filesBlock?.files.find((f) => f.key === diffKey)
        || (samePath.length === 1 ? samePath[0] : null)
      if (file && card.diff) {
        file.diff = card.diff
        file.additions = card.additions; file.deletions = card.deletions
        filesBlock.additions = sumOrNull(filesBlock.files, 'additions')
        filesBlock.deletions = sumOrNull(filesBlock.files, 'deletions')
      }
      break
    }
    case 'ssh-tunnel': {
      const tunnel = asObject(src.tunnel)
      const card = upsertToolCard(state, { ...ev, tool: ev.tool || 'ssh_tunnel',
        args: { ...tunnel, ...ev.args } }, t, now)
      card.type = 'ssh-tunnel'
      card.status = tunnel.status === 'running' || tunnel.running ? 'running' : 'done'
      if (tunnel.status) card.output = String(tunnel.status)
      break
    }
    case 'todo': {
      const todos = Array.isArray(src.todos) ? src.todos : []
      const doneCount = todos.filter((x) => asObject(x).status === 'completed').length
      const card = upsertToolCard(state, { ...ev, id: ev.id || 'todo', tool: 'todo_write',
        src: { ...src, summary: fmt(t, '任务清单 {0}/{1} 已完成', [doneCount, todos.length]) } }, t, now,
        { reuseTerminal: true })
      card.output = todos.map((x) => {
        const o = asObject(x)
        const mark = o.status === 'completed' ? '☑' : o.status === 'in_progress' ? '◐' : '☐'
        return `${mark} ${o.content || ''}`
      }).join('\n')
      card.progress = todos.length ? Math.round(doneCount / todos.length * 100) : null
      card.status = 'done'
      break
    }
    case 'fileChanges': {
      // 多次编辑事件合并进同一张独立卡（参考实现形态）；行按 A10 身份键
      // 聚合：同 operation/ledger 重发只更新不累加，无身份同 asset+path
      // 的多次编辑累加增删数；同路径不同 asset/ledger 分行保留。
      const files = normalizeFiles(src)
      const id = ev.id || 'fileChanges'
      const existing = state.blocks.find((b) => b.id === id)
      const block = existing || { id, type: 'fileChanges', standalone: true, files: [] }
      if (!Array.isArray(block.files)) block.files = []
      for (const f of files) {
        const sameTarget = (x) => x.path === f.path && x.asset_id === f.asset_id
          && x.scope === f.scope && !!x.remote === !!f.remote
        let old = block.files.find((x) => x.key === f.key)
        if (!old && (f.operation_id || f.ledger_id))
          // 身份后到：并入此前无身份的同目标行并升级其身份，不重复出行
          old = block.files.find((x) => sameTarget(x) && !x.operation_id && !x.ledger_id)
        if (!old && !f.operation_id && !f.ledger_id) {
          const candidates = block.files.filter(sameTarget)
          if (candidates.length === 1) old = candidates[0]
        }
        if (old) {
          const sameIdentity = !!(f.operation_id || f.ledger_id)
          if (f.additions != null)
            old.additions = sameIdentity ? f.additions : (old.additions || 0) + f.additions
          if (f.deletions != null)
            old.deletions = sameIdentity ? f.deletions : (old.deletions || 0) + f.deletions
          if (f.diff) old.diff = f.diff
          if (f.action) old.action = f.action
          for (const k of ['operation_id', 'ledger_id', 'asset_id', 'run_id', 'scope'])
            if (f[k]) old[k] = f[k]
          if (f.remote) old.remote = true
          if (f.recoverable != null) old.recoverable = f.recoverable
          if (f.bytes != null) old.bytes = f.bytes
          old.key = fileChangeKey(old)
        } else block.files.push(f)
      }
      block.additions = sumOrNull(block.files, 'additions')
      block.deletions = sumOrNull(block.files, 'deletions')
      if (!existing) state.blocks.push(block)
      break
    }
    case 'chart': {
      const chart = normalizeChart(pick(src, ['chart', 'data']) ?? src, src)
      const id = ev.id || nextId('chart')
      const existing = state.blocks.find((b) => b.id === id)
      const block = existing || { id, type: 'chart', standalone: true }
      Object.assign(block, chart)
      if (!existing) state.blocks.push(block)
      break
    }
    case 'context': {
      const items = Array.isArray(src.items) ? src.items : []
      let block = state.blocks.find((b) => b.type === 'context')
      if (!block) { block = { id: 'context', type: 'context', status: 'running', items: [], startedAt: now, endedAt: null }; state.blocks.unshift(block) }
      block.status = src.status === 'error' ? 'error' : src.status === 'done' ? 'done' : 'running'
      if (items.length) block.items = items
      if (src.detail) block.detail = String(src.detail)
      if (block.status !== 'running') block.endedAt = now
      break
    }
    case 'skill': {
      const skills = Array.isArray(src.skills) ? src.skills : []
      let block = state.blocks.find((b) => b.type === 'skill')
      if (!block) {
        block = { id: 'skill', type: 'skill', skills: [], startedAt: now }
        const ci = state.blocks.findIndex((b) => b.type === 'context')
        state.blocks.splice(ci + 1, 0, block)
      }
      if (skills.length) block.skills = skills
      break
    }
    case 'approval': {
      const ap = asObject(src.approval)
      const apArgs = asObject(pick(ap, ['args', 'input', 'arguments']) ?? ev.args)
      const apTool = String(pick(ap, ['tool', 'tool_name', 'name']) || ev.tool || '')
      const approval = {
        id: String(pick(ap, ['id', 'approval_id']) || pick(src, ['approval_id']) || ev.id || nextId('approval')),
        toolCallId: String(pick(ap, ['tool_call_id']) || pick(src, ['tool_call_id']) || ''),
        tool: apTool,
        summary: String(pick(ap, ['summary', 'title']) || pick(src, ['summary', 'title'])
          || deriveSummary(apTool, classifyTool(apTool), apArgs, {}, t)),
        detail: asText(pick(ap, ['detail', 'command', 'sql', 'input']) || pick(src, ['detail', 'command', 'sql'])
          || pick(apArgs, ['command', 'sql', 'query'])
          || (Object.keys(apArgs).length ? JSON.stringify(apArgs, null, 2) : '')),
        reason: String(pick(ap, ['reason', 'risk', 'message']) || pick(src, ['reason', 'risk']) || ''),
        args: apArgs,
        timeoutSecs: Number(pick(ap, ['timeout_secs']) ?? src.timeout_secs ?? 0) || null,
        status: 'pending',
      }
      if (!state.approvals.some((a) => a.id === approval.id)) state.approvals.push(approval)
      ev.approval = approval
      // 审批对应的工具行先以「等待审批」蓝字形态出现；有 tool_call_id 时
      // 绑定已有 pending 卡，无则以 approval_id 为卡 key、providerId 留空
      // 等 tool_start 补 id 绑定（A08）
      if (approval.tool || approval.summary) {
        const card = upsertToolCard(state, { ...ev, id: approval.toolCallId || approval.id, tool: approval.tool,
          args: approval.args, src: { ...src, summary: approval.summary || undefined,
          running_summary: approval.summary || undefined } }, t, now,
          { providerId: approval.toolCallId, cardKey: approval.toolCallId || approval.id })
        card.status = 'awaiting'
        card.awaitingResult = true
        card.approvalId = approval.id
        card.prefix = toolPrefix(card.tool, card.type, card.status)
      }
      break
    }
    case 'approval_resolved': {
      const id = String(pick(src, ['approval_id', 'approvalId']) || ev.id || '')
      resolveApproval(state, id, String(pick(src, ['decision']) || (src.approved === false ? 'deny' : 'allow')))
      break
    }
    case 'done': case 'error': case 'cancelled': {
      // A07：保留 stoppedReason，终局状态区分 done/partial/step_limit/
      // cancelled/error；已终局后到达的合成终局（invoke 返回兜底）不覆盖
      // 真实终局（如 step_limit 不得被随后的普通 done 冲掉）。
      if (state.status !== 'running') break
      const reason = String(pick(src, ['stopped_reason', 'stoppedReason'])
        || (ev.kind === 'cancelled' ? 'cancelled' : ev.kind === 'error' ? 'error' : 'stop'))
      state.stoppedReason = reason
      state.endedAt = now
      if (ev.error) state.error = ev.error
      if (src.usage) state.usage = src.usage
      const saved = Number(pick(src, ['saved_chars', 'savedChars']) || 0)
      if (saved > 0) state.savedChars = saved
      const lastUsage = pick(src, ['last_usage', 'lastUsage', 'context_usage', 'contextUsage'])
      if (lastUsage) state.lastUsage = lastUsage
      // 未收到 tool_result 的卡绝不标 done：审批 pending→cancelled；
      // 其余按终局原因标 cancelled（用户停止）/unknown（结果未知）并带原因。
      // ssh-tunnel 等非 awaitingResult 的存活卡不误伤。
      let unfinished = 0
      for (const b of state.blocks) {
        if (!TOOL_CARD_TYPES.has(b.type)) continue
        if (b.status === 'awaiting') {
          b.status = 'cancelled'; b.endReason = 'approval_cancelled'
          b.awaitingResult = false; b.endedAt = now; unfinished++
          b.prefix = toolPrefix(b.tool, b.type, b.status)
        } else if (b.status === 'running' && b.awaitingResult) {
          b.status = reason === 'cancelled' ? 'cancelled' : 'unknown'
          b.endReason = reason === 'stop' ? 'no_tool_result' : reason
          b.awaitingResult = false; b.endedAt = now; unfinished++
          b.prefix = toolPrefix(b.tool, b.type, b.status)
        }
      }
      state.approvals = []
      state.status = ev.kind === 'error' || reason === 'error' ? 'error'
        : reason === 'cancelled' ? 'cancelled'
        : reason === 'step_limit' ? 'step_limit'
        : unfinished ? 'partial' : 'done'
      break
    }
  }
  return ev
}

/** 用户作出审批决定后回写状态：拒绝→工具行 denied，允许→running。 */
export function resolveApproval(state, approvalId, decision) {
  if (!Array.isArray(state.approvals)) state.approvals = []
  if (!Array.isArray(state.blocks)) state.blocks = []
  const i = state.approvals.findIndex((a) => a.id === approvalId)
  if (i >= 0) state.approvals.splice(i, 1)
  const card = state.blocks.find((b) => b.approvalId === approvalId || b.id === approvalId)
  if (card && card.status === 'awaiting') {
    card.status = decision === 'deny' ? 'denied' : 'running'
    if (decision === 'deny') { card.awaitingResult = false; card.endReason = 'denied' }
    card.prefix = toolPrefix(card.tool, card.type, card.status)
  }
}

/** 连续工具卡归为一个「操作集」组；thinking/text/独立卡打断分组。 */
export function groupBlocks(blocks) {
  const groups = []
  for (const b of (Array.isArray(blocks) ? blocks : [])) {
    if (!b || typeof b !== 'object') continue
    if (TOOL_CARD_TYPES.has(b.type)) {
      const last = groups[groups.length - 1]
      if (last && last.kind === 'ops') last.cards.push(b)
      else groups.push({ kind: 'ops', id: 'ops-' + b.id, cards: [b] })
    } else {
      groups.push({ kind: b.type, id: b.id, block: b })
    }
  }
  return groups
}

/** 操作集摘要计数：SQL 条数 + 其他操作数（参考实现「1 条 SQL，1 个其他操作」）。 */
export function opSummary(cards) {
  const list = Array.isArray(cards) ? cards : []
  const sql = list.filter((c) => c?.isSql).length
  return { sql, other: list.length - sql, total: list.length }
}

/** 时长 → [{v, unit}]，unit 为中文源串（秒/分/时），组件走 $t。 */
export function formatDurationParts(ms) {
  const totalSec = Math.max(0, Math.round((ms || 0) / 1000))
  if (totalSec < 60) return [{ v: totalSec, unit: '秒' }]
  const min = Math.floor(totalSec / 60), sec = totalSec % 60
  if (min < 60) return sec ? [{ v: min, unit: '分' }, { v: sec, unit: '秒' }] : [{ v: min, unit: '分' }]
  const hour = Math.floor(min / 60), restMin = min % 60
  return restMin ? [{ v: hour, unit: '时' }, { v: restMin, unit: '分' }] : [{ v: hour, unit: '时' }]
}

export const hasProcess = (state) => !!state && Array.isArray(state.blocks) && state.blocks.some((b) => !STANDALONE_TYPES.has(b.type) && b.type !== 'text')
