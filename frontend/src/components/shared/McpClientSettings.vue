<template>
  <!-- 外部 MCP client（只读限权）：配置外部服务、列工具看策略判定、
       只读调用；写工具由后端同一权限策略拦截，前端不绕过。 -->
  <div class="items-wrapper">
    <div class="sec-title"><span class="mdi mdi-lan-connect" aria-hidden="true"></span>{{ $t('外部 MCP 服务（只读）') }}</div>
    <div class="item-group">
      <div class="item-col">
        <div class="item stack">
          <div class="item-head">
            <span class="setting-tip">{{ $t('连接外部 MCP server 并只读调用其工具：与内置 Agent 同一权限策略，写/破坏/无法确认只读的工具一律拦截。请求头与环境变量值加密保存，前端不回读。') }}</span>
          </div>
          <div class="item-body" style="justify-content:flex-start;flex-wrap:wrap;gap:6px">
            <button class="lm-btn" :disabled="busy" @click="addServer"><v-icon size="14">mdi-plus</v-icon>{{ $t('添加外部服务') }}</button>
            <button class="lm-btn ghost" :disabled="busy" @click="load"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button>
          </div>
        </div>
        <div v-if="!servers.length" class="item"><span class="muted">{{ $t('尚未配置外部 MCP 服务') }}</span></div>
        <div v-for="s in servers" :key="s.id || s._key" class="item stack">
          <div class="item-head">
            <span class="name">{{ s.name || $t('未命名服务') }}
              <span class="lm-tag">{{ s.transport === 'stdio' ? 'stdio' : 'HTTP' }}</span>
              <span v-if="!s.enabled" class="lm-tag">{{ $t('已停用') }}</span>
            </span>
            <span class="setting-tip mono">{{ s.transport === 'stdio' ? [s.command, ...(s.args || [])].join(' ') : s.url }}</span>
          </div>
          <div class="item-body" style="justify-content:flex-start;flex-wrap:wrap;gap:6px">
            <button class="lm-btn ghost sm" :disabled="busy" @click="editServer(s)">{{ $t('编辑') }}</button>
            <button class="lm-btn ghost sm" :disabled="busy || !s.id" @click="listTools(s)">{{ $t('连接并列工具') }}</button>
            <button class="lm-btn ghost sm danger-text" :disabled="busy" @click="removeServer(s)">{{ $t('删除') }}</button>
          </div>
          <template v-if="toolsOf[s.id]">
            <div v-if="!toolsOf[s.id].length" class="setting-tip">{{ $t('该服务未返回任何工具') }}</div>
            <div v-for="tool in toolsOf[s.id]" :key="tool.name" class="tool-row">
              <span class="lm-tag" :class="tool.read_only ? 'ok' : 'bad'">
                {{ tool.read_only ? $t('只读可调用') : $t('已拦截') }}</span>
              <div class="tool-main">
                <span class="name mono">{{ tool.name }}</span>
                <span class="setting-tip">{{ tool.description || tool.policy_reason }}</span>
                <span class="setting-tip">{{ tool.policy_reason }}</span>
              </div>
              <button class="lm-icon-btn" :title="$t('权限解读')" @click="aiPermission(s, tool)">
                <v-icon size="15">mdi-creation-outline</v-icon>
              </button>
              <button class="lm-btn ghost sm" :disabled="busy || !tool.read_only"
                @click="pickTool(s, tool)">{{ $t('调用') }}</button>
            </div>
          </template>
        </div>
      </div>
    </div>
  </div>

  <div v-if="form" class="items-wrapper">
    <div class="sec-title"><span class="mdi mdi-pencil-outline" aria-hidden="true"></span>{{ form.id ? $t('编辑外部服务') : $t('添加外部服务') }}</div>
    <div class="item-group">
      <div class="item-col">
        <div class="item"><span class="name">{{ $t('名称') }}</span>
          <span class="value"><input v-model="form.name" class="lm-input ctl-input" :placeholder="$t('例如：文档检索')"></span></div>
        <div class="item"><span class="name">{{ $t('传输方式') }}</span>
          <span class="value">
            <select v-model="form.transport" class="lm-input ctl-input-sm">
              <option value="http">HTTP</option>
              <option value="stdio">stdio</option>
            </select>
          </span></div>
        <div v-if="form.transport === 'http'" class="item stack">
          <div class="item-head"><span class="name">{{ $t('服务地址（Streamable HTTP）') }}</span></div>
          <div class="item-body"><input v-model="form.url" class="lm-input mono" placeholder="http://127.0.0.1:3000/mcp"></div>
        </div>
        <template v-else>
          <div class="item stack">
            <div class="item-head"><span class="name">{{ $t('启动命令') }}</span>
              <span class="setting-tip">{{ $t('直接执行该程序，不经 shell；参数逐行填写') }}</span></div>
            <div class="item-body"><input v-model="form.command" class="lm-input mono" placeholder="npx"></div>
          </div>
          <div class="item stack">
            <div class="item-head"><span class="name">{{ $t('命令参数（每行一个）') }}</span></div>
            <div class="item-body"><textarea v-model="form.args_text" class="lm-input area mono" rows="3"
              placeholder="-y&#10;@modelcontextprotocol/server-filesystem&#10;/path"></textarea></div>
          </div>
        </template>
        <div class="item stack">
          <div class="item-head"><span class="name">{{ form.transport === 'http' ? $t('请求头（一行一个「名称: 值」，值留空保留已存值）') : $t('环境变量（一行一个「名称=值」，值留空保留已存值）') }}</span></div>
          <div class="item-body"><textarea v-model="form.secrets_text" class="lm-input area mono" rows="3"
            :placeholder="form.transport === 'http' ? 'Authorization: Bearer …' : 'API_KEY='"></textarea></div>
        </div>
        <div class="item"><span class="name">{{ $t('启用') }}</span>
          <span class="value"><label class="switch"><input type="checkbox" v-model="form.enabled"><span class="track"></span></label></span></div>
        <div class="item">
          <span class="value" style="justify-content:flex-start">
            <button class="lm-btn primary" :disabled="busy" @click="saveServer">{{ $t('保存') }}</button>
            <button class="lm-btn ghost" @click="form = null">{{ $t('取消') }}</button>
          </span>
        </div>
      </div>
    </div>
  </div>

  <div v-if="callTarget" class="items-wrapper">
    <div class="sec-title"><span class="mdi mdi-play-circle-outline" aria-hidden="true"></span>{{ $t('只读调用') }} · {{ callTarget.server.name }} / {{ callTarget.tool.name }}</div>
    <div class="item-group">
      <div class="item-col">
        <div class="item stack">
          <div class="item-head"><span class="name">{{ $t('参数（JSON）') }}</span>
            <span class="setting-tip mono">{{ JSON.stringify(callTarget.tool.input_schema || {}) }}</span></div>
          <div class="item-body"><textarea v-model="callArgs" class="lm-input area mono" rows="4" placeholder="{}"></textarea></div>
        </div>
        <div class="item">
          <span class="value" style="justify-content:flex-start">
            <button class="lm-btn primary" :disabled="busy" @click="doCall">{{ busy ? $t('调用中…') : $t('调用（只读）') }}</button>
            <button class="lm-btn ghost" @click="callTarget = null; callResult = ''">{{ $t('关闭') }}</button>
          </span>
        </div>
        <div v-if="callResult" class="item stack">
          <div class="item-body"><pre class="lm-sql mono result">{{ callResult }}</pre></div>
        </div>
      </div>
    </div>
  </div>
