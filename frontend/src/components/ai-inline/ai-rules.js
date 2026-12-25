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

export function frameInterpret(text = '', charset = '') {
  const s = String(text || '')
  const findings = []
  if (!s.trim()) return { findings: [F('info', '未选中内容')] }
  const repl = (s.match(/�/g) || []).length
  const ctrl = (s.match(/[\x00-\x08\x0e-\x1f\x7f]/g) || []).length // eslint-disable-line no-control-regex
  if (repl || ctrl > 2)
    findings.push(F('warn', $t('疑似编码不匹配：替换字符 {0} 个、控制字符 {1} 个，当前编码 {2}，可切换 UTF-8 / GBK 后看新数据', [repl, ctrl, charset || $t('未知')])))
  const hex = s.trim().match(/^(?:[0-9a-fA-F]{2}[\s:-]?)+$/)
  if (hex && s.replace(/[^0-9a-fA-F]/g, '').length >= 8) {
    const bytes = s.replace(/[^0-9a-fA-F]/g, '').length / 2
    findings.push(F('info', $t('疑似协议帧：约 {0} 字节，首字节 {1}，末字节 {2}（帧头/校验需对照设备协议，未知不臆测）', [bytes, s.trim().slice(0, 2).toUpperCase(), s.trim().slice(-2).toUpperCase()])))
  }
  if (has(s, /\bERROR\b|\+CME ERROR|\+CMS ERROR/i))
    findings.push(F('warn', '设备返回 ERROR：核对指令格式、参数与当前模式（AT 指令需确认回显与行尾）'))
  else if (has(s, /(^|\n)\s*OK\s*($|\n)/)) findings.push(F('ok', '设备已确认（OK）'))
  if (has(s, /%Error|Unrecognized command|Invalid input/i))
    findings.push(F('warn', '设备未识别该命令：核对命令字、当前视图模式与厂商语法'))
  if (has(s, /bootloader|boot:|rst:0x/i))
    findings.push(F('info', '启动日志：设备刚复位/上电，关注复位原因与固件版本行'))
  if (!findings.length)
    findings.push(F('info', repl || ctrl ? '含少量异常字符，结合上下文判断' : '未发现乱码或已知协议特征，按普通文本解读'))
  return { findings }
}

export function tunnelDiagnose(status = {}, tunnel = {}) {
  const err = String(status.error || status.last_error || '')
  const findings = []
  let draft = null
  const bind = `${tunnel.bind_host || '127.0.0.1'}:${tunnel.bind_port || ''}`
  if (status.state === 'degraded') findings.push(F('warn', '隧道降级：转发通道异常但进程未退出'))
  if (status.state === 'reconnecting') findings.push(F('warn', '隧道重连中：与跳板机的 SSH 会话不稳定'))
  if (status.reconnects > 0) findings.push(F('info', $t('已重连 {0} 次', [status.reconnects])))
  if (has(err, /address already in use|addrinuse|端口.*占用|bind.*fail/i)) {
    findings.push(F('bad', $t('断点在本地：绑定地址 {0} 被占用，换端口或停掉占用进程', [bind])))
    if (tunnel.bind_port) draft = { before: bind,
      after: `${tunnel.bind_host || '127.0.0.1'}:${Number(tunnel.bind_port) + 1}`,
      label: '绑定地址草稿（预填编辑表单，不自动保存/启动）' }
  } else if (has(err, /channel.*open.*fail|administratively prohibited|connect failed/i))
    findings.push(F('bad', $t('断点在远端：跳板机无法连到目标 {0}:{1}，核对目标服务与跳板机到目标的网络', [tunnel.target_host || '?', tunnel.target_port || '?'])))
  else if (has(err, /refused/i))
    findings.push(F('bad', '连接被拒绝：跳板机 SSH 未监听或目标服务未起，先分别直连验证两段'))
  else if (has(err, /auth|permission denied|password/i))
    findings.push(F('bad', '断点在跳板机认证：核对 SSH 凭证与转发权限（AllowTcpForwarding）'))
  else if (has(err, /timed out|timeout|unreachable|no route/i))
    findings.push(F('warn', '超时/不可达：跳板机网络不通或防火墙拦截'))
  else if (err) findings.push(F('warn', $t('报错原文：{0}', [err.slice(0, 200)])))
  if (!status.running && !err && !findings.length)
    findings.push(F('info', '隧道未运行且无报错记录，启动后看状态变化'))
  if (status.running && !findings.length)
    findings.push(F('ok', '隧道运行中，未见断开记录'))
  return { findings, draft }
}

