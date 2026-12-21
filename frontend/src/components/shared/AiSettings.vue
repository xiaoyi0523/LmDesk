<template>
  <div class="ai-settings">
    <div v-if="msg" class="hx-msg" :class="msgOk ? 'ok' : 'warn'">{{ msg }}</div>
    <div v-if="!real" class="hx-msg">{{ $t('浏览器预览模拟模式：模型与预设保存在本机浏览器，API Key 不会被保存；桌面版密钥由后端加密保管，前端不落盘。') }}</div>

    <!-- 模型配置 -->
    <template v-if="section==='model'">
      <div class="sec-title">{{ $t('模型配置') }}</div>
      <div class="panel">
        <div v-if="!models.length" class="muted empty">{{ $t('尚未配置模型，点下方「新增模型」添加一个 OpenAI 兼容接口。') }}</div>
        <div v-for="m in models" :key="m.id" class="model-row" :class="{on:editingId===m.id}">
          <v-icon size="16" color="var(--primary)">mdi-creation-outline</v-icon>
          <span class="model-main">
            <span class="model-name">{{ m.name || m.model }}
              <span v-if="m.id===defaultId" class="hx-tag ok">{{ $t('默认') }}</span>
              <span class="hx-tag">{{ m.has_api_key ? $t('已设密钥') : $t('未设密钥') }}</span>
              <span v-if="m.stream" class="hx-tag">{{ $t('流式') }}</span>
              <span v-if="m.context_window" class="hx-tag">{{ $t('{0}k 上下文', [Math.round(m.context_window/1000)]) }}</span>
              <span v-if="m.custom_header_names?.length" class="hx-tag">{{ $t('{0} 个请求头', [m.custom_header_names.length]) }}</span>
              <span v-if="m.proxy_set" class="hx-tag">{{ $t('代理 {0}', [m.proxy_display]) }}</span>
            </span>
            <span class="muted model-sub mono">{{ m.model }} · {{ m.base_url }}</span>
          </span>
          <button class="hx-btn ghost sm" :disabled="busy" @click="testModel(m)">{{ $t('测试连接') }}</button>
          <button v-if="m.id!==defaultId" class="hx-btn ghost sm" :disabled="busy" @click="setDefault(m)">{{ $t('设为默认') }}</button>
          <button class="hx-btn ghost sm" @click="editModel(m)">{{ $t('编辑') }}</button>
          <button class="hx-btn ghost sm danger-text" :disabled="busy" @click="deleteModel(m)">{{ $t('删除') }}</button>
        </div>
        <div class="row">
          <button class="hx-btn" @click="newModel"><v-icon size="14">mdi-plus</v-icon>{{ $t('新增模型') }}</button>
          <button class="hx-btn ghost" :disabled="busy" @click="loadModels"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button>
        </div>
      </div>

      <div v-if="form" class="sec-title">{{ form.id ? $t('编辑模型') : $t('新增模型') }}</div>
      <div v-if="form" class="panel form-grid">
        <label class="field"><span>{{ $t('名称') }}</span><input v-model="form.name" class="hx-input" :placeholder="$t('例如：DeepSeek')"></label>
        <label class="field"><span>{{ $t('模型名') }}</span><input v-model="form.model" class="hx-input mono" :placeholder="$t('例如：deepseek-chat')"></label>
        <label class="field wide"><span>{{ $t('API 地址（OpenAI 兼容）') }}</span>
          <input v-model="form.base_url" class="hx-input mono" placeholder="https://api.deepseek.com/v1"></label>
        <label class="field wide"><span>API Key</span>
          <input v-model="form.api_key" type="password" class="hx-input mono" autocomplete="off"
            :placeholder="form.has_api_key ? $t('已保存，留空保留旧密钥') : $t('sk-...（仅提交给后端加密保存，前端不落盘）')"></label>
        <label class="field"><span>{{ $t('温度（0–2）') }}</span>
          <input v-model.number="form.temperature" type="number" min="0" max="2" step="0.1" class="hx-input"></label>
        <label class="field"><span>{{ $t('最大输出 Token') }}</span>
          <input v-model.number="form.max_tokens" type="number" min="1" step="1" class="hx-input"></label>
        <div class="field"><span>{{ $t('流式输出') }}</span>
          <label class="switch"><input type="checkbox" v-model="form.stream"><span class="track"></span></label></div>
        <label class="field"><span>{{ $t('上下文窗口（Token，历史截断与用量圈分母）') }}</span>
          <input v-model.number="form.context_window" type="number" min="1024" step="1024" class="hx-input" placeholder="128000"></label>
        <label class="field"><span>{{ $t('HTTP/HTTPS 代理（留空保留已存，SOCKS 不支持）') }}</span>
          <input v-model="form.proxy" class="hx-input mono" autocomplete="off"
            :placeholder="form.proxy_set ? $t('已保存：') + form.proxy_display + $t('（留空保留）') : $t('http://127.0.0.1:7890（可带账号密码）')"></label>
        <div v-if="form.proxy_set" class="field"><span>{{ $t('清除已保存代理') }}</span>
          <label class="switch"><input type="checkbox" v-model="form.proxy_clear"><span class="track"></span></label></div>
        <label class="field wide"><span>{{ $t('自定义请求头（一行一个「名称: 值」，值留空保留已存值；不能覆盖 Authorization）') }}</span>
          <textarea v-model="form.headers_text" class="hx-input area mono" rows="3"
            placeholder="X-Api-Version: 2024-01&#10;X-Route-Tag:"></textarea></label>
        <div class="field wide row">
          <button class="hx-btn primary" :disabled="busy" @click="saveModel">{{ $t('保存模型') }}</button>
          <button class="hx-btn" :disabled="busy" @click="testForm">{{ $t('测试连接') }}</button>
          <button class="hx-btn ghost" @click="form=null">{{ $t('取消') }}</button>
          <span class="muted hint">{{ $t('保存后密钥框立即清空；留空保存不会覆盖已存密钥') }}</span>
        </div>
      </div>

      <div class="sec-title">{{ $t('提示词预设') }}</div>
      <div class="panel">
        <div class="preset-layout">
          <div class="preset-list">
            <button v-for="p in presets" :key="p.id" class="preset-item" :class="{on:presetForm?.id===p.id}" @click="editPreset(p)">
              <span class="preset-name">{{ $t(p.name) }}</span>
              <span class="hx-tag">{{ sceneLabel(p.scene) }}</span>
              <span v-if="p.builtin" class="hx-tag">{{ $t('内置') }}</span>
            </button>
            <div v-if="!presets.length" class="muted empty">{{ $t('暂无预设') }}</div>
          </div>
          <div v-if="presetForm" class="preset-form">
            <label class="field"><span>{{ $t('名称') }}</span><input v-model="presetForm.name" class="hx-input"></label>
            <label class="field"><span>{{ $t('场景') }}</span>
              <select v-model="presetForm.scene" class="hx-input">
                <option value="general">{{ $t('通用助手') }}</option>
                <option value="sql_optimize">{{ $t('SQL 优化') }}</option>
                <option value="sql_explain">{{ $t('SQL 解释') }}</option>
                <option value="terminal_explain">{{ $t('命令解释') }}</option>
                <option value="error_diagnose">{{ $t('报错诊断') }}</option>
                <option value="sql_generate">{{ $t('SQL 生成') }}</option>
                <option value="terminal_command">{{ $t('终端命令') }}</option>
                <option v-if="!['general','sql_generate','terminal_command'].includes(presetForm.scene)" :value="presetForm.scene">{{ presetForm.scene }}</option>
              </select></label>
            <label class="field wide"><span>{{ $t('系统提示词（system_prompt）') }}</span>
              <textarea v-model="presetForm.system_prompt" class="hx-input area" rows="5"></textarea></label>
            <label class="field wide"><span>{{ $t('附加要求（extra）') }}</span>
              <textarea v-model="presetForm.extra" class="hx-input area" rows="3" :placeholder="$t('可选，例如：回答用中文、SQL 只用只读语句')"></textarea></label>
            <div class="row">
              <button class="hx-btn primary" :disabled="busy" @click="savePreset">{{ $t('保存预设') }}</button>
              <button class="hx-btn ghost danger-text" :disabled="busy || !presetForm.id" @click="deletePreset">{{ $t('删除') }}</button>
            </div>
          </div>
        </div>
        <div class="row">
          <button class="hx-btn" @click="newPreset"><v-icon size="14">mdi-plus</v-icon>{{ $t('新增预设') }}</button>
          <button class="hx-btn ghost" :disabled="busy" @click="resetPresets">{{ $t('恢复内置预设') }}</button>
        </div>
      </div>
    </template>

    <!-- MCP 服务 -->
    <template v-else-if="section==='mcp'">
      <div class="sec-title">{{ $t('MCP 服务') }}</div>
      <div class="panel">
        <div class="mcp-row">
          <span class="model-main">
            <span class="model-name">{{ $t('启用 MCP 服务') }} <span class="hx-tag" :class="{ok:mcp.running}">{{ mcp.running ? $t('运行中 · 端口 ') + mcp.port : $t('已停止') }}</span>
            </span>
            <span class="muted model-sub">{{ $t('供外部 AI 客户端调用本机工具；仅监听本机。端口、权限与开关都会保存，重启后解锁连接库自动恢复；改端口或权限前请先停用') }}</span>
          </span>
          <label class="switch"><input type="checkbox" :checked="mcp.running" :disabled="busy" @change="toggleMcp($event.target.checked)"><span class="track"></span></label>
        </div>
        <div class="form-grid">
          <label class="field"><span>{{ $t('监听端口') }}</span>
            <input v-model.number="mcpPort" type="number" min="1" max="65535" class="hx-input" :disabled="mcp.running" @change="saveMcpConfig"></label>
          <div class="field"><span>{{ $t('允许数据读取（SQL / Redis / Docker，高风险）') }}</span>
            <label class="switch"><input type="checkbox" v-model="mcpAllowSql" :disabled="mcp.running" @change="saveMcpConfig"><span class="track"></span></label></div>
          <div class="field"><span>{{ $t('允许终端与文件（SSH 命令 / 文件列表，高风险）') }}</span>
            <label class="switch"><input type="checkbox" v-model="mcpAllowTerminal" :disabled="mcp.running" @change="saveMcpConfig"><span class="track"></span></label></div>
        </div>
        <div class="row">
          <button class="hx-btn ghost" :disabled="busy" @click="loadMcp"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新状态') }}</button>
          <span class="muted hint">{{ $t('工具：连接列表恒有；数据读取含只读 SQL、表结构、Redis 键、Docker 容器/镜像/日志；终端与文件含 SSH 命令（危险命令拦截）、文件列表与本机文本读取。另提供 resources（连接/表结构）与 prompts 模板。开启前请确认') }}</span>
        </div>
        <div class="mcp-row">
          <span class="model-main">
            <span class="model-name">{{ $t('鉴权 Token') }}</span>
            <span class="muted model-sub mono">{{ mcpToken ? (showToken ? mcpToken : mcpToken.slice(0, 8) + '••••••••' + mcpToken.slice(-4)) : $t('连接库解锁后生成') }}</span>
            <span class="muted hint">{{ $t('客户端请求必须带请求头 Authorization: Bearer <token>，无 token 一律拒绝；重置后旧 token 立即失效') }}</span>
          </span>
          <button class="hx-btn ghost sm" :disabled="!mcpToken" @click="showToken = !showToken">{{ showToken ? $t('隐藏') : $t('显示') }}</button>
          <button class="hx-btn ghost sm" :disabled="!mcpToken" @click="copyToken">{{ $t('复制') }}</button>
          <button class="hx-btn ghost sm danger-text" :disabled="busy" @click="resetToken">{{ $t('重置') }}</button>
        </div>
        <div class="mcp-row">
          <span class="model-main">
            <span class="model-name">{{ $t('客户端配置片段') }}</span>
            <span class="muted hint">{{ $t('一键复制到 AI 客户端的 MCP 配置里（含真实 token，请勿外发）') }}</span>
          </span>
          <button class="hx-btn ghost sm" :disabled="!mcpToken" @click="copySnippet('json')">{{ $t('复制 JSON 配置') }}</button>
          <button class="hx-btn ghost sm" :disabled="!mcpToken" @click="copySnippet('curl')">{{ $t('复制 curl 示例') }}</button>
        </div>
        <pre class="snippet mono">{{ mcpSnippetPreview }}</pre>
      </div>

      <div class="sec-title">{{ $t('调用记录') }}</div>
      <div class="panel">
        <div class="row">
          <button class="hx-btn ghost" :disabled="busy" @click="loadMcpLogs"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新记录') }}</button>
          <button class="hx-btn ghost danger-text" :disabled="busy || !mcpLogs.length" @click="clearMcpLogs">{{ $t('清空记录') }}</button>
          <span class="muted hint">{{ $t('工具调用、资源读取与提示词获取都会落库保存（最新在前，最多 200 条；只记参数摘要与成败，不记结果正文）') }}</span>
        </div>
        <div v-if="!mcpLogs.length" class="muted empty">{{ $t('暂无调用记录，外部客户端调用工具后会出现在这里。') }}</div>
        <div v-for="log in mcpLogs" :key="log.id" class="log-row">
          <span class="hx-tag" :class="{ok:log.ok, bad:!log.ok}">{{ log.ok ? $t('成功') : $t('失败') }}</span>
          <span class="model-main">
            <span class="model-name mono">{{ log.tool || log.method }}<span v-if="log.asset_name" class="muted"> · {{ log.asset_name }}</span></span>
            <span v-if="log.summary" class="muted model-sub mono">{{ log.summary }}</span>
          </span>
          <span class="muted hint mono">{{ fmtLogTime(log.ts_ms) }} · {{ log.duration_ms }}ms</span>
        </div>
      </div>
    </template>
  </div>
