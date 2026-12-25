// 原位 AI 第二批（P1）规则层：表设计/ER/高级/Redis/Mongo·ES/文件/监控/连接首页。
// 纯函数、无模型兜底；查不到的证据如实标注，不编造。结果形态同 ai-rules.js。
import { classifyError, connFailure, diskRisk, fixSql } from './ai-rules.js'
import { t as $t } from '../../locales/index.js'

const F = (level, text) => ({ level, text })
const snake = s => String(s || '').replace(/([a-z0-9])([A-Z])/g, '$1_$2')
  .replace(/[\s-]+/g, '_').toLowerCase()

// ① 表设计器：选中字段建议（类型/长度/索引/命名），草稿差异呈现
export function fieldAdvice(col = {}, ctx = {}) {
  const findings = [], patch = {}
  const name = String(col.name || '').trim()
  const type = String(col.data_type || '').toLowerCase()
  if (!name) return { findings: [F('info', $t('字段名为空，先填字段名再看建议'))] }
  const sn = snake(name)
  if (sn !== name) { patch.name = sn; findings.push(F('warn', $t('命名建议改为蛇形：{0} → {1}', [name, sn]))) }
  const suggest = (t, why, len) => {
    if (type !== t) { patch.data_type = t; findings.push(F('warn', $t('{0}，建议类型 {1}', [why, t]))) }
    if (len != null && String(col.length || '') !== String(len)) patch.length = len
  }
  if (/_id$/.test(sn) && !col.primary_key) suggest('bigint', $t('外键类字段'))
  else if (/(_at|_time|_date)$/.test(sn) && /varchar|text|char/.test(type)) suggest('datetime', $t('时间字段用字符串存'))
  else if (/^(is_|has_|can_)/.test(sn) && !/tinyint|boolean|bool|bit/.test(type)) suggest('tinyint', $t('布尔语义字段'), 1)
  else if (/(price|amount|money|balance|fee)/.test(sn) && /float|double|real/.test(type)) suggest('decimal', $t('金额用浮点会丢精度'), '12,2')
  else if (/email/.test(sn) && /varchar|char/.test(type) && Number(col.length || 0) < 128) {
    patch.length = 255; findings.push(F('info', $t('邮箱长度建议 255')))
  } else if (/(content|description|remark|detail)/.test(sn) && /varchar/.test(type) && Number(col.length || 0) <= 255)
    suggest('text', $t('长文本字段'))
  else if (/varchar/.test(type) && !col.length) { patch.length = 255; findings.push(F('warn', $t('varchar 未填长度，建议 255 或按实际收紧'))) }
  if (col.primary_key && col.nullable) findings.push(F('bad', $t('主键不应可空')))
  const indexed = (ctx.indexes || []).some(ix => (ix.columns || []).includes(name))
  if (/_id$/.test(sn) && !col.primary_key && !indexed)
    findings.push(F('info', $t('建议为 {0} 建普通索引（关联查询常用），在「索引」页签添加', [sn])))
  if (!col.comment) findings.push(F('info', $t('无字段注释，可用 AI 补全注释预览勾选写回')))
  if (!findings.length) findings.push(F('ok', $t('类型、命名与索引未发现明显问题')))
  const fmt = c => `${c.name || name} ${c.data_type || type || '?'}${c.length ? `(${c.length})` : ''}`
  const after = { ...col, ...patch }
  return { findings, patch,
    draft: Object.keys(patch).length
      ? { before: fmt(col), after: fmt(after), label: $t('字段建议草稿'), patch } : null }
}

