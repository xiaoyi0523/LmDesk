// 搜索引擎：终端「搜索选中文本」等入口共用。
// 读取设置页「自定义搜索引擎」（ai-search 分区：引擎名称/搜索地址/设为默认搜索引擎，
// 键规则与 Setting.vue 一致：setting:ai-search/自定义搜索引擎/<名称>）。
// 设为默认开启且搜索地址合法时用自定义模板（{keyword} 替换 + URL 编码，
// 无占位符时拼在末尾，与设置页测试搜索一致）；未开启/读不到时用内置引擎。
import { inTauriEnv, settingGet } from './tauri.js'
import { readSettingsBlob } from '../utils/storage.js'
import { t as $t } from '../locales/index.js'

export const BUILTIN_ENGINES = [
  { id: 'google', label: 'Google', template: 'https://www.google.com/search?q={keyword}' },
  { id: 'baidu', label: 'Baidu', template: 'https://www.baidu.com/s?wd={keyword}' },
  { id: 'github', label: 'Github', template: 'https://github.com/search?q={keyword}' },
  { id: 'stackoverflow', label: 'StackOverflow', template: 'https://stackoverflow.com/search?q={keyword}' },
]

const KEY = (name) => `setting:ai-search/自定义搜索引擎/${name}`

function parseSettingValue(raw) {
  // 真环境 setting_get 返回 JSON 字符串；浏览器 blob 里可能是原值
  if (raw === null || raw === undefined) return null
  if (typeof raw !== 'string') return raw
  try { return JSON.parse(raw) } catch { return raw }
}

async function readSetting(name) {
  try {
    if (inTauriEnv()) return parseSettingValue(await settingGet(KEY(name)))
    const blob = readSettingsBlob()
    return parseSettingValue(blob[KEY(name)])
  } catch { return null }
}

/** 自定义搜索引擎配置；未设为默认/地址不合法时返回 null（走内置）。 */
export async function customSearchEngine() {
  const [name, template, isDefault] = await Promise.all([
    readSetting('引擎名称'), readSetting('搜索地址'), readSetting('设为默认搜索引擎'),
  ])
  const tpl = String(template || '').trim()
  const enabled = isDefault === true || isDefault === 'true'
  if (!enabled || !/^https?:\/\//i.test(tpl)) return null
  return { id: 'custom', label: String(name || '').trim() || $t('自定义搜索引擎'), template: tpl }
}

/** 用模板拼搜索 URL：{keyword} 全替换并 URL 编码，无占位符拼末尾。 */
export function buildSearchUrl(template, keyword) {
  const kw = encodeURIComponent(String(keyword ?? '').trim())
  return template.includes('{keyword}')
    ? template.replaceAll('{keyword}', kw)
    : template + kw
}

/**
 * 解析一次搜索的目标 URL。
 * builtinId 指定内置引擎（菜单里点名 Google/Baidu 等）时优先用该内置引擎；
 * 不指定（默认搜索入口）时：自定义引擎设为默认则用自定义，否则用 Google。
 * 返回 { url, label, custom }。
 */
export async function resolveSearchUrl(keyword, builtinId = null) {
  if (!builtinId) {
    const custom = await customSearchEngine()
    if (custom) return { url: buildSearchUrl(custom.template, keyword), label: custom.label, custom: true }
  }
  const engine = BUILTIN_ENGINES.find(e => e.id === builtinId) || BUILTIN_ENGINES[0]
  return { url: buildSearchUrl(engine.template, keyword), label: engine.label, custom: false }
}

/** 打开搜索（桌面壳走 shell 插件，浏览器 window.open）。返回所用引擎信息。 */
export async function openWebSearch(keyword, builtinId = null) {
  const { url, label, custom } = await resolveSearchUrl(keyword, builtinId)
  try {
    if (!inTauriEnv()) throw new Error('browser')
    const { invoke } = await import('@tauri-apps/api/core')
    await invoke('plugin:shell|open', { path: url })
  } catch {
    window.open(url, '_blank', 'noopener')
  }
  return { url, label, custom }
}
