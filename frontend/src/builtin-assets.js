// 内置默认连接：本地终端。
// 桌面端连接列表恒有一条「本地终端」——真 PTY（local_terminal_* 命令），
// 不依赖连接库解锁、连接库为空时也在；它不是模拟数据，也不是连接库记录：
// 无 raw（健康检测/最近记录/收藏落库等按 raw 判真连接的路径不会误调后端），
// 不可删除/编辑/剪切（菜单禁用 + 动作层拦截），删不掉自然无需恢复。
// 浏览器预览已有模拟本地终端，不再注入，避免重复。
import { t as $t } from './locales/index.js'

export const BUILTIN_LOCAL_TERMINAL_ID = 'builtin:local-terminal'
const FAVORITE_KEY = 'lmdesk-builtin-local-terminal-favorite'

function storedFavorite() {
  try { return localStorage.getItem(FAVORITE_KEY) === '1' } catch { return false }
}

// 单例：收藏等会话内状态不因 groups 重算丢失
const builtinLocalTerminal = {
  id: BUILTIN_LOCAL_TERMINAL_ID,
  builtin: true,
  name: '本地终端',
  type: '本地终端',
  kind: 'local_terminal', // rawOf(asset) 直传后端 Asset 时必填
  host: 'localhost',
  port: 0,
  user: '',
  ping: 0,
  group: '本地',
  favorite: storedFavorite(),
  tags: [],
  extra: {},
}

export function isBuiltinAsset(asset) {
  return !!asset?.builtin || asset?.id === BUILTIN_LOCAL_TERMINAL_ID
}

export function builtinLocalTerminalAsset() {
  // 语言切换后 type/group 跟随当前语言（consoleTypes 同样按 $t 求值）
  builtinLocalTerminal.type = $t('本地终端')
  builtinLocalTerminal.group = $t('本地')
  return builtinLocalTerminal
}

export function persistBuiltinFavorite(asset) {
  if (!isBuiltinAsset(asset)) return
  try { localStorage.setItem(FAVORITE_KEY, asset.favorite ? '1' : '0') } catch { /* 忽略 */ }
}

/**
 * 把内置本地终端注入分组列表：置于「本地」分组首位（无此分组则新建并置顶）。
 * 不修改入参（分组与资产数组浅拷贝），真实连接原样保留。
 */
export function withBuiltinLocalTerminal(groups) {
  const asset = builtinLocalTerminalAsset()
  const list = (groups || []).map(g => ({ ...g, assets: [...(g.assets || [])] }))
  // 防重复注入（groups 多次重算/上游已含内置条目时只留一份）
  for (const g of list) g.assets = g.assets.filter(a => !isBuiltinAsset(a))
  const home = list.find(g => g.name === asset.group)
  if (home) home.assets.unshift(asset)
  else list.unshift({ name: asset.group, assets: [asset] })
  return list
}