export function transferSpeed(task = {}, peers = []) {
  const findings = []
  const speed = Number(task.speed) || 0
  const rate = Number(task.rateBps) || 0
  const total = Number(task.total) || 0
  const done = Number(task.transferred) || 0
  const running = peers.filter(p => p.status === 'running').length
  let draft = null
  if (rate > 0 && speed >= rate * 0.9) {
    findings.push(F('warn', $t('已贴单任务限速 {0} KB/s，慢是限速所致', [(rate / 1024).toFixed(0)])))
    draft = { before: `${Math.round(rate / 1024)} KB/s`, after: $t('0 KB/s（不限速）'),
      label: '限速草稿（预填限速框，改后回车才生效）' }
  }
  if (task.status === 'running' && speed === 0)
    findings.push(F('bad', '速度为 0：连接可能已停滞，看对端响应与网络，必要时暂停后续传'))
  else if (task.status === 'running' && speed > 0 && speed < 50 * 1024 && !draft)
    findings.push(F('warn', $t('速度偏低（{0} KB/s）：可能是节点带宽、并发分摊或对端限速', [(speed / 1024).toFixed(0)])))
  if (running > 1)
    findings.push(F('info', $t('同时有 {0} 个传输在跑，带宽被分摊', [running])))
  if (speed > 0 && total > done) {
    const eta = Math.round((total - done) / speed)
    findings.push(F('info', $t('按当前速度预计还需 {0}', [eta >= 60 ? $t('{0} 分钟', [Math.round(eta / 60)]) : $t('{0} 秒', [eta])])))
  }
  if (!findings.length) findings.push(F('ok', '速度未见异常'))
  return { findings, draft }
}

export function taskCenterDiagnose(task = {}) {
  const findings = [...classifyError(String(task.error || task.log || '')).findings]
  if (task.status === 'unknown')
    findings.unshift(F('bad', '结果未知：先核对目标数据，禁止直接重试（写入可能已生效）'))
  if ((task.attempt ?? 1) > 1) findings.push(F('info', $t('已尝试 {0} 次', [task.attempt])))
  if (task.isWrite || task.is_write)
    findings.push(F('warn', '写入任务：重试前确认幂等性或先核对已写入部分'))
  if (!task.error && !task.log)
    findings.push(F('info', '无错误文本与日志记录，打开详情看载荷与运行记录'))
  return { findings }
}

