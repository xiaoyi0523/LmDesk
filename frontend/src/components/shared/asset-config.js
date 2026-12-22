// 连接配置编辑器定义：各连接类型的页签/字段/默认值（原 AssetConfigEditor.vue 内联定义拆出）。
// 工厂函数在组件 setup 时调用，$t 求值时机与拆分前一致（语言切换后重挂载即新文案）；
// showIf 闭包经 getForm() 读表单（form 在 cfg 构建之后才创建，与原闭包捕获同一绑定）。
import { t as $t } from '../../locales/index.js'

export function createAssetConfigDefs({ sshAssets, getForm }) {
  const COLOR_TAGS = ['#F44336', '#FF9800', '#FFC107', '#4CAF50', '#00BCD4', '#2196F3', '#9C27B0', '#9E9E9E']
  const AUTH_MODES = [
    { v: 'password', label: $t('密码') }, { v: 'key', label: $t('私钥') }, { v: 'mfa', label: 'MFA/2FA' },
    { v: 'credential', label: $t('凭据') }, { v: 'jumpkey', label: $t('跳板机私钥'), disabled: true },
    { v: 'agent', label: 'SSH Agent' }, { v: 'none', label: $t('不验证') },
  ]
  const F = (key, label, type = 'text', extra = {}) => ({ key, label, type, ...extra })
  /** 必填提示：中文「{标签}不能为空」，英文随语言切换 */
  const req = (label) => $t('{0}不能为空', [label])
  const head = [{ key: 'color', type: 'color' }, { key: 'env', type: 'env' }]
  const remark = F('remark', $t('备注'), 'textarea', { span: 2 })
  const proxyTab = (hostLabel = $t('主机'), timeoutLabel = $t('连接超时(秒)')) => ({ name: $t('代理'), fields: [
    F('proxyMode', $t('代理方式'), 'select', { options: ['关闭', 'HTTP', 'SOCKS5'] }),
    F('proxyTimeout', timeoutLabel, 'number'),
    F('proxyHost', hostLabel), F('proxyPort', $t('端口'), 'number'),
    F('proxyUser', $t('账号')), F('proxyPassword', $t('密码'), 'password'),
  ] })
  const sslTab = (tls = false) => ({ name: tls ? 'TLS' : 'SSL', fields: [
    F('sslEnabled', tls ? $t('启用TLS') : $t('启用SSL/TLS'), 'checkbox'),
    F('sslMode', tls ? $t('TLS校验') : $t('模式'), 'select', { options: tls ? ['校验', '不校验'] : ['Require(不验证证书)', 'VerifyCA', 'VerifyFull'] }),
    F('sslCa', $t('CA证书')), F('sslCert', tls ? 'Client Cert' : 'Client Cert File'),
    ...(tls ? [F('sslKey', 'Client Key')] : [F('sslKey', 'Client Key File'), F('sslKeyPassword', 'Client Key Password', 'password')]),
  ] })
  const paramsTab = (empty = $t('鼠标右键添加参数')) => ({ name: $t('参数'), fields: [
    { key: 'params', type: 'kvtable', empty, addLabel: $t('添加参数'),
      columns: [{ key: 'name', label: $t('名称') }, { key: 'value', label: $t('值') }] },
  ] })
  const advDb = (extra = []) => ({ name: $t('高级'), fields: [
    F('sshTunnelEnabled', $t('启用SSH隧道'), 'checkbox'),
    F('sshTunnel', $t('SSH隧道'), 'select', { options: [{ v: '', label: $t('请选择') }] }),
    ...extra,
    F('timeout', $t('连接超时(秒)'), 'number'),
    F('encoding', $t('编码'), 'select', { options: [{ v: '', label: $t('自动') }, 'UTF-8', 'GBK', 'Latin1'] }),
    F('expireAt', $t('到期时间'), 'text', { ph: $t('留空表示永不过期') }),
  ] })
  const dbMain = (o = {}) => [
    ...head,
    F('name', $t('名称'), 'text', { required: req($t('名称')) }),
    F('host', o.hostLabel || $t('主机')),
    F('username', $t('用户')), F('port', $t('端口'), 'number'),
    F('authMethod', $t('验证方式'), 'select', { options: o.authOptions || ['密码', '不验证'] }),
    F('password', $t('密码'), 'password', o.passwordRequired ? { required: req($t('密码')) } : {}),
    ...(o.extra || []),
    remark,
  ]
  const UNUSED_DB = $t('SSH隧道/代理、SSL证书路径、参数表与连接超时均已真参与连接（参数名须为该驱动支持的会话/启动参数，未知参数连接时明确报错；证书主机名校验 VerifyFull 与隧道/代理不能组合）。颜色标签与环境仅作标记。只读模式已生效：开启后写语句会被拦截。')

  function buildCfg(kind, label) {
    const credentialOptions = [{ v: '', label: $t('请选择') },
      ...sshAssets.filter(a => a.raw?.password || a.raw?.extra?.private_key_path || a.raw?.extra?.private_key_pem)
        .map(a => ({ v: a.id, label: `${$t(a.name)} · ${a.username || ''}@${a.host || ''}${$t('（')}${a.raw?.extra?.private_key_path || a.raw?.extra?.private_key_pem ? $t('私钥') : $t('密码')}${$t('）')}` }))]
    const sshTunnelOptions = [{ v: '', label: $t('请选择') },
      ...sshAssets.map(a => ({ v: a.id, label: a.name }))]
    const patchAdv = (tab) => { const f = tab.fields.find(x => x.key === 'sshTunnel'); if (f) f.options = sshTunnelOptions; return tab }
    switch (kind) {
      case 'ssh': return { title: $t('SSH配置编辑'), width: 680, unusedNote: $t('隧道、代理、环境变量、自动化与高级页字段会保存到连接配置；SSH 驱动真使用主机/用户/端口/密码/私钥、MFA 验证码（登录时输入或预填）与 SSH Agent（系统/指定 Socket，含 Agent 转发）；凭据模式保存时复制所选连接的密码/私钥。'), tabs: [
        { name: $t('常规'), fields: [...head,
          F('name', $t('名称'), 'text', { required: req($t('名称')) }),
          F('host', $t('主机'), 'text', { required: req($t('主机')) }),
          F('username', $t('用户')), F('port', $t('端口'), 'number'),
          { key: 'authchips', type: 'authchips' },
          F('password', $t('密码'), 'password', { showIf: () => ['password', 'mfa'].includes(getForm().authMode) }),
          F('privateKey', $t('私钥'), 'password', { required: req($t('私钥')), ph: $t('私钥文件路径或 PEM 内容'), showIf: () => getForm().authMode === 'key' }),
          F('keyPassphrase', $t('密码'), 'password', { ph: $t('私钥口令（可选）'), showIf: () => getForm().authMode === 'key' }),
          F('credentialId', $t('凭据'), 'select', { options: credentialOptions,
            required: credentialOptions.length > 1 ? req($t('凭据')) : '',
            hint: credentialOptions.length > 1 ? $t('复用已有 SSH 连接的密码/私钥，保存时复制到本连接') : $t('暂无可用凭据，请先建带密码/私钥的 SSH 连接'),
            showIf: () => getForm().authMode === 'credential' }),
          F('mfaMethod', $t('MFA 方式'), 'select', { options: ['键盘交互验证码', '一次性验证码'], showIf: () => getForm().authMode === 'mfa' }),
          F('mfaCode', $t('验证码'), 'text', { ph: $t('6 位数字（可选，登录时输入则留空）'), pattern: '^\\d{6}$',
            patternMsg: $t('验证码须为 6 位数字'), showIf: () => getForm().authMode === 'mfa' && !getForm().mfaPrompt }),
          F('mfaPrompt', $t('登录时输入验证码'), 'checkbox', { checkLabel: $t('每次登录时弹出输入'), showIf: () => getForm().authMode === 'mfa' }),
          F('agentMode', $t('Agent 来源'), 'select', { options: ['系统默认 Agent', '指定 Socket 路径'], showIf: () => getForm().authMode === 'agent' }),
          F('agentSocket', 'Agent Socket', 'text', { ph: '$SSH_AUTH_SOCK', showIf: () => getForm().authMode === 'agent' && getForm().agentMode === '指定 Socket 路径' }),
          F('agentForward', $t('转发 Agent'), 'checkbox', { checkLabel: $t('允许服务器使用本机 Agent'), showIf: () => getForm().authMode === 'agent' }),
          F('password', $t('兜底密码'), 'password', { ph: $t('可选：Agent 无可用身份时用密码连接'), showIf: () => getForm().authMode === 'agent' }),
          remark] },
        { name: $t('隧道'), fields: [{ key: 'tunnels', type: 'kvtable', empty: $t('鼠标右键添加隧道'), addLabel: $t('添加隧道'),
          columns: [{ key: 'name', label: $t('名称') }, { key: 'type', label: $t('类型'), options: ['本地转发', '远程转发', '动态转发'] },
            { key: 'bindIp', label: $t('绑定IP') }, { key: 'bindPort', label: $t('绑定端口'), type: 'number' },
            { key: 'targetIp', label: $t('目标IP') }, { key: 'targetPort', label: $t('目标端口'), type: 'number' },
            { key: 'disabled', label: $t('禁用隧道'), type: 'checkbox' }] }] },
        proxyTab(),
        { name: $t('环境变量'), fields: [{ key: 'envVars', type: 'kvtable', empty: $t('右键添加环境变量'), addLabel: $t('添加环境变量'),
          columns: [{ key: 'name', label: $t('名称') }, { key: 'value', label: $t('值') }] }] },
        { name: $t('自动化'), fields: [
          { key: 'reuseSsh', type: 'button', label: $t('从SSH资产复用'), span: 2, hint: $t('选择已有 SSH 连接，复用其主机/用户/端口') },
          F('proxyJump', $t('跳板机链 ProxyJump'), 'text', { span: 2, ph: $t('逗号分隔 user@host[:port] 或已有 SSH 连接名/ID，逐跳校验主机密钥') }),
          F('autoCommands', $t('登录后自动执行命令'), 'textarea', { span: 2, ph: $t('每行一条，登录后逐行自动执行（危险命令仍确认）') })] },
        { name: $t('高级'), fields: [
          { key: 'checks', type: 'checkgroup', items: [
            { key: 'advSftp', label: 'SFTP' }, { key: 'advLrzsz', label: 'lrzsz' }, { key: 'advTrzsz', label: 'trzsz', dim: true },
            { key: 'advSftpSudo', label: 'SFTP-SUDO' }, { key: 'advX11', label: $t('X11 转发') }, { key: 'advTermEnhance', label: $t('终端增强') },
            { key: 'advCompat', label: $t('兼容模式') }, { key: 'advRecord', label: $t('录制日志') }] },
          F('x11Display', 'X11 Display'), F('sftpCommand', $t('SFTP命令'), 'text', { ph: 'sudo -S /usr/lib/openssh/sftp-server' }),
          F('encoding', $t('编码'), 'select', { options: ['UTF-8', 'GBK', 'Latin1'] }),
          F('termType', $t('终端类型'), 'select', { options: ['xterm-256color', 'xterm', 'vt100'] }),
          F('sftpDefaultPath', $t('SFTP默认路径')),
          F('expireAt', $t('到期时间'), 'text', { ph: $t('留空表示永不过期') }),
          F('idleEnter', $t('空闲时发送回车间隔(秒)'), 'number', { hint: $t('超过设定时间无输入时，清空当前输入并发送回车；设为0时不执行') }),
          F('keepAlive', $t('保持活动消息间隔(秒)'), 'number', { hint: $t('每隔设定时间发送SSH协议保持活动消息；设为0时不发送') }),
          F('timeout', $t('连接超时(秒)'), 'number'),
          F('initCommands', $t('初始执行命令'), 'textarea', { span: 2 })] },
      ] }
      case 'docker': return { title: $t('Docker配置编辑'), width: 600, unusedNote: $t('代理页真参与连接：TCP/TLS 直连经 SOCKS5/HTTP 代理转发（Unix/命名管道/SSH 组合明确报错），并作为 registry 代理注入 Compose/构建环境（daemon 拉取仍受 daemon 自身代理配置）。TLS 页签用于 TCP 2376 双向 TLS。'), tabs: [
        { name: $t('常规'), fields: [...head,
          F('name', $t('名称'), 'text', { required: req($t('名称')) }),
          F('protocol', $t('协议'), 'select', { options: ['Unix Socket', 'TCP'] }),
          F('socketPath', $t('Unix Socket 路径'), 'text', { span: 2, showIf: () => getForm().protocol === 'Unix Socket' }),
          F('host', $t('主机'), 'text', { showIf: () => getForm().protocol === 'TCP' }),
          F('port', $t('端口'), 'number', { showIf: () => getForm().protocol === 'TCP' }),
          F('connectMode', $t('连接方式'), 'select', { options: ['SSH', '直连'] }),
          F('sshTunnel', $t('SSH隧道'), 'select', { options: sshTunnelOptions }),
          remark] },
        { name: 'TLS', fields: [
          F('sslEnabled', $t('启用 TLS（2376）'), 'checkbox', { checkLabel: $t('TCP 连接走 HTTPS 双向 TLS') }),
          F('sslMode', $t('verify（校验服务端证书）'), 'select', { options: ['校验', '不校验'] }),
          F('sslCa', $t('CA 证书路径'), 'text', { ph: '~/.docker/ca.pem', span: 2 }),
          F('sslCert', $t('客户端证书路径'), 'text', { ph: '~/.docker/cert.pem', span: 2 }),
          F('sslKey', $t('客户端私钥路径'), 'text', { ph: '~/.docker/key.pem', span: 2 }),
          { key: 'dockerTlsNote', type: 'note', text: $t('启用后协议选 TCP、端口填 2376；证书留空时后端按 ~/.docker（或 DOCKER_CERT_PATH）下的 ca.pem/cert.pem/key.pem 查找，缺件连接时明确报错，不降级明文。') },
        ] },
        { name: $t('代理'), fields: [
          F('proxyMode', $t('代理方式'), 'select', { options: ['关闭', 'HTTP', 'SOCKS5'] }),
          F('proxyHost', $t('主机')), F('proxyPort', $t('端口'), 'number'),
          F('proxyUser', $t('账号')), F('proxyPassword', $t('密码'), 'password'),
          F('proxyNoProxy', 'NO_PROXY', 'text', { span: 2, ph: 'localhost,127.0.0.1,.local' }),
          { key: 'dockerProxyNote', type: 'note', text: $t('daemon 连接代理与 registry 代理共用此配置：TCP/TLS 直连经代理转发，Compose/构建注入 HTTP(S)_PROXY。') },
        ] },
      ] }
      case 'redis': return { title: $t('Redis配置编辑'), width: 600, readonly: true, unusedNote: $t('哨兵/集群模式主机端口填任一哨兵/集群节点；哨兵常规账号为哨兵认证、主节点用户/密码为数据节点认证。SSH隧道/代理仅单机模式（哨兵/集群节点发现会绕过转发，组合会明确报错）。SSL证书路径与连接超时真参与连接。只读模式已生效。'), tabs: [
        { name: $t('常规'), fields: [...head,
          F('name', $t('名称'), 'text', { required: req($t('名称')) }),
          F('host', $t('主机地址')), F('username', $t('用户')), F('password', $t('密码'), 'password'),
          F('port', $t('端口'), 'number'), F('timeout', $t('连接超时(秒)'), 'number'), remark] },
        patchAdv({ name: $t('高级'), fields: [
          F('redisMode', $t('连接模式'), 'select', { options: ['单机', '哨兵', '集群'] }),
          F('sentinelName', $t('主节点名称')), F('sentinelUser', $t('主节点用户名称')), F('sentinelPassword', $t('主节点密码'), 'password'),
          F('sshTunnelEnabled', $t('启用SSH隧道'), 'checkbox'),
          F('sshTunnel', $t('SSH隧道'), 'select', { options: sshTunnelOptions })] }),
        proxyTab($t('主机地址')),
        sslTab(),
      ] }
      case 'mongo': return { title: $t('MongoDB配置编辑'), width: 680, readonly: true, unusedNote: UNUSED_DB, tabs: [
        { name: $t('常规'), fields: [...head,
          F('name', $t('名称'), 'text', { required: req($t('名称')) }),
          F('host', $t('主机')), F('port', $t('端口'), 'number'),
          F('authMethod', $t('验证方式'), 'select', { options: ['无认证', '密码'] }),
          F('database', $t('默认/认证数据库'), 'text', { ph: 'admin' }),
          F('username', $t('用户'), 'text', { showIf: () => getForm().authMethod === '密码' }),
          F('password', $t('密码'), 'password', { showIf: () => getForm().authMethod === '密码' }),
          F('srvMode', $t('SRV 模式'), 'checkbox'),
          remark] },
        patchAdv({ name: $t('高级'), fields: [
          F('sshTunnelEnabled', $t('启用SSH隧道'), 'checkbox'),
          F('sshTunnel', $t('SSH隧道'), 'select', { options: sshTunnelOptions }),
          F('replicaSet', 'replicaSet'), F('readPreference', 'readPreference', 'select', { options: ['', 'primary', 'primaryPreferred', 'secondary', 'secondaryPreferred', 'nearest'] }),
          F('directConnection', 'directConnection', 'checkbox'),
          F('timeout', $t('连接超时(秒)'), 'number'),
          F('expireAt', $t('到期时间'), 'text', { ph: $t('留空表示永不过期') }),
          F('encoding', $t('编码'), 'select', { options: [{ v: '', label: $t('自动') }, 'UTF-8'] }),
          { key: 'clusterNodes', type: 'kvtable', empty: $t('暂无集群节点'), addLabel: $t('添加节点'),
            columns: [{ key: 'host', label: $t('集群节点') }, { key: 'port', label: $t('端口'), type: 'number' }] }] }),
        paramsTab($t('暂无数据')),
        sslTab(true),
      ] }
      case 'elasticsearch': return { title: $t('Elasticsearch 连接配置'), width: 680, readonly: true, unusedNote: UNUSED_DB, tabs: [
        { name: $t('常规'), fields: [...head,
          F('name', $t('名称'), 'text', { required: req($t('名称')) }),
          F('host', $t('主机')), F('port', $t('端口'), 'number'),
          F('authMethod', $t('验证方式'), 'select', { options: ['无认证', '密码', 'ApiKey'] }),
          F('database', $t('默认索引')),
          F('username', $t('用户'), 'text', { showIf: () => getForm().authMethod === '密码' }),
          F('password', $t('密码'), 'password', { showIf: () => getForm().authMethod !== '无认证' }),
          F('basePath', 'Base path', 'text', { ph: '/elasticsearch' }),
          remark] },
        patchAdv({ name: $t('高级'), fields: [
          F('sshTunnelEnabled', $t('启用SSH隧道'), 'checkbox'),
          F('sshTunnel', $t('SSH隧道'), 'select', { options: sshTunnelOptions }),
          F('tlsServerName', 'TLS server name'),
          F('timeout', $t('连接超时(秒)'), 'number'),
          F('encoding', $t('编码'), 'select', { options: [{ v: '', label: $t('自动') }, 'UTF-8'] }),
          F('expireAt', $t('到期时间'), 'text', { ph: $t('留空表示永不过期') })] }),
        sslTab(true),
      ] }
      case 'sqlite': case 'duckdb': return { title: $t('{0}配置编辑', [label]), width: 600, readonly: true, unusedNote: $t('附加数据库打开时自动 ATTACH（SQLite 加密附加库暂不支持会明确报错）；本地文件库不支持 SSH 隧道/代理/SSL。颜色标签与环境仅作标记。只读模式已生效：开启后写语句会被拦截。'), tabs: [
        { name: $t('常规'), fields: [...head,
          F('name', $t('名称'), 'text', { required: req($t('名称')) }),
          F('dataSource', $t('数据源'), 'select', { options: kind === 'sqlite' ? ['文件', '内存'] : ['内存', '文件'] }),
          ...(kind === 'sqlite' ? [F('authMethod', $t('验证方式'), 'select', { options: ['不验证', '密码'] })] : []),
          F('host', $t('文件'), 'text', { required: kind === 'sqlite' ? req($t('文件')) : '' }),
          ...(kind === 'duckdb' ? [F('defaultSchema', $t('默认Schema'))] : [F('username', $t('用户')), F('password', $t('密码'), 'password')]),
          remark] },
        { name: $t('附加数据库'), fields: [{ key: 'attachedDbs', type: 'kvtable', empty: $t('暂无数据'), addLabel: $t('添加附加数据库'),
          columns: [{ key: 'name', label: $t('名称') }, { key: 'path', label: $t('路径') },
            kind === 'sqlite' ? { key: 'encrypted', label: $t('加密'), type: 'checkbox' } : { key: 'readonly', label: $t('只读'), type: 'checkbox' }] }] },
        { name: $t('高级'), fields: [F('encoding', $t('编码'), 'select', { options: [{ v: '', label: $t('自动') }, 'UTF-8', 'GBK'] })] },
      ] }
      case 'sql_server': return { title: $t('SQL Server配置编辑'), width: 650, readonly: true, unusedNote: UNUSED_DB, tabs: [
        { name: $t('常规'), fields: [...head,
          F('name', $t('名称'), 'text', { required: req($t('名称')) }),
          F('host', $t('主机')),
          F('authMethod', $t('验证方式'), 'select', { options: ['SQL Server认证', 'Windows认证'] }),
          F('port', $t('端口'), 'number'), F('username', $t('用户')),
          F('password', $t('密码'), 'password', { required: req($t('密码')) }),
          F('database', $t('默认数据库'), 'text', { ph: 'master' }),
          F('instanceName', $t('实例名 (可选)')), remark] },
        patchAdv({ name: $t('高级'), fields: [
          F('encoding', $t('编码'), 'select', { options: [{ v: '', label: $t('自动') }, 'UTF-8', 'GBK'] }),
          F('sshTunnelEnabled', $t('启用SSH隧道'), 'checkbox'),
          F('sshTunnel', $t('SSH隧道'), 'select', { options: sshTunnelOptions }),
          F('timeout', $t('连接超时(秒)'), 'number'),
          F('appName', $t('应用程序名称')),
          F('encryptMode', $t('加密模式'), 'select', { options: ['可选', '强制', '严格'] }),
          F('trustCert', $t('信任服务器证书'), 'checkbox'),
          F('defaultSchema', $t('默认Schema')),
          F('expireAt', $t('到期时间'), 'text', { ph: $t('留空表示永不过期') })] }),
        paramsTab(),
        { name: 'SSL', fields: [
          F('sslEnabled', $t('启用SSL/TLS'), 'checkbox'),
          F('sslMode', $t('模式'), 'select', { options: ['Require(不验证证书)', 'VerifyCA', 'VerifyFull'] }),
          F('sslCa', $t('CA证书')), F('sslCert', 'Client Cert File'), F('sslKey', 'Client Key File'),
          F('sslKeyPassword', $t('Client Key密码'), 'password'), F('sslHostName', $t('证书中的主机名'))] },
      ] }
      case 'postgres': return { title: $t('PostgreSQL配置编辑'), width: 600, readonly: true, unusedNote: UNUSED_DB, tabs: [
        { name: $t('常规'), fields: dbMain({ extra: [F('database', $t('数据库')), F('defaultSchema', $t('默认Schema'))] }) },
        patchAdv({ name: $t('高级'), fields: [
          F('sshTunnelEnabled', $t('启用SSH隧道'), 'checkbox'),
          F('sshTunnel', $t('SSH隧道'), 'select', { options: sshTunnelOptions }),
          F('encoding', $t('编码'), 'select', { options: [{ v: '', label: $t('自动') }, 'UTF-8', 'GBK', 'Latin1'] }),
          F('timeout', $t('连接超时(秒)'), 'number'),
          F('expireAt', $t('到期时间'), 'text', { ph: $t('留空表示永不过期') })] }),
        paramsTab(), sslTab(),
      ] }
      case 'telnet': return { title: $t('Telnet配置编辑'), width: 600, unusedNote: $t('长连接会话：IAC 协商自动应答；高级页自动登录按匹配文本真执行，会话日志真落盘（敏感值脱敏、大小轮转）。'), tabs: [
        { name: $t('常规'), fields: [{ key: 'color', type: 'color' },
          F('name', $t('名称'), 'text', { required: req($t('名称')) }),
          F('host', $t('主机地址')), F('port', $t('端口'), 'number'),
          F('timeout', $t('超时时间(秒)'), 'number'),
          F('encoding', $t('字符编码'), 'select', { options: ['UTF-8', 'GBK', 'Latin1'] }),
          F('initCommands', $t('初始执行命令'), 'textarea', { span: 2 })] },
        { name: $t('高级'), fields: [
          F('autoLoginUserMatch', $t('自动登录（匹配文本）'), 'text', { ph: $t('匹配文本') }),
          F('autoLoginUserSend', $t('发送内容（用户）')),
          F('autoLoginPassMatch', $t('匹配文本（密码）'), 'text', { ph: $t('匹配文本') }),
          F('autoLoginPassSend', $t('发送内容（密码）'), 'password'),
          F('termType', $t('终端类型 TTYPE'), 'text', { ph: 'xterm-256color' }),
          F('localEcho', $t('本地回显'), 'checkbox'),
          F('lineEnding', $t('行尾'), 'select', { options: ['CRLF', 'CR', 'LF', '无'] }),
          F('keepAlive', $t('保活间隔(秒)'), 'number'),
          F('backspaceH', $t('退格 = ^H'), 'checkbox'),
          F('sessionLog', $t('会话日志'), 'checkbox', { checkLabel: $t('记录到数据目录 session-logs（脱敏轮转）') }),
          remark] },
      ] }
      case 'serial': return { title: $t('串口配置编辑'), width: 600, unusedNote: $t('长连接会话持续接收；波特率/数据位/停止位（含 1.5）/校验（含 Mark/Space）/流控真下发驱动；自动登录与会话日志真参与连接。'), tabs: [
        { name: $t('常规'), fields: [{ key: 'color', type: 'color' },
          F('name', $t('名称'), 'text', { required: req($t('名称')) }),
          F('host', $t('串口'), 'text', { ph: 'COM3 / /dev/ttyUSB0' }),
          F('baudRate', $t('波特率'), 'select', { options: ['9600', '19200', '38400', '57600', '115200', '230400', '460800', '921600'] }),
          F('dataBits', $t('数据位'), 'select', { options: ['5', '6', '7', '8'] }),
          F('stopBits', $t('停止位'), 'select', { options: ['1', '1.5', '2'] }),
          F('parity', $t('校验位'), 'select', { options: ['无校验(None)', '奇校验(Odd)', '偶校验(Even)', '标记(Mark)', '空格(Space)'] }),
          F('flowControl', $t('流控'), 'select', { options: ['无', '硬件 RTS/CTS', '软件 XON/XOFF'] }),
          F('encoding', $t('字符编码'), 'select', { options: ['UTF-8', 'GBK', 'GB2312', 'GB18030', 'ISO-8859-1', 'ASCII'] }),
          F('initCommands', $t('初始执行命令'), 'textarea', { span: 2 })] },
        { name: $t('高级'), fields: [
          F('autoLoginUserMatch', $t('自动登录（匹配文本）'), 'text', { ph: $t('匹配文本') }),
          F('autoLoginUserSend', $t('发送内容（用户）')),
          F('autoLoginPassMatch', $t('匹配文本（密码）'), 'text', { ph: $t('匹配文本') }),
          F('autoLoginPassSend', $t('发送内容（密码）'), 'password'),
          F('dtr', 'DTR 初始电平', 'checkbox', { checkLabel: $t('打开时拉高 DTR') }),
          F('rts', 'RTS 初始电平', 'checkbox', { checkLabel: $t('打开时拉高 RTS') }),
          F('backspaceH', $t('退格 = ^H'), 'checkbox'),
          F('sessionLog', $t('会话日志'), 'checkbox', { checkLabel: $t('记录到数据目录 session-logs（脱敏轮转）') }),
          remark] },
      ] }
      case 'local_terminal': return { title: $t('终端配置编辑'), width: 535,
        unusedNote: $t('Shell 留空用系统默认（macOS zsh / Linux 登录 Shell / Windows cmd），可带参数如 /bin/zsh -l；工作路径支持 ~，初始命令打开终端时逐行执行。'), tabs: [
        { name: $t('常规'), fields: [{ key: 'color', type: 'color' },
          F('name', $t('名称'), 'text', { required: req($t('名称')) }),
          F('shell', 'Shell', 'text', { ph: $t('留空用系统默认，如 /bin/zsh') }),
          F('workDir', $t('工作路径'), 'text', { ph: $t('留空用家目录，支持 ~') }),
          F('initCommands', $t('初始执行命令'), 'textarea', { span: 2 }),
          remark] },
      ] }
      case 'ftp': return { title: $t('{0}配置编辑', [label]), width: 600, unusedNote: $t('传输真暂停/续传（.part + REST/APPE）；超时、主动/被动、代理、编码均真参与连接。'), tabs: [
        { name: $t('常规'), fields: [...head,
          F('name', $t('名称'), 'text', { required: req($t('名称')) }),
          F('host', $t('主机')), F('username', $t('用户')), F('port', $t('端口'), 'number'),
          F('password', $t('密码'), 'password'), remark] },
        { name: $t('高级'), fields: [
          F('ftpTlsMode', 'TLS', 'select', { options: [
            { v: 'none', label: $t('明文 FTP') }, { v: 'explicit', label: $t('显式 FTPS (AUTH TLS)') },
            { v: 'implicit', label: $t('隐式 FTPS (990)') }] }),
          F('ftpMode', $t('数据连接'), 'select', { options: [
            { v: 'auto', label: $t('自动（EPSV→PASV）') }, { v: 'passive', label: $t('被动') },
            { v: 'active', label: $t('主动 EPRT/PORT') }] }),
          F('encoding', $t('文件名编码'), 'select', { options: [
            { v: 'auto', label: $t('自动（UTF8 协商）') }, 'UTF-8', 'GBK', 'GB18030', 'ISO-8859-1'] }),
          F('connectTimeout', $t('连接超时(秒)'), 'number'),
          F('readTimeout', $t('读超时(秒)'), 'number'),
          F('writeTimeout', $t('写超时(秒)'), 'number'),
        ] },
        proxyTab(),
      ] }
      default: { // mysql/mariadb/clickhouse/doris/starrocks/tdengine/cassandra
        const noSsl = ['clickhouse', 'tdengine', 'cassandra'].includes(kind)
        return { title: $t('{0}配置编辑', [label]), width: 600, readonly: true, unusedNote: UNUSED_DB, tabs: [
          { name: $t('常规'), fields: dbMain() },
          patchAdv(advDb([F('database', $t('默认数据库'))])),
          paramsTab(),
          ...(noSsl ? [] : [sslTab()]),
        ] }
      }
    }
  }

  const DEFAULTS = {
    mysql: { host: 'localhost', username: 'root', port: 3306 }, mariadb: { host: 'localhost', username: 'root', port: 3306 },
    postgres: { host: 'localhost', username: 'postgres', port: 5432, database: 'postgres' },
    redis: { host: 'localhost', port: 6379, timeout: 30 },
    mongo: { host: 'localhost', port: 27017, database: 'admin', authMethod: '无认证' },
    elasticsearch: { host: 'localhost', port: 9200, authMethod: '无认证' },
    sql_server: { host: 'localhost', username: 'sa', port: 1433, database: 'master', authMethod: 'SQL Server认证' },
    clickhouse: { host: 'localhost', username: 'default', port: 8123 },
    doris: { host: 'localhost', username: 'root', port: 9030 },
    starrocks: { host: 'localhost', username: 'root', port: 9030 },
    tdengine: { host: 'localhost', username: 'root', port: 6041 },
    cassandra: { host: 'localhost', username: 'cassandra', port: 9042 },
    sqlite: { dataSource: '文件', authMethod: '不验证' },
    duckdb: { dataSource: '内存', host: ':memory:', defaultSchema: 'main' },
    ssh: { username: 'root', port: 22 },
    docker: { protocol: 'Unix Socket', socketPath: '/var/run/docker.sock', connectMode: 'SSH', port: 2375 },
    telnet: { port: 23, timeout: 10 }, serial: { baudRate: '115200', dataBits: '8', stopBits: '1', parity: '无校验(None)' },
    ftp: { port: 21 },
  }
  return { COLOR_TAGS, AUTH_MODES, buildCfg, DEFAULTS }
}
