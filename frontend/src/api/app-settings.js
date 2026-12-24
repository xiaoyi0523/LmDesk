// 全局设置中心：设置页每一项的单一消费入口。
// 键与 Setting.vue 行键规则一致：setting:<页>/<分区>/<名称>，值 JSON。
// 真环境存连接库 setting 表；localStorage 镜像供解锁前/浏览器模式即时生效。
import { reactive } from 'vue'
import { inTauriEnv, settingGet, settingSet } from './tauri.js'
import { normalizeSettingValue } from './setting-values.js'

export const SETTING_DEFAULTS = {
  'appearance/界面/整体缩放': '100%',
  'appearance/界面/UI 字体': 'system-ui',
  'appearance/界面/连接列表密度': 'comfortable',
  'appearance/界面/显示连接延迟': true,
  'appearance/界面/标签样式': 'round',
  'appearance/界面/界面动画': false,
  'appearance-terminal/终端显示/终端字体': 'monospace',
  'appearance-terminal/终端显示/终端字号': '13px',
  'appearance-terminal/终端显示/终端行高': 1,
  'appearance-terminal/终端显示/终端间距': 0,
  'appearance-terminal/终端显示/终端高亮增强': true,
  'appearance-terminal/终端显示/条纹背景': true,
  'appearance-terminal/终端显示/WebGL 渲染': true,
  'appearance-terminal/终端显示/最大缓存行数': 1000,
  'appearance-terminal/文件列表显示/文件列表布局': 'right',
  'appearance-terminal/文件列表显示/远程文件显示列': 'name,size',
  'appearance-terminal/文件列表显示/本地文件显示列': 'name,modified,type,size',
  'appearance-terminal/文件列表显示/显示隐藏文件': true,
  'general/基本/中键关闭标签': true,
  'general/基本/界面动画': false,
  'general/基本/服务器指标': false,
  'general/基本/关闭按钮位置': true,
  'general/基本/提示消息位置': 'bottom',
  'general/基本/语言': 'zh-CN',
  'general/基本/更新通道': 'stable',
  'general/基本/字体连字': true,
  'general/基本/滚轮缩放': false,
  'general/锁屏设置/启动时锁屏': false,
  'general/锁屏设置/自动锁屏': 'off',
  'general/标签/关闭前确认': true,
  'general/标签/标签闪烁提醒': true,
  'general/标签/多行标签': false,
  'general/标签/自动缩略标签': true,
  'general/标签/恢复上次标签': false,
  'general/编辑器/编辑器字体': 'Monospace',
  'general/编辑器/编辑器字号': '14px',
  'general/编辑器/换行符': '(兼容) \\r\\n',
  'general/编辑器/自动换行': false,
  'general/编辑器/Tab 键': 'tab',
  'ssh/SSH/默认认证方式': 'password',
  'ssh/SSH/默认私钥路径': '~/.ssh/id_ed25519',
  'ssh/SSH/连接时自动重连': true,
  'ssh/SSH/连接超时（秒）': '15',
  'ssh/SSH/心跳间隔（秒）': '30',
  'ssh/SSH/保存终端会话日志': false,
  'ssh/终端/字符编码': 'UTF-8',
  'ssh/终端/回滚行数': '10000',
  'ssh/终端/选中即复制': false,
  'ssh/终端/右键粘贴': true,
  'ssh/终端/粘贴多行时': 'ask',
  'ssh/终端/响铃提醒': false,
  'database/查询/单次查询行数上限': '1000',
  'database/查询/执行前确认危险语句': true,
  'database/查询/自动补全': true,
  'database/查询/结果集字体大小': '12px',
  'database/查询/NULL 显示为斜体': true,
  'database/查询/查询超时（秒）': '60',
  'database/表格/表头显示类型': true,
  'database/表格/表头显示注释': true,
  'database/表格/表头显示主键标记': true,
  'database/表格/纵向分割线': true,
  'database/表格/横向分割线': true,
  'database/表格/斑马纹': 'third',
  'database/表格/行高密度': 'standard',
  'database/表格/NULL 显示文本': 'NULL',
  'database/表格/显示行号': true,
  'database/表格/记住列宽': true,
  'database/表格/空字符串显示': 'blank',
  'database/表格/数字千分位': false,
  'database/表格/数字对齐': 'auto',
  'database/表格/日期时间格式': 'original',
  'database/表格/布尔显示': 'truefalse',
  'database/表格/等宽字体': true,
  'database/表格/长文本换行': false,
  'database/连接/打开连接时自动选择上次库': true,
  'database/连接/连接池大小': '5',
  'database/连接/SSL 默认开启': false,
  'database/连接/默认事务隔离级别': 'repeatable-read',
  'cli/CLI 工具/启用 CLI': true,
  'cli/CLI 工具/命令别名': 'lmdesk',
  'cli/CLI 工具/允许 CLI 认领连接': false,
  'cli/CLI 工具/日志级别': 'info',
  'ai-search/自定义搜索引擎/引擎名称': '必应',
  'ai-search/自定义搜索引擎/搜索地址': 'https://www.bing.com/search?q={keyword}',
  'ai-search/自定义搜索引擎/设为默认搜索引擎': true,
  'storage/储存仓库/自动备份连接': true,
  'storage/储存仓库/备份保留份数': '7',
  'storage/储存仓库/备份目录': '~/Downloads',
  'storage/储存仓库/备份时间': '03:00',
  'general/基本/自动检查更新': true,
  'general/基本/更新检查间隔（小时）': '24',
  'general/基本/托盘显示指标': false,
  'general/基本/开机自启': false,
  'general/基本/静默启动到托盘': false,
  'general/基本/窗口置顶': false,
  'general/基本/智能动态首页': true,
  'general/基本/启动打开': 'feed',
  'general/基本/安静时段': true,
  'general/基本/安静开始': '23:00',
  'general/基本/安静结束': '07:00',
  'general/基本/作息学习': true,
  'general/系统通知/启用系统通知': true,
  'general/系统通知/禁止系统通知': false,
  'general/系统通知/禁止时长': 'manual',
  'general/系统通知/禁止截止': 0,
  'general/系统通知/告警': true,
  'general/系统通知/自动化': true,
  'general/系统通知/备份': true,
  'general/系统通知/传输': true,
  'general/系统通知/更新': true,
  'general/系统通知/连接': true,
  'general/系统通知/提示音': false,
  'general/系统通知/仅窗口不在前台时': true,
  // 邮件通知统一配置：非密字段走设置键，SMTP 密码走后端加密密钥表
  // （绝不进本表/镜像，见 Setting.vue 密码行特殊处理）
  'general/邮件通知/SMTP 服务器': '',
  'general/邮件通知/SMTP 端口': '465',
  'general/邮件通知/加密方式': 'ssl',
  'general/邮件通知/账号': '',
  'general/邮件通知/发件人': '',
  'general/邮件通知/默认收件人': '',
  'general/Webhook/默认地址': '',
}
export const appSettings = reactive({ ...SETTING_DEFAULTS })
const listeners = new Set()
export function onSettingsChange(fn) { listeners.add(fn); return () => listeners.delete(fn) }
function emit(key) {
  applyCssSettings()
  for (const fn of listeners) { try { fn(key, appSettings) } catch {} }
  try { dispatchEvent(new CustomEvent('lmdesk:settings-changed', { detail: { key } })) } catch {}
}
export const getAppSetting = (key) => appSettings[key] ?? SETTING_DEFAULTS[key]
export const settingBool = (key) => getAppSetting(key) === true || getAppSetting(key) === 'true'
export const settingNum = (key, fallback) => {
  const n = Number(getAppSetting(key)); return Number.isFinite(n) ? n : fallback
}
function mirror() {
  try {
    const blob = JSON.parse(localStorage.getItem('lmdesk-settings') || '{}')
    // 锁屏密码/SMTP 密码绝不进镜像（防御：旧版曾把密码行同步进设置中心）
    delete blob['setting:general/锁屏设置/锁屏密码']
    delete blob['setting:general/邮件通知/SMTP 密码']
    for (const [k, v] of Object.entries(appSettings)) {
      if (k.includes('锁屏密码') || k.includes('SMTP 密码')) continue
      blob['setting:' + k] = v
    }
    localStorage.setItem('lmdesk-settings', JSON.stringify(blob))
  } catch {}
}
export function setAppSetting(key, value, { persist = true } = {}) {
  // 枚举设置只存稳定 id：译文/旧值在此归一，无法识别回退默认
  const normalized = normalizeSettingValue(key, value)
  value = normalized === undefined ? SETTING_DEFAULTS[key] : normalized
  // 界面动画单一事实源：两处入口互相同步（审计四-21）
  if (key === 'appearance/界面/界面动画' || key === 'general/基本/界面动画') {
    appSettings['appearance/界面/界面动画'] = value
    appSettings['general/基本/界面动画'] = value
  }
  appSettings[key] = value
  mirror()
  if (persist && inTauriEnv()) settingSet('setting:' + key, JSON.stringify(value)).catch(() => {})
  emit(key)
}
let loaded = false
export async function loadAppSettings() {
  // 先镜像（解锁前也能生效），再真库校准
  try {
    const blob = JSON.parse(localStorage.getItem('lmdesk-settings') || '{}')
    for (const k of Object.keys(SETTING_DEFAULTS))
      if (('setting:' + k) in blob) {
        const normalized = normalizeSettingValue(k, blob['setting:' + k])
        appSettings[k] = normalized === undefined ? SETTING_DEFAULTS[k] : normalized
      }
    // 旧默认 12px → 参考实现终端 13px（仅当仍是历史默认值时迁移）
    const sizeKey = 'appearance-terminal/终端显示/终端字号'
    if (appSettings[sizeKey] === '12px' && !blob['setting:appearance-terminal/终端显示/_sizeMigrated13']) {
      appSettings[sizeKey] = '13px'
      blob['setting:' + sizeKey] = '13px'
      blob['setting:appearance-terminal/终端显示/_sizeMigrated13'] = true
      localStorage.setItem('lmdesk-settings', JSON.stringify(blob))
    }
  } catch {}
  emit(null)
  if (inTauriEnv()) {
    try {
      const vals = await Promise.all(Object.keys(SETTING_DEFAULTS).map(k => settingGet('setting:' + k)))
      Object.keys(SETTING_DEFAULTS).forEach((k, i) => {
        if (vals[i] === null || vals[i] === undefined) return
        let parsed
        try { parsed = JSON.parse(vals[i]) } catch { parsed = vals[i] }
        const normalized = normalizeSettingValue(k, parsed)
        appSettings[k] = normalized === undefined ? SETTING_DEFAULTS[k] : normalized
      })
      mirror(); emit(null)
    } catch { /* 未解锁保留镜像/默认，解锁后 App 再次调用 */ }
  }
  loaded = true
  return appSettings
}
export const settingsLoaded = () => loaded