</template>
<script setup>
import { ref, computed, onMounted } from 'vue'
import { aiReal, aiModelsList, aiModelSave, aiModelDelete, aiModelTest, aiDefaultModelId, aiSetDefaultModel,
  aiPresetsList, aiPresetSave, aiPresetDelete, aiPresetsReset, aiMcpStart, aiMcpStop, aiMcpStatus, aiMcpTokenGet, aiMcpTokenReset,
  aiMcpConfigSave, aiMcpLogList, aiMcpLogClear } from '../../api/ai.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

defineProps({ section: { type: String, default: 'model' } })
const real = aiReal()
const busy = ref(false), msg = ref(''), msgOk = ref(true)
const models = ref([]), defaultId = ref(''), form = ref(null), editingId = ref('')
const presets = ref([]), presetForm = ref(null)
const mcp = ref({ running: false, port: 18765 }), mcpPort = ref(18765)
const mcpAllowSql = ref(false), mcpAllowTerminal = ref(false)
const mcpToken = ref(''), showToken = ref(false)
const mcpLogs = ref([])

function show(text, ok = true) { msg.value = text; msgOk.value = ok }
const sceneLabel = (s) => ({ chat: $t('通用对话'), sql_generate: $t('SQL 生成'), terminal_command: $t('终端命令') })[s] || s || $t('通用对话')

