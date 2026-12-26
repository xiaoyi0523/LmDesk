<template>
  <div v-if="locked" class="lock-mask">
    <div class="lock-box">
      <v-icon size="40" color="var(--primary)">mdi-lock-outline</v-icon>
      <h3>{{ $t('LmDesk 已锁定') }}</h3>
      <p class="muted">{{ $t('输入锁屏密码解锁') }}</p>
      <input v-model="pwd" type="password" class="lm-input" :class="{invalid:err}" :placeholder="$t('锁屏密码')"
             autocomplete="current-password" @input="err=''" @keyup.enter="unlock" ref="pwdInput">
      <p v-if="err" class="lock-err" role="alert">{{ err }}</p>
      <button class="lm-btn primary lock-btn" :disabled="busy" @click="unlock">{{ busy ? $t('验证中…') : $t('解锁') }}</button>
    </div>
  </div>
</template>
<script setup>
import { ref, onMounted, onUnmounted, nextTick, watch } from 'vue'
import { inTauriEnv, invoke } from '../../api/tauri.js'
import { appSettings, settingBool, loadAppSettings, setAppSetting } from '../../api/app-settings.js'
import { t as $t } from '../../locales/index.js'
import { readSettingsBlob } from '../../utils/storage.js'

// 首帧即锁（审计四-11）：镜像里启动锁开启时初始即锁定，不闪现主界面；
// 后端配置回来后若未设密码/未开启再解除。
function initialLocked(){
  try{
    const blob = readSettingsBlob()
    return !!blob['setting:general/锁屏设置/启动时锁屏']
  }catch{ return false }
}
const locked = ref(initialLocked()), pwd = ref(''), err = ref(''), busy = ref(false), pwdInput = ref(null)
async function syncLockState(){
  if(inTauriEnv()) invoke('lock_state_set',{locked:locked.value}).catch(()=>{})
  // 锁定期间窗口内容保护（截图/任务切换预览不暴露，平台支持时）
  try{
    const { getCurrentWindow } = await import('@tauri-apps/api/window')
    await getCurrentWindow().setContentProtected(locked.value)
  }catch{}
}
let idleTimer = null, idleDeadline = 0, hasPassword = false
/* 后端 lock.json 里的启动/自动锁配置（连接库未解锁也能读）；
   读到后覆盖 appSettings 镜像值，消费以它为准。浏览器模式走镜像设置。 */

async function refreshHasPassword() {
  if (inTauriEnv()) {
    try { hasPassword = !!(await invoke('lock_password_status'))?.has_password } catch { hasPassword = false }
  } else hasPassword = !!localStorage.getItem('lmdesk-lock-hash')
  return hasPassword
}
async function loadBackendConfig() {
  if (!inTauriEnv()) return null
  try {
    const cfg = await invoke('lock_config_get')
    if (!cfg) return null
    hasPassword = !!cfg.has_password
    // 同步到设置中心（不重复写连接库），设置页/镜像与后端一致
    setAppSetting('general/锁屏设置/启动时锁屏', !!cfg.startup, { persist: false })
    setAppSetting('general/锁屏设置/自动锁屏',
      cfg.auto_minutes ? String(cfg.auto_minutes) : 'off', { persist: false })
    return cfg
  } catch { return null }
}
async function lockNow() {
  if (!(await refreshHasPassword())) { locked.value = false; syncLockState(); return false }
  locked.value = true; pwd.value = ''; err.value = ''
  syncLockState()
  nextTick(() => pwdInput.value?.focus())
  return true
}
async function unlock() {
  if (busy.value) return
  if (!pwd.value) { err.value = $t('请输入锁屏密码'); return }
  busy.value = true
  try {
    let ok = false
    if (inTauriEnv()) {
      const r = await invoke('lock_password_verify', { password: pwd.value })
      ok = !!r?.ok
      if (!ok && r?.retry_after_secs > 0) {
        err.value = $t('验证失败次数过多，请 {0} 秒后再试', [r.retry_after_secs])
        return
      }
      if (ok && r?.weak_password)
        setTimeout(()=>alert($t('当前锁屏密码少于 8 位，建议在设置中升级为更强的密码')), 50)
    } else {
      const buf = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(pwd.value))
      const hex = [...new Uint8Array(buf)].map(b => b.toString(16).padStart(2, '0')).join('')
      ok = hex === localStorage.getItem('lmdesk-lock-hash')
    }
    if (ok) { locked.value = false; pwd.value = ''; syncLockState(); scheduleIdle() }
    else err.value = $t('锁屏密码不正确')
  } catch (e) { err.value = $t('验证失败：') + e }
  finally { busy.value = false }
}
function idleMs() {
  const m = Number(appSettings['general/锁屏设置/自动锁屏'])
  return [5,15,30,60].includes(m) ? m * 60000 : 0
}
/* 自动锁用截止时间戳 + 巡检，不只靠单个 setTimeout：
   窗口隐藏到托盘时 WebView 定时器会被节流/暂停，回来时靠 deadline 补锁。
   自动锁屏=关闭（禁用态）时清掉计时，永不触发。 */
