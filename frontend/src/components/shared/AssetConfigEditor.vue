<template>
  <!-- 配置编辑器（参考实现多页签形态：标题 + small-tabs + 白卡两列字段 + 测试连接/保存文字按钮） -->
  <Transition name="lm-pop" @after-leave="emit('close')"><div v-if="shown" class="lm-mask" @click.self="close">
    <div class="cfg-dialog" :style="{width:cfg.width+'px'}" role="dialog" :aria-label="cfg.title">
      <div class="cfg-head">
        <span class="cfg-title">{{ $t(cfg.title || '') }}</span>
        <span v-if="kind==='docker'" class="help-chip" :title="$t('Docker 连接说明')" @click="helpNote=!helpNote">{{ $t('帮助') }}</span>
        <span class="sp"></span>
        <button class="cfg-close" :title="$t('关闭')" @click="close"><v-icon size="15">mdi-close</v-icon></button>
      </div>
      <div class="cfg-card">
        <div v-if="cfg.tabs.length>1" class="small-tabs-wrap">
          <div class="small-tabs">
            <div v-for="t in cfg.tabs" :key="t.name" class="tab-item" :class="{active:tab===t.name}" @click="tab=t.name">
              <span class="text">{{ t.name }}</span>
            </div>
          </div>
        </div>
        <div class="cfg-body">
          <p v-if="helpNote" class="cfg-note">{{ $t('本机 Docker 选 Unix Socket 并填 socket 路径；远端 Docker 选连接方式 SSH 并选择一个已有 SSH 连接作跳板，或协议选 TCP 填主机端口。') }}</p>
          <div class="cfg-grid">
            <template v-for="f in visibleFields" :key="f.key">
              <!-- 颜色标签 / 环境 头行 -->
              <div v-if="f.type==='color'" class="cfg-field">
                <div class="cfg-label">{{ $t('颜色标签') }}</div>
                <div class="color-row">
                  <button v-for="c in COLOR_TAGS" :key="c" class="color-dot" :class="{on:form.color===c}"
                          :style="{background:c}" :title="c" @click="form.color=form.color===c?'':c"></button>
                  <button class="color-x" :title="$t('清除颜色')" @click="form.color=''"><v-icon size="13">mdi-close</v-icon></button>
                </div>
              </div>
              <div v-else-if="f.type==='env'" class="cfg-field">
                <div class="cfg-label env-label"><span>{{ $t('环境') }}</span>
                  <label v-if="cfg.readonly" class="cfg-check"><input v-model="form.readonly" type="checkbox">{{ $t('只读模式') }}</label>
                </div>
                <select v-model="form.env" class="cfg-input">
                  <option v-for="o in envOptions" :key="o.v" :value="o.v">{{ $t(o.label || '') }}</option>
                </select>
              </div>
              <!-- SSH 验证方式 chips -->
              <div v-else-if="f.type==='authchips'" class="cfg-field auth-chips">
                <button v-for="a in AUTH_MODES" :key="a.v" class="auth-chip" :class="{on:form.authMode===a.v}"
                        :disabled="a.disabled" :title="a.disabled?$t('跳板机私钥需先配置跳板机，暂不可用'):a.label"
                        @click="form.authMode=a.v">{{ $t(a.label || '') }}</button>
              </div>
              <!-- 参数/环境变量/隧道 表格 -->
              <div v-else-if="f.type==='kvtable'" class="cfg-field span2">
                <table class="kv-table">
                  <thead><tr><th v-for="c in f.columns" :key="c.key">{{ $t(c.label || '') }}</th><th class="kv-op"></th></tr></thead>
                  <tbody>
                    <tr v-for="(row,i) in form[f.key]" :key="i">
                      <td v-for="c in f.columns" :key="c.key">
                        <input v-if="c.type==='checkbox'" v-model="row[c.key]" type="checkbox">
                        <select v-else-if="c.options" v-model="row[c.key]" class="kv-input">
                          <option v-for="o in c.options" :key="o" :value="o">{{ $t(o) }}</option>
                        </select>
                        <input v-else v-model="row[c.key]" class="kv-input" :type="c.type||'text'">
                      </td>
                      <td class="kv-op"><button class="kv-del" :title="$t('删除此行')" @click="form[f.key].splice(i,1)"><v-icon size="14">mdi-close</v-icon></button></td>
                    </tr>
                    <tr v-if="!form[f.key].length"><td :colspan="f.columns.length+1" class="kv-empty">{{ f.empty }}</td></tr>
                  </tbody>
                </table>
                <button class="kv-add" @click="addRow(f)"><v-icon size="14">mdi-plus</v-icon>{{ f.addLabel }}</button>
              </div>
              <!-- 复选框组（SSH 高级） -->
              <div v-else-if="f.type==='checkgroup'" class="cfg-field span2 check-group">
                <label v-for="c in f.items" :key="c.key" class="cfg-check" :class="{dim:c.dim}">
                  <input v-model="form[c.key]" type="checkbox">{{ $t(c.label || '') }}</label>
              </div>
              <div v-else-if="f.type==='note'" class="cfg-field span2 cfg-note">{{ f.text }}</div>
              <div v-else-if="f.type==='button'" class="cfg-field cfg-btn-row" :class="{span2:f.span===2}">
                <button class="lm-btn" @click="onFieldButton(f)">{{ $t(f.label || '') }}</button>
                <span v-if="f.hint" class="cfg-hint inline">{{ $t(f.hint || '') }}</span>
              </div>
              <!-- 普通字段 -->
              <div v-else class="cfg-field" :class="{span2:f.span===2}">
                <div class="cfg-label" :class="{err:fieldError(f)}">{{ $t(f.label || '') }}</div>
                <div v-if="f.type==='password'" class="pw-wrap">
                  <input v-model="form[f.key]" :type="showPw[f.key]?'text':'password'" class="cfg-input" :placeholder="f.ph||''" autocomplete="off">
                  <button class="pw-eye" :title="showPw[f.key]?$t('隐藏'):$t('显示')" @click="showPw[f.key]=!showPw[f.key]">
                    <v-icon size="15">{{ showPw[f.key]?'mdi-eye-off-outline':'mdi-eye-outline' }}</v-icon></button>
                </div>
                <textarea v-else-if="f.type==='textarea'" v-model="form[f.key]" class="cfg-input cfg-textarea" :placeholder="f.ph||''" rows="2"></textarea>
                <select v-else-if="f.type==='select'" v-model="form[f.key]" class="cfg-input">
                  <option v-for="o in f.options" :key="o.v??o" :value="o.v??o">{{ $t(o.label??o) }}</option>
                </select>
                <label v-else-if="f.type==='checkbox'" class="cfg-check solo">
                  <input v-model="form[f.key]" type="checkbox">{{ f.checkLabel||'' }}</label>
                <input v-else v-model="form[f.key]" :type="f.type==='number'?'number':'text'" class="cfg-input"
                       :placeholder="f.ph||''" :disabled="f.disabled">
                <div v-if="fieldError(f)" class="cfg-err">{{ fieldError(f) }}</div>
                <div v-else-if="f.hint" class="cfg-hint">{{ $t(f.hint || '') }}</div>
              </div>
            </template>
          </div>
          <p v-if="cfg.unusedNote" class="cfg-unused">{{ cfg.unusedNote }}</p>
          <p v-if="testMsg" class="cfg-test" :class="{ok:testOk}">{{ testMsg }}</p>
          <p v-if="saveErr" class="cfg-test">{{ saveErr }}</p>
        </div>
      </div>
      <Transition name="lm-pop"><div v-if="reuseOpen" class="reuse-mask" @click.self="reuseOpen=false">
        <div class="reuse-dialog">
          <div class="reuse-head"><b>{{ $t('从 SSH 资产复用') }}</b><span class="sp"></span>
            <button class="cfg-close" :title="$t('关闭')" @click="reuseOpen=false"><v-icon size="15">mdi-close</v-icon></button></div>
          <input v-model="reuseKw" class="cfg-input" :placeholder="$t('搜索连接名称/主机')">
          <label class="cfg-check"><input v-model="reuseCred" type="checkbox">{{ $t('同时复用凭据（密码/私钥）') }}</label>
          <div class="reuse-list">
            <button v-for="a in reuseList" :key="a.id" class="reuse-item" @click="applyReuse(a)">
              <v-icon size="16">mdi-console</v-icon><span class="reuse-name">{{ a.name }}</span>
              <span class="muted mono">{{ a.username }}@{{ a.host }}:{{ a.port }}</span>
            </button>
            <div v-if="!reuseList.length" class="reuse-empty">{{ $t('暂无已有 SSH 连接可复用') }}</div>
          </div>
        </div>
      </div></Transition>
      <div class="cfg-foot">
        <button v-if="kind==='docker'" class="foot-link green" @click="autoDocker">{{ $t('连接失败?自动配置!!!') }}</button>
        <button v-else-if="cfg.testable!==false" class="foot-link teal" :disabled="!valid||testing" @click="doTest">{{ testing?$t('测试中…'):$t('测试连接') }}</button>
        <span class="sp"></span>
        <button v-if="kind==='docker'" class="foot-link teal" :disabled="!valid||testing" @click="doTest">{{ testing?$t('测试中…'):$t('测试连接') }}</button>
        <button class="foot-link blue" :disabled="!valid||saving" @click="doSave">{{ saving?$t('保存中…'):$t('保存') }}</button>
      </div>
    </div>
  </div></Transition>
