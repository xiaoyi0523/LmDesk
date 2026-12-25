<template>
  <div class="ai-settings">
    <div v-if="msg" class="lm-msg" :class="msgOk ? 'ok' : 'warn'">{{ msg }}</div>
    <div v-if="!real" class="lm-msg">{{ $t('浏览器预览模拟模式：模型与预设保存在本机浏览器，API Key 不会被保存；桌面版密钥由后端加密保管，前端不落盘。') }}</div>

    <!-- 模型配置 -->
    <template v-if="section==='model'">
      <div class="items-wrapper">
        <div class="sec-title"><span class="mdi mdi-creation-outline sec-ico" aria-hidden="true"></span>{{ $t('模型配置') }}</div>
        <div class="item-group">
          <div class="item-col">
            <div v-if="!models.length" class="item"><span class="muted">{{ $t('尚未配置模型，点下方「新增模型」添加一个 OpenAI 兼容接口。') }}</span></div>
            <div v-for="m in models" :key="m.id" class="item model-item" :class="{on:editingId===m.id}">
              <div class="model-main">
                <span class="name">{{ m.name || m.model }}
                  <span v-if="m.id===defaultId" class="lm-tag ok">{{ $t('默认') }}</span>
                  <span class="lm-tag">{{ m.has_api_key ? $t('已设密钥') : $t('未设密钥') }}</span>
                  <span v-if="m.stream" class="lm-tag">{{ $t('流式') }}</span>
                  <span v-if="m.context_window" class="lm-tag">{{ $t('{0}k 上下文', [Math.round(m.context_window/1000)]) }}</span>
                  <span v-if="m.custom_header_names?.length" class="lm-tag">{{ $t('{0} 个请求头', [m.custom_header_names.length]) }}</span>
                  <span v-if="m.proxy_set" class="lm-tag">{{ $t('代理 {0}', [m.proxy_display]) }}</span>
                </span>
                <span class="setting-tip mono">{{ m.model }} · {{ m.base_url }}</span>
              </div>
              <span class="value">
                <button class="lm-btn ghost sm" :disabled="busy" @click="testModel(m)">{{ $t('测试连接') }}</button>
                <button class="lm-icon-btn" :title="$t('连通性诊断')" :disabled="busy" @click="aiDiagnoseModel(m)">
                  <v-icon size="15">mdi-creation-outline</v-icon>
                </button>
                <button v-if="m.id!==defaultId" class="lm-btn ghost sm" :disabled="busy" @click="setDefault(m)">{{ $t('设为默认') }}</button>
                <button class="lm-btn ghost sm" @click="editModel(m)">{{ $t('编辑') }}</button>
                <button class="lm-btn ghost sm danger-text" :disabled="busy" @click="deleteModel(m)">{{ $t('删除') }}</button>
              </span>
            </div>
            <div class="item">
              <span class="value" style="justify-content:flex-start">
                <button class="lm-btn" @click="newModel"><v-icon size="14">mdi-plus</v-icon>{{ $t('新增模型') }}</button>
                <button class="lm-btn ghost" :disabled="busy" @click="loadModels"><v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button>
              </span>
            </div>
          </div>
        </div>
      </div>

      <div v-if="form" class="items-wrapper">
        <div class="sec-title"><span class="mdi mdi-pencil-outline sec-ico" aria-hidden="true"></span>{{ form.id ? $t('编辑模型') : $t('新增模型') }}</div>
        <div class="item-group">
          <div class="item-col">
            <div v-if="!form.id" class="item stack">
              <div class="item-head"><span class="name" :title="$t('选模板后只需填 API Key，接口地址和模型参数已预填；自定义则全部手动填写')">{{ $t('模型模板') }}</span></div>
              <div class="item-body tpl-row">
                <button v-for="t in AI_MODEL_TEMPLATES" :key="t.id" class="tpl-chip" :class="{on:templateId===t.id}" @click="pickTemplate(t.id)">{{ t.label }}</button>
                <button class="tpl-chip" :class="{on:templateId==='custom'}" @click="pickTemplate('custom')">{{ $t('自定义') }}</button>
              </div>
            </div>
            <div class="item"><span class="name">{{ $t('名称') }}</span><span class="value"><input v-model="form.name" class="lm-input ctl-input" :placeholder="$t('例如：DeepSeek')"></span></div>
            <div class="item stack">
              <div class="item-head"><span class="name" :title="$t('保存后密钥框立即清空；留空保存不会覆盖已存密钥')">API Key</span></div>
              <div class="item-body"><input v-model="form.api_key" type="password" class="lm-input mono" autocomplete="off"
                :placeholder="form.has_api_key ? $t('已保存，留空保留旧密钥') : $t('sk-...（仅提交给后端加密保存，前端不落盘）')"></div>
            </div>
            <div class="item"><span class="name">{{ $t('模型名') }}</span><span class="value">
              <template v-if="activeTemplate">
                <select v-model="form.model" class="lm-input mono ctl-input" @change="pickTemplateModel">
                  <option v-for="m in modelOptions" :key="m" :value="m">{{ m }}</option>
                </select>
                <button class="lm-btn ghost sm" :disabled="fetchingModels" @click="fetchModelList">{{ fetchingModels ? $t('获取中…') : $t('获取模型') }}</button>
              </template>
              <input v-else v-model="form.model" class="lm-input mono ctl-input" :placeholder="$t('例如：deepseek-flash')"></span></div>
            <!-- 模板自带接口地址，不显示；自定义/编辑才填 -->
            <div v-if="!activeTemplate" class="item stack">
              <div class="item-head"><span class="name">{{ $t('API 地址（OpenAI 兼容）') }}</span></div>
              <div class="item-body"><input v-model="form.base_url" class="lm-input mono" placeholder="https://api.deepseek.com/v1"></div>
            </div>
            <div v-if="activeTemplate" class="item"><span class="name">{{ $t('高级设置') }}</span><span class="value">
              <button class="lm-btn ghost sm" @click="showAdvanced=!showAdvanced">{{ showAdvanced ? $t('收起') : $t('展开') }}</button></span></div>
            <template v-if="advancedVisible">
            <div class="item"><span class="name">{{ $t('温度（0–2）') }}</span><span class="value">
              <input v-model.number="form.temperature" type="number" min="0" max="2" step="0.1" class="lm-input ctl-input-sm"></span></div>
            <div class="item"><span class="name">{{ $t('最大输出 Token') }}</span><span class="value">
              <input v-model.number="form.max_tokens" type="number" min="1" step="1" class="lm-input ctl-input-sm"></span></div>
            <div class="item"><span class="name">{{ $t('流式输出') }}</span><span class="value">
              <label class="switch"><input type="checkbox" v-model="form.stream"><span class="track"></span></label></span></div>
            <div class="item stack">
              <div class="item-head"><span class="name">{{ $t('上下文窗口') }}</span></div>
              <div class="item-body"><input v-model.number="form.context_window" type="number" min="1024" step="1024" class="lm-input ctl-input" placeholder="128000"></div>
            </div>
            <div class="item stack">
              <div class="item-head"><span class="name">{{ $t('HTTP/HTTPS 代理') }}</span></div>
              <div class="item-body"><input v-model="form.proxy" class="lm-input mono" autocomplete="off"
                :placeholder="form.proxy_set ? $t('已保存：') + form.proxy_display + $t('（留空保留）') : $t('http://127.0.0.1:7890（可带账号密码）')"></div>
            </div>
            <div v-if="form.proxy_set" class="item"><span class="name">{{ $t('清除已保存代理') }}</span><span class="value">
              <label class="switch"><input type="checkbox" v-model="form.proxy_clear"><span class="track"></span></label></span></div>
            <div class="item stack">
              <div class="item-head"><span class="name"><span :title="$t('自定义请求头（一行一个「名称: 值」，值留空保留已存值；不能覆盖 Authorization）')">{{ $t('自定义请求头') }}</span></span></div>
              <div class="item-body"><textarea v-model="form.headers_text" class="lm-input area mono" rows="3"
                placeholder="X-Api-Version: 2024-01&#10;X-Route-Tag:"></textarea></div>
            </div>
            </template>
            <div class="item">
              <span class="value" style="justify-content:flex-start">
                <button class="lm-btn primary" :disabled="busy" @click="saveModel">{{ $t('保存模型') }}</button>
                <button class="lm-btn" :disabled="busy" @click="testForm">{{ $t('测试连接') }}</button>
                <button class="lm-btn ghost" @click="form=null">{{ $t('取消') }}</button>
              </span>
            </div>
          </div>
        </div>
      </div>

      <div class="items-wrapper">
        <div class="sec-title"><span class="mdi mdi-script-text-outline sec-ico" aria-hidden="true"></span>{{ $t('提示词预设') }}</div>
        <div class="item-group preset-layout">
          <div class="item-col preset-list">
            <button v-for="p in presets" :key="p.id" class="preset-item" :class="{on:presetForm?.id===p.id}" @click="editPreset(p)">
              <span class="preset-name">{{ $t(p.name) }}</span>
              <span class="lm-tag">{{ sceneLabel(p.scene) }}</span>
              <span v-if="p.builtin" class="lm-tag">{{ $t('内置') }}</span>
            </button>
            <div v-if="!presets.length" class="item"><span class="muted">{{ $t('暂无预设') }}</span></div>
            <div class="item">
              <span class="value" style="justify-content:flex-start;flex-wrap:wrap">
                <button class="lm-btn" @click="newPreset"><v-icon size="14">mdi-plus</v-icon>{{ $t('新增预设') }}</button>
                <button class="lm-btn ghost" :disabled="busy" @click="resetPresets">{{ $t('恢复内置预设') }}</button>
              </span>
            </div>
          </div>
          <div v-if="presetForm" class="item-col preset-form">
            <div class="item"><span class="name">{{ $t('名称') }}</span><span class="value"><input v-model="presetForm.name" class="lm-input ctl-input"></span></div>
            <div class="item"><span class="name">{{ $t('场景') }}</span><span class="value">
              <select v-model="presetForm.scene" class="lm-input ctl-input">
                <option value="general">{{ $t('通用助手') }}</option>
                <option value="sql_optimize">{{ $t('SQL 优化') }}</option>
                <option value="sql_explain">{{ $t('SQL 解释') }}</option>
                <option value="terminal_explain">{{ $t('命令解释') }}</option>
                <option value="error_diagnose">{{ $t('报错诊断') }}</option>
                <option value="sql_generate">{{ $t('SQL 生成') }}</option>
                <option value="terminal_command">{{ $t('终端命令') }}</option>
                <option v-if="!['general','sql_generate','terminal_command'].includes(presetForm.scene)" :value="presetForm.scene">{{ presetForm.scene }}</option>
              </select></span></div>
            <div class="item stack">
              <div class="item-head"><span class="name">{{ $t('系统提示词') }}</span></div>
              <div class="item-body"><textarea v-model="presetForm.system_prompt" class="lm-input area" rows="5"></textarea></div>
            </div>
            <div class="item stack">
              <div class="item-head"><span class="name">{{ $t('附加要求') }}</span></div>
              <div class="item-body"><textarea v-model="presetForm.extra" class="lm-input area" rows="3" :placeholder="$t('可选，例如：回答用中文、SQL 只用只读语句')"></textarea></div>
            </div>
            <div class="item">
              <span class="value" style="justify-content:flex-start">
                <button class="lm-btn primary" :disabled="busy" @click="savePreset">{{ $t('保存预设') }}</button>
                <button class="lm-btn ghost danger-text" :disabled="busy || !presetForm.id" @click="deletePreset">{{ $t('删除') }}</button>
              </span>
            </div>
          </div>
        </div>
      </div>
    </template>

    <!-- MCP 服务：紧凑布局——状态条 + 权限双列 + 合并卡片，说明收悬停 -->
    <template v-else-if="section==='mcp'">
      <div class="mcp">
        <div class="mcp-card mcp-hero">
          <span class="mdi mdi-lan-connect sec-ico" aria-hidden="true"></span>
          <span class="mcp-title" :title="$t('供外部 AI 客户端调用本机工具；仅监听本机。端口、权限与开关都会保存，重启后解锁连接库自动恢复；改端口或权限前请先停用')">{{ $t('MCP 服务') }}</span>
          <span class="tm-status" :class="mcp.running ? 'on' : 'off'"><i class="dot"></i>{{ mcp.running ? $t('运行中 · 端口 ') + mcp.port : $t('已停止') }}</span>
          <span v-if="mcp.session_count" class="mcp-muted">{{ $t('当前会话') }} {{ mcp.session_count }}<template v-if="(mcp.sessions || []).length"> · {{ (mcp.sessions || []).map(x => x.client || x.id_prefix).join('、') }}</template></span>
          <span class="mcp-spacer"></span>
          <label class="mcp-port"><span>{{ $t('监听端口') }}</span>
            <input v-model.number="mcpPort" type="number" min="1" max="65535" class="lm-input mono mcp-port-input" :disabled="mcp.running" @change="saveMcpConfig">
          </label>
          <button class="lm-icon-btn" :title="$t('刷新状态')" :disabled="busy" @click="loadMcp"><v-icon size="15">mdi-refresh</v-icon></button>
          <button class="lm-icon-btn" :title="$t('测试连接')" :disabled="busy || !mcp.running" @click="selfTestMcp"><v-icon size="15">mdi-play-circle-outline</v-icon></button>
          <button class="lm-icon-btn" :title="$t('权限解读')" @click="aiMcpExposure"><v-icon size="15">mdi-creation-outline</v-icon></button>
          <button v-if="mcp.session_count" class="lm-icon-btn danger-text" :title="$t('清空会话')" :disabled="busy" @click="clearSessions"><v-icon size="15">mdi-lan-disconnect</v-icon></button>
          <label class="switch" :title="$t('启用 MCP 服务')"><input type="checkbox" :checked="mcp.running" :disabled="busy" @change="toggleMcp($event.target.checked)"><span class="track"></span></label>
        </div>
        <div v-if="mcpSelfTest" class="mcp-note">{{ mcpSelfTest }}</div>

        <div class="mcp-card">
          <div class="mcp-grid2">
            <label class="mcp-perm" :class="{on:mcpAllowSql}">
              <span class="mdi mdi-database-outline mcp-perm-ico" aria-hidden="true"></span>
              <span class="mcp-perm-main">
                <span class="mcp-perm-name">{{ $t('数据读取') }}<span class="mcp-risk">{{ $t('高风险') }}</span></span>
                <span class="mcp-perm-sub mono">SQL · Redis · Docker</span>
              </span>
              <span class="switch"><input type="checkbox" v-model="mcpAllowSql" :disabled="mcp.running" @change="saveMcpConfig"><span class="track"></span></span>
            </label>
            <label class="mcp-perm" :class="{on:mcpAllowTerminal}">
              <span class="mdi mdi-console mcp-perm-ico" aria-hidden="true"></span>
              <span class="mcp-perm-main">
                <span class="mcp-perm-name">{{ $t('终端与文件') }}<span class="mcp-risk">{{ $t('高风险') }}</span></span>
                <span class="mcp-perm-sub mono">SSH · {{ $t('文件列表') }}</span>
              </span>
              <span class="switch"><input type="checkbox" v-model="mcpAllowTerminal" :disabled="mcp.running" @change="saveMcpConfig"><span class="track"></span></span>
            </label>
          </div>
          <div class="mcp-row">
            <span class="mcp-label">{{ $t('SSH 命令模式') }}</span>
            <div class="mcp-seg">
              <button :class="{on:mcpSshMode==='approval'}" :disabled="mcp.running" @click="setSshMode('approval')">{{ $t('弹窗审批') }}</button>
              <button :class="{on:mcpSshMode==='allowlist'}" :disabled="mcp.running" @click="setSshMode('allowlist')">{{ $t('命令白名单') }}</button>
            </div>
            <span class="mcp-spacer"></span>
            <span class="mcp-label" :title="$t('数据工具只读，写操作请回应用内。')">{{ $t('当前暴露工具') }}</span>
            <span class="tool-chips"><span v-for="tool in (mcp.tools || [])" :key="tool" class="lm-tag mono">{{ tool }}</span></span>
          </div>
          <textarea v-if="mcpSshMode==='allowlist'" v-model="mcpCmdAllow" class="lm-input area mono mcp-allow" rows="3" :disabled="mcp.running" @change="saveMcpConfig"
            :title="$t('命令前缀白名单（每行一条，如 ls / df -h / systemctl status；含 ; | & 等符号的命令一律拒绝）')" placeholder="ls&#10;df -h"></textarea>
          <div class="mcp-row wrap">
            <span class="mcp-label">{{ $t('连接白名单') }}</span>
            <label v-for="a in mcpAssets" :key="a.id" class="lm-tag mcp-asset" :class="{on:mcpAllowlist.includes(a.id)}">
              <input type="checkbox" :checked="mcpAllowlist.includes(a.id)" :disabled="mcp.running" @change="toggleAllowAsset(a.id, $event.target.checked)"> {{ a.name }}
            </label>
            <span v-if="!mcpAssets.length" class="mcp-muted">{{ $t('暂无连接') }}</span>
            <span class="mcp-muted">{{ $t('不勾选任何连接 = 全部暴露；勾选后仅勾选的连接对 MCP 可见') }}</span>
          </div>
        </div>

        <div class="mcp-card">
          <div class="mcp-row">
            <span class="mdi mdi-key-variant mcp-ico" aria-hidden="true"></span>
            <span class="mcp-label">{{ $t('鉴权 Token') }}</span>
            <span class="mono mcp-token">{{ mcpToken ? (showToken ? mcpToken : mcpToken.slice(0, 8) + '••••••••' + mcpToken.slice(-4)) : $t('连接库解锁后生成') }}</span>
            <span class="mcp-spacer"></span>
            <button class="lm-icon-btn" :title="showToken ? $t('隐藏') : $t('显示')" :disabled="!mcpToken" @click="showToken = !showToken"><v-icon size="15">{{ showToken ? 'mdi-eye-off-outline' : 'mdi-eye-outline' }}</v-icon></button>
            <button class="lm-icon-btn" :title="$t('复制')" :disabled="!mcpToken" @click="copyToken"><v-icon size="15">mdi-content-copy</v-icon></button>
            <button class="lm-btn ghost sm danger-text" :title="$t('重置后旧 token 立即失效')" :disabled="busy" @click="resetToken">{{ $t('重置') }}</button>
          </div>
          <div class="mcp-row wrap">
            <span class="mdi mdi-code-json mcp-ico" aria-hidden="true"></span>
            <span class="mcp-label" :title="$t('含真实 token，请勿外发')">{{ $t('客户端配置片段') }}</span>
            <button class="lm-btn ghost sm" :disabled="!mcpToken" @click="copySnippet('claude')">Claude Code</button>
            <button class="lm-btn ghost sm" :disabled="!mcpToken" @click="copySnippet('cursor')">Cursor</button>
            <button class="lm-btn ghost sm" :disabled="!mcpToken" @click="copySnippet('vscode')">VS Code</button>
            <button class="lm-btn ghost sm" :disabled="!mcpToken" @click="copySnippet('codex')">Codex</button>
            <button class="lm-btn ghost sm" :disabled="!mcpToken" @click="copySnippet('json')">{{ $t('通用 JSON') }}</button>
            <button class="lm-btn ghost sm" :disabled="!mcpToken" @click="copySnippet('curl')">{{ $t('curl 示例') }}</button>
            <span class="mcp-spacer"></span>
            <button class="lm-btn ghost sm" @click="showSnippet = !showSnippet">{{ showSnippet ? $t('收起') : $t('展开') }}</button>
          </div>
          <pre v-if="showSnippet" class="lm-sql mono snippet">{{ mcpSnippetPreview }}</pre>
        </div>

        <div class="mcp-card">
          <div class="mcp-row">
            <span class="mdi mdi-history mcp-ico" aria-hidden="true"></span>
            <span class="mcp-label">{{ $t('调用记录') }}</span>
            <span v-if="mcpLogs.length" class="mcp-muted">{{ mcpLogs.length }}</span>
            <span class="mcp-spacer"></span>
            <input v-model="mcpLogKw" class="lm-input mcp-filter" :placeholder="$t('筛选工具/连接/客户端')">
            <select v-model="mcpLogOk" class="lm-input mcp-filter-sel">
              <option value="">{{ $t('全部') }}</option><option value="ok">{{ $t('成功') }}</option><option value="bad">{{ $t('失败') }}</option>
            </select>
            <button class="lm-icon-btn" :title="$t('刷新记录')" :disabled="busy" @click="loadMcpLogs"><v-icon size="15">mdi-refresh</v-icon></button>
            <button class="lm-icon-btn" :title="$t('导出')" :disabled="!filteredLogs.length" @click="exportLogs"><v-icon size="15">mdi-download-outline</v-icon></button>
            <button class="lm-icon-btn danger-text" :title="$t('清空记录')" :disabled="busy || !mcpLogs.length" @click="clearMcpLogs"><v-icon size="15">mdi-delete-outline</v-icon></button>
          </div>
          <div v-if="!mcpLogs.length" class="mcp-empty">{{ $t('暂无调用记录，外部客户端调用工具后会出现在这里。') }}</div>
          <div v-for="log in filteredLogs" :key="log.id" class="mcp-log">
            <span class="lm-tag" :class="{ok:log.ok, bad:!log.ok}">{{ log.ok ? $t('成功') : $t('失败') }}</span>
            <span class="mono mcp-log-tool">{{ log.tool || log.method }}</span>
            <span v-if="log.asset_name" class="mcp-muted">{{ log.asset_name }}</span>
            <span v-if="log.client" class="mcp-muted">{{ log.client }}</span>
            <span v-if="log.summary" class="mcp-muted mono mcp-log-sum">{{ log.summary }}</span>
            <span class="mcp-spacer"></span>
            <span class="mcp-muted mono">{{ fmtLogTime(log.ts_ms) }} · {{ log.duration_ms }}ms</span>
          </div>
        </div>
        <McpClientSettings @message="show" />
      </div>
    </template>
  </div>