function scheduleIdle() {
  clearTimeout(idleTimer); idleTimer = null; idleDeadline = 0
  const ms = idleMs()
  if (!ms || locked.value) return
  idleDeadline = Date.now() + ms
  idleTimer = setTimeout(checkIdle, Math.min(ms, 15000))
}
function checkIdle() {
  if (locked.value || !idleDeadline) return
  if (Date.now() >= idleDeadline) { idleDeadline = 0; lockNow(); return }
  clearTimeout(idleTimer)
  idleTimer = setTimeout(checkIdle, Math.min(idleDeadline - Date.now(), 15000))
}
let lastActivityAt = 0
function onActivity() {
  if (locked.value || !idleMs()) return
  const now = Date.now()
  if (now - lastActivityAt < 1000) return // mousemove 高频，1 秒内只重置一次
  lastActivityAt = now
  scheduleIdle()
}
function onVisible() { if (!document.hidden) checkIdle() }
async function onLockEvent() {
  if (!(await lockNow()))
    dispatchEvent(new CustomEvent('lmdesk:toast',
      { detail: $t('尚未设置锁屏密码，请先在设置中设置后再锁屏') }))
}
watch(() => appSettings['general/锁屏设置/自动锁屏'], scheduleIdle)
onMounted(async () => {
  await loadAppSettings()
  const cfg = await loadBackendConfig()
  addEventListener('lmdesk:lock', onLockEvent)
  for (const ev of ['mousemove', 'mousedown', 'keydown', 'wheel', 'touchstart'])
    addEventListener(ev, onActivity, { passive: true })
  document.addEventListener('visibilitychange', onVisible)
  addEventListener('focus', onVisible)
  // 启动时锁屏：后端配置优先（镜像丢失/未解锁也能生效），无后端配置走镜像设置；
  // 未设密码时 lockNow 返回 false 不锁（设置页会提示先设密码）
  const startup = cfg ? !!cfg.startup : settingBool('general/锁屏设置/启动时锁屏')
  if (startup) await lockNow()
  else if (locked.value) { locked.value = false; syncLockState() }
  scheduleIdle()
})
onUnmounted(() => {
  clearTimeout(idleTimer)
  removeEventListener('lmdesk:lock', onLockEvent)
  for (const ev of ['mousemove', 'mousedown', 'keydown', 'wheel', 'touchstart'])
    removeEventListener(ev, onActivity)
  document.removeEventListener('visibilitychange', onVisible)
  removeEventListener('focus', onVisible)
})
defineExpose({ lockNow })
</script>
<style scoped>
.lock-mask{position:fixed;inset:0;z-index:4000;background:var(--bg);display:flex;align-items:center;justify-content:center}
.lock-box{display:flex;flex-direction:column;align-items:center;gap:10px;width:300px;padding:28px;background:var(--surface);border:1px solid var(--border-soft);border-radius:10px;box-shadow:var(--shadow)}
.lock-box h3{margin:0;font-size:16px}
.lock-box .lm-input{width:100%}
.lock-btn{width:100%}
.lock-err{color:var(--danger);font-size:12px;margin:0}
</style>