</template>
<script setup>
import { ref, reactive, computed } from 'vue'
import { inTauriEnv, assetHealthCheck } from '../../api/tauri.js'
import { appSettings, settingBool } from '../../api/app-settings.js'
import { friendlyError } from '../../utils/errors.js'
import { ENV_OPTIONS } from '../../utils/db-features.js'
import { t as $t } from '../../locales/index.js'
import { createAssetConfigDefs } from './asset-config.js'

const props = defineProps({
  kind: { type: String, required: true },        // mysql/ssh/docker/.../local_terminal
  typeLabel: { type: String, default: '' },       // MySQL/SSH/本地终端
  initial: { type: Object, default: null },       // 已有连接 raw（编辑）或 null（新建）
  group: { type: String, default: '' },           // 新建时所属目录
  sshAssets: { type: Array, default: () => [] },  // 可选 SSH 跳板连接（Docker/高级隧道）
})
const emit = defineEmits(['close', 'save'])
const shown = ref(true)
function close(){ shown.value = false } // 退场后 after-leave 才 emit close

const { COLOR_TAGS, AUTH_MODES, buildCfg, DEFAULTS } = createAssetConfigDefs({ sshAssets: props.sshAssets, getForm: () => form })
const cfg = buildCfg(props.kind, props.typeLabel || props.kind)
const tab = ref(cfg.tabs[0].name)
const showPw = reactive({})
const helpNote = ref(false)
const testing = ref(false), saving = ref(false)
const testMsg = ref(''), testOk = ref(false), saveErr = ref('')