// ① 保存前变更影响：original/current 为设计器 payload，statements 为真实预览
export function designImpact(original, current, statements = [], warnings = []) {
  const findings = []
  if (!original) findings.push(F('info', $t('新建表，无存量数据影响')))
  const cols = d => new Map((d?.columns || []).map(c => [c.original_name || c.name, c]))
  const before = cols(original), after = cols(current)
  for (const [k, c] of after) {
    const o = before.get(k)
    if (!o) { if (original) findings.push(F('info', $t('新增字段 {0}', [c.name]))); continue }
    if (o.name !== c.name) findings.push(F('warn', $t('字段改名 {0} → {1}，引用旧名的查询/视图会失效', [o.name, c.name])))
    if (String(o.data_type).toLowerCase() !== String(c.data_type).toLowerCase())
      findings.push(F('warn', $t('字段 {0} 类型 {1} → {2}，存量数据可能转换失败或截断', [c.name, o.data_type, c.data_type])))
    else if (Number(c.length) && Number(o.length) && Number(c.length) < Number(o.length))
      findings.push(F('bad', $t('字段 {0} 长度 {1} → {2}，超长存量会被截断', [c.name, o.length, c.length])))
    if (o.nullable && !c.nullable) findings.push(F('warn', $t('字段 {0} 改为非空，存量空值会让执行失败', [c.name])))
  }
  for (const [k, c] of before) if (!after.has(k))
    findings.push(F('bad', $t('删除字段 {0}，该列数据不可恢复', [c.name])))
  findings.push(F(statements.length ? 'info' : 'ok',
    statements.length ? $t('将执行 {0} 条语句（见 SQL 预览）', [statements.length]) : $t('暂无变更语句')))
  for (const w of warnings || []) findings.push(F('warn', String(w)))
  findings.push(F('info', $t('引用清单（查询/视图/自动化任务）未采集，改名与删字段前请自行核对')))
  return { findings }
}

// ① ER 图：选中表关系解读
export function erTable(table = {}, tables = [], relations = []) {
  const findings = []
  const name = table.name || ''
  const out = (table.foreign_keys || [])
  const incoming = tables.filter(t => t.name !== name
    && (t.foreign_keys || []).some(fk => fk.ref_table === name))
  const logical = relations.filter(r => r.from_table === name || r.to_table === name)
  findings.push(F('info', $t('{0}：{1} 字段，外键出 {2} 条、被引用 {3} 张表，逻辑关系 {4} 条', [name, (table.columns || []).length, out.length, incoming.length, logical.length])))
  if (!out.length && !incoming.length && !logical.length)
    findings.push(F('warn', $t('孤儿表：与图中其他表没有任何关系，确认是否废弃或漏连')))
  const seen = new Set()
  for (const fk of out) {
    const k = `${(fk.columns || []).join(',')}->${fk.ref_table}`
    if (seen.has(k)) findings.push(F('warn', $t('冗余外键：{0} 与已有外键指向相同列与表', [fk.name])))
    seen.add(k)
    if (!tables.some(t => t.name === fk.ref_table))
      findings.push(F('bad', $t('外键 {0} 引用的表 {1} 不在当前图中', [fk.name, fk.ref_table])))
  }
  const unconfirmed = logical.filter(r => r.origin === 'inferred')
  if (unconfirmed.length) findings.push(F('info', $t('{0} 条推断关系未确认，确认后才算数', [unconfirmed.length])))
  if (!(table.columns || []).some(c => c.primary_key)) findings.push(F('warn', $t('未识别到主键')))
  const noComment = (table.columns || []).filter(c => !c.comment).length
  if (noComment) findings.push(F('info', $t('{0} 个字段无注释，可原位补全', [noComment])))
  return { findings }
}

