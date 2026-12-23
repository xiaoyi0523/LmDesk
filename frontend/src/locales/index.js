// vue-i18n 实例与语言切换。key 为中文源串（zh-CN 恒等包 / en-US 翻译包）。
// 本模块不静态依赖 app-settings（避免与 api/tauri.js 等模块循环依赖）：
// 初始语言从 localStorage 设置镜像同步读取，之后由 main.js 监听设置变更调用 setLocale。
//
// 语言包按需加载（主入口瘦身）：
// - zh-CN 是恒等包（5317 键里除下方 3 条真实改写外，值与键相同，其余差异只是
//   vue-i18n 的 {'@'} / {'{'} 转义），整包打进主入口纯属浪费，故不打包：
//   中文直接返回源串并在本地做 {0} 插值。zh-CN/ 分片文件保留在仓库里，
//   供 scripts/check-i18n.mjs 做键集守卫；新增真实改写必须同步进 ZH_OVERRIDES，
//   check-i18n 会拦截漏同步。
// - en-US 用动态 import() 独立成 chunk，仅初始语言为英文（main.js 挂载前
//   await loadLocale）或用户切到英文（setLocale 内 await）时才下载解析。
import { createI18n } from 'vue-i18n'

export const LOCALES = [
  { value: 'zh-CN', code: 'zh-CN', label: '简体中文' },
  { value: 'en-US', code: 'en-US', label: 'English' },
]
// 设置值存稳定 id（zh-CN/en-US）；存量中文/英文名一并识别迁移
export const codeOf = (value) => (value === 'en-US' || value === 'English' ? 'en-US' : 'zh-CN')
export const valueOf = (code) => (code === 'en-US' ? 'en-US' : 'zh-CN')

function initialCode() {
  try {
    const blob = JSON.parse(localStorage.getItem('lmdesk-settings') || '{}')
    return codeOf(blob['setting:general/基本/语言'])
  } catch { return 'zh-CN' }
}

// zh-CN 恒等包里仅有的真实改写（键是占位名/简写，值是完整文案）
export const ZH_OVERRIDES = {
  '请输入创建时设置的主密码': '请输入创建时设置的主密码（不是锁屏密码）',
  '输入 SQL 占位提示': '输入 SQL，多条语句以分号分隔；模板参数用 name:type（双花括号包裹）',
  '脚本内容占位提示': '脚本内容，参数占位 name（双花括号），执行时 shell 转义注入',
}

/** 去掉文案里的 {{ }}，避免 vue-i18n 当嵌套插值编译报错；键名含 {{ 的条目一并改写 */
function scrubMessages(msgs) {
  const out = {}
  for (const [k, v] of Object.entries(msgs || {})) {
    const sk = String(k).includes('{{') ? String(k).replaceAll('{{', '『').replaceAll('}}', '』') : k
    const sv = typeof v === 'string' && v.includes('{{') ? v.replaceAll('{{', '『').replaceAll('}}', '』') : v
    out[sk] = sv
  }
  return out
}

export const i18n = createI18n({
  legacy: false,
  locale: initialCode(),
  fallbackLocale: 'zh-CN',
  // 开发模式缺键显著报错；生产回退中文并记日志，不静默显示键名
  missingWarn: import.meta.env?.DEV ?? false,
  fallbackWarn: import.meta.env?.DEV ?? false,
  // 中文只注册改写条目（供模板全局 $t 用）；其余键走 missing 返回源串
  messages: { 'zh-CN': scrubMessages(ZH_OVERRIDES) },
  // 缺失 key 时返回已去掉 {{ }} 的串，避免 fallback 再进 message compiler 报错
  missing: (_locale, key) => {
    if (key == null) return ''
    return String(key).replaceAll('{{', '『').replaceAll('}}', '』')
  },
})

// ---- 按需加载：只有 en-US 需要下载，zh-CN 恒等无需语言包 ----
const LOADERS = {
  'en-US': () => import('./en-US.js'),
}
const loaded = new Set(['zh-CN'])
const loading = new Map()

/** 加载某语言包（已加载/加载中直接复用）；失败抛错由调用方决定回退 */
export function loadLocale(code) {
  code = codeOf(code)
  if (loaded.has(code)) return Promise.resolve(code)
  if (!loading.has(code)) {
    loading.set(code, LOADERS[code]()
      .then((mod) => {
        i18n.global.setLocaleMessage(code, scrubMessages(mod.default))
        loaded.add(code)
        return code
      })
      .finally(() => loading.delete(code)))
  }
  return loading.get(code)
}

export const currentLocale = () => i18n.global.locale.value

function applyDocumentLang(code) {
  try {
    document.documentElement.lang = code
    document.title = 'LmDesk'
  } catch {}
}
applyDocumentLang(currentLocale())

// 快速来回切换时只让最后一次生效，避免慢加载的旧语言覆盖新选择
let switchSeq = 0
/** 切语言：先把目标语言包加载完再翻 locale，调用方 await 后再 remount 才无残留 */
export async function setLocale(code) {
  code = codeOf(code)
  const seq = ++switchSeq
  await loadLocale(code)
  if (seq !== switchSeq) return currentLocale()
  i18n.global.locale.value = code
  applyDocumentLang(code)
  return code
}

// 本地插值：{0} 列表 / {name} 命名，仅替换有实参的占位符，其余原样保留
// （文案里的 JSON 示例、{name,role:...} 之类字面花括号不受影响）
function interpolate(str, args) {
  if (!args.length || !str.includes('{')) return str
  const list = Array.isArray(args[0]) ? args[0] : null
  const named = !list && args[0] && typeof args[0] === 'object' ? args[0] : null
  return str.replace(/\{(\w+)\}/g, (m, name) => {
    const v = list ? list[name] : named ? named[name] : undefined
    return v === undefined ? m : String(v)
  })
}

// 全站文案调用入口：$t('中文源串') / $t('共 {0} 条', [n])。
// 未收录字符串（用户数据等）原样返回，可安全用于 $t(变量)。
export function t(key, ...args) {
  if (key == null) return ''
  const k = String(key)
  if (k.includes('{{')) return k
  // 中文（或英文包尚未就绪的兜底）：源串即译文，不经 vue-i18n 编译，
  // @、|、字面花括号都按原文显示，只做占位符插值
  if (currentLocale() === 'zh-CN' || !loaded.has('en-US')) {
    return interpolate(ZH_OVERRIDES[k] ?? k, args)
  }
  try {
    // 英文包未收录的键 missing 返回源串，再补一次插值与旧回退行为一致
    return interpolate(i18n.global.t(k, ...args), args)
  } catch { return interpolate(ZH_OVERRIDES[k] ?? k, args) }
}
