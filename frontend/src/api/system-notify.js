// 系统通知统一层（Mac/Windows/Linux 原生通知）：
// 各场景（告警/自动化/备份/传输/更新/连接）统一走这里分级判定，
// 应用内 toast 由调用方保留，这里只决定要不要再弹系统通知。
// 判定顺序：总开关 → 分类开关 → 勿扰时段（urgent 可穿透）→
// 仅窗口不在前台（urgent 除外）→ 同类去重窗口。
// 真发走后端 system_notify_send（tauri-plugin-notification，
// 点击回应用定位）；浏览器预览用 Notification API 兜底，
// 权限被拒/不可用如实返回 sent:false，调用方靠 toast 兜底。
import { inTauriEnv, invoke } from './invoke.js'
import { getAppSetting, setAppSetting, settingBool } from './app-settings.js'

export const NOTIFY_CATEGORIES = [
  { key: 'alert', setting: 'general/系统通知/告警', label: '监控告警' },
  { key: 'automation', setting: 'general/系统通知/自动化', label: '自动化结果' },
  { key: 'backup', setting: 'general/系统通知/备份', label: '备份结果' },
  { key: 'transfer', setting: 'general/系统通知/传输', label: '传输完成' },
  { key: 'update', setting: 'general/系统通知/更新', label: '更新可用' },
  { key: 'connection', setting: 'general/系统通知/连接', label: '连接断开' },
]

const parseMin = (v, fallback) => {
  const m = String(v || '').match(/^(\d{1,2}):(\d{2})$/)
  return m ? Math.min(23, +m[1]) * 60 + Math.min(59, +m[2]) : fallback
}
/** 勿扰时段（复用安静时段设置）：跨夜区间同样成立。 */
export function quietActive(now = new Date()) {
  if (!settingBool('general/基本/安静时段')) return false
  const start = parseMin(getAppSetting('general/基本/安静开始'), 23 * 60)
  const end = parseMin(getAppSetting('general/基本/安静结束'), 7 * 60)
  const min = now.getHours() * 60 + now.getMinutes()
  return start <= end ? min >= start && min < end : min >= start || min < end
}

const lastSent = new Map()
export const _resetNotifyDedupe = () => lastSent.clear()

/**
 * 纯判定（可单测）：返回 {send, reason}。
 * opts: {category, level: info|warning|urgent, focused, now}
 */
/** 禁止系统通知是否生效中：开关开且未过截止（0=直到手动打开）。
 *  过期即自动恢复（判定层直接放行，notifySystem 顺手清开关）。 */
export function notifyProhibited(now = new Date()) {
  if (!settingBool('general/系统通知/禁止系统通知')) return false
  const until = Number(getAppSetting('general/系统通知/禁止截止')) || 0
  return until === 0 || now.getTime() < until
}
/** 一键禁止/恢复：duration manual|1h|today，today 到今晚 24 点。 */
export function setNotifyProhibited(on, duration, now = new Date()) {
  const dur = duration || getAppSetting('general/系统通知/禁止时长') || 'manual'
  let until = 0
  if (on && dur === '1h') until = now.getTime() + 3600000
  else if (on && dur === 'today') {
    const end = new Date(now); end.setHours(24, 0, 0, 0)
    until = end.getTime()
  }
  setAppSetting('general/系统通知/禁止时长', dur)
  setAppSetting('general/系统通知/禁止截止', until)
  setAppSetting('general/系统通知/禁止系统通知', !!on)
  return { prohibited: !!on, until }
}

export function notifyDecision({ category = 'automation', level = 'info',
  focused = false, now = new Date(), dedupeKey = '' } = {}) {
  if (notifyProhibited(now))
    return { send: false, reason: 'prohibited' }
  if (!settingBool('general/系统通知/启用系统通知'))
    return { send: false, reason: 'master-off' }
  const cat = NOTIFY_CATEGORIES.find(c => c.key === category)
  if (cat && !settingBool(cat.setting))
    return { send: false, reason: 'category-off' }
  if (quietActive(now) && level !== 'urgent')
    return { send: false, reason: 'quiet' }
  if (focused && level !== 'urgent'
      && settingBool('general/系统通知/仅窗口不在前台时'))
    return { send: false, reason: 'focused' }
  if (dedupeKey) {
    const last = lastSent.get(dedupeKey) || 0
    if (now.getTime() - last < 60000)
      return { send: false, reason: 'deduped' }
  }
  return { send: true, reason: 'ok' }
}

const windowFocused = () => typeof document !== 'undefined'
  && document.visibilityState === 'visible' && document.hasFocus?.()

/**
 * 发系统通知。target 为点击跳转目标（场景意图形状的子集）：
 * {kind:'open-run',taskId,runId} / {kind:'open-schedule',taskId} /
 * {kind:'monitor',sourceId,tab} / {kind:'setting'} / {kind:'home'} /
 * {kind:'transfers'}；可带 inspector:{title,objectName,text}
 * 点击后同时打开 AI 悬浮弹窗（text 只放通知正文同级内容）。
 * 返回 {sent, reason}，不抛错。
 */
export async function notifySystem({ category = 'automation', level = 'info',
  title = '', body = '', target = null, sound, dedupeKey = '' } = {}) {
  // 禁止到期自动恢复：清掉开关，设置页/顶栏状态随之回正
  if (settingBool('general/系统通知/禁止系统通知')
      && !notifyProhibited()) setNotifyProhibited(false)
  const decision = notifyDecision({ category, level,
    focused: windowFocused(), dedupeKey })
  if (!decision.send) return { sent: false, reason: decision.reason }
  const useSound = sound ?? settingBool('general/系统通知/提示音')
  try {
    if (inTauriEnv()) {
      await invoke('system_notify_send',
        { title, body, sound: useSound, target })
    } else if (typeof Notification !== 'undefined'
        && Notification.permission === 'granted') {
      const n = new Notification(title, { body, silent: !useSound })
      n.onclick = () => {
        window.focus()
        dispatchEvent(new CustomEvent('lmdesk:system-notify-click',
          { detail: { target } }))
      }
    } else {
      return { sent: false, reason: 'unavailable' }
    }
  } catch (e) {
    return { sent: false, reason: 'failed', error: String(e?.message || e) }
  }
  if (dedupeKey) lastSent.set(dedupeKey, Date.now())
  return { sent: true, reason: 'ok' }
}

/** 权限结果归一：{permission, openedSettings}。旧形态字符串也收。 */
export function normalizeNotifyPermission(r) {
  if (typeof r === 'string') return { permission: r, openedSettings: false }
  return { permission: r?.permission || 'unknown',
    openedSettings: !!r?.openedSettings }
}

/** 权限状态/申请（设置页用）。Mac 原生读授权状态：未决定弹系统
 *  授权框，已拒绝自动打开系统设置通知页（openedSettings=true）；
 *  其余桌面端插件恒 granted；浏览器走 Notification。 */
export async function systemNotifyPermission(request = false) {
  if (inTauriEnv()) {
    try {
      return normalizeNotifyPermission(
        await invoke('system_notify_permission', { request }))
    } catch { return { permission: 'unknown', openedSettings: false } }
  }
  if (typeof Notification === 'undefined')
    return { permission: 'unsupported', openedSettings: false }
  if (request && Notification.permission === 'default')
    return normalizeNotifyPermission(await Notification.requestPermission())
  return normalizeNotifyPermission(Notification.permission)
}