const form = reactive({
  name: '', host: '', port: 0, username: '', password: '', database: '', remark: '',
  color: '', env: '', readonly: false, authMode: 'password', authMethod: '密码',
  privateKey: '', keyPassphrase: '', credentialId: '', agentNote: '',
  mfaMethod: '键盘交互验证码', mfaCode: '', mfaPrompt: true,
  agentMode: '系统默认 Agent', agentSocket: '', agentForward: false,
  protocol: 'Unix Socket', socketPath: '/var/run/docker.sock', connectMode: 'SSH', sshTunnel: '', sshTunnelEnabled: false,
  timeout: 5, encoding: '', expireAt: '', defaultSchema: '', instanceName: '', appName: '', encryptMode: '可选', trustCert: false,
  proxyMode: '关闭', proxyTimeout: 5, proxyHost: '127.0.0.1', proxyPort: 7890, proxyUser: '', proxyPassword: '',
  sslEnabled: false, sslMode: 'Require(不验证证书)', sslCa: '', sslCert: '', sslKey: '', sslKeyPassword: '', sslHostName: '',
  redisMode: '单机', sentinelName: '', sentinelUser: '', sentinelPassword: '',
  srvMode: false, replicaSet: '', readPreference: '', directConnection: false,
  basePath: '', tlsServerName: '', dataSource: '文件',
  baudRate: '115200', dataBits: '8', stopBits: '1', parity: '无校验(None)',
  shell: '', workDir: '', initCommands: '', autoCommands: '',
  autoLoginUserMatch: 'Username:', autoLoginUserSend: '', autoLoginPassMatch: 'Password:', autoLoginPassSend: '',
  backspaceH: false, sessionLog: false,
  advSftp: true, advLrzsz: true, advTrzsz: true, advSftpSudo: false, advX11: false,
  advTermEnhance: false, advCompat: false, advRecord: false,
  x11Display: 'localhost:0.0', sftpCommand: '', sftpDefaultPath: '', termType: 'xterm-256color',
  idleEnter: 0, keepAlive: 60,
  params: [], envVars: [], tunnels: [], clusterNodes: [], attachedDbs: [],
  ...(DEFAULTS[props.kind] || {}),
})
if (props.kind === 'ssh') form.encoding = 'UTF-8'
if (['telnet', 'serial'].includes(props.kind)) form.encoding = 'UTF-8'
if (props.kind === 'redis') form.timeout = 30
if (['mongo', 'elasticsearch', 'docker'].includes(props.kind)) form.sslMode = '校验' // 编辑时 extra.config 回填覆盖
if (props.kind === 'ssh') form.timeout = 15