const FONT_STACKS = {
  'system-ui': 'system-ui,-apple-system,"PingFang SC","Microsoft YaHei",sans-serif',
  'PingFang SC': '"PingFang SC",system-ui,sans-serif',
  'Microsoft YaHei': '"Microsoft YaHei",system-ui,sans-serif',
  'Noto Sans SC': '"Noto Sans SC",system-ui,sans-serif',
  'JetBrainsMono': '"JetBrains Mono",ui-monospace,monospace',
  'Monospace': 'Menlo,Monaco,ui-monospace,Consolas,monospace',
  // 只用系统已装等宽字体；避免无效族名回退到 Roboto/PingFang，导致按 W 测宽把字距撑开
  'monospace': 'Menlo,Monaco,ui-monospace,Consolas,monospace',
  'Menlo': 'Menlo,Monaco,ui-monospace,monospace',
  'Consolas': 'Consolas,ui-monospace,monospace',
  'Fira Code': '"Fira Code",Menlo,ui-monospace,monospace',
}
export const fontStack = (name) => FONT_STACKS[name] || name || FONT_STACKS['system-ui']

export function applyCssSettings() {
  if (typeof document === 'undefined') return
  const root = document.documentElement
  const zoom = parseFloat(getAppSetting('appearance/界面/整体缩放')) || 100
  root.style.setProperty('--app-zoom', String(zoom / 100))
  root.style.fontSize = '16px'
  // 整体缩放真实作用于全界面（审计四-20）：WebView zoom 让 px 写死组件
  // 一并等比缩放；终端/Canvas 监听 settings-changed 重算尺寸。
  const appEl = document.querySelector('.app')
  if (appEl) appEl.style.zoom = String(zoom / 100)
  root.style.setProperty('--ui-font', fontStack(getAppSetting('appearance/界面/UI 字体')))
  root.style.setProperty('--editor-font', fontStack(getAppSetting('general/编辑器/编辑器字体')))
  root.style.setProperty('--editor-font-size', getAppSetting('general/编辑器/编辑器字号'))
  root.style.setProperty('--result-font-size', getAppSetting('database/查询/结果集字体大小'))
  root.style.setProperty('--terminal-font', fontStack(getAppSetting('appearance-terminal/终端显示/终端字体')))
  root.style.setProperty('--terminal-font-size', getAppSetting('appearance-terminal/终端显示/终端字号') || '13px')
  root.dataset.density = getAppSetting('appearance/界面/连接列表密度') || 'comfortable'
  root.dataset.tabStyle = getAppSetting('appearance/界面/标签样式') || 'round'
  const anim = settingBool('appearance/界面/界面动画')
  root.classList.toggle('no-anim', !anim)
  root.classList.toggle('ligatures-off', !settingBool('general/基本/字体连字'))
  root.classList.toggle('null-italic', settingBool('database/查询/NULL 显示为斜体'))
  root.dataset.toastPos = getAppSetting('general/基本/提示消息位置') || 'bottom'
  root.dataset.lang = getAppSetting('general/基本/语言')
  root.lang = getAppSetting('general/基本/语言') === 'en-US' ? 'en' : 'zh-CN'
}
