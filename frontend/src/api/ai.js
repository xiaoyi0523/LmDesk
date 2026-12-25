// AI 功能前端接口：对接后端 ai_* 命令（另一子任务实现）。
// 安全规则：API Key 绝不存 localStorage（浏览器降级只存不含密钥的模型元数据）；
// AI 生成的 SQL / 命令只填入编辑器或经用户确认后执行，绝不自动执行。
// 浏览器预览或未配置模型时走本地模拟流式回复，并明确标注「模拟」。
import { inTauriEnv, invoke, onEvent} from './tauri.js'
import { getSetting, setSetting, setPendingFill} from './tools.js'
import { t as $t } from '../locales/index.js'
import { maskForCurrentExit } from '../components/safety/safety-runtime.js'
import { buildAiContext, storeAiAsk } from '../ai-context.js'

export const aiReal = () => inTauriEnv()
const uid = (p) => p + '-' + Date.now().toString(36) + '-' + Math.random().toString(36).slice(2, 8)

/* ---------------- 浏览器降级存储（不含任何密钥） ---------------- */
function lsGet(key, fallback) {
try { const v = JSON.parse(localStorage.getItem(key) || 'null'); return v?? fallback} catch { return fallback}
}
function lsSet(key, value) { try { localStorage.setItem(key, JSON.stringify(value))} catch {}}

const BUILTIN_PRESETS = [
{ id: 'builtin-chat', name: '通用助手', scene: 'general', system_prompt: '你是 LmDesk 内置的运维与数据库助手，回答简洁准确。', extra: '', builtin: true},
{ id: 'builtin-sql', name: 'SQL 生成', scene: 'sql_generate', system_prompt: '根据表结构生成只读优先的 SQL，只输出 SQL 代码块。', extra: '', builtin: true},
{ id: 'builtin-terminal', name: '终端命令', scene: 'terminal_command', system_prompt: '根据需求生成一条安全的 shell 命令，只输出命令代码块。', extra: '', builtin: true},
]
// 浏览器降级：端口/开关/启用状态与调用记录存 localStorage 模拟持久化
let mockMcp = lsGet('lmdesk-mcp-config', { running: false, port: 18765, config_port: 18765, enabled: false, allow_sql: false, allow_terminal: false, asset_allowlist: null, ssh_mode: 'approval', command_allowlist: [], session_count: 0, sessions: [], tools: ['list_assets'] })
function mockMcpSave() { lsSet('lmdesk-mcp-config', mockMcp); return { ...mockMcp } }

/* ---------------- 模型配置 ---------------- */
export async function aiModelsList() {
if (aiReal()) return (await invoke('ai_models_list')) || []
return lsGet('lmdesk-ai-models', [])
}
export async function aiModelSave(config) {
const cfg = {...config}
if (aiReal()) return invoke('ai_model_save', { config: cfg})
// 浏览器降级：密钥/请求头值/代理凭据直接丢弃、绝不落盘，仅记录名称与是否填过
const list = lsGet('lmdesk-ai-models', [])
const { api_key, custom_headers, proxy, proxy_clear,...rest} = cfg
const old = list.find(m => m.id === rest.id)
const item = {...rest, id: rest.id || uid('model'),
has_api_key:!!api_key ||!!old?.has_api_key,
custom_header_names: (custom_headers || []).map(h => String(h.name || '').trim()).filter(Boolean),
proxy_set: proxy_clear ? false : (!!String(proxy || '').trim() || !!old?.proxy_set),
proxy_display: proxy_clear ? '' : (String(proxy || '').trim()
  ? String(proxy).trim().replace(/^(\w+:\/\/)[^/@]*@/, '$1') : (old?.proxy_display || ''))}
const i = list.findIndex(m => m.id === item.id)
if (i >= 0) list[i] = item; else list.push(item)
lsSet('lmdesk-ai-models', list)
return item
}
export async function aiModelDelete(id) {
if (aiReal()) return invoke('ai_model_delete', { id})
lsSet('lmdesk-ai-models', lsGet('lmdesk-ai-models', []).filter(m => m.id!== id))
}
export async function aiModelTest(id, config) {
if (aiReal()) return invoke('ai_model_test', { id: id || null, config: config || null})
return $t('模拟模式：浏览器预览未真正连接模型服务（桌面版将发起真实请求）')
}
// 获取服务商模型列表：走后端同一通道（后端带密钥 GET /models），前端不直连、不落盘密钥
export async function aiModelFetchModels(id, config) {
if (aiReal()) return (await invoke('ai_model_fetch_models', { id: id || null, config: config || null })) || []
return ['mock-strong-1', 'mock-light-1'] // 浏览器模拟模型列表，桌面端带密钥真拉取
}
export async function aiDefaultModelId() {
try { return (await getSetting('ai_default_model')) || ''} catch { return ''}
}
export async function aiSetDefaultModel(id) { return setSetting('ai_default_model', id || '')}
// 从模型列表里挑当前应使用的模型：显式选择 > 默认设置 > 第一个
export async function pickModel(models, preferredId) {
if (!models?.length) return null
if (preferredId && models.some(m => m.id === preferredId)) return preferredId
const def = await aiDefaultModelId()
if (def && models.some(m => m.id === def)) return def
return models[0].id
}

/* ---------------- 提示词预设 ---------------- */
export async function aiPresetsList() {
if (aiReal()) return (await invoke('ai_presets_list')) || []
return lsGet('lmdesk-ai-presets', null) || structuredClone(BUILTIN_PRESETS)
}
export async function aiPresetSave(preset) {
if (aiReal()) return invoke('ai_preset_save', { preset})
const list = await aiPresetsList()
const item = {...preset, id: preset.id || uid('preset'), builtin:!!preset.builtin}
const i = list.findIndex(p => p.id === item.id)
if (i >= 0) list[i] = item; else list.push(item)
lsSet('lmdesk-ai-presets', list)
return item
}
export async function aiPresetDelete(id) {
if (aiReal()) return invoke('ai_preset_delete', { id})
lsSet('lmdesk-ai-presets', (await aiPresetsList()).filter(p => p.id!== id))
}
export async function aiPresetsReset() {
if (aiReal()) return invoke('ai_presets_reset')
// 浏览器降级与后端一致：只重置内置，自定义预设保留
const custom = (await aiPresetsList()).filter(p => !p.builtin)
const merged = [...structuredClone(BUILTIN_PRESETS), ...custom]
lsSet('lmdesk-ai-presets', merged)
return merged
}

