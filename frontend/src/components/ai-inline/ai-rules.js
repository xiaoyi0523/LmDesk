// 原位 AI 规则层：无模型时兜底，有模型时先行。纯函数，可单测。
// 每条 finding: {level:'ok'|'warn'|'bad'|'info', text}
// 结果: {findings:[], draft:{before,after,label}|null, prefill:{text,label,danger:[]}|null}
import { t as $t } from '../../locales/index.js'

const F = (level, text) => ({ level, text })
const has = (s, re) => re.test(s || '')

export function explainSql(sql = '') {
  const s = sql.trim(); const out = []
  if (!s) return { findings: [F('info', $t('未选中 SQL'))] }
  const verb = (s.match(/^\s*(\w+)/) || [])[1]?.toUpperCase() || ''
  out.push(F('info', $t('语句类型：{0}', [verb || $t('未知')])))
  const tables = [...s.matchAll(/\b(?:from|join|into|update)\s+[`"[]?([\w.]+)/gi)].map(m => m[1])
  if (tables.length) out.push(F('info', $t('涉及表：{0}', [[...new Set(tables)].join('、')])))
  if (has(s, /\bselect\s+\*/i)) out.push(F('warn', $t('SELECT * 拉取全部列，建议只查需要的列')))
  if (verb === 'SELECT' && !has(s, /\bwhere\b/i) && !has(s, /\blimit\b/i))
    out.push(F('warn', $t('无 WHERE 也无 LIMIT，可能全表扫描并返回大量行')))
  if (has(s, /\bwhere\b[^;]*\b(or)\b/i)) out.push(F('warn', $t('WHERE 中含 OR，可能使索引失效')))
  if (has(s, /like\s+'%/i)) out.push(F('warn', $t("LIKE 前缀通配 '%…' 无法走普通索引")))
  if (has(s, /\bjoin\b/i) && !has(s, /\bon\b/i)) out.push(F('bad', $t('JOIN 缺少 ON 条件，疑似笛卡尔积')))
  if ((verb === 'UPDATE' || verb === 'DELETE') && !has(s, /\bwhere\b/i))
    out.push(F('bad', $t('{0} 无 WHERE，将影响全表', [verb])))
  if (has(s, /\border\s+by\b/i) && !has(s, /\blimit\b/i) && verb === 'SELECT')
    out.push(F('info', $t('ORDER BY 无 LIMIT，大结果集排序成本高')))
  if (out.length <= 2) out.push(F('ok', $t('未发现明显结构风险')))
  return { findings: out }
}

export function fixSql(sql = '', error = '') {
  const s = sql.trim(); const findings = []
  let after = s
  if (has(error, /unknown column|no such column|column .* does not exist/i))
    findings.push(F('warn', $t('列名不存在：核对字段拼写与所属表，必要时加表前缀')))
  if (has(error, /doesn't exist|no such table|relation .* does not exist/i))
    findings.push(F('warn', $t('表不存在：核对库名/模式与表名拼写')))
  if (has(error, /syntax/i)) findings.push(F('warn', $t('语法错误：检查逗号、括号配对与保留字')))
  if (has(s, /\bform\b/i)) { after = after.replace(/\bform\b/i, 'FROM'); findings.push(F('info', $t('疑似把 FROM 写成 FORM，已在草稿中修正'))) }
  if (has(s, /\bselet\b|\bselct\b/i)) { after = after.replace(/\b(selet|selct)\b/i, 'SELECT'); findings.push(F('info', $t('疑似 SELECT 拼写错误，已在草稿中修正'))) }
  const open = (s.match(/\(/g) || []).length, close = (s.match(/\)/g) || []).length
  if (open !== close) findings.push(F('bad', $t('括号不配对：左 {0} 个、右 {1} 个', [open, close])))
  if (!findings.length) findings.push(F('info', error
    ? $t('报错原文：{0}', [error.slice(0, 200)]) : $t('未发现可规则修复的问题')))
  return { findings, draft: after !== s ? { before: s, after, label: $t('修复草稿') } : null }
}

export function optimizeSql(sql = '') {
  const s = sql.trim(); const findings = explainSql(s).findings.filter(f => f.level !== 'info')
  let after = s
  if (has(s, /\bselect\s+\*/i)) findings.push(F('warn', $t('把 * 换成需要的列，减少回表与传输')))
  if (has(s, /!=\s*|<>/)) findings.push(F('info', $t('不等条件通常无法走索引，确认是否可改范围条件')))
  if (has(s, /\bcount\(\*\)/i) && !has(s, /\bwhere\b/i))
    findings.push(F('info', $t('无条件 COUNT(*) 大表较慢，可考虑近似统计')))
  if (!has(s, /\blimit\b/i) && has(s, /^\s*select/i)) {
    after = s.replace(/;?\s*$/, '') + '\nLIMIT 100'
    findings.push(F('info', $t('草稿已加 LIMIT 100 防大结果集，确认后再应用')))
  }
  if (!findings.length) findings.push(F('ok', $t('规则层未发现可优化点，结合执行计划再判断')))
  return { findings, draft: after !== s ? { before: s, after, label: $t('优化草稿') } : null }
}

export function comparePlans(a = '', b = '') {
  const scan = t => has(t, /full|seq scan|ALL/i) ? $t('全表扫描')
    : has(t, /index|ref|range|eq_ref/i) ? $t('索引扫描') : $t('未知')
  const rows = t => { const m = String(t).match(/rows[=:\s]+([\d,]+)/i); return m ? m[1] : $t('未知') }
  const findings = [
    F(scan(a) === $t('全表扫描') ? 'warn' : 'info', $t('改前：{0}，估算行数 {1}', [scan(a), rows(a)])),
    F(scan(b) === $t('全表扫描') ? 'warn' : 'ok', $t('改后：{0}，估算行数 {1}', [scan(b), rows(b)])),
  ]
  if (scan(a) === $t('全表扫描') && scan(b) !== $t('全表扫描'))
    findings.push(F('ok', $t('改后命中索引，扫描类型改善')))
  return { findings }
}

export function columnProfile(values = [], name = '') {
  const total = values.length
  if (!total) return { findings: [F('info', $t('无数据'))] }
  const nulls = values.filter(v => v == null || v === '').length
  const uniq = new Set(values.map(v => String(v))).size
  const nums = values.map(Number).filter(Number.isFinite)
  const findings = [
    F(nulls / total > 0.3 ? 'warn' : 'info', $t('{0}：共 {1} 行，空值 {2}（{3}%），去重后 {4} 个值',
      [name || $t('列'), total, nulls, Math.round(nulls / total * 100), uniq])),
  ]
  if (nums.length > 3) {
    const avg = nums.reduce((a, b) => a + b, 0) / nums.length
    const sd = Math.sqrt(nums.reduce((a, b) => a + (b - avg) ** 2, 0) / nums.length)
    const outliers = nums.filter(n => sd && Math.abs(n - avg) > 3 * sd)
    findings.push(F(outliers.length ? 'warn' : 'ok', outliers.length
      ? $t('数值范围 {0} ~ {1}，均值 {2}，疑似异常值 {3} 个',
        [Math.min(...nums), Math.max(...nums), avg.toFixed(2), outliers.length])
      : $t('数值范围 {0} ~ {1}，均值 {2}',
        [Math.min(...nums), Math.max(...nums), avg.toFixed(2)])))
  }
  if (uniq === total && total > 5) findings.push(F('info', $t('每行都不同，疑似主键/唯一标识')))
  if (uniq <= 3 && total > 10) findings.push(F('info', $t('取值很少，疑似状态/枚举列')))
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
  const findings = ERR_RULES.filter(([re]) => has(text, re)).map(([, t]) => F('warn', $t(t)))
  if (!findings.length) findings.push(F('info', text
    ? $t('未匹配已知错误模式，结合上下文与日志判断') : $t('未选中报错')))
  return { findings }
}

// 建议命令只作预填候选：优先只读排查命令，危险动作不自动生成
const CMD_RULES = [
  [/no space left/i, 'df -h'],
  [/address already in use/i, 'ss -tlnp'],
  [/connection refused/i, 'ss -tlnp'],
  [/permission denied/i, 'ls -la'],
  [/command not found/i, 'which '],
  [/timed out|timeout/i, 'ping -c 3 '],
  [/authentication failed|access denied/i, 'whoami'],
  [/segmentation fault|core dumped/i, 'dmesg | tail -n 50'],
]
export function suggestedCommand(text = '') {
  const hit = CMD_RULES.find(([re]) => has(text, re))
  return hit ? hit[1] : ''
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
  for (const [re, label] of rules) if (has(cmd, re)) parts.push($t(label))
  return parts
}

export function dockerExitCode(container = {}) {
  if (container.exitCode != null) return container.exitCode
  if (container.exit_code != null) return container.exit_code
  const m = String(container.status || '').match(/Exited\s*\((-?\d+)\)/i)
  return m ? Number(m[1]) : null
}
export function isAbnormalContainer(c = {}) {
  if (c.state === 'restarting' || c.state === 'dead') return true
  const code = dockerExitCode(c)
  return c.state === 'exited' && code != null && code !== 0
}
export function dockerExit(container = {}) {
  const code = dockerExitCode(container)
  const findings = []
  const map = { 0: ['ok', '正常退出（0）'], 1: ['warn', '应用错误退出（1），看日志尾部'],
    126: ['warn', '命令不可执行（126）：权限或入口脚本问题'],
    127: ['warn', '命令不存在（127）：入口或依赖缺失'],
    137: ['bad', '被 SIGKILL 杀掉（137）：常见于内存超限 OOM 或手动 kill'],
    139: ['bad', '段错误（139）'], 143: ['info', '收到 SIGTERM 正常停止（143）'] }
  const hit = map[code]
  findings.push(hit ? F(hit[0], $t(hit[1]))
    : F('info', $t('退出码 {0}', [code ?? $t('未知')])))
  if (container.state) findings.push(F('info', $t('状态：{0}', [container.status || container.state])))
  if (container.restartCount > 3)
    findings.push(F('warn', $t('已重启 {0} 次，疑似反复崩溃', [container.restartCount])))
  if (container.oomKilled) findings.push(F('bad', $t('确认 OOMKilled：调大内存限额或排查泄漏')))
  return { findings }
}

const SAFE_DIRS = [/cache/i, /tmp/i, /\.log$/i, /node_modules/i, /target/i, /__pycache__/i, /\.trash/i]
const NEVER_DIRS = [/^\/etc/i, /^\/usr/i, /^\/bin/i, /^\/System/i, /AppData\\Roaming/i, /Library\/Application Support/i]
export function diskRisk(path = '', sizeText = '') {
  if (NEVER_DIRS.some(re => re.test(path)))
    return { findings: [F('bad', $t('系统/应用数据目录，不要动'))], level: 'never' }
  if (SAFE_DIRS.some(re => re.test(path)))
    return { findings: [F('ok', sizeText
      ? $t('可放心清，预计释放 {0}', [sizeText]) : $t('可放心清'))], level: 'safe' }
  return { findings: [F('warn', $t('需确认内容后再清理'))], level: 'confirm' }
}

export function taskFailure(log = '') {
  const findings = [...classifyError(log).findings]
  const steps = []
  if (has(log, /timed out|timeout/i)) steps.push($t('调大超时或加重试（间隔退避）'))
  if (has(log, /connection refused|timed out|timeout/i)) steps.push($t('核对目标地址/端口与服务状态'))
  if (has(log, /authentication failed|access denied|permission denied/i))
    steps.push($t('更新凭证或授权范围'))
  if (has(log, /no space left/i)) steps.push($t('先清理目标磁盘大目录'))
  if (!steps.length) steps.push($t('核对失败步骤参数与目标状态'))
  findings.push(F('info', $t('修复草稿可保存为新版本，旧版本保留可回滚')))
  return { findings, draft: { before: String(log).slice(0, 300),
    after: steps.map(s => '- ' + s).join('\n'), label: $t('修复草稿') } }
}

export function redisKey(meta = {}) {
  const findings = []
  if (meta.ttl === -1) findings.push(F('warn', $t('无过期时间，确认是否应设 TTL')))
  if (meta.ttl === -2) findings.push(F('bad', $t('键不存在')))
  if ((meta.sizeBytes || 0) > 10 * 1024 * 1024) findings.push(F('warn', $t('大 key，建议拆分或归档')))
  if (!findings.length) findings.push(F('ok', $t('未发现明显异常')))
  return { findings }
}

export function composeReview(text = '') {
  const findings = []
  if (!has(text, /healthcheck/i)) findings.push(F('warn', $t('未配置健康检查')))
  if (has(text, /privileged:\s*true/i)) findings.push(F('bad', $t('privileged: true 权限过大')))
  if (has(text, /image:\s*\S+:latest/i)) findings.push(F('warn', $t('镜像用 latest 标签，版本不可控')))
  const ports = [...text.matchAll(/["']?(\d+):\d+/g)].map(m => m[1])
  const dup = ports.filter((p, i) => ports.indexOf(p) !== i)
  if (dup.length) findings.push(F('bad', $t('宿主端口重复映射：{0}', [[...new Set(dup)].join('、')])))
  if (!findings.length) findings.push(F('ok', $t('未发现明显配置风险')))
  return { findings }
}

export function connFailure(text = '') {
  const rules = [[/refused/i, '服务未起或端口不对'], [/timed out|timeout/i, '网络/防火墙/隧道不通'],
    [/auth|password|access denied/i, '认证失败，核对凭证'],
    [/certificate|ssl|tls/i, '证书问题，核对 SSL 配置'],
    [/unknown host|name resolution|dns/i, '域名解析失败']]
  const findings = rules.filter(([re]) => has(text, re)).map(([, t]) => F('warn', $t(t)))
  if (!findings.length) findings.push(F('info', $t('未匹配已知分类，看报错原文')))
  return { findings }
}

export function sensitiveColumns(columns = []) {
  const re = /password|passwd|secret|token|id_card|身份证|phone|mobile|手机|email|邮箱|bank|银行卡/i
  const hits = columns.filter(c => re.test(String(c)))
  return { findings: hits.length
    ? [F('warn', $t('疑似敏感列：{0}，导出前确认脱敏', [hits.join('、')]))]
    : [F('ok', $t('未识别到敏感列'))] }
}