export function modelConnectivity(model = {}, test = null) {
  const findings = []
  const url = String(model.base_url || '')
  if (!/^https?:\/\//i.test(url)) findings.push(F('bad', 'API 地址不合法：需以 http:// 或 https:// 开头'))
  else if (/^http:\/\//i.test(url) && !/127\.0\.0\.1|localhost/i.test(url))
    findings.push(F('warn', 'API 地址为明文 HTTP：密钥将明文传输，确认服务商支持 HTTPS'))
  if (!model.has_api_key) findings.push(F('warn', '未设密钥：多数服务商会返回 401'))
  if (!String(model.model || '').trim()) findings.push(F('bad', '模型名为空'))
  if (model.proxy_set) findings.push(F('info', '已配置代理：连不通时先排查代理是否可用'))
  if (test?.ok) findings.push(F('ok', $t('连通性测试通过{0}', [test.text ? '：' + String(test.text).slice(0, 120) : ''])))
  else if (test && !test.ok) {
    const e = String(test.text || '')
    if (has(e, /\b401\b|\b403\b|unauthorized|invalid.*key|api key/i))
      findings.push(F('bad', '认证失败：核对密钥是否正确、是否属于该服务商'))
    else if (has(e, /\b404\b|not found|model.*not/i))
      findings.push(F('bad', '模型或路径不存在：核对模型名拼写与 API 地址路径（如 /v1）'))
    else if (has(e, /\b429\b|rate limit|quota|insufficient/i))
      findings.push(F('warn', '限额/余额问题：服务商限流或额度不足，稍后再试或核对账户'))
    else if (has(e, /timed out|timeout/i))
      findings.push(F('warn', '超时：网络或代理不通，或服务商响应过慢'))
    else if (has(e, /refused|dns|name resolution|unknown host/i))
      findings.push(F('bad', '连不上服务商地址：核对域名、端口与代理'))
    else if (has(e, /\b5\d\d\b/))
      findings.push(F('warn', '服务商服务端错误（5xx），稍后再试'))
    else findings.push(F('warn', $t('测试失败原文：{0}', [e.slice(0, 200)])))
  } else if (!findings.length) findings.push(F('info', '配置表面完整，点「测试连接」验证真实连通性'))
  return { findings }
}

export function usageInterpret(usage = {}, budget = null) {
  const findings = []
  const byModel = usage.todayByModel || []
  const today = Number(usage.todayTokens) || 0
  const calls = Number(usage.todayCalls) || 0
  if (!today && !calls) findings.push(F('info', '今日暂无用量记录'))
  if (byModel.length && today > 0) {
    const top = [...byModel].sort((a, b) => (b.tokens || 0) - (a.tokens || 0))[0]
    findings.push(F('info', $t('今日大头：{0} 占 {1}%（{2} tokens / {3} 次）', [top.modelId, Math.round((top.tokens || 0) / today * 100), top.tokens, top.calls])))
  }
  if (calls > 0) findings.push(F('info', $t('今日平均每次 {0} tokens', [Math.round(today / calls)])))
  const d7 = Number(usage.last7dTokens) || 0
  if (d7 > 0 && today > d7 / 7 * 2) findings.push(F('warn', '今日用量超过近 7 天日均 2 倍，留意异常调用'))
  if (budget?.dailyTokenLimit > 0) {
    const pct = Math.round((budget.usedToday || 0) / budget.dailyTokenLimit * 100)
    findings.push(F(pct >= 90 ? 'bad' : pct >= 70 ? 'warn' : 'info',
      $t('今日预算已用 {0}%（剩余 {1}）', [pct, budget.remainingToday ?? $t('未知')])))
  }
  findings.push(F('info', '后端只按模型汇总用量，未提供按模块/动作拆分，该维度查不到'))
  return { findings }
}

export function mcpPermission(tool = {}, server = {}) {
  const findings = []
  if (tool.read_only) findings.push(F('ok', $t('只读工具，可调用{0}', [tool.policy_reason ? '：' + tool.policy_reason : ''])))
  else findings.push(F('bad', $t('已拦截：{0}', [tool.policy_reason || $t('写/破坏/无法确认只读的工具一律拦截')])))
  if (server.name) findings.push(F('info', $t('来源服务：{0}（{1}）', [server.name, server.transport === 'stdio' ? 'stdio' : 'HTTP'])))
  if (!tool.description) findings.push(F('info', '该工具未提供描述，权限判定只依据名称与策略'))
  return { findings }
}

export function mcpExposure(state = {}, logs = []) {
  const findings = []
  const tools = state.tools || []
  findings.push(F('info', $t('当前暴露工具 {0} 个{1}', [tools.length, tools.length ? '：' + tools.join('、') : ''])))
  if (state.allow_sql) findings.push(F('warn', '允许数据读取（SQL/Redis/Docker）：外部客户端可读连接数据'))
  if (state.allow_terminal) findings.push(F('warn', $t('允许终端与文件：SSH 命令走{0}', [$t(state.ssh_mode === 'allowlist' ? '命令白名单' : '弹窗审批')])))
  const allow = state.asset_allowlist || []
  findings.push(allow.length
    ? F('info', $t('连接白名单 {0} 个，其余连接对 MCP 不可见', [allow.length]))
    : F('warn', '未设连接白名单：全部连接对 MCP 暴露'))
  const failed = logs.filter(l => !l.ok).length
  findings.push(F(failed ? 'warn' : 'info',
    failed ? $t('调用记录中失败/拦截 {0} 条（共 {1} 条），明细见下方记录', [failed, logs.length]) : '调用记录中暂无失败/拦截'))
  if (!state.running) findings.push(F('info', 'MCP 服务未运行，以上为已保存配置的暴露面'))
  return { findings }
}

export function crashClassify(text = '', name = '') {
  const s = String(text || '')
  const findings = []
  if (has(s, /panic|panicked at/i)) findings.push(F('bad', 'Rust panic：看 panic 位置与触发操作'))
  else if (has(s, /segmentation fault|sigsegv|access violation/i)) findings.push(F('bad', '原生段错误：多为底层库/驱动问题'))
  else if (has(s, /out of memory|oom|allocation failed/i)) findings.push(F('bad', '内存不足：崩溃前是否有大查询/大文件操作'))
  else if (has(s, /unhandledrejection|uncaught|typeerror|referenceerror/i)) findings.push(F('warn', '前端未捕获异常：看堆栈首帧所在模块'))
  else if (s.trim()) findings.push(F('info', '未匹配已知崩溃类型，结合堆栈判断'))
  else findings.push(F('info', '日志为空或读取不到内容'))
  findings.push(F('info', '是否已知问题本地查不到（无已知问题库），不臆测'))
  const clean = s.split('\n').slice(0, 30).join('\n')
    .replace(/(\/Users|\/home|C:\\Users\\)[^\s'"]*/g, '<path>')
    .replace(/(sk-|Bearer\s+)[A-Za-z0-9._-]+/g, '$1<redacted>')
  return { findings, prefill: { label: '反馈草稿（确认后复制，自行发送）',
    text: $t('崩溃反馈{0}', [name ? '（' + name + '）' : '']) + '\n' + (clean || $t('（无日志内容）')), danger: [] } }
}

const UPDATE_MODULES = [
  [/ssh|终端|telnet|串口/i, '终端'], [/sql|数据库|mysql|postgres|redis|mongo/i, '数据库'],
  [/docker|容器/i, 'Docker'], [/文件|sftp|ftp|传输/i, '文件与传输'],
  [/自动化|定时|任务/i, '自动化'], [/监控|告警/i, '监控'],
  [/ai|模型|mcp|agent/i, 'AI'], [/隧道/i, '隧道'], [/磁盘/i, '磁盘'],
]
export function updateSummary(notes = '', usedTypes = []) {
  const lines = String(notes || '').split('\n').map(l => l.replace(/^[-*#\s]+/, '').trim()).filter(Boolean)
  if (!lines.length) return { findings: [F('info', '本次更新未附变更说明')] }
  const used = new Set(usedTypes.map(t => {
    const hit = UPDATE_MODULES.find(([re]) => re.test(String(t)))
    return hit ? hit[1] : null
  }).filter(Boolean))
  const groups = new Map()
  for (const line of lines) {
    const hit = UPDATE_MODULES.find(([re]) => re.test(line))
    const mod = hit ? hit[1] : '其他'
    if (!groups.has(mod)) groups.set(mod, [])
    groups.get(mod).push(line)
  }
  const findings = []
  const relevant = [...groups].filter(([m]) => used.has(m))
  const rest = [...groups].filter(([m]) => !used.has(m))
  for (const [mod, items] of relevant)
    findings.push(F('ok', $t('{0}（你用过）：{1}{2}', [$t(mod), items.slice(0, 3).join('；'), items.length > 3 ? $t(' 等 {0} 条', [items.length]) : ''])))
  for (const [mod, items] of rest)
    findings.push(F('info', $t('{0}：{1}{2}', [$t(mod), items.slice(0, 2).join('；'), items.length > 2 ? $t(' 等 {0} 条', [items.length]) : ''])))
  if (!used.size) findings.push(F('info', '无最近使用记录，未按使用模块过滤，以上为全部变更归类'))
  return { findings }
}