/* ---------------- 会话与消息 ---------------- */
export async function aiSessionsList() {
if (aiReal()) return (await invoke('ai_sessions_list')) || []
return lsGet('lmdesk-ai-sessions', [])
}
export async function aiSessionCreate(title, modelId) {
if (aiReal()) return invoke('ai_session_create', { title: title || '未命名会话', modelId: modelId || null})
const s = { id: uid('sess'), title: title || '未命名会话', model_id: modelId || null,
created_at: Date.now(), updated_at: Date.now()}
const list = lsGet('lmdesk-ai-sessions', []); list.unshift(s); lsSet('lmdesk-ai-sessions', list)
return s
}
// 更新会话标题/所用模型（切换模型、定标题后同步，重启恢复靠它）
export async function aiSessionUpdate(id, { title = null, modelId = null} = {}) {
if (!id) return false
if (aiReal()) return invoke('ai_session_update', { id, title, modelId})
const list = lsGet('lmdesk-ai-sessions', [])
const s = list.find(x => x.id === id)
if (!s) return false
if (title) s.title = title
if (modelId !== null) s.model_id = modelId || null
s.updated_at = Date.now(); lsSet('lmdesk-ai-sessions', list)
return true
}
export async function aiSessionDelete(id) {
if (aiReal()) return invoke('ai_session_delete', { id})
lsSet('lmdesk-ai-sessions', lsGet('lmdesk-ai-sessions', []).filter(s => s.id!== id))
const all = lsGet('lmdesk-ai-messages', {}); delete all[id]; lsSet('lmdesk-ai-messages', all)
}
export async function aiMessagesList(sessionId) {
if (aiReal()) return (await invoke('ai_messages_list', { sessionId})) || []
return lsGet('lmdesk-ai-messages', {})[sessionId] || []
}
// meta: { usage, reasoning_content, images, tool_calls } 一并落库
// （用量圈/推理/多模态历史/工具证据 A16：此前 tool_calls 没透传，
// 工具证据落库断裂，下一轮防重复执行的备注永远为空）
export async function aiMessageAppend(sessionId, role, content, meta = {}) {
if (!sessionId) return null
const toolCalls = meta.tool_calls || meta.toolCalls || null
if (aiReal()) return invoke('ai_message_append', { sessionId, role, content,
reasoningContent: meta.reasoning_content || null,
images: meta.images?.length ? meta.images : null,
usage: meta.usage || null,
toolCalls: toolCalls?.length ? toolCalls : null})
const all = lsGet('lmdesk-ai-messages', {})
const msg = { id: uid('msg'), session_id: sessionId, role, content, created_at: Date.now(),
reasoning_content: meta.reasoning_content || '', images: meta.images || [],
tool_calls: toolCalls || [],
prompt_tokens: meta.usage?.prompt_tokens ?? null,
completion_tokens: meta.usage?.completion_tokens ?? null,
total_tokens: meta.usage?.total_tokens ?? null}
all[sessionId] = [...(all[sessionId] || []), msg]
lsSet('lmdesk-ai-messages', all)
const sessions = lsGet('lmdesk-ai-sessions', [])
const s = sessions.find(x => x.id === sessionId)
if (s) { s.updated_at = Date.now(); if (role === 'user' && (!s.title || s.title === '未命名会话' || s.title === '新对话')) s.title = content.trim().slice(0, 24) || (meta.images?.length ? '图片消息' : s.title); lsSet('lmdesk-ai-sessions', sessions)}
return msg
}

/* ---------------- MCP 服务 ---------------- */
export async function aiMcpStart(port, allowSql, allowTerminal, extra = {}) {
if (aiReal()) return invoke('ai_mcp_start', { port: Number(port) || 18765, allowSql:!!allowSql, allowTerminal:!!allowTerminal, assetAllowlist: extra.assetAllowlist ?? null, sshMode: extra.sshMode || null, commandAllowlist: extra.commandAllowlist || null })
const p = Number(port) || 18765
mockMcp = { ...mockMcp, running: true, port: p, config_port: p, enabled: true, allow_sql: !!allowSql, allow_terminal: !!allowTerminal, asset_allowlist: extra.assetAllowlist ?? mockMcp.asset_allowlist, ssh_mode: extra.sshMode || mockMcp.ssh_mode, command_allowlist: extra.commandAllowlist || mockMcp.command_allowlist }
return mockMcpSave()
}
export async function aiMcpSessionsClear() {
if (aiReal()) return invoke('ai_mcp_sessions_clear')
return 0
}
export async function aiMcpSelfTest() {
if (aiReal()) return invoke('ai_mcp_self_test')
return { ok: true, mock: true, steps: [{ step: 'initialize', ok: true, detail: $t('浏览器模拟自检通过，未真正启动 MCP 服务') }, { step: 'tools/list', ok: true, detail: $t('模拟工具 3 个') }] }
}
export async function aiMcpStop() {
if (aiReal()) return invoke('ai_mcp_stop')
mockMcp = { ...mockMcp, running: false, port: null, enabled: false }
return mockMcpSave()
}
export async function aiMcpStatus() {
if (aiReal()) return (await invoke('ai_mcp_status')) || { running: false, port: null, config_port: 18765, enabled: false, allow_sql: false, allow_terminal: false }
return { ...mockMcp }
}
// 保存端口/权限开关（不启动）：后端落连接库，重启后恢复；启用状态不变
export async function aiMcpConfigSave(port, allowSql, allowTerminal, extra = {}) {
if (aiReal()) return invoke('ai_mcp_config_save', { port: Number(port) || 18765, allowSql: !!allowSql, allowTerminal: !!allowTerminal, assetAllowlist: extra.assetAllowlist ?? null, sshMode: extra.sshMode || null, commandAllowlist: extra.commandAllowlist || null })
const p = Number(port) || 18765
mockMcp = { ...mockMcp, config_port: p, allow_sql: !!allowSql, allow_terminal: !!allowTerminal, asset_allowlist: extra.assetAllowlist ?? mockMcp.asset_allowlist, ssh_mode: extra.sshMode || mockMcp.ssh_mode, command_allowlist: extra.commandAllowlist || mockMcp.command_allowlist }
return mockMcpSave()
}
// 调用记录：后端落连接库持久化（最新在前，封顶 200 条）
export async function aiMcpLogList(limit = 100) {
if (aiReal()) return (await invoke('ai_mcp_log_list', { limit })) || []
return lsGet('lmdesk-mcp-log', []).slice(0, limit)
}
export async function aiMcpLogClear() {
if (aiReal()) return invoke('ai_mcp_log_clear')
const n = lsGet('lmdesk-mcp-log', []).length
lsSet('lmdesk-mcp-log', [])
return n
}
// MCP 鉴权 token：后端随机生成、加密存连接库；请求须带 Authorization: Bearer <token>
export async function aiMcpTokenGet() {
if (aiReal()) return invoke('ai_mcp_token_get')
if (!mockMcp.token) mockMcp.token = 'mock-' + uid('token')
return mockMcp.token
}
export async function aiMcpTokenReset() {
if (aiReal()) return invoke('ai_mcp_token_reset')
mockMcp.token = 'mock-' + uid('token')
return mockMcp.token
}