// ① ER 图：两表生成 JOIN 草稿（外键/逻辑关系优先，无关系只给推断标注）
export function erJoin(a = {}, b = {}, relations = []) {
  const rels = [
    ...(a.foreign_keys || []).map(fk => ({ from_table: a.name, from_columns: fk.columns,
      to_table: fk.ref_table, to_columns: fk.ref_columns, origin: 'fk' })),
    ...(b.foreign_keys || []).map(fk => ({ from_table: b.name, from_columns: fk.columns,
      to_table: fk.ref_table, to_columns: fk.ref_columns, origin: 'fk' })),
    ...relations]
  const hit = rels.find(r => (r.from_table === a.name && r.to_table === b.name)
    || (r.from_table === b.name && r.to_table === a.name))
  if (hit) {
    const on = (hit.from_columns || []).map((c, i) =>
      `a.${hit.from_table === a.name ? c : hit.to_columns[i]} = b.${hit.from_table === a.name ? hit.to_columns[i] : c}`).join(' AND ')
    const sql = `SELECT a.*, b.*\nFROM ${a.name} a\nJOIN ${b.name} b ON ${on}\nLIMIT 100`
    return { findings: [F('ok', hit.origin === 'fk' ? $t('按外键关系生成，草稿只预填/复制不执行') : $t('按逻辑关系生成，草稿只预填/复制不执行'))],
      draft: { before: '', after: sql, label: $t('JOIN 草稿') } }
  }
  const guess = (a.columns || []).find(c => /_id$/.test(c.name)
    && (b.columns || []).some(x => x.name === 'id'))
  if (guess) {
    const sql = `SELECT a.*, b.*\nFROM ${a.name} a\nJOIN ${b.name} b ON a.${guess.name} = b.id\nLIMIT 100`
    return { findings: [F('warn', $t('两表无已确认关系，按 {0} → id 推断，执行前务必核对', [guess.name]))],
      draft: { before: '', after: sql, label: $t('JOIN 草稿（推断）') } }
  }
  return { findings: [F('info', $t('两表无外键/逻辑关系，也无可推断的关联字段，未生成草稿'))] }
}

// ② 问题面板：模型修复草稿（规则 fix 优先，复杂问题给分类建议）
const PROBLEM_ADVICE = {
  'unknown-table': '表名不存在：核对库/模式与拼写，接近的表名已在草稿中替换',
  'unknown-column': '字段不存在：核对字段拼写与所属表',
  'select-star': '展开字段列表可减少回表与传输',
  'unqualified-column': '多表查询补表别名限定，避免歧义',
}
export function problemFix(sql = '', problem = {}) {
  const findings = [F(problem.severity === 'error' ? 'bad' : 'warn',
    problem.message || $t('未命名问题'))]
  if (PROBLEM_ADVICE[problem.code]) findings.push(F('info', $t(PROBLEM_ADVICE[problem.code])))
  const fix = problem.fix
  if (fix && Number.isFinite(fix.start) && fix.text != null) {
    const after = sql.slice(0, fix.start) + fix.text + sql.slice(fix.end)
    findings.push(F('info', fix.label || $t('规则修复草稿，应用后只填回编辑器不运行')))
    return { findings, draft: { before: sql, after, label: $t('修复草稿') } }
  }
  const base = fixSql(sql, problem.message || '')
  findings.push(...base.findings.filter(f => !f.text.startsWith('报错原文')))
  return { findings, draft: base.draft }
}

// ② 依赖节点解读：传递影响与失效风险
export function depNode(name = '', depLayers = [], impactLayers = [], brokenRefs = []) {
  const count = ls => ls.reduce((s, l) => s + (l.names || []).length, 0)
  const direct = impactLayers.find(l => l.depth === 1)?.names || []
  const findings = [
    F('info', $t('{0} 依赖 {1} 个对象（{2} 层），被 {3} 个对象依赖（{4} 层）', [name, count(depLayers), depLayers.length, count(impactLayers), impactLayers.length])),
  ]
  if (direct.length) findings.push(F(direct.length > 3 ? 'warn' : 'info',
    $t('直接影响 {0} 个：{1}，改结构先通知这些对象', [direct.length, direct.slice(0, 6).join('、') + (direct.length > 6 ? '…' : '')])))
  else findings.push(F('ok', $t('没有对象直接依赖它，变更波及面小')))
  const deep = impactLayers.filter(l => l.depth > 1)
  if (deep.length) findings.push(F('info', $t('传递影响再扩 {0} 个对象，失效会沿链传播', [count(deep)])))
  const mine = brokenRefs.filter(b => b.from === name || b.ref === name)
  if (mine.length) findings.push(F('bad', $t('{0} 条失效引用与它有关：{1}', [mine.length, mine.map(b => `${b.from}→${b.ref}`).join('、')])))
  return { findings }
}