async function loadModels() {
  try {
    models.value = await aiModelsList()
    defaultId.value = await aiDefaultModelId()
    if (defaultId.value && !models.value.some(m => m.id === defaultId.value)) defaultId.value = ''
  } catch (e) { show($t('模型列表加载失败：') + errText(e), false) }
}
function blankForm() {
  return { id: '', name: '', base_url: 'https://api.openai.com/v1', api_key: '', model: '',
    temperature: 0.7, max_tokens: 4096, stream: true, has_api_key: false,
    context_window: 128000, headers_text: '', proxy: '', proxy_set: false, proxy_display: '', proxy_clear: false }
}
function newModel() { form.value = blankForm(); editingId.value = '' }
function editModel(m) {
  // 密钥永不回填前端：api_key 恒为空，留空保存保留后端旧值
  // 请求头值/代理凭据永不回填：名称列出、值留空保留后端旧值
  form.value = { ...blankForm(), ...m, api_key: '', proxy: '', proxy_clear: false,
    context_window: m.context_window || 128000,
    headers_text: (m.custom_header_names || []).map(n => n + ':').join('\n') }
  editingId.value = m.id
}
function formConfig() {
  const f = form.value
  const custom_headers = String(f.headers_text || '').split('\n')
    .map(line => line.trim()).filter(Boolean)
    .map(line => { const i = line.indexOf(':')
      return i < 0 ? { name: line, value: '' }
        : { name: line.slice(0, i).trim(), value: line.slice(i + 1).trim() } })
  return { id: f.id || '', name: f.name.trim(), base_url: f.base_url.trim(), api_key: f.api_key,
    model: f.model.trim(), temperature: Number(f.temperature) || 0,
    max_tokens: Number(f.max_tokens) || 4096, stream: !!f.stream,
    context_window: Number(f.context_window) > 0 ? Number(f.context_window) : null,
    custom_headers, proxy: f.proxy?.trim() || null, proxy_clear: !!f.proxy_clear }
}
function validateForm() {
  const f = form.value
  if (!f.name.trim()) return $t('请填写模型名称')
  if (!/^https?:\/\//i.test(f.base_url.trim())) return $t('API 地址需以 http:// 或 https:// 开头')
  if (!f.model.trim()) return $t('请填写模型名')
  const proxy = f.proxy?.trim()
  if (proxy && !/^https?:\/\//i.test(proxy)) return $t('代理仅支持 http:// 或 https:// 地址（SOCKS 不支持）')
  for (const line of String(f.headers_text || '').split('\n')) {
    const name = line.split(':')[0]?.trim()
    if (name && /^(authorization|host|content-length|content-type)$/i.test(name))
      return $t('自定义请求头不能覆盖 ') + name + $t('（密钥与传输头由应用管理）')
  }
  return ''
}
async function saveModel() {
  const err = validateForm(); if (err) return show(err, false)
  busy.value = true
  try {
    const saved = await aiModelSave(formConfig())
    form.value.api_key = ''; form.value.proxy = '' // 立即清空秘密框，不留在前端
    await loadModels()
    const id = saved?.id || form.value.id
    if (id && !defaultId.value) { await aiSetDefaultModel(id); defaultId.value = id }
    show($t('模型已保存') + (real ? $t('，密钥由后端加密保管') : $t('（模拟模式，密钥未保存）')))
    const m = models.value.find(x => x.id === id)
    if (m) editModel(m); else form.value = null
  } catch (e) { show($t('保存模型失败：') + errText(e), false) }
  finally { busy.value = false }
}
async function testModel(m) {
  busy.value = true; show($t('正在测试连接「') + (m.name || m.model) + '」…')
  try { show(String(await aiModelTest(m.id, null) || $t('连接成功'))) }
  catch (e) { show($t('测试连接失败：') + errText(e), false) }
  finally { busy.value = false }
}
async function testForm() {
  const err = validateForm(); if (err) return show(err, false)
  busy.value = true; show($t('正在测试连接…'))
  try { show(String(await aiModelTest(form.value.id || null, formConfig()) || $t('连接成功'))) }
  catch (e) { show($t('测试连接失败：') + errText(e), false) }
  finally { busy.value = false }
}
async function setDefault(m) {
  try { await aiSetDefaultModel(m.id); defaultId.value = m.id; show($t('已设为默认模型：') + (m.name || m.model)) }
  catch (e) { show($t('设为默认失败：') + errText(e), false) }
}
async function deleteModel(m) {
  if (!confirm($t('确定删除模型「{0}」？其保存的密钥也会一并删除。', [m.name || m.model]))) return
  busy.value = true
  try {
    await aiModelDelete(m.id)
    if (defaultId.value === m.id) { await aiSetDefaultModel(''); defaultId.value = '' }
    if (editingId.value === m.id) { form.value = null; editingId.value = '' }
    await loadModels(); show($t('模型已删除'))
  } catch (e) { show($t('删除模型失败：') + errText(e), false) }
  finally { busy.value = false }
}

async function loadPresets() {
  try {
    presets.value = await aiPresetsList()
    if (!presetForm.value && presets.value.length) editPreset(presets.value[0])
  } catch (e) { show($t('预设列表加载失败：') + errText(e), false) }
}
function editPreset(p) { presetForm.value = { ...p, extra: p.extra || '' } }
function newPreset() { presetForm.value = { id: '', name: $t('新预设'), scene: 'general', system_prompt: '', extra: '', builtin: false } }
async function savePreset() {
  if (!presetForm.value.name.trim()) return show($t('请填写预设名称'), false)
  busy.value = true
  try {
    const saved = await aiPresetSave({ ...presetForm.value, id: presetForm.value.id || '' })
    await loadPresets()
    const p = presets.value.find(x => x.id === (saved?.id || presetForm.value.id))
    if (p) editPreset(p)
    show($t('预设已保存'))
  } catch (e) { show($t('保存预设失败：') + errText(e), false) }
  finally { busy.value = false }
}
async function deletePreset() {
  const p = presetForm.value
  if (!p?.id) return
  if (!confirm($t('确定删除预设「{0}」？{1}', [p.name, p.builtin ? $t('内置预设可通过「恢复内置预设」找回。') : '']))) return
  busy.value = true
  try { await aiPresetDelete(p.id); presetForm.value = null; await loadPresets(); show($t('预设已删除')) }
  catch (e) { show($t('删除预设失败：') + errText(e), false) }
  finally { busy.value = false }
}
async function resetPresets() {
  if (!confirm($t('恢复内置预设？自定义预设将保留，内置预设回到默认内容。'))) return
  busy.value = true
  try { await aiPresetsReset(); presetForm.value = null; await loadPresets(); show($t('已恢复内置预设')) }
  catch (e) { show($t('恢复内置预设失败：') + errText(e), false) }
  finally { busy.value = false }
}

async function loadMcp() {
  try {
    mcp.value = await aiMcpStatus()
    // 端口/权限以持久化配置为准（未运行时 port 为空、看 config_port）
    mcpPort.value = mcp.value.port || mcp.value.config_port || 18765
    mcpAllowSql.value = !!mcp.value.allow_sql
    mcpAllowTerminal.value = !!mcp.value.allow_terminal
    mcpToken.value = await aiMcpTokenGet().catch(() => '')
    await loadMcpLogs()
  } catch (e) { show($t('MCP 状态获取失败：') + errText(e), false) }
}
async function saveMcpConfig() {
  if (mcp.value.running) return
  const port = Number(mcpPort.value)
  if (!port || port < 1 || port > 65535) { show($t('端口需在 1–65535 之间'), false); return }
  try {
    mcp.value = await aiMcpConfigSave(port, mcpAllowSql.value, mcpAllowTerminal.value)
    show($t('MCP 端口与权限已保存，重启后自动恢复'))
  } catch (e) { show($t('保存 MCP 配置失败：') + errText(e), false); await loadMcp() }
}
const mcpUrl = computed(() => `http://127.0.0.1:${mcp.value.port || mcpPort.value}/mcp`)
function mcpSnippet(kind, token) {
  if (kind === 'curl') {
    return `curl -s ${mcpUrl.value} -H 'Content-Type: application/json' -H 'Authorization: Bearer ${token}' -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"curl","version":"1"}}}' -i`
  }
  return JSON.stringify({
    mcpServers: {
      lmdesk: {
        url: mcpUrl.value,
        headers: { Authorization: `Bearer ${token}` },
      },
    },
  }, null, 2)
}
// 预览不露真实 token，复制时才带上
const mcpSnippetPreview = computed(() => mcpSnippet('json', '<token>'))
async function copyText(text, okMsg) {
  try { await navigator.clipboard.writeText(text); show(okMsg) }
  catch { show($t('复制失败，请手动复制'), false) }
}
async function copySnippet(kind) {
  if (!mcpToken.value) return
  await copyText(mcpSnippet(kind, mcpToken.value),
    kind === 'curl' ? $t('curl 示例已复制（含 token，请勿外发）') : $t('客户端配置已复制（含 token，请勿外发）'))
}
async function loadMcpLogs() {
  try { mcpLogs.value = await aiMcpLogList(100) } catch { mcpLogs.value = [] }
}
async function clearMcpLogs() {
  if (!confirm($t('清空全部 MCP 调用记录？此操作不可恢复。'))) return
  busy.value = true
  try {
    const n = await aiMcpLogClear()
    mcpLogs.value = []
    show($t('已清空 {0} 条调用记录', [n]))
  } catch (e) { show($t('清空调用记录失败：') + errText(e), false) }
  finally { busy.value = false }
}
const fmtLogTime = (ts) => ts ? new Date(ts).toLocaleString('zh-CN', { hour12: false }) : ''
async function copyToken() { await copyText(mcpToken.value, $t('MCP token 已复制')) }
async function resetToken() {
  if (!confirm($t('重置 MCP token？旧 token 立即失效，已配置的客户端需要更新请求头。'))) return
  busy.value = true
  try { mcpToken.value = await aiMcpTokenReset(); showToken.value = true; show($t('MCP token 已重置，旧 token 已失效')) }
  catch (e) { show($t('重置 token 失败：') + errText(e), false) }
  finally { busy.value = false }
}
async function toggleMcp(on) {
  busy.value = true
  try {
    if (on) {
      const port = Number(mcpPort.value)
      if (!port || port < 1 || port > 65535) { show($t('端口需在 1–65535 之间'), false); return }
      await aiMcpStart(port, mcpAllowSql.value, mcpAllowTerminal.value)
      show($t('MCP 服务已启动，监听端口 {0}', [port]) + (real ? '' : $t('（模拟）')))
    } else {
      await aiMcpStop(); show($t('MCP 服务已停止'))
    }
    await loadMcp()
  } catch (e) { show((on ? $t('启动') : $t('停止')) + $t(' MCP 服务失败：') + errText(e), false); await loadMcp() }
  finally { busy.value = false }
}

onMounted(() => { loadModels(); loadPresets(); loadMcp() })
</script>
<style scoped>
.ai-settings{display:flex;flex-direction:column;gap:10px}
.sec-title{font-size:12px;font-weight:500;line-height:30px}
.panel{border:1px solid var(--border-soft);border-radius:6px;background:var(--surface-2);padding:12px;display:flex;flex-direction:column;gap:9px}
.row{display:flex;align-items:center;gap:7px;flex-wrap:wrap}
.empty{padding:10px 2px;font-size:12px}
.hint{font-size:11.5px}
.model-row,.mcp-row{display:flex;align-items:center;gap:9px;padding:8px 10px;border:1px solid var(--border-soft);border-radius:6px;background:var(--surface)}
.model-row.on{border-color:var(--primary)}
.model-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:2px}
.model-name{display:flex;align-items:center;gap:7px;font-weight:550;font-size:13px;flex-wrap:wrap}
.model-sub{font-size:11.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.hx-tag.ok{color:var(--success)}
.hx-tag.bad{color:var(--danger)}
.snippet{margin:0;padding:9px 10px;border:1px solid var(--border-soft);border-radius:6px;background:var(--surface);font-size:11.5px;line-height:1.55;white-space:pre-wrap;word-break:break-all;max-height:180px;overflow:auto}
.log-row{display:flex;align-items:center;gap:9px;padding:7px 10px;border:1px solid var(--border-soft);border-radius:6px;background:var(--surface)}
.hx-btn.sm{padding:3px 8px;font-size:12px}
.hx-btn:disabled{opacity:.45;cursor:default}
.danger-text{color:var(--danger)}
.form-grid{display:grid;grid-template-columns:1fr 1fr;gap:12px 16px}
.field{display:flex;flex-direction:column;gap:6px;font-size:12px;color:var(--text-2)}
.field.wide{grid-column:1/-1}
.field .area{line-height:1.55;resize:vertical}
.preset-layout{display:flex;gap:14px;align-items:flex-start}
.preset-list{width:220px;flex:none;display:flex;flex-direction:column;gap:2px}
.preset-item{display:flex;align-items:center;gap:6px;text-align:left;padding:7px 9px;border-radius:6px;width:100%}
.preset-item:hover{background:var(--hover)} .preset-item.on{background:var(--primary-soft)}
.preset-name{flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;font-size:12px}
.preset-form{flex:1;min-width:0;display:grid;grid-template-columns:1fr 1fr;gap:12px 16px}
.preset-form .row{grid-column:1/-1}
@media (max-width:900px){.form-grid,.preset-form{grid-template-columns:1fr}.preset-layout{flex-direction:column}.preset-list{width:100%}}
</style>