// 编辑已有连接：核心字段 + extra.config 回填
const init = props.initial
if (init) {
  const c = init.extra?.config || {}
  Object.assign(form, c)
  form.name = init.name || form.name
  if (init.host) form.host = init.host
  if (init.port) form.port = init.port
  if (init.username) form.username = init.username
  if (init.password) form.password = init.password
  if (init.database) form.database = init.database
  if (props.kind === 'docker') {
    if (init.host?.startsWith('/')) { form.protocol = 'Unix Socket'; form.socketPath = init.host }
    else if (init.host) { form.protocol = 'TCP'; form.host = init.host }
    if (init.extra?.ssh?.host) form.connectMode = 'SSH'
  }
  if (props.kind === 'ssh' && init.extra?.private_key_path) { form.authMode = 'key'; form.privateKey = init.extra.private_key_path }
  if (props.kind === 'ssh' && init.extra?.private_key_pem) { form.authMode = 'key'; form.privateKey = init.extra.private_key_pem }
  // SSH 旧形态回填：extra.mfa / ssh_agent_socket / agent_forwarding / ssh_auth_mode
  if (props.kind === 'ssh') {
    if (!c.authMode && init.extra?.ssh_auth_mode) form.authMode = init.extra.ssh_auth_mode
    if (init.extra?.mfa) {
      if (init.extra.mfa.method) form.mfaMethod = init.extra.mfa.method
      if (init.extra.mfa.prompt !== undefined) form.mfaPrompt = !!init.extra.mfa.prompt
    }
    if (init.extra?.ssh_agent_socket) { form.agentMode = '指定 Socket 路径'; form.agentSocket = init.extra.ssh_agent_socket }
    if (init.extra?.agent_forwarding !== undefined && c.agentForward === undefined)
      form.agentForward = !!init.extra.agent_forwarding
  }
  // Docker TLS 旧形态回填：extra.tls{ca,cert,key,verify} / docker_tls_*
  if (props.kind === 'docker') {
    const tls = init.extra?.tls || {}
    if (tls.ca || tls.cert || tls.key || init.extra?.docker_tls) form.sslEnabled = true
    form.sslCa = form.sslCa || tls.ca || tls.ca_cert || init.extra?.docker_tls_ca || ''
    form.sslCert = form.sslCert || tls.cert || tls.client_cert || init.extra?.docker_tls_cert || ''
    form.sslKey = form.sslKey || tls.key || tls.client_key || init.extra?.docker_tls_key || ''
    const verify = tls.verify ?? init.extra?.docker_tls_verify
    if (verify !== undefined && !c.sslMode) form.sslMode = verify ? '校验' : '不校验'
  }
}

// 新建连接套用设置页默认值（编辑已有连接不覆盖）：
// SSH 默认认证方式/默认私钥路径、数据库 SSL 默认开启。
if (!init) {
  if (props.kind === 'ssh') {
    const auth = appSettings['ssh/SSH/默认认证方式']
    form.authMode = ['password','key','mfa'].includes(auth) ? auth : 'password'
    if (form.authMode === 'key')
      form.privateKey = String(appSettings['ssh/SSH/默认私钥路径'] || '')
  }
  if (['mysql', 'mariadb', 'postgres', 'redis', 'mongo', 'elasticsearch',
       'sql_server', 'doris', 'starrocks'].includes(props.kind))
    form.sslEnabled = settingBool('database/连接/SSL 默认开启')
}

const envOptions = computed(() => ENV_OPTIONS.some(o => o.v === form.env)
  ? ENV_OPTIONS : [...ENV_OPTIONS, { v: form.env, label: form.env }])
const visibleFields = computed(() => {
  const t = cfg.tabs.find(x => x.name === tab.value) || cfg.tabs[0]
  return t.fields.filter(f => !f.showIf || f.showIf())
})
function fieldError(f) {
  const v = form[f.key]
  if (f.pattern && v && !new RegExp(f.pattern).test(String(v))) return f.patternMsg || $t('格式不正确')
  if (!f.required) return ''
  return v === '' || v == null ? f.required : ''
}
const valid = computed(() => cfg.tabs.every(t => t.fields.every(f =>
  (f.showIf && !f.showIf()) || (!f.required || String(form[f.key] ?? '').trim() !== '')
    && (!f.pattern || !form[f.key] || new RegExp(f.pattern).test(String(form[f.key]))))))