// ② Git 提交前变更摘要：文件状态 + DDL 破坏性识别，草稿为提交说明
export function gitSummary(files = [], diffText = '') {
  const findings = []
  const byStatus = {}
  for (const f of files) byStatus[f.status || '?'] = (byStatus[f.status || '?'] || 0) + 1
  findings.push(F('info', $t('变更文件 {0} 个（{1}）', [files.length,
    Object.entries(byStatus).map(([k, v]) => `${k} ${v}`).join('、') || $t('无')])))
  const tables = [...String(diffText).matchAll(/\b(?:create|alter|drop)\s+table\s+(?:if\s+(?:not\s+)?exists\s+)?[`"[]?([\w.]+)/gi)]
    .map(m => m[1])
  if (tables.length) findings.push(F('info', $t('涉及表：{0}', [[...new Set(tables)].join('、')])))
  const destructive = /\b(drop\s+(table|column)|truncate\s+table|delete\s+from)\b/i.test(diffText)
  if (destructive) findings.push(F('bad', $t('差异含删表/删列/清空语句，属于破坏性变更，提交前再核对')))
  if (!diffText) findings.push(F('info', $t('未打开任一文件差异，破坏性判断无证据，先点文件看差异')))
  const msg = tables.length
    ? $t(destructive ? '破坏性变更：{0}' : '模型变更：{0}', [[...new Set(tables)].slice(0, 4).join('、')])
    : $t('模型变更：{0} 个文件', [files.length])
  return { findings, draft: files.length
    ? { before: '', after: msg, label: $t('提交说明草稿') } : null }
}

// ③ Redis 选中键 / 大 key 行内
const REDIS_TYPE = { string: '字符串/缓存值', hash: '哈希（对象字段）', list: '列表（队列）',
  set: '集合', zset: '有序集合（排行榜/延时队列）', stream: '流（消息）' }
export function redisKeyExplain(meta = {}) {
  const findings = [F('info', $t('{0}：{1}', [meta.key || $t('键'), REDIS_TYPE[meta.type] ? $t(REDIS_TYPE[meta.type]) : meta.type || $t('未知类型')]))]
  if (meta.ttl === -1) findings.push(F('warn', $t('无过期时间，缓存类键确认是否应设 TTL')))
  else if (meta.ttl === -2) findings.push(F('bad', $t('键不存在')))
  else if (meta.ttl != null) findings.push(F('ok', $t('剩余 TTL {0} 秒', [meta.ttl])))
  const bytes = meta.sizeBytes ?? meta.memory
  if (bytes != null && bytes > 10 * 1024 * 1024)
    findings.push(F('warn', $t('占用约 {0} MB，属大 key，建议拆分或归档', [(bytes / 1048576).toFixed(1)])))
  else if (bytes != null) findings.push(F('info', $t('占用约 {0} 字节', [bytes])))
  else findings.push(F('info', $t('内存占用未采集（MEMORY USAGE 未返回），不判断大小')))
  if (meta.length != null && meta.length > 10000)
    findings.push(F('warn', $t('元素数 {0}，全量读取会阻塞，分页/分批处理', [meta.length])))
  return { findings }
}
export function bigKeyRow(row = {}) {
  const base = redisKeyExplain({ key: row.key, type: row.type, ttl: row.ttl,
    sizeBytes: row.memory, length: row.length })
  const draft = { before: '', label: $t('归档/清理草稿（只复制，不执行）'),
    after: `# ${$t('先归档再清理，逐条确认后在控制台手动执行')}\nDUMP ${row.key}\n# UNLINK ${row.key}` }
  return { findings: [...base.findings,
    F('info', $t('草稿命令只复制不执行；也可建巡检任务定期复查大 key'))], draft }
}

// ③ Mongo / ES 查询解释
export function docQuery(kind = '', text = '') {
  const s = String(text || '').trim(), findings = []
  if (!s) return { findings: [F('info', $t('查询为空'))] }
  let draft = null
  if (kind === 'mongo') {
    if (/\.find\s*\(/.test(s)) findings.push(F('info', $t('find 查询')))
    if (/aggregate\s*\(/.test(s)) findings.push(F('info', $t('聚合管道，阶段顺序影响索引使用，$match 尽量靠前')))
    if (!/\$match|find\s*\(\s*\{[^}]/.test(s)) findings.push(F('warn', $t('无过滤条件，可能全集合扫描')))
    if (/regex[^}]*\^?\.\*/i.test(s) || /:\s*\/\.\*/.test(s)) findings.push(F('warn', $t('正则前导通配无法走普通索引')))
    if (/\.sort\s*\(/.test(s) && !/\.limit\s*\(/.test(s)) findings.push(F('warn', $t('sort 无 limit，大结果集排序成本高')))
    if (/\.find\s*\(/.test(s) && !/\.limit\s*\(/.test(s)) {
      draft = { before: s, after: s.replace(/;?\s*$/, '') + '.limit(100)', label: $t('改写草稿') }
      findings.push(F('info', $t('草稿已加 limit(100)，应用后只填回编辑器')))
    }
  } else {
    if (/match_all/.test(s) || /select\s+\*/i.test(s)) findings.push(F('warn', $t('全量匹配/SELECT *，确认是否需要全部字段与文档')))
    if (/wildcard[^}]*"\*/.test(s)) findings.push(F('warn', $t('wildcard 前导 * 无法走倒排索引，慢查询常见原因')))
    if (!/\bsize\b|\blimit\b/i.test(s)) {
      findings.push(F('warn', $t('未限制返回条数（size/LIMIT）')))
      if (/^\s*select/i.test(s)) draft = { before: s, after: s.replace(/;?\s*$/, '') + '\nLIMIT 100', label: $t('改写草稿') }
    }
    if (/\bsort\b|order\s+by/i.test(s)) findings.push(F('info', $t('带排序：排序字段需 keyword/数值类型，text 字段排序会报错或走 fielddata')))
  }
  findings.push(F('info', $t('现有索引未采集，索引建议需结合索引列表再判断')))
  if (findings.length <= 1) findings.push(F('ok', $t('未发现明显慢查询结构')))
  return { findings, draft }
}

// ④ 文件行内解读 / 传输失败 / 同步差异
const FILE_KIND = [[/\.log(\.\d+)?$/i, '日志文件'], [/node_modules/i, '依赖目录，可重装生成'],
  [/\.git(\/|$)/, 'Git 仓库数据，不要手动删'], [/cache/i, '缓存，可重建'],
  [/\.(zip|tar|gz|7z|rar)$/i, '压缩包'], [/\.(sql|dump|bak)$/i, '数据库备份/导出'],
  [/\.(conf|config|ini|ya?ml|toml|env)$/i, '配置文件，改前先备份'],
  [/\.(jpg|png|gif|mp4|mov)$/i, '媒体文件']]
export function fileExplain(file = {}, dir = '') {
  const path = `${dir}/${file.name || ''}`.replace(/\/+/g, '/')
  const hit = FILE_KIND.find(([re]) => re.test(path))
  const risk = diskRisk(path, file.size)
  return { findings: [
    F('info', $t('{0}：{1}{2}{3}', [file.name || path, file.dir ? $t('目录') : $t('文件'),
      hit ? `，${$t(hit[1])}` : '', file.size ? $t('，大小 {0}', [file.size]) : ''])),
    ...risk.findings,
    F('info', $t('占用增长无历史快照对比，未判断涨因')),
  ], level: risk.level }
}
export function transferFailure(task = {}) {
  const findings = classifyError(task.error || '').findings
  const err = String(task.error || '')
  let strategy = $t('先重试一次，仍失败看报错原文分类')
  if (/permission|denied/i.test(err)) strategy = $t('权限问题：改目标目录权限或换目录，重试无用')
  else if (/no space/i.test(err)) strategy = $t('目标磁盘满：清理空间后再重试')
  else if (/timed out|timeout|reset|broken pipe/i.test(err)) strategy = $t('网络中断：断点续传重试，必要时限速/降并发')
  else if (/not found|no such/i.test(err)) strategy = $t('源或目标路径不存在：核对路径后再重试')
  findings.push(F('info', $t('重试策略：{0}', [strategy])))
  return { findings, draft: { before: task.error || $t('失败'), after: strategy, label: $t('重试策略草稿') } }
}
export function syncDiff(summary = {}, items = []) {
  const findings = [F('info', $t('新增 {0} · 覆盖 {1} · 删除 {2} · 冲突 {3} · 一致 {4}',
    [summary.add || 0, summary.overwrite || 0, summary.delete || 0, summary.conflict || 0, summary.skip || 0]))]
  const conflicts = items.filter(i => i.action === 'conflict')
  for (const c of conflicts.slice(0, 5))
    findings.push(F('warn', $t('冲突 {0}：建议先「改名保留」双方，确认内容后再覆盖', [c.rel_path])))
  const timeOnly = items.filter(i => /时间|mtime|timestamp/i.test(i.reason || ''))
  if (timeOnly.length) findings.push(F('info', $t('{0} 项疑似仅时间戳差异，内容可能一致', [timeOnly.length])))
  if (summary.delete) findings.push(F('bad', $t('将删除 {0} 项，执行同步前逐条核对', [summary.delete])))
  if (!items.length) findings.push(F('info', $t('差异明细未加载，先生成对比计划')))
  return { findings }
}

// ⑤ 监控：时间段 / 进程 / 端口 / 告警
export function monitorRange(points = [], events = []) {
  const vals = k => points.map(p => p[k]).filter(v => Number.isFinite(v))
  const stat = k => { const v = vals(k); if (!v.length) return null
    const avg = v.reduce((a, b) => a + b, 0) / v.length
    return { avg, max: Math.max(...v) } }
  const cpu = stat('cpu'), mem = stat('mem')
  const findings = []
  if (!points.length) return { findings: [F('info', $t('该时间段无采样点'))] }
  if (cpu) findings.push(F(cpu.max >= 90 ? 'warn' : 'info',
    $t('CPU 平均 {0}%，峰值 {1}%', [cpu.avg.toFixed(1), cpu.max.toFixed(1)])))
  if (mem) findings.push(F(mem.max >= 90 ? 'warn' : 'info',
    $t('内存平均 {0}%，峰值 {1}%', [mem.avg.toFixed(1), mem.max.toFixed(1)])))
  findings.push(F(events.length ? 'warn' : 'ok',
    events.length ? $t('段内高占用事件 {0} 条', [events.length]) : $t('段内无高占用事件')))
  findings.push(F('info', $t('告警/任务运行/容器事件未与该时间轴对齐采集，不做关联断言')))
  return { findings }
}
export function processExplain(p = {}) {
  const findings = [F('info', $t('{0}（PID {1}）{2}', [p.name || $t('进程'), p.pid ?? $t('未知'),
    p.user ? $t('，用户 {0}', [p.user]) : '']))]
  if (String(p.status).toLowerCase() === 'zombie')
    findings.push(F('bad', $t('僵尸进程：父进程未回收，结束它本身无用，查父进程')))
  if (Number(p.cpu) >= 50) findings.push(F('warn', $t('CPU {0}%，持续高占用', [Number(p.cpu).toFixed(1)])))
  if (Number(p.memPct) >= 30) findings.push(F('warn', $t('内存占比 {0}%', [Number(p.memPct).toFixed(1)])))
  if (p.cmd) findings.push(F('info', $t('命令：{0}', [String(p.cmd).slice(0, 160)])))
  findings.push(F('info', $t('无历史基线对比，是否异常需结合平时占用判断；结束进程走现有确认')))
  return { findings }
}
const WELL_KNOWN = { 22: 'SSH', 80: 'HTTP', 443: 'HTTPS', 3306: 'MySQL', 5432: 'PostgreSQL',
  6379: 'Redis', 27017: 'MongoDB', 9200: 'Elasticsearch', 8080: 'HTTP 服务', 3389: 'RDP' }
export function portExplain(p = {}) {
  const findings = [F('info', $t('{0} {1}:{2} {3}{4}', [String(p.proto || '').toUpperCase(),
    p.localAddr || '*', p.localPort ?? '—', p.state || '', p.process ? $t('，进程 {0}', [p.process]) : '']))]
  if (WELL_KNOWN[p.localPort]) findings.push(F('info', $t('常见服务端口：{0}', [WELL_KNOWN[p.localPort]])))
  if (p.state === 'LISTEN' && /^(0\.0\.0\.0|\*|::)$/.test(String(p.localAddr || '*')))
    findings.push(F('warn', $t('监听全部网卡，对外暴露面大，确认防火墙与认证')))
  else if (p.state === 'LISTEN') findings.push(F('ok', $t('仅监听指定地址')))
  if (p.state === 'TIME_WAIT') findings.push(F('info', $t('TIME_WAIT 为连接正常回收状态，量大时看短连接频率')))
  if (!p.pid) findings.push(F('info', $t('占用进程未采集到（权限或平台限制）')))
  return { findings }
}
export function alertExplain(incident = {}) {
  const s = incident.snapshot || {}
  const findings = [F(incident.state === 'firing' ? 'bad' : 'warn',
    $t('{0} 当前 {1}，阈值 {2}，已触发 {3} 次', [incident.metric || $t('指标'),
    incident.value ?? $t('未知'), incident.threshold ?? $t('未知'), incident.count || 1]))]
  if (s.cpu != null || s.memory != null)
    findings.push(F('info', $t('快照 CPU {0}%，内存 {1}%，磁盘 {2}%', [s.cpu ?? '—', s.memory ?? '—', s.disk ?? '—'])))
  if (s.top_process) findings.push(F('info',
    $t('最耗资源进程 {0}（PID {1}，CPU {2}%）', [s.top_process.name, s.top_process.pid, s.top_process.cpu])))
  findings.push(F('info', $t('静默/确认走现有按钮；建巡检草稿不自动执行')))
  return { findings }
}

// ⑥ 首页卡 / 全局搜索结果状态
export function homeCard(item = {}) {
  const findings = [F(item.level === 'critical' || item.level === 'bad' ? 'bad' : 'info',
    item.title || $t('动态'))]
  if (item.body) findings.push(F('info', String(item.body).slice(0, 200)))
  if (item.prediction) findings.push(F('info', $t('预测：{0}{1}', [item.prediction,
    item.confidence ? $t('（置信度 {0}%）', [Math.round(item.confidence * 100)]) : ''])))
  if (item.evidence) findings.push(F('info', $t('依据：{0}', [String(item.evidence).slice(0, 200)])))
  if (item.kind === 'offline') findings.push(...connFailure(item.body || '').findings)
  return { findings }
}
export function searchStatus(item = {}) {
  const findings = [F('info', $t('{0}（{1}）', [item.name || $t('结果'), item.type || item.kind || $t('未知类型')]))]
  const sub = item.host || item.subtitle || item.path
  if (sub) findings.push(F('info', String(sub)))
  if (item.kind === 'container') findings.push(F('info', $t('容器实时状态未在此探测，打开容器页看最新状态')))
  else if (item.table || item.kind === 'table') findings.push(F('info', $t('表行数/大小未实时采集，打开表看真实数据')))
  else findings.push(F('info', $t('实时状态未在此探测，不凭搜索索引断言在线/离线')))
  return { findings }
}