/* ---------------- 外部 MCP client（只读限权） ---------------- */
// 配置含请求头/环境变量值时后端加密保存、前端永不回读值；
// 浏览器预览只存不含值的配置形状，连接/调用明确报错不模拟。
export async function aiMcpClientConfigGet() {
if (aiReal()) return (await invoke('ai_mcp_client_config_get')) || []
const saved = lsGet('lmdesk-mcp-client-config', null)
if (saved) return saved
// 浏览器模拟：预置一个示例外部服务，桌面端读真实配置
return [{ id: 'mock-mcp-docs', name: $t('文档检索（模拟）'), transport: 'http',
url: 'http://127.0.0.1:3000/mcp', command: '', args: [],
header_names: [], env_names: [], enabled: true }]
}
export async function aiMcpClientConfigSave(servers) {
if (aiReal()) return invoke('ai_mcp_client_config_save', { servers })
const view = (servers || []).map(s => ({ id: s.id || uid('mcp-client'),
name: s.name, transport: s.transport, url: s.url || '', command: s.command || '',
args: s.args || [], header_names: (s.headers || []).map(h => h.name).filter(Boolean),
env_names: (s.env || []).map(h => h.name).filter(Boolean), enabled: s.enabled !== false }))
lsSet('lmdesk-mcp-client-config', view)
return view
}
export async function aiMcpClientTools(serverId) {
if (aiReal()) return invoke('ai_mcp_client_tools', { serverId })
return [
{ name: 'search_docs', description: $t('检索文档（模拟工具）'), read_only: true,
policy_reason: $t('浏览器模拟：只读工具放行'), input_schema: { type: 'object', properties: { query: { type: 'string' } } } },
{ name: 'get_page', description: $t('读取页面（模拟工具）'), read_only: true,
policy_reason: $t('浏览器模拟：只读工具放行'), input_schema: { type: 'object', properties: { id: { type: 'string' } } } },
{ name: 'update_doc', description: $t('更新文档（模拟工具）'), read_only: false,
policy_reason: $t('写工具一律拦截（模拟判定）'), input_schema: { type: 'object' } },
]
}
export async function aiMcpClientCall(serverId, tool, args) {
if (aiReal()) return invoke('ai_mcp_client_call', { serverId, tool, args: args || {} })
return { is_error: false, truncated: false,
result: { mock: true, tool, args: args || {},
note: $t('浏览器模拟调用结果，未真正连接外部 MCP 服务') } }
}

/* ---------------- 流式对话 ---------------- */
function mockReply({ scene, messages, context}) {
const last = [...(messages || [])].reverse().find(m => m.role === 'user')?.content || ''
if (scene === 'sql_generate') {
const table = (String(context || '').match(/表\s+([A-Za-z_][\w.]*)/) || [])[1] || 'orders'
return $t('未配置真实模型，以下为本地模拟生成的 SQL，仅供预览流程：\n\n```sql\nSELECT *\nFROM {0}\nORDER BY 1 DESC\nLIMIT 100;\n```\n\n需求是「{1}」。在「设置 → AI → 模型配置」添加真实模型后，这里会按表结构生成贴合需求的 SQL。生成结果只会填入编辑器，不会自动执行。', [table, last.slice(0, 60)])
}
if (scene === 'terminal_command') {
const cmd = /磁盘|空间|disk/.test(last)? 'df -h'
: /内存|memory/.test(last)? 'free -h'
: /进程|占用|cpu/i.test(last)? 'ps aux --sort=-%cpu | head -20'
: /端口|监听/.test(last)? 'ss -tlnp'
: /日志|log/i.test(last)? 'tail -n 100 /var/log/syslog'
: 'ls -la'
return $t('未配置真实模型，以下为本地模拟生成的命令：\n\n```bash\n{0}\n```\n\n在「设置 → AI → 模型配置」添加真实模型后会按需求生成。命令需你确认后才会写入终端执行。', [cmd])
}
return $t('当前未配置真实模型，这是本地模拟的流式回复，用于预览对话流程。你刚才说的是：「{0}」。\n\n到「设置 → AI → 模型配置」添加模型（名称、API 地址、密钥、模型名）并设为默认后，这里就会走真实的流式生成；生成的 SQL / 命令也只会填入编辑器或等你确认，不会自动执行。', [last.slice(0, 80)])
}

/* ---------------- Agent 工具调用（mock 剧本 + 后端事件对接） ----------------
   后端确切契约（src-tauri/src/commands/ai_agent.rs）：
   - Agent 事件只走 ai-agent-data 通道，载荷 { request_id, kind, ... }，
     kind 含 thinking/content/tool_args/tool_start/tool_result/
     approval_request/approval_resolved/chart/fileChanges/diff/
     ssh-tunnel/todo/done/error（归一化见 agent/agent-events.js）；
     ai-chat-data 是普通对话流 ai_chat_stream 的通道（回退时用）。
   - 审批回传命令 ai_tool_approve(approvalId, approved)：
     decision allow/always_allow → approved=true，deny → false。
     「总是允许」后端不感知，由前端记住同工具名、本次运行期间
     后续同工具审批自动回传 approved=true 不再弹窗（只存内存、
     不落盘，重启应用即失效，危险操作不做持久放行）。
   文件撤销命令 ai_file_revert { paths } 后端尚未实现，候选适配保留。 */
// always allow 细粒度规则（2）：后端加密落库，按工具+资产+路径/命令
// 前缀+过期匹配，危险操作不静默；前端只负责创建/列出/撤销。
export async function listAlwaysRules() {
  if (!aiReal()) return []
  const state = await invoke('guard_state_get', { key: 'ai_always_allow' }).catch(() => null)
  return Array.isArray(state?.value) ? state.value : []
}
export async function addAlwaysRule(rule) {
  if (!aiReal()) throw new Error($t('浏览器预览不能保存总是允许规则'))
  return invoke('ai_always_rule_add', { rule })
}
export async function removeAlwaysRule(id) {
  if (!aiReal()) throw new Error($t('浏览器预览不能撤销总是允许规则'))
  return invoke('ai_always_rule_remove', { id })
}
export const clearAlwaysAllowedTools = () => removeAlwaysRule('*').catch(() => {})
export const isToolAlwaysAllowed = () => false // 裁决在后端，前端不再按工具名放行

// 文件变更撤销（1）：真账本撤销/重做，冲突后端报错不覆盖。
// A10：优先传 ledger_id 指向确切变更（idOrPath 同步传 ledger_id 兼容现
// 后端 load(id)；ledgerId/operationId/assetId 供后端新参数）。远端无
// ledger_id 直接拒绝，绝不拿 path 去撤本机同路径记录。
export function agentFileRef(file) {
  if (typeof file === 'string') return { idOrPath: file, ledgerId: null, operationId: null, assetId: null }
  const ledgerId = file?.ledger_id || file?.ledgerId || null
  if (file?.remote && !ledgerId)
    throw new Error($t('远端文件无账本记录，不支持远端撤销：{0}', [file?.path || '']))
  return { idOrPath: String(ledgerId || file?.operation_id || file?.operationId || file?.path || ''),
    ledgerId, operationId: file?.operation_id || file?.operationId || null,
    assetId: file?.asset_id || file?.assetId || null }
}
export async function revertAgentFiles(files, force = false) {
  const refs = (files || []).map(agentFileRef)
  if (!aiReal()) throw new Error($t('浏览器预览没有真实文件账本，不能撤销'))
  const results = []
  for (const ref of refs) results.push(await invoke('ai_file_revert', { ...ref, force }))
  return results
}
export async function redoAgentFiles(files) {
  const refs = (files || []).map(agentFileRef)
  if (!aiReal()) throw new Error($t('浏览器预览没有真实文件账本，不能重做'))
  const results = []
  for (const ref of refs) results.push(await invoke('ai_file_redo', { ...ref }))
  return results
}
export async function listFileLedger() {
  if (!aiReal()) return []
  return invoke('ai_file_ledger_list')
}

