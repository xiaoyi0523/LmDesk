// 原位 AI 规则层：无模型时兜底，有模型时先行。纯函数，可单测。
// 每条 finding: {level:'ok'|'warn'|'bad'|'info', text}
// 结果: {findings:[], draft:{before,after,label}|null, prefill:{text,label,danger:[]}|null}
const F = (level, text) => ({ level, text })
const has = (s, re) => re.test(s || '')

export function explainSql(sql = '') {
  const s = sql.trim(); const out = []
  if (!s) return { findings: [F('info', '未选中 SQL')] }
  const verb = (s.match(/^\s*(\w+)/) || [])[1]?.toUpperCase() || ''
  out.push(F('info', `语句类型：${verb || '未知'}`))
  const tables = [...s.matchAll(/\b(?:from|join|into|update)\s+[`"[]?([\w.]+)/gi)].map(m => m[1])
  if (tables.length) out.push(F('info', `涉及表：${[...new Set(tables)].join('、')}`))
  if (has(s, /\bselect\s+\*/i)) out.push(F('warn', 'SELECT * 拉取全部列，建议只查需要的列'))
  if (verb === 'SELECT' && !has(s, /\bwhere\b/i) && !has(s, /\blimit\b/i))
    out.push(F('warn', '无 WHERE 也无 LIMIT，可能全表扫描并返回大量行'))
  if (has(s, /\bwhere\b[^;]*\b(or)\b/i)) out.push(F('warn', 'WHERE 中含 OR，可能使索引失效'))
  if (has(s, /like\s+'%/i)) out.push(F('warn', "LIKE 前缀通配 '%…' 无法走普通索引"))
  if (has(s, /\bjoin\b/i) && !has(s, /\bon\b/i)) out.push(F('bad', 'JOIN 缺少 ON 条件，疑似笛卡尔积'))
  if ((verb === 'UPDATE' || verb === 'DELETE') && !has(s, /\bwhere\b/i))
    out.push(F('bad', `${verb} 无 WHERE，将影响全表`))
  if (has(s, /\border\s+by\b/i) && !has(s, /\blimit\b/i) && verb === 'SELECT')
    out.push(F('info', 'ORDER BY 无 LIMIT，大结果集排序成本高'))
  if (out.length <= 2) out.push(F('ok', '未发现明显结构风险'))
  return { findings: out }
}

export function fixSql(sql = '', error = '') {
  const s = sql.trim(); const findings = []
  let after = s
  if (has(error, /unknown column|no such column|column .* does not exist/i))
    findings.push(F('warn', '列名不存在：核对字段拼写与所属表，必要时加表前缀'))
  if (has(error, /doesn't exist|no such table|relation .* does not exist/i))
    findings.push(F('warn', '表不存在：核对库名/模式与表名拼写'))
  if (has(error, /syntax/i)) findings.push(F('warn', '语法错误：检查逗号、括号配对与保留字'))
  if (has(s, /\bform\b/i)) { after = after.replace(/\bform\b/i, 'FROM'); findings.push(F('info', '疑似把 FROM 写成 FORM，已在草稿中修正')) }
  if (has(s, /\bselet\b|\bselct\b/i)) { after = after.replace(/\b(selet|selct)\b/i, 'SELECT'); findings.push(F('info', '疑似 SELECT 拼写错误，已在草稿中修正')) }
  const open = (s.match(/\(/g) || []).length, close = (s.match(/\)/g) || []).length
  if (open !== close) findings.push(F('bad', `括号不配对：左 ${open} 个、右 ${close} 个`))
  if (!findings.length) findings.push(F('info', error ? `报错原文：${error.slice(0, 200)}` : '未发现可规则修复的问题'))
  return { findings, draft: after !== s ? { before: s, after, label: '修复草稿' } : null }
}

export function optimizeSql(sql = '') {
  const s = sql.trim(); const findings = explainSql(s).findings.filter(f => f.level !== 'info')
  let after = s
  if (has(s, /\bselect\s+\*/i)) findings.push(F('warn', '把 * 换成需要的列，减少回表与传输'))
  if (has(s, /!=\s*|<>/) ) findings.push(F('info', '不等条件通常无法走索引，确认是否可改范围条件'))
  if (has(s, /\bcount\(\*\)/i) && has(s, /\bwhere\b/i) === false)
    findings.push(F('info', '无条件 COUNT(*) 大表较慢，可考虑近似统计'))
  if (!has(s, /\blimit\b/i) && has(s, /^\s*select/i)) {
    after = s.replace(/;?\s*$/, '') + '\nLIMIT 100'
    findings.push(F('info', '草稿已加 LIMIT 100 防大结果集，确认后再应用'))
  }
  if (!findings.length) findings.push(F('ok', '规则层未发现可优化点，结合执行计划再判断'))
  return { findings, draft: after !== s ? { before: s, after, label: '优化草稿' } : null }
}

export function comparePlans(a = '', b = '') {
  const scan = t => has(t, /full|seq scan|ALL/i) ? '全表扫描' : has(t, /index|ref|range|eq_ref/i) ? '索引扫描' : '未知'
  const rows = t => { const m = String(t).match(/rows[=:\s]+([\d,]+)/i); return m ? m[1] : '未知' }
  const findings = [
    F(scan(a) === '全表扫描' ? 'warn' : 'info', `改前：${scan(a)}，估算行数 ${rows(a)}`),
    F(scan(b) === '全表扫描' ? 'warn' : 'ok', `改后：${scan(b)}，估算行数 ${rows(b)}`),
  ]
  if (scan(a) === '全表扫描' && scan(b) !== '全表扫描') findings.push(F('ok', '改后命中索引，扫描类型改善'))
  return { findings }
}

export function columnProfile(values = [], name = '列') {
  const total = values.length
  if (!total) return { findings: [F('info', '无数据')] }
  const nulls = values.filter(v => v == null || v === '').length
  const uniq = new Set(values.map(v => String(v))).size
  const nums = values.map(Number).filter(Number.isFinite)
  const findings = [
    F(nulls / total > 0.3 ? 'warn' : 'info', `${name}：共 ${total} 行，空值 ${nulls}（${Math.round(nulls / total * 100)}%），去重后 ${uniq} 个值`),
  ]
  if (nums.length > 3) {
    const avg = nums.reduce((a, b) => a + b, 0) / nums.length
    const sd = Math.sqrt(nums.reduce((a, b) => a + (b - avg) ** 2, 0) / nums.length)
    const outliers = nums.filter(n => sd && Math.abs(n - avg) > 3 * sd)
    findings.push(F(outliers.length ? 'warn' : 'ok',
      `数值范围 ${Math.min(...nums)} ~ ${Math.max(...nums)}，均值 ${avg.toFixed(2)}${outliers.length ? `，疑似异常值 ${outliers.length} 个` : ''}`))
  }
  if (uniq === total && total > 5) findings.push(F('info', '每行都不同，疑似主键/唯一标识'))
  if (uniq <= 3 && total > 10) findings.push(F('info', '取值很少，疑似状态/枚举列'))
  return { findings }
}

const ERR_RULES = [
  [/permission denied/i, '权限不足：确认当前用户对目标的读写/执行权限，建议命令只预填不自动执行'],
  [/no such file|not found|command not found/i, '文件或命令不存在：核对路径拼写与是否已安装'],
  [/connection refused/i, '连接被拒绝：目标服务未监听或端口不对，先查监听端口'],
  [/timed out|timeout/i, '超时：网络不通、防火墙拦截或服务无响应'],
  [/no space left/i, '磁盘已满：先看大目录占用再清理'],
  [/address already in use/i, '端口被占用：查占用进程再决定停掉还是换端口'],
  [/authentication failed|access denied/i, '认证失败：核对账号、密码与授权范围'],
  [/segmentation fault|core dumped/i, '进程崩溃：看日志尾部与最近变更'],
]
export function classifyError(text = '') {
  const findings = ERR_RULES.filter(([re]) => has(text, re)).map(([, t]) => F('warn', t))
  if (!findings.length) findings.push(F('info', text ? '未匹配已知错误模式，结合上下文与日志判断' : '未选中报错'))
  return { findings }
}

export function dangerousParts(cmd = '') {
  const parts = []
  const rules = [[/\brm\s+(-[a-z]*r[a-z]*f|-[a-z]*f[a-z]*r)\b/i, 'rm 递归强制删除'],
    [/\b(drop\s+(table|database)|truncate\s+table)\b/i, '删表/清空表'],
    [/\bchmod\s+(-R\s+)?777\b/i, 'chmod 777 放开全部权限'],
    [/\b(mkfs|dd\s+if=)/i, '格式化/裸写磁盘'],
    [/>\s*\/dev\/sd/i, '写入裸设备'],
    [/\b(kill\s+-9|shutdown|reboot)\b/i, '强制杀进程/关机重启'],
    [/\bdelete\s+from\b(?![^;]*\bwhere\b)/i, 'DELETE 无 WHERE']]
  for (const [re, label] of rules) if (has(cmd, re)) parts.push(label)
  return parts
}

export function dockerExit(container = {}) {
  const code = container.exitCode ?? container.exit_code
  const findings = []
  const map = { 0: ['ok', '正常退出（0）'], 1: ['warn', '应用错误退出（1），看日志尾部'],
    126: ['warn', '命令不可执行（126）：权限或入口脚本问题'],
    127: ['warn', '命令不存在（127）：入口或依赖缺失'],
    137: ['bad', '被 SIGKILL 杀掉（137）：常见于内存超限 OOM 或手动 kill'],
    139: ['bad', '段错误（139）'], 143: ['info', '收到 SIGTERM 正常停止（143）'] }
  const hit = map[code]
  findings.push(hit ? F(hit[0], hit[1]) : F('info', `退出码 ${code ?? '未知'}`))
  if (container.restartCount > 3) findings.push(F('warn', `已重启 ${container.restartCount} 次，疑似反复崩溃`))
  if (container.oomKilled) findings.push(F('bad', '确认 OOMKilled：调大内存限额或排查泄漏'))
  return { findings }
}

const SAFE_DIRS = [/cache/i, /tmp/i, /\.log$/i, /node_modules/i, /target/i, /__pycache__/i, /\.trash/i]
const NEVER_DIRS = [/^\/etc/i, /^\/usr/i, /^\/bin/i, /^\/System/i, /AppData\\Roaming/i, /Library\/Application Support/i]
export function diskRisk(path = '', sizeText = '') {
  if (NEVER_DIRS.some(re => re.test(path)))
    return { findings: [F('bad', '系统/应用数据目录，不要动')], level: 'never' }
  if (SAFE_DIRS.some(re => re.test(path)))
    return { findings: [F('ok', `可放心清${sizeText ? `，预计释放 ${sizeText}` : ''}`)], level: 'safe' }
  return { findings: [F('warn', '需确认内容后再清理')], level: 'confirm' }
}

export function taskFailure(log = '') {
  const base = classifyError(log).findings
  const findings = [...base]
  if (has(log, /exit code|退出码/i)) findings.push(F('info', '修复草稿可保存为新版本，旧版本保留可回滚'))
  return { findings }
}

export function redisKey(meta = {}) {
  const findings = []
  if (meta.ttl === -1) findings.push(F('warn', '无过期时间，确认是否应设 TTL'))
  if (meta.ttl === -2) findings.push(F('bad', '键不存在'))
  if ((meta.sizeBytes || 0) > 10 * 1024 * 1024) findings.push(F('warn', '大 key，建议拆分或归档'))
  if (!findings.length) findings.push(F('ok', '未发现明显异常'))
  return { findings }
}

export function composeReview(text = '') {
  const findings = []
  if (!has(text, /healthcheck/i)) findings.push(F('warn', '未配置健康检查'))
  if (has(text, /privileged:\s*true/i)) findings.push(F('bad', 'privileged: true 权限过大'))
  if (has(text, /image:\s*\S+:latest/i)) findings.push(F('warn', '镜像用 latest 标签，版本不可控'))
  const ports = [...text.matchAll(/["']?(\d+):\d+/g)].map(m => m[1])
  const dup = ports.filter((p, i) => ports.indexOf(p) !== i)
  if (dup.length) findings.push(F('bad', `宿主端口重复映射：${[...new Set(dup)].join('、')}`))
  if (!findings.length) findings.push(F('ok', '未发现明显配置风险'))
  return { findings }
}

export function connFailure(text = '') {
  const rules = [[/refused/i, '服务未起或端口不对'], [/timed out|timeout/i, '网络/防火墙/隧道不通'],
    [/auth|password|access denied/i, '认证失败，核对凭证'], [/certificate|ssl|tls/i, '证书问题，核对 SSL 配置'],
    [/unknown host|name resolution|dns/i, '域名解析失败']]
  const findings = rules.filter(([re]) => has(text, re)).map(([, t]) => F('warn', t))
  if (!findings.length) findings.push(F('info', '未匹配已知分类，看报错原文'))
  return { findings }
}

export function sensitiveColumns(columns = []) {
  const re = /password|passwd|secret|token|id_card|身份证|phone|mobile|手机|email|邮箱|bank|银行卡/i
  const hits = columns.filter(c => re.test(String(c)))
  return { findings: hits.length
    ? [F('warn', `疑似敏感列：${hits.join('、')}，导出前确认脱敏`)]
    : [F('ok', '未识别到敏感列')] }
}