</template>
<script setup>
import { ref, onMounted } from 'vue'
import { aiMcpClientConfigGet, aiMcpClientConfigSave,
  aiMcpClientTools, aiMcpClientCall } from '../../api/ai.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

const emit = defineEmits(['message'])
const busy = ref(false)
const servers = ref([])
const form = ref(null)
const toolsOf = ref({})
const callTarget = ref(null)
const callArgs = ref('{}')
const callResult = ref('')

function show(text, ok = true) { emit('message', text, ok) }

async function load() {
  try { servers.value = await aiMcpClientConfigGet() }
  catch (e) { show($t('外部 MCP 配置加载失败：') + errText(e), false) }
}
function blankForm() {
  return { id: '', name: '', transport: 'http', url: '', command: '',
    args_text: '', secrets_text: '', enabled: true }
}
function addServer() { form.value = blankForm() }
function editServer(s) {
  // 秘密值永不回填：只列名称、值留空保留后端已存值
  const names = s.transport === 'stdio' ? (s.env_names || []) : (s.header_names || [])
  form.value = { id: s.id, name: s.name, transport: s.transport,
    url: s.url || '', command: s.command || '',
    args_text: (s.args || []).join('\n'),
    secrets_text: names.map((n) => s.transport === 'stdio' ? `${n}=` : `${n}:`).join('\n'),
    enabled: s.enabled !== false }
}
function parseSecrets(text, transport) {
  return String(text || '').split('\n').map((l) => l.trim()).filter(Boolean)
    .map((line) => {
      const sep = transport === 'stdio' ? line.indexOf('=') : line.indexOf(':')
      return sep < 0 ? { name: line, value: '' }
        : { name: line.slice(0, sep).trim(), value: line.slice(sep + 1).trim() }
    }).filter((h) => h.name)
}
function toWire(s, formOverride = null) {
  const f = formOverride
  return {
    id: s.id || '', name: f ? f.name.trim() : s.name,
    transport: f ? f.transport : s.transport,
    url: f ? f.url.trim() : (s.url || ''),
    command: f ? f.command.trim() : (s.command || ''),
    args: f ? f.args_text.split('\n').map((x) => x.trim()).filter(Boolean)
      : (s.args || []),
    headers: f && f.transport === 'http' ? parseSecrets(f.secrets_text, 'http')
      : (s.header_names || []).map((name) => ({ name, value: '' })),
    env: f && f.transport === 'stdio' ? parseSecrets(f.secrets_text, 'stdio')
      : (s.env_names || []).map((name) => ({ name, value: '' })),
    enabled: f ? !!f.enabled : s.enabled !== false,
  }
}
async function saveServer() {
  const f = form.value
  if (!f.name.trim()) return show($t('请填写外部 MCP 服务名称'), false)
  if (f.transport === 'http' && !/^https?:\/\//i.test(f.url.trim()))
    return show($t('服务地址需以 http:// 或 https:// 开头'), false)
  if (f.transport === 'stdio' && !f.command.trim())
    return show($t('请填写启动命令'), false)
  busy.value = true
  try {
    const list = servers.value.map((s) =>
      s.id && s.id === f.id ? toWire(s, f) : toWire(s))
    if (!f.id) list.push(toWire({}, f))
    servers.value = await aiMcpClientConfigSave(list)
    form.value = null
    show($t('外部 MCP 服务已保存（秘密值加密保管）'))
  } catch (e) { show($t('保存外部 MCP 服务失败：') + errText(e), false) }
  finally { busy.value = false }
}
async function removeServer(s) {
  if (!confirm($t('确定删除外部 MCP 服务「{0}」？其保存的请求头/环境变量值也会一并删除。', [s.name]))) return
  busy.value = true
  try {
    servers.value = await aiMcpClientConfigSave(
      servers.value.filter((x) => x.id !== s.id).map((x) => toWire(x)))
    delete toolsOf.value[s.id]
    show($t('外部 MCP 服务已删除'))
  } catch (e) { show($t('删除外部 MCP 服务失败：') + errText(e), false) }
  finally { busy.value = false }
}
async function listTools(s) {
  busy.value = true
  try {
    toolsOf.value = { ...toolsOf.value, [s.id]: await aiMcpClientTools(s.id) }
    show($t('已连接「{0}」，共 {1} 个工具', [s.name, toolsOf.value[s.id].length]))
  } catch (e) { show($t('连接外部 MCP 服务失败：') + errText(e), false) }
  finally { busy.value = false }
}
function aiPermission(server, tool) {
  runAiAction('mcp.permission', { tool, server, title: '权限解读',
    objectName: tool.name, selection: tool.policy_reason || '',
    evidence: [
      { label: $t('服务'), value: server.name || '—' },
      { label: $t('工具'), value: tool.name },
      { label: $t('权限'), value: tool.read_only ? $t('只读可调用') : $t('已拦截') },
    ] })
}
function pickTool(server, tool) {
  callTarget.value = { server, tool }
  callArgs.value = '{}'
  callResult.value = ''
}
async function doCall() {
  let args
  try { args = JSON.parse(callArgs.value || '{}') }
  catch { return show($t('参数不是合法 JSON'), false) }
  busy.value = true
  try {
    const r = await aiMcpClientCall(
      callTarget.value.server.id, callTarget.value.tool.name, args)
    callResult.value = JSON.stringify(r.result, null, 2)
      + (r.truncated ? `\n${$t('（结果过长已截断）')}` : '')
    show(r.is_error ? $t('工具返回错误') : $t('只读调用完成'), !r.is_error)
  } catch (e) { show($t('只读调用失败：') + errText(e), false) }
  finally { busy.value = false }
}
onMounted(load)
</script>
<style scoped>
.ctl-input{width:min(320px,100%);max-width:100%}
.ctl-input-sm{width:120px}
.area{line-height:1.55;resize:vertical;width:100%}
.lm-btn.sm{min-width:0;padding:0 8px;height:26px;font-size:12px}
.lm-btn:disabled{opacity:.45;cursor:default}
.danger-text{color:var(--danger)}
.lm-tag.ok{color:var(--success)}
.lm-tag.bad{color:var(--danger)}
.tool-row{display:flex;align-items:flex-start;gap:8px;padding:6px 0;border-top:1px solid var(--border-soft)}
.tool-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:2px;align-items:flex-start}
.result{width:100%;max-height:320px;overflow:auto;white-space:pre-wrap;word-break:break-word}
</style>