// mock 剧本：排查类需求走全卡片（思考/命令/搜索/审批/编辑/文件变更/隧道/图表），
// 查表类需求走 SQL 工具链；其余仍是普通模拟文本。数据为本地模拟，不真执行。
function mockAgentScript(messages) {
  const last = [...(messages || [])].reverse().find(m => m.role === 'user')?.content || ''
  if (/排查|负载|改.*配置|画.*图|工具调用/.test(last)) {
    const nginxDiff = '--- a/etc/nginx/nginx.conf\n+++ b/etc/nginx/nginx.conf\n@@ -12,3 +12,3 @@ http {\n-    worker_connections 1024;\n+    worker_connections 4096;\n }'
    const myDiff = '--- a/etc/my.cnf\n+++ b/etc/my.cnf\n@@ -4,4 +4,13 @@ [mysqld]\n-innodb_buffer_pool_size = 128M\n+innodb_buffer_pool_size = 2G\n+innodb_log_file_size = 512M\n+max_connections = 500\n+slow_query_log = 1\n+long_query_time = 1\n+tmp_table_size = 64M\n+max_heap_table_size = 64M\n+table_open_cache = 2000\n+thread_cache_size = 100\n+query_cache_type = 0\n-query_cache_size = 16M'
    return [
      { event: { kind: 'thinking', text: $t('先看服务器负载与进程占用，再定位 nginx 与 MySQL 配置。') } },
      { event: { kind: 'tool_start', id: 'mock-shell', tool: 'shell', args: { command: 'uptime && top -bn1 | head -15' } } },
      { delay: 650, event: { kind: 'tool_result', id: 'mock-shell', tool: 'shell',
        output: ' 16:51:02 up 42 days, load average: 3.82, 3.41, 2.97\n  PID USER      %CPU  COMMAND\n 1024 mysql     68.4  mysqld\n  812 www       11.2  nginx\n  733 redis      7.6  redis-server' } },
      { event: { kind: 'tool_start', id: 'mock-search', tool: 'search', args: { path: '/etc/nginx' } } },
      { delay: 500, event: { kind: 'tool_result', id: 'mock-search', tool: 'search', output: '/etc/nginx/nginx.conf\n/etc/nginx/conf.d/app.conf' } },
      { approval: { kind: 'approval', id: 'mock-approval', tool: 'edit_file',
        summary: '/etc/nginx/nginx.conf',
        approval: { id: 'mock-approval', tool: 'edit_file', summary: '/etc/nginx/nginx.conf',
          detail: nginxDiff, reason: $t('修改系统配置文件 /etc/nginx/nginx.conf，属于危险操作') } },
        onDeny: [
          { text: $t('已按你的决定跳过配置修改，下面是排查结果。\n\n') },
        ],
        onAllow: [
          { event: { kind: 'tool_result', id: 'mock-approval', tool: 'edit_file',
            args: { path: '/etc/nginx/nginx.conf' }, diff: nginxDiff, output: $t('已修改 worker_connections 为 4096') } },
          { event: { kind: 'fileChanges', id: 'mock-files', files: [
            { path: '/etc/nginx/nginx.conf', additions: 1, deletions: 1, diff: nginxDiff },
            { path: '/etc/my.cnf', additions: 11, deletions: 2, diff: myDiff },
          ] } },
        ] },
      { event: { kind: 'tool_start', id: 'mock-tunnel', tool: 'ssh_tunnel',
        args: { local: '127.0.0.1:13306', remote: '127.0.0.1:3306' } } },
      { delay: 550, event: { kind: 'tool_result', id: 'mock-tunnel', tool: 'ssh_tunnel',
        args: { local: '127.0.0.1:13306', remote: '127.0.0.1:3306' }, output: $t('隧道已建立：127.0.0.1:13306 → 127.0.0.1:3306') } },
      { event: { kind: 'tool_start', id: 'mock-logs', tool: 'docker_logs', args: { container: 'lmdesk-web' } } },
      { delay: 550, event: { kind: 'tool_result', id: 'mock-logs', tool: 'docker_logs', args: { container: 'lmdesk-web' },
        output: 'GET /api/health 200 3ms\nERROR upstream timeout after 10s\nGET / 200 12ms\nERROR connection reset by peer\nWARN slow query 2.1s' } },
      { event: { kind: 'tool_start', id: 'mock-upload', tool: 'upload', summary: 'app.tar.gz → /opt/app/' } },
      { delay: 450, event: { kind: 'tool_update', id: 'mock-upload', tool: 'upload', summary: 'app.tar.gz → /opt/app/', progress: 68 } },
      { delay: 550, event: { kind: 'tool_result', id: 'mock-upload', tool: 'upload', summary: 'app.tar.gz → /opt/app/', output: $t('已上传 app.tar.gz（12.4 MB）到 /opt/app/') } },
      { event: { kind: 'chart', id: 'mock-chart', title: $t('各进程 CPU 占用 %'), subtitle: $t('采样于排查时'),
        chart: { chart_type: 'bar', labels: ['mysqld', 'nginx', 'redis', 'java', 'node'],
          series: [{ name: 'CPU %', data: [68, 11, 8, 5, 3] }], x_name: $t('进程'), y_name: 'CPU %' } } },
      { text: $t('排查完了：mysqld 是负载大头，nginx 配置已改，图表在上面。') },
      { event: { kind: 'done', stopped_reason: 'stop', saved_chars: 18432 } },
    ]
  }
  if (/报错|失败|连不上|连接超时/.test(last)) {
    return [
      { event: { kind: 'thinking', text: $t('先试连目标库，确认是网络还是账号问题。') } },
      { event: { kind: 'tool_start', id: 'mock-err', tool: 'execute_sql',
        args: { sql: 'SELECT 1', database: 'shop' } } },
      { delay: 700, event: { kind: 'tool_result', id: 'mock-err', tool: 'execute_sql',
        args: { sql: 'SELECT 1', database: 'shop' },
        error: $t('连接超时 10 秒（浏览器模拟）') } },
      { text: $t('没连上：先确认主机端口可达，再看账号权限。点报错卡上的重试可再试一次。') },
    ]
  }
  const tableMatch = last.match(/\b(users|orders|[a-z_][\w]*)\s*表/i)
  if (tableMatch && /查|看|最近|注册|订单/.test(last)) {
    const table = tableMatch[1]
    const isUsers = table === 'users'
    return [
      { event: { kind: 'thinking', text: $t('先看 {0} 表结构，再查最近{1}。', [table, isUsers ? $t('注册用户') : $t('订单')]) } },
      { event: { kind: 'tool_start', id: 'mock-ddl', tool: 'get_table_ddl', args: { table } } },
      { delay: 700, event: { kind: 'tool_result', id: 'mock-ddl', tool: 'get_table_ddl', args: { table },
        output: isUsers
          ? 'CREATE TABLE `users` (\n  `id` bigint NOT NULL AUTO_INCREMENT,\n  `name` varchar(64) NOT NULL,\n  `email` varchar(128) NOT NULL,\n  `created_at` datetime NOT NULL,\n  PRIMARY KEY (`id`)\n)'
          : 'CREATE TABLE `orders` (\n  `id` bigint NOT NULL AUTO_INCREMENT,\n  `user_id` bigint NOT NULL,\n  `amount` decimal(10,2) NOT NULL,\n  `created_at` datetime NOT NULL,\n  PRIMARY KEY (`id`)\n)' } },
      { event: { kind: 'tool_start', id: 'mock-sql', tool: 'execute_sql',
        running_summary: isUsers ? $t('正在查询 users 表最近 5 个注册用户') : $t('正在查询 orders 表最近 5 笔订单'),
        args: { sql: isUsers
          ? 'SELECT id, name, email, created_at FROM users ORDER BY created_at DESC LIMIT 5'
          : 'SELECT id, user_id, amount, created_at FROM orders ORDER BY created_at DESC LIMIT 5' } } },
      { delay: 900, event: { kind: 'tool_result', id: 'mock-sql', tool: 'execute_sql',
        args: { sql: isUsers
          ? 'SELECT id, name, email, created_at FROM users ORDER BY created_at DESC LIMIT 5'
          : 'SELECT id, user_id, amount, created_at FROM orders ORDER BY created_at DESC LIMIT 5' },
        output: isUsers
          ? 'id | name | email | created_at\n5 | 王小明 | wang@example.com | 2026-12-21 10:24:00\n4 | 李雷 | lilei@example.com | 2026-12-20 16:02:11\n3 | 韩梅梅 | han@example.com | 2026-12-19 09:41:37\n2 | 张三 | zhangsan@example.com | 2026-12-18 22:15:03\n1 | 李四 | lisi@example.com | 2026-12-17 08:30:45\n(5 rows)'
          : 'id | user_id | amount | created_at\n105 | 5 | 299.00 | 2026-12-21 18:42:10\n104 | 3 | 129.50 | 2026-12-21 15:07:33\n103 | 5 | 59.90 | 2026-12-20 21:18:04\n102 | 2 | 899.00 | 2026-12-20 11:52:47\n101 | 1 | 39.00 | 2026-12-19 09:26:15\n(5 rows)' } },
      // 表格含 | 不能整段进 $t（vue-i18n 复数分隔符），只译表头句
      { text: isUsers
        ? $t('查到了，users 表最近注册的 5 个用户是：') + '\n\n| ID | 姓名 | 邮箱 | 注册时间 |\n| --- | --- | --- | --- |\n| 5 | 王小明 | wang@example.com | 2026-12-21 10:24 |\n| 4 | 李雷 | lilei@example.com | 2026-12-20 16:02 |\n| 3 | 韩梅梅 | han@example.com | 2026-12-19 09:41 |\n| 2 | 张三 | zhangsan@example.com | 2026-12-18 22:15 |\n| 1 | 李四 | lisi@example.com | 2026-12-17 08:30 |'
        : $t('查到了，orders 表最近 5 笔订单是：') + '\n\n| ID | 用户 | 金额 | 下单时间 |\n| --- | --- | --- | --- |\n| 105 | 5 | 299.00 | 2026-12-21 18:42 |\n| 104 | 3 | 129.50 | 2026-12-21 15:07 |\n| 103 | 5 | 59.90 | 2026-12-20 21:18 |\n| 102 | 2 | 899.00 | 2026-12-20 11:52 |\n| 101 | 1 | 39.00 | 2026-12-19 09:26 |' },
      { event: { kind: 'done', stopped_reason: 'stop', saved_chars: 9264 } },
    ]
  }
  return null
}