</template>
<script setup>
import { ref, computed, onMounted } from 'vue'
import { aiReal, aiModelsList, aiModelSave, aiModelDelete, aiModelTest, aiModelFetchModels, aiDefaultModelId, aiSetDefaultModel,
  aiPresetsList, aiPresetSave, aiPresetDelete, aiPresetsReset, aiMcpStart, aiMcpStop, aiMcpStatus, aiMcpTokenGet, aiMcpTokenReset,
  aiMcpConfigSave, aiMcpLogList, aiMcpLogClear, aiMcpSessionsClear, aiMcpSelfTest } from '../../api/ai.js'
import { AI_MODEL_TEMPLATES, templateById, applyTemplateToForm, applyTemplateModel, modelOptionsFor } from './ai-model-templates.js'
import McpClientSettings from './McpClientSettings.vue'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

defineProps({ section: { type: String, default: 'model' } })
const real = aiReal()
const busy = ref(false), msg = ref(''), msgOk = ref(true)
const models = ref([]), defaultId = ref(''), form = ref(null), editingId = ref('')
const templateId = ref('custom'), showAdvanced = ref(false)
const activeTemplate = computed(() => form.value && !form.value.id ? templateById(templateId.value) : null)
const fetchedModels = ref([]), fetchingModels = ref(false)
// 下拉选项：获取到的服务商列表优先，没获取/获取失败回退模板预置常用模型；当前选中不在列表里时保留在首位
const modelOptions = computed(() => modelOptionsFor(activeTemplate.value, fetchedModels.value, form.value?.model))
const advancedVisible = computed(() => !activeTemplate.value || showAdvanced.value)
const presets = ref([]), presetForm = ref(null)
const mcp = ref({ running: false, port: 18765 }), mcpPort = ref(18765)
const mcpAllowSql = ref(false), mcpAllowTerminal = ref(false)
const mcpToken = ref(''), showToken = ref(false)
const mcpLogs = ref([])
const mcpSshMode = ref('approval'), mcpCmdAllow = ref(''), mcpAllowlist = ref([]), mcpAssets = ref([])
const mcpSelfTest = ref(''), mcpLogKw = ref(''), mcpLogOk = ref('')
const showSnippet = ref(false)
const filteredLogs = computed(() => mcpLogs.value.filter(l => {
  if (mcpLogOk.value === 'ok' && !l.ok) return false
  if (mcpLogOk.value === 'bad' && l.ok) return false
  const kw = mcpLogKw.value.trim().toLowerCase()
  return !kw || [l.tool, l.method, l.asset_name, l.client, l.summary].some(v => (v || '').toLowerCase().includes(kw))
}))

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
function newModel() {
  form.value = blankForm(); editingId.value = ''; showAdvanced.value = false
  pickTemplate('deepseek')
}
function pickTemplate(id) {
  templateId.value = id; fetchedModels.value = []
  if (!form.value) return
  const tpl = templateById(id)
  if (tpl) applyTemplateToForm(form.value, tpl, models.value.map(m => m.name))
  else Object.assign(form.value, { name: '', base_url: 'https://api.openai.com/v1', model: '',
    temperature: 0.7, context_window: 128000 })
}
function pickTemplateModel() {
  if (activeTemplate.value) applyTemplateModel(form.value, activeTemplate.value, form.value.model)
}
async function fetchModelList() {
  if (!form.value.api_key?.trim()) return show($t('请先填写 API Key，再点「获取模型」拉取该服务的模型列表'), false)
  fetchingModels.value = true; show($t('正在获取模型列表…'))
  try {
    const list = await aiModelFetchModels(null, formConfig())
    if (!list.length) {
      fetchedModels.value = []
      return show($t('服务商未返回模型列表，已回退到模板预置的常用模型，可直接选择后保存'), false)
    }
    fetchedModels.value = list
    show($t('已获取 {0} 个模型，请在下拉里选择', [list.length]))
  } catch (e) {
    fetchedModels.value = []
    show($t('获取模型列表失败：') + errText(e) + $t('。已回退到模板预置的常用模型，可直接选择后保存'), false)
  } finally { fetchingModels.value = false }
}
function editModel(m) {
  // 密钥永不回填前端：api_key 恒为空，留空保存保留后端旧值
  // 请求头值/代理凭据永不回填：名称列出、值留空保留后端旧值
  form.value = { ...blankForm(), ...m, api_key: '', proxy: '', proxy_clear: false,
    context_window: m.context_window || 128000,
    headers_text: (m.custom_header_names || []).map(n => n + ':').join('\n') }
  templateId.value = 'custom'; showAdvanced.value = false; fetchedModels.value = []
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
const safeUrl = (u) => { try { const x = new URL(u); return x.origin + x.pathname } catch { return String(u || '—') } }
async function aiDiagnoseModel(m) {
  busy.value = true; show($t('正在测试连接「') + (m.name || m.model) + '」…')
  let test
  try { test = { ok: true, text: String(await aiModelTest(m.id, null) || $t('连接成功')) } }
  catch (e) { test = { ok: false, text: errText(e) } }
  finally { busy.value = false }
  show(test.ok ? test.text : $t('测试连接失败：') + test.text, test.ok)
  runAiAction('model.connectivity', { model: m, test, title: '连通性诊断',
    objectName: m.name || m.model, selection: test.ok ? '' : test.text,
    evidence: [
      { label: $t('模型'), value: m.model || '—' },
      { label: $t('地址'), value: safeUrl(m.base_url) },
      { label: $t('密钥'), value: m.has_api_key ? $t('已设密钥') : $t('未设密钥') },
      { label: $t('代理'), value: m.proxy_set ? (m.proxy_display || $t('已配置')) : $t('未配置') },
    ] })
}
function aiMcpExposure() {
  runAiAction('mcp.exposure', {
    state: { ...mcp.value, allow_sql: mcpAllowSql.value,
      allow_terminal: mcpAllowTerminal.value, ssh_mode: mcpSshMode.value,
      asset_allowlist: mcpAllowlist.value },
    logs: mcpLogs.value, title: '权限解读', objectName: 'MCP',
    evidence: [
      { label: $t('状态'), value: mcp.value.running ? $t('运行中') : $t('已停止') },
      { label: $t('端口'), value: mcp.value.port || mcpPort.value },
      { label: $t('会话'), value: mcp.value.session_count || 0 },
    ] })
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
    mcpSshMode.value = mcp.value.ssh_mode || 'approval'
    mcpCmdAllow.value = (mcp.value.command_allowlist || []).join('\n')
    mcpAllowlist.value = mcp.value.asset_allowlist || []
    try { const { assetList } = await import('../../api/tauri.js'); mcpAssets.value = (await assetList(null)) || [] } catch { mcpAssets.value = [] }
    mcpToken.value = await aiMcpTokenGet().catch(() => '')
    await loadMcpLogs()
  } catch (e) { show($t('MCP 状态获取失败：') + errText(e), false) }
}
async function saveMcpConfig() {
  if (mcp.value.running) return
  const port = Number(mcpPort.value)
  if (!port || port < 1 || port > 65535) { show($t('端口需在 1–65535 之间'), false); return }
  try {
    mcp.value = await aiMcpConfigSave(port, mcpAllowSql.value, mcpAllowTerminal.value, mcpExtra())
    show($t('MCP 端口与权限已保存，重启后自动恢复'))
  } catch (e) { show($t('保存 MCP 配置失败：') + errText(e), false); await loadMcp() }
}
function mcpExtra() {
  return {
    assetAllowlist: mcpAllowlist.value.length ? [...mcpAllowlist.value] : null,
    sshMode: mcpSshMode.value,
    commandAllowlist: mcpCmdAllow.value.split('\n').map(x => x.trim()).filter(Boolean),
  }
}
function setSshMode(mode) { if (mcp.value.running || mcpSshMode.value === mode) return; mcpSshMode.value = mode; saveMcpConfig() }
function toggleAllowAsset(id, on) {
  mcpAllowlist.value = on ? [...new Set([...mcpAllowlist.value, id])] : mcpAllowlist.value.filter(x => x !== id)
  saveMcpConfig()
}
async function selfTestMcp() {
  try {
    const r = await aiMcpSelfTest()
    mcpSelfTest.value = (r.steps || []).map(x => `${x.step} ${x.ok ? '✓' : '✗'} ${x.detail}`).join('；')
    show(r.ok ? $t('MCP 自检通过') : $t('MCP 自检未通过'), r.ok)
  } catch (e) { show($t('MCP 自检失败：') + errText(e), false) }
}
async function clearSessions() {
  try { const n = await aiMcpSessionsClear(); show($t('已清空 {0} 个会话', [n])); await loadMcp() }
  catch (e) { show(errText(e), false) }
}
function exportLogs() {
  const blob = new Blob([JSON.stringify(filteredLogs.value, null, 2)], { type: 'application/json' })
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob); a.download = 'lmdesk-mcp-log.json'; a.click()
  URL.revokeObjectURL(a.href)
}
const mcpUrl = computed(() => `http://127.0.0.1:${mcp.value.port || mcpPort.value}/mcp`)
function mcpSnippet(kind, token) {
  if (kind === 'claude') return `claude mcp add --transport http lmdesk ${mcpUrl.value} --header "Authorization: Bearer ${token}"`
  if (kind === 'codex') return `[mcp_servers.lmdesk]\nurl = "${mcpUrl.value}"\nhttp_headers = { Authorization = "Bearer ${token}" }`
  if (kind === 'vscode') return JSON.stringify({ servers: { lmdesk: { type: 'http', url: mcpUrl.value, headers: { Authorization: `Bearer ${token}` } } } }, null, 2)
  if (kind === 'cursor') return JSON.stringify({ mcpServers: { lmdesk: { url: mcpUrl.value, headers: { Authorization: `Bearer ${token}` } } } }, null, 2)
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
      await aiMcpStart(port, mcpAllowSql.value, mcpAllowTerminal.value, mcpExtra())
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
.ai-settings{display:flex;flex-direction:column;gap:0;min-width:0}
.ai-settings :deep(.lm-msg){margin-bottom:10px}
.tpl-row{flex-wrap:wrap;gap:6px;justify-content:flex-start}
.tpl-chip{display:inline-flex;align-items:center;flex:none;padding:7px 16px;border-radius:999px;
  border:1px solid var(--border-soft);background:var(--surface-2);color:var(--muted);font-size:12.5px;cursor:pointer}
.tpl-chip:hover{color:var(--text)}
.tpl-chip.on{border-color:var(--primary);color:var(--primary);background:var(--primary-soft);font-weight:600}
.lm-input[readonly]{opacity:.65}
.ctl-input{width:min(320px,100%);max-width:100%}
.ctl-input-sm{width:120px}
.area{line-height:1.55;resize:vertical;width:100%}
.lm-btn.sm{min-width:0;padding:0 8px;height:26px;font-size:12px}
.lm-btn:disabled{opacity:.45;cursor:default}
.danger-text{color:var(--danger)}
.hint{font-size:11.5px;white-space:nowrap}
.lm-tag.ok{color:var(--success)}
.lm-tag.bad{color:var(--danger)}
.model-item{align-items:flex-start;gap:10px;padding-top:8px;padding-bottom:8px}
.model-item.on{background:var(--primary-soft)}
.model-item .model-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:2px;align-items:flex-start}
.model-item .name{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin-right:0}
.model-item .value{flex:none;flex-wrap:wrap}
.model-item .setting-tip{text-align:left;opacity:.65}
.log-item{gap:10px}
.log-item .model-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:2px;align-items:flex-start}
.log-item .name{margin-right:0;font-weight:500}
.log-item .setting-tip{text-align:left;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:100%}
.tm-status{display:inline-flex;align-items:center;gap:5px;font-size:12px;font-weight:400;margin-left:8px}
.tm-status .dot{width:7px;height:7px;border-radius:50%;background:var(--muted);flex:none}
.tm-status.on{color:var(--success)}
.tm-status.on .dot{background:var(--success)}
.tm-status.off{color:var(--muted)}
.snippet{width:100%;max-height:180px}
.tool-chips{display:flex;flex-wrap:wrap;gap:5px}
.preset-layout{gap:16px}
.preset-list{width:240px;flex:none;margin-right:0!important}
.preset-form{flex:1;min-width:0;margin-right:0!important}
.preset-item{display:flex;align-items:center;gap:6px;text-align:left;padding:11px 14px;border-bottom:1px solid var(--border-soft);width:100%;border-radius:0}
.preset-item:last-of-type{border-bottom:1px solid var(--border-soft)}
.preset-item:hover{background:var(--hover)}
.preset-item.on{background:var(--primary-soft)}
.preset-name{flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;font-size:12px}
@media (max-width:900px){
  .preset-layout{flex-direction:column}
  .preset-list{width:100%}
  .ctl-input{width:100%}
}
/* MCP 页紧凑布局 */
.mcp{display:flex;flex-direction:column;gap:12px;min-width:0}
.mcp-card{border:1px solid var(--border-soft);border-radius:12px;background:var(--surface-2);padding:12px 14px;display:flex;flex-direction:column;gap:10px;min-width:0}
.mcp-hero{flex-direction:row;align-items:center;gap:10px;padding:10px 14px;flex-wrap:wrap}
.mcp-title{font-size:14px;font-weight:600}
.mcp-label{font-size:12.5px;font-weight:500;white-space:nowrap}
.mcp-muted{color:var(--muted);font-size:11.5px;white-space:nowrap}
.mcp-spacer{flex:1;min-width:8px}
.mcp-ico{font-size:16px;color:var(--muted);flex:none}
.mcp-port{display:inline-flex;align-items:center;gap:7px;font-size:12.5px;color:var(--muted)}
.mcp-port-input{width:84px;height:30px;text-align:right}
.mcp-note{color:var(--muted);font-size:11.5px;padding:0 4px;word-break:break-all}
.mcp-grid2{display:grid;grid-template-columns:1fr 1fr;gap:10px}
.mcp-perm{display:flex;align-items:center;gap:10px;padding:10px 12px;border:1px solid var(--border-soft);border-radius:10px;background:var(--surface);cursor:pointer;min-width:0;transition:border-color .15s,background .15s}
.mcp-perm:hover{border-color:var(--primary)}
.mcp-perm.on{border-color:var(--primary);background:var(--primary-soft)}
.mcp-perm-ico{font-size:20px;color:var(--muted);flex:none}
.mcp-perm.on .mcp-perm-ico{color:var(--primary)}
.mcp-perm-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:1px}
.mcp-perm-name{font-size:13px;font-weight:550;display:inline-flex;align-items:center;gap:6px}
.mcp-risk{font-size:10.5px;font-weight:600;color:var(--danger);border:1px solid var(--danger);border-radius:4px;padding:0 4px;line-height:1.5;opacity:.85}
.mcp-perm-sub{font-size:11px;color:var(--muted);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.mcp-row{display:flex;align-items:center;gap:8px;min-width:0}
.mcp-row.wrap{flex-wrap:wrap}
.mcp-seg{display:inline-flex;gap:2px;padding:2px;border:1px solid var(--border-soft);border-radius:9px;background:var(--surface)}
.mcp-seg button{padding:4px 12px;border:none;border-radius:7px;background:transparent;color:var(--muted);font-size:12px;cursor:pointer;white-space:nowrap}
.mcp-seg button:hover:not(:disabled){color:var(--text)}
.mcp-seg button.on{background:var(--primary);color:#fff;font-weight:600}
.mcp-seg button:disabled{opacity:.5;cursor:default}
.mcp-allow{width:100%}
.mcp-asset{cursor:pointer;padding:3px 9px}
.mcp-asset.on{border-color:var(--primary);color:var(--primary);background:var(--primary-soft)}
.mcp-token{font-size:12.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;min-width:0}
.mcp-filter{width:170px;height:30px}
.mcp-filter-sel{width:76px;height:30px}
.mcp-empty{color:var(--muted);font-size:12px;padding:2px 0}
.mcp-log{display:flex;align-items:center;gap:8px;padding:5px 0;border-top:1px solid var(--border-soft);font-size:12px;min-width:0}
.mcp-log-tool{font-weight:550;white-space:nowrap}
.mcp-log-sum{overflow:hidden;text-overflow:ellipsis;min-width:0}
@media (max-width:900px){.mcp-grid2{grid-template-columns:1fr}}
</style>
