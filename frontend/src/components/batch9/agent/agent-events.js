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

export const STANDALONE_TYPES = new Set(['fileChanges', 'chart'])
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
  done: 'done', finish: 'done', complete: 'done', completed: 'done',
  error: 'error', cancelled: 'cancelled', canceled: 'cancelled',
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
  return { status: 'running', startedAt, endedAt: null, blocks: [], approvals: [], error: '' }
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

function deriveSummary(tool, cardType, args, raw) {
  const explicit = pick(raw, ['summary', 'title', 'label', 'description', 'desc'])
  if (explicit) return String(explicit)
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
  if (n === 'redis_command' || n === 'mongo_query') return String(pick(args, ['command', 'query', 'filter']) || tool)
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

/** 图表数据归一化：兼容 {labels,values} / {categories,series} /
 *  [{label,value}] / ECharts option 形态。 */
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
          .map((v) => (v && typeof v === 'object' ? Number(pick(v, ['value', 'y'])) || 0 : Number(v) || 0)),
      }
    })
  }
  const points = pick(src, ['data', 'points', 'rows', 'values'])
  if (!series.length && Array.isArray(points)) {
    if (points.length && points[0] && typeof points[0] === 'object' && !Array.isArray(points[0])) {
      labels = points.map((p) => String(pick(p, ['label', 'name', 'x', 'category']) ?? ''))
      series = [{ name: String(pick(src, ['series_name', 'seriesName', 'name']) || ''),
        type: '', data: points.map((p) => Number(pick(p, ['value', 'y', 'count'])) || 0) }]
    } else {
      series = [{ name: String(pick(src, ['series_name', 'seriesName', 'name']) || ''),
        type: '', data: points.map((v) => Number(v) || 0) }]
    }
  }
  const titleObj = asObject(src.title)
  const chartType = String(pick(src, ['chart_type', 'chartType', 'type']) || series[0]?.type || 'bar').toLowerCase()
  return {
    title: String(pick(raw, ['title']) || pick(c, ['title']) || titleObj.text || ''),
    subtitle: String(pick(raw, ['subtitle', 'sub_title']) || pick(c, ['subtitle']) || titleObj.subtext || ''),
    chartType: chartType === 'line' ? 'line' : 'bar',
    labels: (Array.isArray(labels) ? labels : []).map(String),
    series,
    xName: String(pick(src, ['x_name', 'xName']) || asObject(src.xAxis).name || ''),
    yName: String(pick(src, ['y_name', 'yName']) || asObject(src.yAxis).name || ''),
  }
}

