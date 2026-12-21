// 关闭窗口行为四档：quit 彻底退出 / tray 最小化到托盘（后端常驻，默认）/
// destroy 销毁窗口（后端常驻，托盘打开时重建窗口、页面重新加载）/ ask 每次询问。
// 真模式走后端命令 get/set_close_behavior（持久化 ~/.lmdesk/close-behavior，
// 连接库未解锁也能读）；浏览器模拟存 localStorage 并由调用方标注「浏览器模拟」。
import { inTauriEnv, getCloseBehavior, setCloseBehavior } from './tauri.js'
import { t as $t } from '../locales/index.js'

export const CLOSE_BEHAVIOR_OPTIONS = [
  { value: 'quit', get label() { return $t('彻底退出') } },
  { value: 'tray', get label() { return $t('最小化到托盘（后台常驻）') } },
  { value: 'destroy', get label() { return $t('销毁窗口（后端常驻）') } },
  { value: 'ask', get label() { return $t('每次询问') } },
]
export const CLOSE_BEHAVIOR_DEFAULT = 'tray'
const LS_KEY = 'lmdesk-close-behavior'

export function normalizeCloseBehavior(v) {
  return CLOSE_BEHAVIOR_OPTIONS.some(o => o.value === v) ? v : CLOSE_BEHAVIOR_DEFAULT
}

export async function loadCloseBehavior() {
  if (inTauriEnv()) return normalizeCloseBehavior(await getCloseBehavior())
  try { return normalizeCloseBehavior(localStorage.getItem(LS_KEY)) } catch { return CLOSE_BEHAVIOR_DEFAULT }
}

export async function saveCloseBehavior(value) {
  const v = normalizeCloseBehavior(value)
  if (inTauriEnv()) return normalizeCloseBehavior(await setCloseBehavior(v))
  try { localStorage.setItem(LS_KEY, v) } catch {}
  return v
}