function addRow(f) {
  const row = {}
  for (const c of f.columns) row[c.key] = c.type === 'checkbox' ? false : (c.options ? c.options[0] : '')
  form[f.key].push(row)
}
const reuseOpen = ref(false), reuseKw = ref(''), reuseCred = ref(false)
const reuseList = computed(() => props.sshAssets.filter(a =>
  !reuseKw.value || a.name.includes(reuseKw.value) || (a.host || '').includes(reuseKw.value)))
function onFieldButton(f) {
  if (f.key === 'reuseSsh') { reuseKw.value = ''; reuseOpen.value = true }
}
function applyReuse(src) {
  form.host = src.host || form.host; form.username = src.username || form.username
  form.port = src.port || form.port
  if (reuseCred.value && (src.raw?.password || src.raw?.extra?.private_key_path || src.raw?.extra?.private_key_pem)) {
    form.authMode = 'credential'; form.credentialId = src.id
  }
  reuseOpen.value = false; tab.value = $t('常规')
  testMsg.value = $t('已复用「{0}」的主机/用户/端口', [src.name]) + (reuseCred.value ? $t('与凭据') : ''); testOk.value = true
}
function autoDocker() {
  form.protocol = 'Unix Socket'; form.socketPath = '/var/run/docker.sock'
  testMsg.value = $t('已填入本机默认 Unix Socket 路径，点「测试连接」验证'); testOk.value = true
}