function normalizeFiles(raw) {
  const list = pick(raw, ['files', 'file_changes', 'fileChanges', 'changes']) || []
  return (Array.isArray(list) ? list : []).map((f) => {
    const o = asObject(f)
    const diff = String(pick(o, ['diff', 'patch']) || '')
    const stats = diff ? diffStats(diff) : null
    return {
      path: String(pick(o, ['path', 'file', 'file_path', 'name']) || ''),
      additions: pick(o, ['additions', 'add', 'added', 'insertions']) ?? stats?.additions ?? null,
      deletions: pick(o, ['deletions', 'del', 'deleted', 'removals']) ?? stats?.deletions ?? null,
      action: String(o.action || ''),
      diff,
      reverted: !!o.reverted,
    }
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
  return { kind, src, tool, args, id,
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

function upsertToolCard(state, ev, t, now) {
  const { src, tool, args } = ev
  const cardType = classifyTool(tool, pick(src, ['card_type', 'cardType', 'card']))
  let card = ev.id ? state.blocks.find((b) => b.id === ev.id) : null
  if (!card) {
    card = { id: ev.id || nextId('tool'), type: cardType, tool, args,
      summary: '', runningSummary: '', status: 'running',
      detail: '', input: '', output: '', error: '',
      additions: null, deletions: null, diff: '', startedAt: now, endedAt: null }
    state.blocks.push(card)
  }
  if (tool) card.tool = tool
  if (Object.keys(args).length) card.args = args
  if (cardType !== 'generic' || card.type === 'generic') card.type = cardType
  card.summary = deriveSummary(card.tool, card.type, card.args, src) || card.summary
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

function appendTextBlock(state, type, text) {
  if (!text) return
  const last = state.blocks[state.blocks.length - 1]
  if (last && last.type === type) last.text += text
  else state.blocks.push({ id: nextId(type), type, text })
}

/**
 * 把一个原始事件应用到状态（原地修改，Vue 响应式可直接用）。
 * opts: { now, t } t 为 i18n 翻译函数（缺省中文恒等）。
 * 返回归一化事件（approval 时含 .approval），无法识别返回 null。
 */
export function applyAgentEvent(state, raw, opts = {}) {
  const ev = normalizeAgentEvent(raw)
  if (!ev) return null
  const now = opts.now ?? Date.now()
  const t = opts.t
  const { src } = ev
  switch (ev.kind) {
    case 'thinking': appendTextBlock(state, 'thinking', ev.text); break
    case 'text': appendTextBlock(state, 'text', ev.text); break
    case 'tool_start': {
      const card = upsertToolCard(state, ev, t, now)
      card.status = 'running'
      card.prefix = toolPrefix(card.tool, card.type, card.status, pick(src, ['prefix']))
      break
    }
    case 'tool_args': {
      // 参数分片阶段先出运行行，tool_start 到达后同 id 补全参数
      const card = upsertToolCard(state, ev, t, now)
      card.status = 'running'
      card.argsText = (card.argsText || '') + String(src.arguments_delta || '')
      break
    }
    case 'tool_update': {
      const card = upsertToolCard(state, ev, t, now)
      if (ev.output) card.output = ev.output
      break
    }
    case 'tool_result': {
      const card = upsertToolCard(state, ev, t, now)
      card.status = ev.error || src.is_error || src.ok === false || src.success === false ? 'error' : 'done'
      if (src.duration_ms != null) card.durationMs = Number(src.duration_ms)
      const cardData = asObject(src.card)
      if (cardData.command && !card.input) card.input = String(cardData.command)
      if (cardData.exit_code != null) card.exitCode = cardData.exit_code
      card.error = ev.error || card.error
      if (ev.output) card.output = ev.output
      card.detail = String(pick(src, ['detail']) || card.detail || '')
      card.endedAt = now
      card.prefix = toolPrefix(card.tool, card.type, card.status, pick(src, ['prefix']))
      break
    }
    case 'diff': {
      const card = upsertToolCard(state, { ...ev, tool: ev.tool || 'edit',
        args: { path: src.path || ev.args.path } }, t, now)
      card.type = 'diff'
      if (ev.output) card.output = ev.output
      card.status = src.status === 'running' ? 'running' : 'done'
      if (card.status === 'done') card.endedAt = now
      // diff 统计同步进文件变更卡对应行（后端 changes 本身不带增删数）
      const filesBlock = state.blocks.find((b) => b.type === 'fileChanges')
      const file = filesBlock?.files.find((f) => f.path === src.path)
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
        src: { ...src, summary: fmt(t, '任务清单 {0}/{1} 已完成', [doneCount, todos.length]) } }, t, now)
      card.output = todos.map((x) => {
        const o = asObject(x)
        const mark = o.status === 'completed' ? '☑' : o.status === 'in_progress' ? '◐' : '☐'
        return `${mark} ${o.content || ''}`
      }).join('\n')
      card.status = 'done'
      break
    }
    case 'fileChanges': {
      // 多次编辑事件合并进同一张独立卡（参考实现形态），同路径累加/更新
      const files = normalizeFiles(src)
      const id = ev.id || 'fileChanges'
      const existing = state.blocks.find((b) => b.id === id)
      const block = existing || { id, type: 'fileChanges', standalone: true, files: [] }
      for (const f of files) {
        const old = block.files.find((x) => x.path === f.path)
        if (old) {
          if (f.additions != null) old.additions = (old.additions || 0) + f.additions
          if (f.deletions != null) old.deletions = (old.deletions || 0) + f.deletions
          if (f.diff) old.diff = f.diff
          if (f.action) old.action = f.action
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
    case 'approval': {
      const ap = asObject(src.approval)
      const apArgs = asObject(pick(ap, ['args', 'input', 'arguments']) ?? ev.args)
      const apTool = String(pick(ap, ['tool', 'tool_name', 'name']) || ev.tool || '')
      const approval = {
        id: String(pick(ap, ['id', 'approval_id']) || pick(src, ['approval_id']) || ev.id || nextId('approval')),
        toolCallId: String(pick(ap, ['tool_call_id']) || pick(src, ['tool_call_id']) || ''),
        tool: apTool,
        summary: String(pick(ap, ['summary', 'title']) || pick(src, ['summary', 'title'])
          || deriveSummary(apTool, classifyTool(apTool), apArgs, {})),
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
      // 审批对应的工具行先以「等待审批」蓝字形态出现
      if (approval.tool || approval.summary) {
        const card = upsertToolCard(state, { ...ev, id: approval.toolCallId || approval.id, tool: approval.tool,
          args: approval.args, src: { ...src, summary: approval.summary || undefined,
          running_summary: approval.summary || undefined } }, t, now)
        card.status = 'awaiting'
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
      state.status = ev.kind === 'done'
        ? (src.stopped_reason === 'cancelled' ? 'cancelled' : 'done') : ev.kind
      state.endedAt = now
      if (ev.error) state.error = ev.error
      for (const b of state.blocks) {
        if (TOOL_CARD_TYPES.has(b.type) && (b.status === 'running' || b.status === 'awaiting')) {
          b.status = ev.kind === 'error' ? 'error' : 'done'
          b.endedAt = now
          b.prefix = toolPrefix(b.tool, b.type, b.status)
        }
      }
      break
    }
  }
  return ev
}

/** 用户作出审批决定后回写状态：拒绝→工具行 denied，允许→running。 */
export function resolveApproval(state, approvalId, decision) {
  const i = state.approvals.findIndex((a) => a.id === approvalId)
  if (i >= 0) state.approvals.splice(i, 1)
  const card = state.blocks.find((b) => b.approvalId === approvalId || b.id === approvalId)
  if (card && card.status === 'awaiting') {
    card.status = decision === 'deny' ? 'denied' : 'running'
    card.prefix = toolPrefix(card.tool, card.type, card.status)
  }
}

/** 连续工具卡归为一个「操作集」组；thinking/text/独立卡打断分组。 */
export function groupBlocks(blocks) {
  const groups = []
  for (const b of blocks || []) {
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
  const sql = (cards || []).filter((c) => c.isSql).length
  return { sql, other: (cards || []).length - sql, total: (cards || []).length }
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

export const hasProcess = (state) => !!state && state.blocks.some((b) => !STANDALONE_TYPES.has(b.type) && b.type !== 'text')