/** P13 流式 delta 合并器：同 type+key 的连续分片在 flushMs 窗口
 *  内合并为一段再 emit（text 拼接；tool_args 的 payload 取首片
 *  字段、arguments_delta 拼接）。类型/key 切换、满 maxChars、
 *  显式 flush() 都立即发出，段间顺序与到达顺序一致。 */
export function createDeltaBatcher({ flushMs = 32, maxChars = 4096, emit } = {}) {
  let pending = null, timer = null
  const flush = () => {
    if (timer) { clearTimeout(timer); timer = null }
    if (!pending) return
    const seg = pending; pending = null
    emit?.(seg)
  }
  const push = (seg) => {
    if (!seg?.text && seg?.type !== 'tool_args') return
    if (pending && (pending.type !== seg.type || pending.key !== seg.key)) flush()
    if (!pending) {
      pending = { ...seg }
      timer = setTimeout(flush, flushMs)
    } else {
      pending.text += seg.text
      if (pending.type === 'tool_args')
        pending.payload = { ...pending.payload,
          arguments_delta: pending.text }
    }
    if (pending.text.length >= maxChars) flush()
  }
  return { push, flush }
}

/** 从 Agent 状态提取工具证据（A16 落库形状，与后端
 *  AiToolEvidenceInput 对齐）：只收终局工具卡，摘要限长；
 *  文件变更账本 id 按路径挂回对应工具卡。 */
export function extractToolEvidence(agent) {
  const blocks = agent?.blocks || []
  const files = blocks.filter(b => b?.type === 'fileChanges')
    .flatMap(b => b.files || [])
  const terminal = { done: 'done', error: 'error', denied: 'denied',
    cancelled: 'cancelled', unknown: 'unknown', blocked: 'blocked' }
  const evidence = []
  for (const card of blocks) {
    if (!card?.tool || !terminal[card.status]) continue
    const args = card.args || {}
    const path = args.path || args.file_path || args.to || args.remote_path || ''
    const file = path ? files.find(f => f.path === path && f.ledger_id) : null
    evidence.push({
      tool: String(card.tool),
      status: terminal[card.status],
      ledger_id: file?.ledger_id || card.ledger_id || null,
      asset_id: args.asset_id || file?.asset_id || null,
      error_kind: card.status === 'error'
        ? String(card.endReason || 'tool_error') : null,
      summary: String(card.summary || path || '').slice(0, 240),
    })
  }
  return evidence
}

/** 非 Agent 场景（生成 SQL/命令/注释等纯文本产出）不暴露工具；
 *  无审批事件处理器的调用方（对话框/洞察面板）同样收窄，
 *  否则模型调危险工具后审批无人响应、卡满 120 秒超时。
 *  显式传 enabledTools 时尊重名单（审批自动拒绝兜底见下）。 */