// 组装保存载荷：核心字段进连接模型，其余字段进 extra.config 真保存；
// 驱动实际消费的映射（ssl_mode/tls/timeout_ms/private_key/ssh 跳板等）同步写入 extra 对应键。
function buildPayload() {
  const extra = { ...(init?.extra || {}) }
  const config = { ...form }
  delete config.password // 密码只进连接模型加密字段，不重复进 config
  // MFA 验证码：登录时输入模式不落盘；预填模式保留在 config.mfaCode
  // （连接库加密存储，后端 ssh_params 真消费），保存时与 extra.mfa 双写
  if (!(props.kind === 'ssh' && form.authMode === 'mfa' && !form.mfaPrompt && form.mfaCode))
    delete config.mfaCode
  extra.config = config
  let host = String(form.host || '').trim(), port = Number(form.port) || 0
  let username = String(form.username || '').trim(), password = form.password || ''
  let database = String(form.database || '').trim()
  if (props.kind === 'docker') {
    if (form.protocol === 'Unix Socket') { host = String(form.socketPath || '').trim(); port = 0 }
    const jump = props.sshAssets.find(a => a.id === form.sshTunnel)
    if (form.connectMode === 'SSH' && jump?.raw) {
      const r = jump.raw
      extra.ssh = { host: r.host, port: r.port || 22, username: r.username || '',
        ...(r.password ? { password: r.password } : {}),
        ...(r.extra?.private_key_path ? { private_key_path: r.extra.private_key_path } : {}) }
    } else if (form.connectMode !== 'SSH') delete extra.ssh
    // Docker TLS 双写：extra.tls{ca,cert,key,verify} 为后端首选形态，
    // config.ssl* 同步保留（后端亦读），两处一致
    if (form.sslEnabled) {
      extra.tls = { ca: form.sslCa.trim(), cert: form.sslCert.trim(),
        key: form.sslKey.trim(), verify: form.sslMode !== '不校验' }
      extra.docker_tls = true
      extra.docker_tls_verify = extra.tls.verify
    } else { delete extra.tls; delete extra.docker_tls; delete extra.docker_tls_verify }
  }
  if (props.kind === 'ssh') {
    delete extra.private_key_path; delete extra.private_key_pem; delete extra.private_key_passphrase
    if (form.authMode === 'key' && form.privateKey.trim()) {
      const k = form.privateKey.trim()
      if (k.includes('PRIVATE KEY')) extra.private_key_pem = k
      else extra.private_key_path = k
      if (form.keyPassphrase) extra.private_key_passphrase = form.keyPassphrase
      password = ''
    }
    extra.ssh_auth_mode = form.authMode
    config.authMode = form.authMode // 与 extra.ssh_auth_mode 双写，后端两处都读
    if (form.authMode === 'credential') {
      const src = props.sshAssets.find(a => a.id === form.credentialId)
      if (src?.raw) {
        extra.credential_asset_id = src.id
        if (src.raw.username) username = src.raw.username
        if (src.raw.extra?.private_key_path) extra.private_key_path = src.raw.extra.private_key_path
        if (src.raw.extra?.private_key_pem) extra.private_key_pem = src.raw.extra.private_key_pem
        if (src.raw.extra?.private_key_passphrase) extra.private_key_passphrase = src.raw.extra.private_key_passphrase
        password = src.raw.password || ''
      }
    }
    if (form.authMode === 'mfa') {
      extra.mfa = { method: form.mfaMethod, prompt: !!form.mfaPrompt,
        ...(!form.mfaPrompt && form.mfaCode ? { code: form.mfaCode } : {}) }
      config.mfaMethod = form.mfaMethod; config.mfaPrompt = !!form.mfaPrompt
    } else delete extra.mfa
    if (form.authMode === 'agent') {
      extra.ssh_agent_socket = form.agentMode === '指定 Socket 路径' ? form.agentSocket.trim() : ''
      extra.agent_forwarding = !!form.agentForward
      config.agentSocket = extra.ssh_agent_socket; config.agentForward = !!form.agentForward
    } else { delete extra.ssh_agent_socket; delete extra.agent_forwarding }
    if (form.authMode === 'none') password = ''
  }
  // SSL 校验模式归一键 + 连接超时：后端驱动统一消费（见 lm-db conn_config）
  extra.ssl_verify_mode = { 'Require(不验证证书)': 'require', '不校验': 'no_verify',
    VerifyCA: 'verify_ca', VerifyFull: 'verify_full', '校验': 'verify' }[form.sslMode] || 'require'
  if (Number(form.timeout) > 0) extra.timeout_ms = Number(form.timeout) * 1000
  if (['mysql', 'mariadb', 'postgres', 'doris', 'starrocks'].includes(props.kind))
    extra.ssl_mode = !form.sslEnabled ? 'preferred'
      : { verify_ca: 'verify_ca', verify_full: 'verify_identity' }[extra.ssl_verify_mode] || 'required'
  if (props.kind === 'redis') extra.tls = !!form.sslEnabled
  if (props.kind === 'mongo') {
    extra.auth_source = database || 'admin'
    if (form.replicaSet) extra.replica_set = form.replicaSet; else delete extra.replica_set
    extra.tls = !!form.sslEnabled
    if (form.authMethod === '无认证') { username = ''; password = '' }
  }
  if (['clickhouse', 'tdengine'].includes(props.kind))
    extra.scheme = form.sslEnabled ? 'https' : 'http'
  if (props.kind === 'elasticsearch') {
    extra.scheme = form.sslEnabled ? 'https' : 'http'
    if (form.authMethod === 'ApiKey' && password) { extra.api_key = password; password = ''; username = '' }
    if (form.authMethod === '无认证') { username = ''; password = '' }
  }
  if (props.kind === 'serial') {
    // 串口参数同步写入 extra 顶层键，后端打开串口时真下发驱动
    extra.baud_rate = Number(form.baudRate) || 115200
    extra.data_bits = Number(form.dataBits) || 8
    extra.stop_bits = Number(form.stopBits) || 1
    extra.parity = form.parity
    extra.encoding = form.encoding || 'UTF-8'
  }
  if (props.kind === 'local_terminal') {
    extra.shell = form.shell?.trim() || ''
    extra.work_dir = form.workDir?.trim() || ''
    extra.init_commands = form.initCommands || ''
  }
  if (['sqlite', 'duckdb'].includes(props.kind)) {
    if (form.dataSource === '内存') host = ':memory:'
    database = host
  }
  return {
    id: init?.id || '', name: form.name.trim(), kind: props.kind,
    group: props.group || init?.group || '', host, port, username, password, database, extra,
  }
}
async function doTest() {
  if (testing.value) return
  testing.value = true; testMsg.value = ''; saveErr.value = ''
  try {
    if (!inTauriEnv()) {
      await new Promise(r => setTimeout(r, 500))
      testOk.value = true; testMsg.value = $t('测试连接成功（浏览器模拟，未真实连接）')
    } else {
      const p = buildPayload()
      if (props.kind === 'ssh' && form.authMode === 'mfa' && form.mfaPrompt) {
        const code = (prompt($t('请输入 MFA 一次性验证码（6 位数字）'), '') || '').trim()
        if (!code) { testMsg.value = $t('已取消输入 MFA 验证码，未测试'); return }
        p.extra.config.mfaCode = code
        p.extra.mfa = { ...(p.extra.mfa || {}), code }
      }
      const rec = await assetHealthCheck({ ...p, group: p.group || null, host: p.host || null,
        port: p.port || null, username: p.username || null, password: p.password || null,
        database: p.database || null, favorite: false, tags: [], created_at: 0, updated_at: 0, last_connected_at: null })
      if (rec?.status === 'online') { testOk.value = true; testMsg.value = $t('测试连接成功{0}', [rec.latency_ms != null ? ' · ' + rec.latency_ms + ' ms' : '']) }
      else { testOk.value = false; testMsg.value = $t('测试连接失败：') + (rec?.error || $t('连接不可达')) }
    }
  } catch (e) { testOk.value = false; testMsg.value = $t('测试连接失败：') + friendlyError(e) }
  finally { testing.value = false }
}
async function doSave() {
  if (saving.value || !valid.value) return
  saving.value = true; saveErr.value = ''
  try { await new Promise(res => emit('save', buildPayload(), ok => { if (ok) close(); res() })) }
  catch (e) { saveErr.value = $t('保存失败：') + friendlyError(e) }
  finally { saving.value = false }
}
</script>
<style scoped>
/* 参考实现配置编辑器量测：弹窗圆角 6、标题 15/600、白卡 radius 6、small-tabs 高 24、
   字段两列 label 12 输入高 32 bg input-light radius 4、底栏文字按钮 */
