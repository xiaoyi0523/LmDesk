// 场景链阶段 2/3 动作构建：补齐孤岛（ER/Docker/文件三角/Redis/
// Mongo/ES/连接失败/搜索/设置/右键全覆盖/隧道/ServerAdmin）与
// 动态学习排序。草稿恒停用未授权，命令恒 prefill 只填不执行。
import { t as $t } from './locales/index.js'
import { draftIntent, step, targetOf, dbAutomationDrafts,
  connBackupDraftIntent, monitorSourceIdForAsset } from './scene-actions.js'

// ---------- 阶段 2：补齐孤岛 ----------
const assetIdOf = (asset) => String(asset?.raw?.id ?? asset?.id ?? '')
const askAi = (source, text, target = {}) => ({
  kind: 'ask-ai', mode: 'prefill', source, target, payload: { text } })
const quoteSh = (s) => `'${String(s ?? '').replace(/'/g, `'\\''`)}'`

/** 日志截断：保留尾部 maxLines 行且总长不超 maxChars，标注截断量。 */
export function truncateLog(text, { maxLines = 120, maxChars = 6000 } = {}) {
  const lines = String(text ?? '').split('\n')
  const totalLines = lines.length
  let kept = lines.slice(-maxLines)
  let out = kept.join('\n')
  let charCut = false
  if (out.length > maxChars) { out = out.slice(-maxChars); charCut = true }
  const truncated = kept.length < totalLines || charCut
  return { text: out, truncated, totalLines,
    keptLines: kept.length,
    note: truncated
      ? $t("（日志已截断：共 {0} 行，只带最后 {1} 行{2}）", [totalLines, kept.length, charCut ? '并限长 ' + maxChars + ' 字符' : ''])
      : $t("（共 {0} 行，未截断）", [totalLines]) }
}

// ER 节点 / 设计器保存后互跳
export function erTableActions({ asset, db = '', schema = '', table = '',
  columns = [] } = {}) {
  const src = { module: 'er-diagram', label: $t("ER 图：{0}", [table]) }
  const target = { assetId: assetIdOf(asset), db, schema: schema || db, table }
  const colText = columns.map(c => typeof c === 'string' ? c
    : `${c.name} ${c.data_type || ''}`.trim()).join(', ')
  return [
    { key: 'open-data', icon: 'mdi-table-eye', label: '打开数据',
      intent: { kind: 'open-table', mode: 'execute', source: src, target,
        payload: {} } },
    { key: 'new-query', icon: 'mdi-console-line', label: '新建查询',
      intent: { kind: 'open-query', mode: 'prefill', source: src, target,
        payload: { sql: `SELECT * FROM ${table} LIMIT 100;` } } },
    { key: 'design', icon: 'mdi-table-cog', label: '设计表',
      intent: { kind: 'open-designer', mode: 'prefill', source: src,
        target, payload: {} } },
    { key: 'ask-ai', icon: 'mdi-creation-outline', label: '问 AI',
      intent: askAi(src, [
        $t("帮我分析表 {0}{1} 的结构与关系，给出索引/外键/拆表建议（只建议，不直接改表）：", [db ? db + '.' : '', table]),
        colText ? $t("字段：{0}", [colText]) : '',
      ].filter(Boolean).join('\n'), { assetId: target.assetId }) },
    // 导出 DDL 由 ER 页本地执行（db_export_ddl），无意图
    { key: 'export-ddl', icon: 'mdi-export', label: '导出 DDL', intent: null },
  ]
}
/** 设计器保存后：回 ER 定位 + 打开数据验证。 */
export function designerSavedActions({ asset, db = '', schema = '',
  table = '' } = {}) {
  const src = { module: 'table-designer', label: $t("设计器保存：{0}", [table]) }
  const target = { assetId: assetIdOf(asset), db, schema: schema || db, table }
  return [
    { key: 'back-er', icon: 'mdi-relation-many-to-many', label: '回 ER 图定位',
      intent: { kind: 'open-er', mode: 'execute', source: src, target,
        payload: { highlight: table } } },
    { key: 'verify-data', icon: 'mdi-table-eye', label: '打开数据验证',
      intent: { kind: 'open-table', mode: 'execute', source: src, target,
        payload: {} } },
  ]
}

// Docker 互跳
export function dockerContainerActions({ asset, container = {},
  logs = '' } = {}) {
  const name = container.name || container.id || ''
  const src = { module: 'docker', label: $t("容器：{0}", [name]) }
  const log = truncateLog(logs)
  const target = { type: 'docker', asset_id: assetIdOf(asset),
    label: asset?.name || '', host: asset?.host || '',
    port: asset?.port || 0, container: name }
  const draft = (draftName, steps) => draftIntent(src, {
    name: draftName, enabled: false, authorized: false,
    targets: [target], steps, schedule: { cron: '' } })
  return [
    { key: 'open-monitor', icon: 'mdi-chart-line', label: '打开监控',
      intent: { kind: 'open-monitor', mode: 'execute', source: src,
        target: { assetId: assetIdOf(asset),
          monitorSourceId: 'docker:' + assetIdOf(asset),
          monitorTab: 'processes', containerId: container.id || name },
        payload: { highlight: name } } },
    { key: 'ask-ai-logs', icon: 'mdi-creation-outline', label: '问 AI 分析日志',
      intent: askAi(src, [
        $t("帮我分析容器 {0}（镜像 {1}，状态 {2}）的日志，指出错误原因与下一步排查（只建议，不直接重启/删除）：", [name, container.image || '未知', container.state || '未知']),
        log.note, log.text || '（当前没有已加载的日志，请先打开容器日志页加载后再问）',
      ].join('\n'), { assetId: assetIdOf(asset) }) },
    { key: 'restart-task', icon: 'mdi-restart', label: '建重启任务',
      intent: draft($t("定时重启容器 {0}", [name]),
        [step('s1', '重启容器', 'restart_service',
          { service: name }, true)]) },
    { key: 'cleanup-task', icon: 'mdi-broom', label: '建清理任务',
      intent: draft($t("定时清理容器 {0} 临时文件", [name]),
        [step('s1', '清理容器临时文件', 'docker_command',
          { container: name,
            command: 'find /tmp -type f -mtime +7 -delete; echo cleaned' },
          true)]) },
  ]
}
/** 监控 Docker 源容器行 -> 打开容器详情（可带日志页）。 */
export function monitorContainerIntent({ asset, container = {},
  tab = 'summary' } = {}) {
  return { kind: 'open-conn', mode: 'execute',
    source: { module: 'monitor', label: $t("监控容器：{0}", [container.name || '']) },
    target: { assetId: assetIdOf(asset),
      containerId: container.id || container.name || '' },
    payload: { containerTab: tab } }
}

// 文件 / 传输 / 磁盘三角
export function transferFailureActions(task = {}) {
  const src = { module: 'transfer', label: $t("传输失败：{0}", [task.name || '']) }
  const dirOf = (p) => String(p || '').replace(/\/[^/]*$/, '') || '/'
  const remote = task.direction === 'download'
  const targetPath = remote ? task.localPath : task.remotePath
  return [
    // 重试由传输面板 confirm 后本地执行（confirm-execute 口径），无意图
    { key: 'retry', icon: 'mdi-refresh', label: '重试', intent: null, confirm: true },
    { key: 'open-dir', icon: 'mdi-folder-open-outline', label: '打开目标目录',
      intent: { kind: 'open-files', mode: 'execute', source: src,
        target: { assetId: remote ? 'builtin:local-terminal'
            : String(task.assetId || ''),
          path: dirOf(targetPath) },
        payload: { side: remote ? 'local' : 'remote' } } },
    { key: 'ask-ai', icon: 'mdi-creation-outline', label: '问 AI',
      intent: askAi(src, [
        '帮我分析这次文件传输为什么失败，并给出排查步骤（只建议，不直接重试）：',
        $t("文件：{0}，方向：{1}，连接：{2}", [task.name || '', remote ? '下载' : '上传', task.assetName || '']),
        $t("本地路径：{0}，远端路径：{1}", [task.localPath || '', task.remotePath || '']),
        $t("错误：{0}", [task.error || '（无错误文本）']),
      ].join('\n'), {}) },
  ]
}
export function diskDirActions({ source = {}, path = '', level = '',
  asset = null } = {}) {
  const src = { module: 'disk-analysis', label: $t("磁盘分析：{0}", [path]) }
  const isSsh = source.kind === 'ssh'
  const sshAsset = asset || source.asset || null
  const termAssetId = isSsh ? assetIdOf(sshAsset)
    : 'builtin:local-terminal'
  const draftTarget = isSsh
    ? { type: 'ssh', asset_id: assetIdOf(sshAsset),
        label: sshAsset?.name || source.name || '',
        host: source.host || sshAsset?.host || '',
        port: sshAsset?.port || 22, container: '' }
    : { type: 'local', asset_id: '', label: '本机', host: '', port: 0,
        container: '' }
  return [
    { key: 'open-files', icon: 'mdi-folder-open-outline', label: '在文件浏览器打开',
      disabled: level === 'forbidden' ? false : false,
      intent: { kind: 'open-files', mode: 'execute', source: src,
        target: { assetId: termAssetId, path },
        payload: { side: isSsh ? 'remote' : 'local', readOnly: false } } },
    { key: 'cleanup-task', icon: 'mdi-broom', label: '建清理任务',
      disabled: level === 'forbidden',
      reason: level === 'forbidden' ? '禁删目录不能建清理任务' : '',
      intent: level === 'forbidden' ? null : draftIntent(src, {
        name: $t("定时清理 {0}", [path]), enabled: false, authorized: false,
        targets: [draftTarget],
        steps: [step('s1', '清理日志/缓存', 'cleanup_files',
          { path, keep_days: 30, max_delete: 1000, pattern: '' }, true)],
        schedule: { cron: '' } }) },
    { key: 'terminal', icon: 'mdi-console', label: '终端排查',
      intent: { kind: 'open-terminal', mode: 'prefill', source: src,
        target: { assetId: termAssetId },
        payload: { command:
          `du -h -d 1 ${quoteSh(path)} 2>/dev/null | sort -hr | head -20` } } },
  ]
}
/** 终端选中文本 -> 路径（取第一个像路径的片段），无则 null。 */
export function pathFromSelection(text) {
  const raw = String(text || '').trim().replace(/^['"]|['"]$/g, '')
  if (!raw) return null
  const first = raw.split(/\s+/)[0].replace(/:\d+(:\d+)?$/, '')
    .replace(/[:;,]+$/, '')
  if (/^(\/|~\/|\.\/|\.\.\/)/.test(first)) return first
  if (/^[A-Za-z]:[\\/]/.test(first)) return first
  return null
}
export function terminalPathIntent({ asset, selection = '' } = {}) {
  const path = pathFromSelection(selection)
  if (!path) return null
  const dir = /\.[A-Za-z0-9]{1,8}$/.test(path.split('/').pop() || '')
    ? path.replace(/\/[^/]*$/, '') || '/' : path
  return { kind: 'open-files', mode: 'execute',
    source: { module: 'terminal', label: $t("终端选中路径：{0}", [path]) },
    target: { assetId: assetIdOf(asset), path: dir },
    payload: { highlightPath: path } }
}

// Redis / Mongo / ES 补链
export function redisKeyActions({ asset, db = 0, key = {}, } = {}) {
  const name = key.key || key.name || ''
  const src = { module: 'redis', label: $t("Redis 键：{0}", [name]) }
  return [
    { key: 'ask-ai', icon: 'mdi-creation-outline', label: '问 AI',
      intent: askAi(src, [
        $t("帮我分析 Redis 键 {0}（db{1}，类型 {2}，TTL {3}，大小 {4}）：它可能是什么业务数据、是否异常、清理或拆分建议（只建议，不直接删除）：", [name, db, key.type || '未知', key.ttl ?? '未知', key.size || '未知']),
      ].join('\n'), { assetId: assetIdOf(asset) }) },
    { key: 'bigkey-patrol', icon: 'mdi-link-variant', label: '建大 key 巡检任务',
      intent: draftIntent(src, {
        name: $t("Redis 大 key 巡检 {0}", [asset?.name || '']).trim(),
        enabled: false, authorized: false,
        targets: [targetOf(asset, 'redis')],
        steps: [step('s1', '大 key 分析', 'redis_bigkeys',
          { threshold_kb: 1024, threshold_bytes: 1048576,
            pattern: name || '*', fail_if_big: false })],
        schedule: { cron: '' } }) },
    { key: 'open-monitor', icon: 'mdi-chart-line', label: '打开监控', disabled: true,
      reason: 'Redis 连接没有监控数据源', intent: null },
  ]
}
export function redisBigKeyActions({ asset, db = 0, row = {} } = {}) {
  const src = { module: 'redis-bigkeys', label: $t("大 key：{0}", [row.key || '']) }
  return [
    { key: 'open-key', icon: 'mdi-key-outline', label: '打开该键',
      intent: { kind: 'open-table', mode: 'execute', source: src,
        target: { assetId: assetIdOf(asset), db: String(db),
          table: row.key || '' }, payload: {} } },
    { key: 'cleanup-task', icon: 'mdi-broom', label: '建清理/归档任务',
      intent: draftIntent(src, {
        name: $t("Redis 大 key 清理/归档 {0}", [row.key || '']).trim(),
        enabled: false, authorized: false,
        targets: [targetOf(asset, 'redis')],
        steps: [
          step('s1', '等待审批', 'approval',
            { message: $t("确认已归档键 {0}（db{1}）后再继续；删除/过期需在 Redis 页人工执行，任务只做复检提醒", [row.key || '', db]) },
            true),
          step('s2', '复检大 key', 'redis_bigkeys',
            { threshold_kb: 1024, threshold_bytes: 1048576,
              pattern: row.key || '*', fail_if_big: true })],
        schedule: { cron: '' } }) },
    { key: 'ask-ai', icon: 'mdi-creation-outline', label: '问 AI',
      intent: askAi(src, [
        $t("帮我分析 Redis 大 key {0}（db{1}，类型 {2}，内存 {3} 字节，元素数 {4}，TTL {5}）：成因、拆分/归档/过期策略建议（只建议，不直接删除）：", [row.key || '', db, row.type || '未知', row.memory ?? '未知', row.length ?? '未知', row.ttl ?? '未知']),
      ].join('\n'), { assetId: assetIdOf(asset) }) },
  ]
}
export function redisConsoleErrorIntent({ asset, db = 0, command = '',
  error = '' } = {}) {
  return askAi({ module: 'redis-console', label: 'Redis 控制台报错' }, [
    $t("我在 Redis（{0}，db{1}）执行命令报错，请分析原因并给出修正命令（只给命令，不要替我执行）：", [asset?.name || '', db]),
    command ? $t("命令：{0}", [command]) : '', $t("报错：{0}", [error]),
  ].filter(Boolean).join('\n'), { assetId: assetIdOf(asset) })
}
/** fill 按 queryKind 分发：mongo 填 pipeline/mongosh、es 填 DSL，
 *  不把 SQL 填进非 SQL 编辑器；形状不对如实拒绝并说明。 */
export function queryKindFill(queryKind, text) {
  const body = String(text ?? '').trim()
  if (!body) return { ok: false, reason: '内容为空' }
  if (queryKind === 'mongo') {
    if (/^\s*(select|insert|update|delete|create|drop)\b/i.test(body))
      return { ok: false, reason: '这是 SQL，Mongo 查询页需要 mongosh/pipeline，已拒绝填入' }
    return { ok: true, kind: 'mongo', text: body }
  }
  if (queryKind === 'es') {
    if (/^\s*(select|insert|update|delete|create|drop)\b/i.test(body))
      return { ok: false, reason: '这是 SQL，ES 查询页需要 DSL JSON，已拒绝填入' }
    try { JSON.parse(body) } catch {
      return { ok: false, reason: 'ES DSL 不是合法 JSON，已拒绝填入' } }
    return { ok: true, kind: 'es', text: body }
  }
  return { ok: true, kind: 'sql', text: body }
}
export function aiQueryPrompt(queryKind, requirement = '') {
  const head = queryKind === 'mongo'
    ? '生成 MongoDB mongosh 查询（如 db.coll.aggregate([...])），只输出查询本身，不要 SQL，不要解释'
    : queryKind === 'es'
      ? '生成 Elasticsearch Query DSL（JSON 对象），只输出 JSON，不要 SQL，不要解释'
      : '生成 SQL，只输出 SQL 本身，不要解释'
  return `${head}：${requirement}`
}
/** 从 AI 输出提取对应 kind 的查询（mongo 取 db.* 语句、es 取 JSON、
 *  sql 取代码块/语句），提取不到返回空串不编造。 */
export function extractQueryForKind(queryKind, output) {
  const text = String(output ?? '')
  const fenced = text.match(/```(?:\w+)?\s*\n?([\s\S]*?)```/)
  const body = (fenced ? fenced[1] : text).trim()
  if (queryKind === 'es') {
    const start = body.indexOf('{'), end = body.lastIndexOf('}')
    if (start < 0 || end <= start) return ''
    const json = body.slice(start, end + 1)
    try { JSON.parse(json); return json } catch { return '' }
  }
  if (queryKind === 'mongo') {
    const m = body.match(/db\.[\s\S]+/)
    return m ? m[0].trim().replace(/;$/, '') : ''
  }
  return body
}

// 连接失败排查链
export function connFailureActions({ asset, error = '',
  localTerminalId = 'builtin:local-terminal' } = {}) {
  const src = { module: 'conn-failure', label: $t("连接失败：{0}", [asset?.name || '']) }
  const host = asset?.host || asset?.raw?.host || ''
  const port = asset?.port || asset?.raw?.port || ''
  const probe = host
    ? `ping -c 3 ${host}${port ? `; nc -vz -w 3 ${host} ${port} || telnet ${host} ${port}` : ''}`
    : ''
  return [
    { key: 'tunnel', icon: 'mdi-lan-connect', label: '查看隧道',
      intent: { kind: 'open-tunnel', mode: 'execute', source: src,
        target: { assetId: assetIdOf(asset) },
        payload: { focusAssetId: assetIdOf(asset), host, port } } },
    { key: 'terminal-probe', icon: 'mdi-console', label: '终端排查',
      disabled: !host, reason: host ? '' : '该连接没有主机地址',
      intent: host ? { kind: 'open-terminal', mode: 'prefill', source: src,
        target: { assetId: localTerminalId },
        payload: { command: probe } } : null },
    { key: 'ask-ai', icon: 'mdi-creation-outline', label: '问 AI',
      intent: askAi(src, [
        $t("连接「{0}」（{1} {2}{3}）连不上，请分析可能原因与排查顺序（网络/端口/隧道/认证/服务状态，只建议不直接改配置）：", [asset?.name || '', asset?.type || asset?.raw?.kind || '', host, port ? ':' + port : '']),
        $t("错误：{0}", [error || '（无错误文本）']),
      ].join('\n'), { assetId: assetIdOf(asset) }) },
    { key: 'edit', icon: 'mdi-pencil-outline', label: '编辑连接',
      intent: { kind: 'edit-conn', mode: 'execute', source: src,
        target: { assetId: assetIdOf(asset) }, payload: {} } },
  ]
}

// 全局搜索下一步
export function searchNextSteps(item = {}) {
  const src = { module: 'global-search', label: $t("搜索：{0}", [item.name || '']) }
  const assetId = String(item.asset?.id ?? item.assetId ?? '')
  const base = { assetId, db: item.db || '', schema: item.schema || '',
    table: item.table || '' }
  if (item.objKind === 'key' || item.kind === 'key')
    return [{ key: 'open-key', icon: 'mdi-key-outline', label: '打开键',
      intent: { kind: 'open-table', mode: 'execute', source: src,
        target: base, payload: {} } }]
  if (item.kind === 'container')
    return [
      { key: 'detail', icon: 'mdi-information-outline', label: '容器详情',
        intent: monitorContainerIntent({ asset: item.asset,
          container: { id: item.containerId, name: item.name } }) },
      { key: 'logs', icon: 'mdi-text-box-outline', label: '日志',
        intent: monitorContainerIntent({ asset: item.asset,
          container: { id: item.containerId, name: item.name },
          tab: 'log' }) },
    ]
  if (item.kind === 'task')
    return [{ key: 'runs', icon: 'mdi-link-variant', label: '运行记录',
      intent: { kind: 'open-run', mode: 'execute', source: src,
        target: { taskId: item.taskId || '' }, payload: {} } }]
  if (item.kind === 'file')
    return [{ key: 'open-dir', icon: 'mdi-folder-open-outline', label: '打开目录',
      intent: { kind: 'open-files', mode: 'execute', source: src,
        target: { assetId: assetId || 'builtin:local-terminal',
          path: item.path || '/' },
        payload: { side: item.side || (assetId ? 'remote' : 'local') } } }]
  if (item.table)
    return [
      { key: 'open-data', icon: 'mdi-table-eye', label: '打开数据',
        intent: { kind: 'open-table', mode: 'execute', source: src,
          target: base, payload: {} } },
      { key: 'design', icon: 'mdi-table-cog', label: '设计',
        intent: { kind: 'open-designer', mode: 'prefill', source: src,
          target: base, payload: {} } },
      { key: 'er', icon: 'mdi-link-variant', label: 'ER 图',
        intent: { kind: 'open-er', mode: 'execute', source: src,
          target: base, payload: { highlight: item.table } } },
    ]
  return []
}

// 设置深链
export function parseSettingTarget(target) {
  const raw = String(target || '').trim()
  if (!raw) return { page: 'general', row: '' }
  const [page, ...rest] = raw.split('/')
  return { page: page || 'general', row: rest.join('/') }
}
export function settingIntent({ page = 'general', row = '',
  source = { module: 'home-feed', label: '首页卡去设置' } } = {}) {
  return { kind: 'open-settings', mode: 'execute', source,
    target: { settingPage: page, settingRow: row }, payload: {} }
}
/** 首页卡 -> 设置落点推断（安静时段/审批/模型等），无把握回 general。 */
export function settingTargetForFeedItem(item = {}) {
  const text = `${item.kind || ''} ${item.title || ''} ${item.body || ''}`
  if (/安静|quiet/i.test(text)) return { page: 'general', row: '安静时段' }
  if (/审批|approval/i.test(text)) return { page: 'general', row: '' }
  if (/模型|AI|ai/i.test(text) && item.action?.kind === 'setting')
    return { page: 'ai-model', row: '' }
  const parsed = parseSettingTarget(item.action?.target)
  return item.action?.target ? parsed : { page: 'general', row: '' }
}

// 右键菜单跨模块全覆盖（表/键/容器/文件/连接）
/** 返回建任务/问 AI/打开监控三项的适用性；不适用禁用并说明原因，
 *  不做点了没反应的假按钮。ctx 按 kind 带 asset/table/key/container/path。 */
export function crossModuleMenuItems(kind, ctx = {}) {
  const { asset } = ctx
  const monitorId = asset ? monitorSourceIdForAsset(asset) : null
  const monitorItem = monitorId
    ? { key: 'open-monitor', icon: 'mdi-chart-line', label: '打开监控', disabled: false, reason: '',
        intent: { kind: 'open-monitor', mode: 'execute',
          source: { module: kind + '-menu', label: '右键菜单' },
          target: { assetId: assetIdOf(asset), monitorSourceId: monitorId,
            monitorTab: 'overview' },
          payload: ctx.container ? { highlight: ctx.container.name || '' } : {} } }
    : { key: 'open-monitor', icon: 'mdi-chart-line', label: '打开监控', disabled: true,
        reason: '该连接类型没有监控数据源', intent: null }
  if (kind === 'table') {
    const drafts = dbAutomationDrafts({ asset, db: ctx.db || '',
      table: ctx.table || '' })
    return [
      { key: 'build-task', icon: 'mdi-robot-outline', label: '建自动化任务', disabled: false,
        reason: '', submenu: drafts.map(d => ({ key: d.key,
          label: d.label, intent: d.intent })) },
      { key: 'ask-ai', icon: 'mdi-creation-outline', label: '问 AI', disabled: false, reason: '',
        intent: askAi({ module: 'table-menu', label: $t("表：{0}", [ctx.table || '']) },
          $t("帮我分析表 {0}{1} 的结构、数据量与优化建议（只建议，不直接改表）：", [ctx.db ? ctx.db + '.' : '', ctx.table || '']),
          { assetId: assetIdOf(asset) }) },
      { key: 'open-er', icon: 'mdi-relation-many-to-many', label: '在 ER 图中查看', disabled: false, reason: '',
        intent: { kind: 'open-er', mode: 'execute',
          source: { module: 'table-menu', label: $t("表：{0}", [ctx.table || '']) },
          target: { assetId: assetIdOf(asset), db: ctx.db || '',
            schema: ctx.schema || ctx.db || '', table: ctx.table || '' },
          payload: { highlight: ctx.table || '' } } },
      monitorItem,
    ]
  }
  if (kind === 'key') {
    const acts = redisKeyActions({ asset, db: ctx.db || 0,
      key: ctx.key || {} })
    return [
      { key: 'build-task', icon: 'mdi-robot-outline', label: '建大 key 巡检任务', disabled: false,
        reason: '', intent: acts[1].intent },
      { key: 'ask-ai', icon: 'mdi-creation-outline', label: '问 AI', disabled: false, reason: '',
        intent: acts[0].intent },
      monitorItem,
    ]
  }
  if (kind === 'container') {
    const acts = dockerContainerActions({ asset,
      container: ctx.container || {}, logs: ctx.logs || '' })
    return [
      { key: 'build-task', icon: 'mdi-robot-outline', label: '建自动化任务', disabled: false,
        reason: '', submenu: acts.slice(2).map(a => ({ key: a.key,
          label: a.label, intent: a.intent })) },
      { key: 'ask-ai', icon: 'mdi-creation-outline', label: '问 AI 分析日志', disabled: false, reason: '',
        intent: acts[1].intent },
      { ...monitorItem, intent: acts[0].intent },
    ]
  }
  if (kind === 'file') {
    const path = ctx.path || ''
    const isSsh = !!monitorId && monitorId.startsWith('ssh:')
    return [
      { key: 'build-task', icon: 'mdi-robot-outline', label: '建清理任务',
        disabled: !path, reason: path ? '' : '未选中文件',
        intent: path ? draftIntent(
          { module: 'file-menu', label: $t("文件：{0}", [path]) }, {
            name: $t("定时清理 {0}", [path]), enabled: false, authorized: false,
            targets: [isSsh ? targetOf(asset, 'ssh')
              : { type: 'local', asset_id: '', label: '本机', host: '',
                  port: 0, container: '' }],
            steps: [step('s1', '清理日志/缓存', 'cleanup_files',
              { path, keep_days: 30, max_delete: 1000, pattern: '' }, true)],
            schedule: { cron: '' } }) : null },
      { key: 'ask-ai', icon: 'mdi-creation-outline', label: '问 AI', disabled: !path,
        reason: path ? '' : '未选中文件',
        intent: path ? askAi({ module: 'file-menu', label: $t("文件：{0}", [path]) },
          $t("帮我分析路径 {0} 可能是什么、能否清理、清理影响（只建议，不直接删除）：", [path]),
          { assetId: assetIdOf(asset) }) : null },
      monitorItem,
    ]
  }
  // connection
  return [
    { key: 'build-task', icon: 'mdi-robot-outline', label: '建备份任务', disabled: false, reason: '',
      intent: connBackupDraftIntent(asset) },
    { key: 'ask-ai', icon: 'mdi-creation-outline', label: '问 AI', disabled: false, reason: '',
      intent: askAi({ module: 'conn-menu', label: $t("连接：{0}", [asset?.name || '']) },
        $t("帮我分析连接「{0}」（{1} {2}{3}）的用途、风险与巡检建议（只建议）：", [asset?.name || '', asset?.type || '', asset?.host || '', asset?.port ? ':' + asset.port : '']),
        { assetId: assetIdOf(asset) }) },
    monitorItem,
    { key: 'tunnel', icon: 'mdi-lan-connect', label: '查看隧道', disabled: false, reason: '',
      intent: { kind: 'open-tunnel', mode: 'execute',
        source: { module: 'conn-menu', label: '连接右键' },
        target: { assetId: assetIdOf(asset) },
        payload: { focusAssetId: assetIdOf(asset),
          host: asset?.host || '', port: asset?.port || '' } } },
    { key: 'via-tunnel', icon: 'mdi-lan-connect', label: '经隧道打开', disabled: false, reason: '',
      intent: { kind: 'open-tunnel', mode: 'execute',
        source: { module: 'conn-menu', label: '连接右键经隧道' },
        target: { assetId: assetIdOf(asset) },
        payload: { focusAssetId: assetIdOf(asset), viaTunnel: true,
          host: asset?.host || '', port: asset?.port || '',
          name: asset?.name || '' } } },
  ]
}

// ServerAdmin <-> 资源监控
export function serverAdminMonitorIntent(asset) {
  return { kind: 'open-monitor', mode: 'execute',
    source: { module: 'server-admin', label: $t("服务器管理：{0}", [asset?.name || '']) },
    target: { assetId: assetIdOf(asset),
      monitorSourceId: 'ssh:' + assetIdOf(asset), monitorTab: 'overview' },
    payload: {} }
}
export function monitorServerAdminIntent(source = {}) {
  const assetId = String(source.asset?.id
    ?? String(source.id || '').replace(/^ssh:/, ''))
  return { kind: 'open-conn', mode: 'execute',
    source: { module: 'monitor', label: $t("资源监控：{0}", [source.name || '']) },
    target: { assetId }, payload: { openServerAdmin: true } }
}

// ---------- 阶段 3：动态学习接入场景链 ----------
export const SCENE_USAGE_KEY = 'lmdesk-scene-usage'
const defaultUsageStorage = () => {
  try { return typeof localStorage !== 'undefined' ? localStorage : null }
  catch { return null }
}
export function loadSceneUsage(storage = defaultUsageStorage()) {
  try {
    const v = JSON.parse(storage?.getItem(SCENE_USAGE_KEY) || '{}')
    return v && typeof v === 'object' ? v : {}
  } catch { return {} }
}
export function recordSceneUsage(key, storage = defaultUsageStorage()) {
  if (!key) return loadSceneUsage(storage)
  const usage = loadSceneUsage(storage)
  usage[key] = (Number(usage[key]) || 0) + 1
  try { storage?.setItem(SCENE_USAGE_KEY, JSON.stringify(usage)) } catch {}
  return usage
}
/** 按使用习惯排序（次数降序、同次数保持原序），返回带依据的清单。 */
export function orderByUsage(actions, usage = {}, keyOf = a => a.key) {
  return (actions || []).map((a, i) => ({ a, i,
      n: Number(usage[keyOf(a)]) || 0 }))
    .sort((x, y) => y.n - x.n || x.i - y.i)
    .map(x => x.a)
}
export function usageBasisText(actions, usage = {}, keyOf = a => a.key,
  labelOf = a => a.label) {
  const used = (actions || [])
    .map(a => ({ label: labelOf(a), n: Number(usage[keyOf(a)]) || 0 }))
    .filter(x => x.n > 0).sort((x, y) => y.n - x.n)
  if (!used.length) return ''
  return '按钮已按你的使用习惯排序：'
    + used.map(x => `${x.label}×${x.n}`).join('、')
}
/** 预测卡推荐下一步：按 kind/文案给一个可点意图，无把握返回 null。 */
export function predictionNextStep(item = {}, assets = []) {
  if (!item.prediction && item.level !== 'critical'
      && item.level !== 'warning') return null
  const findAsset = () => assets.find(a =>
    String(a.id) === String(item.asset_id || item.action?.target || ''))
  const text = `${item.kind || ''} ${item.title || ''} ${item.prediction || ''}`
  if (/disk|磁盘/i.test(text))
    return { key: 'pred-disk', icon: 'mdi-harddisk', label: '推荐：看磁盘分析',
      intent: { kind: 'open-monitor', mode: 'execute',
        source: { module: 'home-prediction', label: '预测卡推荐' },
        target: { monitorSourceId: item.action?.target || 'local',
          monitorTab: 'disk' }, payload: {} } }
  if (/offline|连不上|离线/i.test(text)) {
    const asset = findAsset()
    if (!asset) return null
    const acts = connFailureActions({ asset, error: item.body || '' })
    return { key: 'pred-probe', icon: 'mdi-console', label: '推荐：终端排查',
      intent: acts[1].intent }
  }
  if (/task|任务|失败/i.test(text) && (item.task_id || item.quick?.payload))
    return { key: 'pred-run', icon: 'mdi-history', label: '推荐：看运行记录',
      intent: { kind: 'open-run', mode: 'execute',
        source: { module: 'home-prediction', label: '预测卡推荐' },
        target: { taskId: item.task_id || item.quick.payload },
        payload: {} } }
  if (/bigkey|大 key/i.test(text)) {
    const asset = findAsset()
    if (!asset) return null
    return { key: 'pred-bigkey', icon: 'mdi-key-outline', label: '推荐：打开该连接',
      intent: { kind: 'open-conn', mode: 'execute',
        source: { module: 'home-prediction', label: '预测卡推荐' },
        target: { assetId: String(asset.id) }, payload: {} } }
  }
  if (item.action?.kind === 'monitor')
    return { key: 'pred-monitor', icon: 'mdi-chart-line', label: '推荐：看监控',
      intent: { kind: 'open-monitor', mode: 'execute',
        source: { module: 'home-prediction', label: '预测卡推荐' },
        target: { monitorSourceId: item.action.target || 'local',
          monitorTab: item.action.tab || 'overview' }, payload: {} } }
  return null
}