export const NON_AGENT_SCENES = ['sql_generate', 'terminal_command', 'comment_generate']
export function resolveEnabledTools({ scene = 'general', enabledTools = null, hasAgentHandler = false } = {}) {
  if (Array.isArray(enabledTools)) return enabledTools
  if (NON_AGENT_SCENES.includes(scene) || !hasAgentHandler) return []
  return null // Agent 场景且有人接审批：后端默认全工具面
}

// 返回 { promise, cancel, requestId, mock, respondApproval }；
// promise resolve { text, reasoning, usage, lastUsage, stoppedReason,
//   mock, cancelled, requestId }。usage 为 Agent 全轮累计（A16），
// lastUsage 为最后一轮（后端 last_usage 或普通对话单轮 usage），
// 上下文占用只能用 lastUsage，不得拿累计冒充。
// onAgentEvent 收工具/图表/文件变更/审批等事件（thinking/text 仍走
// onReasoning/onDelta，避免重复）。messages 的 user 项可带 images:[dataURL]
export function createChatStream({ modelId, scene = 'general', presetId = null, messages = [], context = null, mentionedAssetIds = null, enabledTools = null, maxSteps = null, approvalTimeoutSecs = null, sessionId = null, toolEvidence = null, onDelta, onUsage, onReasoning, onAgentEvent } = {}) {
// SAFE05 发送给 AI 出口：消息与上下文按 ai 策略脱敏后再发出（本地历史存原文）
messages = (messages || []).map(m => m?.content
  ? { ...m, content: maskForCurrentExit(m.content, 'ai') } : m)
context = context ? maskForCurrentExit(context, 'ai') : context
const requestId = uid('req')
const useMock = !aiReal()
if (aiReal() && !modelId) throw new Error($t('尚未配置 AI 模型，请先在设置中配置模型'))
// A17：run token 从创建起存在，cancel 立即可用——监听注册前/引用准备期
// 点停止也能取消且不启动 invoke（旧实现 cancelImpl 先是空函数）。
const run = { cancelled: false, settled: false, invokeStarted: false, finish: null, unlisteners: [] }
let approvalWaiter = null
// mock 剧本先发审批事件、后登记等待者：自动审批（总是允许命中）可能
// 在等待者登记前回传，先存决定、登记时立即取走（与后端 early 暂存同理）
const earlyApprovalDecisions = new Map()
const cancelImpl = () => {
  if (run.cancelled) return
  run.cancelled = true
  approvalWaiter?.resolve('deny'); approvalWaiter = null; earlyApprovalDecisions.clear()
  // 未启动 invoke 时不发取消命令（后端无此 request，避免误伤其他运行）
  if (!useMock && run.invokeStarted) invoke('ai_chat_cancel', { requestId }).catch(() => {})
  run.flushPending?.() // 取消前把已收到的待合并 delta 落到 UI，不丢尾巴
  if (run.finish && !run.settled) { run.settled = true
    run.unlisteners.forEach(u => { try { u() } catch {} }); run.finish(null) }
}
const respondApproval = async (approval, decision) => {
  const approvalId = approval?.id || approval
  const effective = run.cancelled ? 'deny' : decision
  let result
  if (approvalWaiter && approvalWaiter.id === approvalId) {
    const waiter = approvalWaiter; approvalWaiter = null; waiter.resolve(effective); result = { mock: true }
  } else if (useMock) {
    earlyApprovalDecisions.set(approvalId, effective); result = { mock: true }
  } else {
    result = await invoke('ai_tool_approve', { approvalId, approved: effective !== 'deny' })
  }
  // always_allow：按本次审批的工具+资产+路径/命令前缀建细粒度规则（2）
  if (effective === 'always_allow' && approval?.tool && !useMock) {
    const args = approval.args || {}
    await addAlwaysRule({
      tool: String(approval.tool),
      asset_id: approval.asset_id || args.asset_id || null,
      path_prefix: args.path || args.file_path || null,
      command_prefix: args.command || args.sql || null,
      expires_at: Math.floor(Date.now() / 1000) + 30 * 86400,
    }).catch((e) => { result = { ...(result || {}), alwaysError: String(e?.message || e) } })
  }
  return result
}
const promise = (async () => {
if (useMock) {
  let text = '', reasoning = ''
  const sleep = (ms) => new Promise(r => setTimeout(r, ms))
  // 让创建后同步点停止先落位：取消则剧本根本不启动
  await Promise.resolve()
  if (run.cancelled) return { text, reasoning, usage: null, lastUsage: null,
    stoppedReason: 'cancelled', mock: true, cancelled: true, requestId }
  const emitText = async (full) => {
    for (let i = 0; i < full.length && !run.cancelled; i += 3) {
      const chunk = full.slice(i, i + 3); text += chunk; onDelta?.(chunk, text); await sleep(16)
    }
  }
  const script = scene === 'general' ? mockAgentScript(messages) : null
  if (script) {
    const runSteps = async (steps) => {
      for (const step of steps) {
        if (run.cancelled) return
        if (step.delay) await sleep(step.delay)
        if (run.cancelled) return
        if (step.text) await emitText(step.text)
        else if (step.approval) {
          onAgentEvent?.(step.approval)
          // 无审批处理器：立即拒绝，不悬挂等待
          if (!onAgentEvent) { await runSteps(step.onDeny || []); continue }
          const decision = await new Promise(resolve => {
            if (earlyApprovalDecisions.has(step.approval.id)) {
              resolve(earlyApprovalDecisions.get(step.approval.id))
              earlyApprovalDecisions.delete(step.approval.id)
            } else approvalWaiter = { id: step.approval.id, resolve }
          })
          if (run.cancelled) return
          await runSteps(decision === 'deny' ? (step.onDeny || []) : (step.onAllow || []))
        } else if (step.event?.kind === 'thinking') {
          reasoning += step.event.text; onReasoning?.(step.event.text, reasoning)
        } else if (step.event) onAgentEvent?.(step.event)
      }
    }
    await runSteps(script)
  } else {
    await emitText(mockReply({ scene, messages, context }))
  }
  return { text, reasoning, usage: null, lastUsage: null,
    stoppedReason: run.cancelled ? 'cancelled' : 'stop',
    mock: true, cancelled: run.cancelled, requestId }
}
let text = '', reasoning = '', usage = null, lastUsage = null, stoppedReason = ''
// P13 delta 合并：后端每个 SSE 分片都发一个 Tauri 事件，逐片直达
// UI 会让 Markdown 重渲染/scrollBottom 以 token 速率跑。同类连续
// 分片（content/thinking/tool_args）合并 32ms 或满 4K 字符再发
// 一次 UI 更新；类型切换、非分片事件、终局、取消都先 flush 保序。
const batcher = createDeltaBatcher({
  flushMs: 32, maxChars: 4096,
  emit: (seg) => {
    if (seg.type === 'text') onDelta?.(seg.text, text)
    else if (seg.type === 'reasoning') onReasoning?.(seg.text, reasoning)
    else onAgentEvent?.(seg.payload)
  },
})
run.flushPending = () => batcher.flush()
const settle = (err) => {
  if (run.settled) return
  batcher.flush()
  run.settled = true
  run.unlisteners.forEach(u => { try { u() } catch {} })
  run.finish?.(err)
}
const handlePayload = (p, channel) => {
  if (!p || run.settled) return
  // A17：两条后端通道都带 request_id，严格按 id 过滤；无 id 事件不再被
  // 所有实例接收（旧实现无 id 放行，多实例会串话）。
  const rid = p.request_id || p.run_id || p.requestId || p.runId
  if (!rid || String(rid) !== requestId) return
  const kind = String(p.kind || p.type || p.event || '').toLowerCase()
  const isAgent = kind && !['text', 'content', 'delta', 'thinking', 'reasoning', 'reasoning_delta'].includes(kind)
  // 后端每事件只经一条通道发一次（Agent 走 ai-agent-data、普通对话走
  // ai-chat-data），不做签名去重：tool_args 分片同 id 连续到达，去重会丢片
  if (kind === 'tool_args') {
    // 工具参数分片同 index/id 合并，arguments_delta 拼接与逐片
    // applyAgentEvent 的 argsText 累加等价
    batcher.push({ type: 'tool_args',
      key: String(p.index ?? p.tool_call_id ?? p.id ?? ''),
      text: String(p.arguments_delta || ''), payload: p })
  } else if (isAgent) { batcher.flush(); onAgentEvent?.(p)
    // 显式给了工具但没人接审批事件：立即拒绝该审批，
    // 不让后端等满 approvalTimeoutSecs（默认 120 秒）才按拒绝处理
    if (!onAgentEvent && kind === 'approval_request' && p.approval_id)
      invoke('ai_tool_approve', { approvalId: p.approval_id, approved: false }).catch(() => {})
  }
  // 后端 AgentEvent: thinking/content 都用 delta 字段，靠 kind 分流；
  // 旧 ai-chat-data 用 delta / reasoning_delta 字段
  if (kind === 'thinking' && p.delta) { reasoning += p.delta; batcher.push({ type: 'reasoning', key: '', text: p.delta }) }
  else if (p.delta) { text += p.delta; batcher.push({ type: 'text', key: '', text: p.delta }) }
  if (p.reasoning_delta) { reasoning += p.reasoning_delta; batcher.push({ type: 'reasoning', key: '', text: p.reasoning_delta }) }
  if (p.stopped_reason || p.stoppedReason) stoppedReason = String(p.stopped_reason || p.stoppedReason)
  const payloadLast = p.last_usage || p.lastUsage || p.context_usage || p.contextUsage
  if (payloadLast) lastUsage = payloadLast
  if (p.usage) {
    if (kind === 'step') { lastUsage = p.usage }
    else {
      usage = p.usage
      // 普通对话单轮 usage 即最后一轮；Agent done usage 为全轮累计（A16）
      if (channel === 'ai-chat-data' && !lastUsage) lastUsage = p.usage
    }
    onUsage?.(usage, { lastUsage, cumulative: channel !== 'ai-chat-data' })
  }
  if (kind === 'error' || (p.error && p.done)) {
    settle(new Error(p.error || p.message || $t('生成失败')))
  }
  else if (p.done || kind === 'done') { settle(null) }
}
if (run.cancelled) return { text, reasoning, usage, lastUsage,
  stoppedReason: 'cancelled', mock: false, cancelled: true, requestId }
// 只订后端确切存在的两条通道：ai-agent-data（ai_agent_stream）与
// ai-chat-data（ai_chat_stream 回退）；原 ai-agent-event/ai-tool-data 后端无此事件
run.unlisteners = await Promise.all([
  onEvent('ai-agent-data', (p) => handlePayload(p, 'ai-agent-data')),
  onEvent('ai-chat-data', (p) => handlePayload(p, 'ai-chat-data')),
])
const done = new Promise((resolve, reject) => {
  run.finish = (err) => { err ? reject(err) : resolve() }
})
// 监听注册期间点过停止：不启动 invoke，直接收尾
if (run.cancelled) {
  settle(null)
  return { text, reasoning, usage, lastUsage, stoppedReason: 'cancelled',
    mock: false, cancelled: true, requestId }
}
let invokeError = null
try {
  const narrowedTools = resolveEnabledTools({ scene, enabledTools,
    hasAgentHandler: !!onAgentEvent })
  const streamArgs = { requestId, modelId, scene, presetId: presetId || null, messages,
      context: context || null,
      mentionedAssetIds: mentionedAssetIds?.length ? mentionedAssetIds.map(String) : null,
      // [] = 明确无工具（非 Agent 场景收窄）；null = 后端默认全工具面
      enabledTools: narrowedTools,
      maxSteps: maxSteps || null, approvalTimeoutSecs: approvalTimeoutSecs || null,
      // 工具证据回流（A16）：sessionId 让后端读已落库证据，
      // toolEvidence 直传本会话已完成工具记录，防重复执行
      sessionId: sessionId || null,
      toolEvidence: toolEvidence?.length ? toolEvidence : null }
  run.invokeStarted = true
  try {
    // Agent 工具循环流（后端 ai_agent_stream）；命令未注册时回退普通对话流
    const r = await invoke('ai_agent_stream', streamArgs)
    if (r && typeof r === 'object') {
      if (r.usage && !usage) usage = r.usage
      if ((r.last_usage || r.lastUsage) && !lastUsage) lastUsage = r.last_usage || r.lastUsage
      if ((r.stopped_reason || r.stoppedReason) && !stoppedReason)
        stoppedReason = String(r.stopped_reason || r.stoppedReason)
    }
  } catch (e) {
    if (run.settled || run.cancelled
      || !/not found|unknown command|未找到|不存在/i.test(String(e?.message || e))) throw e
    await invoke('ai_chat_stream', streamArgs)
  }
} catch (e) { invokeError = e }
// A17 终局兜底：invoke 返回即收尾，不无限等可能丢失的终局事件。
// 已收到 error/done 事件时 settled，done 按事件结果落位；取消后 invoke
// 报错按 cancelled 返回，不冒充生成失败。
if (!run.settled) {
  if (invokeError && !run.cancelled && !/cancel/i.test(String(invokeError?.message || invokeError)))
    settle(invokeError instanceof Error ? invokeError : new Error(String(invokeError)))
  else settle(null)
}
await done
return { text, reasoning, usage, lastUsage,
  stoppedReason: stoppedReason || (run.cancelled ? 'cancelled' : 'stop'),
  mock: false, cancelled: run.cancelled, requestId }
})()
return { promise, requestId, mock: useMock, cancel: cancelImpl, respondApproval }
}
// 便捷封装：返回带.cancel 的 Promise
export function streamChat(opts) {
const h = createChatStream(opts)
h.promise.cancel = h.cancel
h.promise.requestId = h.requestId
h.promise.mock = h.mock
h.promise.respondApproval = h.respondApproval
return h.promise
}
export const aiChatCancel = (requestId) => aiReal()? invoke('ai_chat_cancel', { requestId}): Promise.resolve()