.lm-mask{position:fixed;inset:0;background:rgba(0,0,0,.32);display:flex;align-items:center;justify-content:center;z-index:210}
html[data-theme="dark"] .lm-mask{background:rgba(0,0,0,.18)}
.cfg-dialog{max-width:calc(100vw - 48px);max-height:calc(100vh - 48px);overflow:auto;background:var(--surface-2);
  color:var(--text);border-radius:6px;box-shadow:var(--shadow);padding:14px 16px 8px}
.cfg-head{display:flex;align-items:center;gap:8px;min-height:28px}
.cfg-title{font-size:15px;font-weight:600}
.help-chip{font-size:11px;color:#E65100;background:rgba(230,81,0,.12);padding:2px 8px;border-radius:4px;cursor:pointer}
.sp{flex:1}
.cfg-close{width:28px;height:28px;border-radius:50%;background:var(--hover);display:inline-flex;align-items:center;justify-content:center;color:var(--text-2)}
.cfg-close:hover{background:var(--active);color:var(--text)}
.cfg-card{background:var(--surface);border-radius:6px;margin-top:10px;padding:12px 16px 16px}
.small-tabs-wrap{display:flex;justify-content:center;margin-bottom:8px}
.small-tabs{display:inline-flex;background:var(--surface-2);border-radius:6px;padding:2px;gap:2px}
.small-tabs .tab-item{height:20px;padding:0 10px;border-radius:4px;display:inline-flex;align-items:center;cursor:pointer}
.small-tabs .tab-item .text{font-size:12px;color:var(--text-2);line-height:12px}
.small-tabs .tab-item.active{background:var(--surface);box-shadow:0 1px 3px rgba(0,0,0,.12)}
.small-tabs .tab-item.active .text{color:var(--text)}
.cfg-body{max-height:min(62vh,560px);overflow:auto;padding:4px 2px}
.cfg-grid{display:grid;grid-template-columns:1fr 1fr;gap:14px 24px}
.cfg-field{min-width:0}
.cfg-field.span2{grid-column:span 2}
.cfg-label{font-size:12px;color:var(--text);line-height:25px;display:flex;align-items:center}
.cfg-label.err{color:#E65100}
.env-label{justify-content:space-between}
.cfg-input{width:100%;height:32px;padding:0 10px;border:none;border-radius:4px;background:var(--input-light-bg);
  color:var(--text);font-size:12.5px;outline:none;box-sizing:border-box}
.cfg-input:focus{box-shadow:inset 0 0 0 2px var(--input-focus)}
.cfg-input:disabled{color:var(--muted)}
select.cfg-input{appearance:none;-webkit-appearance:none;cursor:pointer;
  background-image:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='14' height='14' viewBox='0 0 24 24'%3E%3Cpath fill='%23888' d='M7.4 8.6 12 13.2l4.6-4.6L18 10l-6 6-6-6z'/%3E%3C/svg%3E");
  background-repeat:no-repeat;background-position:right 8px center}
.cfg-textarea{height:auto;min-height:48px;padding:8px 10px;resize:vertical;font-family:inherit}
.cfg-err{color:#E65100;font-size:12px;line-height:25px}
.cfg-hint{color:var(--muted);font-size:11px;line-height:1.6;margin-top:4px}
.cfg-btn-row{display:flex;align-items:center;gap:12px;flex-wrap:wrap}
.cfg-hint.inline{margin-top:0;flex:1;min-width:0}
.cfg-note{color:var(--text-2);font-size:12px;line-height:1.7;background:var(--surface-2);border-radius:4px;padding:8px 10px;margin:0 0 12px}
.cfg-unused{color:var(--muted);font-size:11px;line-height:1.6;margin:14px 0 0}
.cfg-test{color:var(--danger);font-size:12px;margin:10px 0 0;white-space:pre-wrap}
.cfg-test.ok{color:var(--success)}
.color-row{display:flex;align-items:center;gap:10px;height:32px}
.color-dot{width:12px;height:12px;border-radius:50%;padding:0;border:2px solid transparent;flex:none}
.color-dot.on{border-color:var(--text);transform:scale(1.25)}
.color-x{display:inline-flex;color:var(--text-2);padding:2px}
.cfg-check{display:inline-flex;align-items:center;gap:6px;font-size:12px;color:var(--text);cursor:pointer}
.cfg-check.solo{height:32px}
.cfg-check.dim{color:var(--muted)}
.check-group{display:grid;grid-template-columns:repeat(4,1fr);gap:16px 12px;padding:8px 0 2px}
.auth-chips{display:flex;flex-wrap:wrap;gap:8px;align-content:flex-start;padding-top:25px}
.auth-chip{height:26px;padding:0 12px;border-radius:13px;background:var(--surface-2);color:var(--text-2);font-size:12px;border:1px solid transparent}
.auth-chip:hover{color:var(--text)}
.auth-chip.on{background:var(--primary-soft);color:var(--primary);border-color:var(--primary)}
.auth-chip:disabled{opacity:.45;cursor:not-allowed}
.pw-wrap{position:relative}
.pw-wrap .cfg-input{padding-right:36px}
.pw-eye{position:absolute;right:4px;top:50%;transform:translateY(-50%);width:28px;height:28px;
  display:inline-flex;align-items:center;justify-content:center;color:var(--text-2);border-radius:4px}
.kv-table{width:100%;border-collapse:collapse;font-size:12px}
.kv-table th{text-align:left;font-weight:500;color:var(--text-2);padding:6px 8px;border-bottom:1px solid var(--border-soft)}
.kv-table td{padding:4px 8px;border-bottom:1px solid var(--border-soft)}
.kv-input{width:100%;height:28px;padding:0 8px;border:none;border-radius:4px;background:var(--input-light-bg);color:var(--text);font-size:12px;outline:none;box-sizing:border-box}
.kv-empty{text-align:center;color:var(--muted);padding:26px 8px !important}
.kv-op{width:32px;text-align:center}
.kv-del{display:inline-flex;color:var(--muted);padding:3px;border-radius:4px}
.kv-del:hover{color:var(--danger);background:var(--hover)}
.kv-add{margin-top:10px;display:inline-flex;align-items:center;gap:4px;font-size:12px;color:var(--primary);padding:4px 6px;border-radius:4px}
.kv-add:hover{background:var(--hover)}
.reuse-mask{position:absolute;inset:0;background:rgba(0,0,0,.32);display:flex;align-items:center;justify-content:center;z-index:5;border-radius:6px}
.reuse-dialog{width:min(420px,92vw);background:var(--surface);border-radius:6px;box-shadow:var(--shadow);padding:14px 16px;display:flex;flex-direction:column;gap:10px}
.reuse-head{display:flex;align-items:center}
.reuse-list{max-height:300px;overflow:auto;display:flex;flex-direction:column}
.reuse-item{display:flex;align-items:center;gap:8px;height:36px;padding:0 8px;border-radius:4px;text-align:left;font-size:12px;color:var(--text)}
.reuse-item:hover{background:var(--hover)}
.reuse-name{font-weight:600}
.reuse-empty{padding:20px;text-align:center;color:var(--muted);font-size:12px}
.cfg-dialog{position:relative}
.cfg-foot{display:flex;align-items:center;gap:18px;min-height:44px;padding:4px 2px 0}
.foot-link{font-size:12.5px;padding:6px 4px;background:none;border:none;cursor:pointer}
.foot-link.teal{color:#26A69A}
.foot-link.green{color:#43A047}
.foot-link.blue{color:var(--primary)}
.foot-link:disabled{opacity:.4;cursor:not-allowed}
</style>