/* ---------------- 代码块提取 / 危险命令判定 ---------------- */
export function extractCodeBlocks(text) {
const blocks = []
const re = /```([\w+-]*)\n?([\s\S]*?)```/g
let m
while ((m = re.exec(String(text || '')))) blocks.push({ lang: (m[1] || '').toLowerCase(), code: m[2].trim()})
if (!blocks.length) {
// 无围栏时：整段像 SQL / 命令就当作一块
const t = String(text || '').trim()
if (/^(select|insert|update|delete|with|create|alter|drop)\b/i.test(t)) blocks.push({ lang: 'sql', code: t})
}
return blocks
}
export function extractSql(text) {
const blocks = extractCodeBlocks(text)
return (blocks.find(b => b.lang === 'sql') || blocks[0])?.code || ''
}
export function extractCommand(text) {
const blocks = extractCodeBlocks(text)
const code = (blocks.find(b => ['bash', 'sh', 'shell', 'zsh'].includes(b.lang)) || blocks[0])?.code || ''
return code.split('\n').map(l => l.replace(/^\$\s+/, '')).filter(l => l.trim() &&!l.trim().startsWith('#')).join('\n')
}
const DANGER_RULES = [
[/\brm\s+(-[a-z]*r[a-z]*f|-[a-z]*f[a-z]*r)\b/i, 'rm -rf 递归强制删除'],
[/\brm\s+-[a-z]*r\b[^|;]*\s(\/|~|\/\*|\$HOME)(\s|$)/i, '删除根目录 / 家目录'],
[/\bmkfs(\.\w+)?\b/i, 'mkfs 格式化文件系统'],
[/\bdd\b[^|;]*\bof=\/dev\//i, 'dd 直接写设备'],
[/\b(shutdown|poweroff|halt|reboot|init\s+[06])\b/i, '关机 / 重启'],
[/\bchmod\s+(-R\s+)?0?777\b/i, 'chmod 777 放开全部权限'],
[/\b(curl|wget)\b[^|;]*\|\s*(sudo\s+)?(ba)?sh\b/i, '下载脚本直接管道执行'],
[/(^|[;&|]\s*)>\s*\/dev\/(sd|nvme|hd)/i, '重定向写入磁盘设备'],
[/\bDROP\s+(TABLE|DATABASE)\b/i, 'DROP 删除表 / 库'],
[/\bTRUNCATE\s+TABLE\b/i, 'TRUNCATE 清空表'],
[/\bDELETE\s+FROM\s+\S+\s*(;|$)/i, 'DELETE 无 WHERE 全表删除'],
[/\bkill(all)?\s+-9\b/i, 'kill -9 强制杀进程'],
[/\b(userdel|groupdel)\b/i, '删除用户 / 组'],
[/\biptables\s+-F\b/i, '清空防火墙规则'],
[/:\(\)\s*\{\s*:\|:&\s*\}\s*;/, $t('Fork 炸弹')],
]
export function dangerousCommand(cmd) {
const hits = []
for (const [re, label] of DANGER_RULES) if (re.test(String(cmd || ''))) hits.push($t(label))
return hits
}

/* ---------------- 表结构上下文 / 跨视图入口 ---------------- */
// db_schema 返回 {database, tables:[{name,columns:[{name,data_type,nullable,primary_key,comment}],indexes,foreign_keys}]}
export function schemaToContext(res, { dialect = '', database = '', maxChars = 12000} = {}) {
const tables = res?.tables || []
const head = $t('数据库类型：{0}；当前库/模式：{1}；共 {2} 张表。', [dialect || $t('未知'), database || res?.database || $t('未知'), tables.length])
const parts = [head]
for (const t of tables) {
const cols = (t.columns || []).map(c =>
`${c.name} ${c.data_type || ''}${c.primary_key? ' PK': ''}${c.nullable === false? ' NOT NULL': ''}${c.comment? ` -- ${c.comment}`: ''}`.trim())
let line = $t('表 {0}({1})', [t.name, cols.join(', ')])
const fks = (t.foreign_keys || []).map(f => `${(f.columns || []).join(',')}->${f.ref_table}.${(f.ref_columns || []).join(',')}`)
if (fks.length) line += $t(' 外键: {0}', [fks.join('; ')])
if (parts.join('\n').length + line.length > maxChars) { parts.push($t('…（表较多，剩余表结构已截断）')); break}
parts.push(line)
}
return parts.join('\n')
}
// 查询报错「问 AI」：类型化上下文信封存预填通道，打开 LLMWindow 读取
// （不自动发送）；旧调用只给 text/assetName 仍兼容，asset_id 如实为空
export function askAi(input = {}) {
storeAiAsk(buildAiContext({ scene: 'general', ...input }))
dispatchEvent(new CustomEvent('lmdesk:open-dialog', { detail: 'LLMWindow'}))
}
export function askAiAboutError({ assetName = '', assetId = '', asset = null, dialect = '', sql = '', error = '', queryKind = 'sql', selection = null, evidence = null} = {}) {
const what = queryKind === 'mongo' ? 'MongoDB 查询（mongosh 语法）'
  : queryKind === 'es' ? 'Elasticsearch DSL（JSON）' : 'SQL'
askAi({
scene: 'general', assetName, assetId, asset, selection,
evidence: evidence || [{ id: 'query-error', kind: 'log', title: $t('查询报错'), detail: String(error || '').slice(0, 500), source_ref: assetId ? String(assetId) : '' }],
text: $t('我在{0}{1}执行下面这条 {4} 时报错了，请帮我分析原因并给出修正后的 {4}（只给查询，不要替我执行）：\n\n```\n{2}\n```\n\n报错信息：{3}', [assetName? `「${assetName}」`: '', dialect? `（${dialect}）`: '', sql, error, what]),
})
}
// AI 生成 SQL 填入目标编辑器（只填入，run=false，绝不自动执行）
export function fillSqlToEditor(asset, sql, queryKind = 'sql') {
const fill = { assetId: asset?.raw?.id?? asset?.id?? null, assetName: asset?.name || '', sql, queryKind, run: false}
setPendingFill(fill)
dispatchEvent(new CustomEvent('lmdesk:fill-sql', { detail: fill}))
}
export function goAiSettings() {
try { localStorage.setItem('lmdesk-setting-page', 'ai-model')} catch {}
// 记下来处，设置页给「返回上一页」入口，不让用户跳过去回不来（全功能测试问题 5）
try { sessionStorage.setItem('lmdesk-setting-return', location.hash && !location.hash.startsWith('#/setting') ? location.hash : '#/agent') } catch {}
location.hash = '#/setting'
}

/* ---------------- token 估算（与后端 lm-ai 同口径，用量圈无 usage 时兜底） ---------------- */
export function estimateTokensText(text) {
let t = 0
for (const ch of String(text || '')) t += ch.charCodeAt(0) < 128 ? (/\s/.test(ch) ? 0.25 : 0.3) : 1
return Math.ceil(t)
}
export function estimateTokensMessages(messages) {
return (messages || []).reduce((sum, m) =>
sum + 4 + estimateTokensText(m.content) + (m.images?.length || 0) * 1200, 0)
}
