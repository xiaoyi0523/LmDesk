// App 主题/提示/关闭询问（自 App.vue 拆分，逻辑逐字搬移）
import { ref } from 'vue'
import { inTauriEnv, settingGet, settingSet, appHideToTray, appDestroyWindow, appQuit } from './api/tauri.js'
import { saveCloseBehavior } from './api/close-behavior.js'

export function useAppTheme(){
const dark = ref(localStorage.getItem('hx-theme')==='dark')
// macOS Overlay 标题栏：红绿灯悬浮在顶栏左上角，顶栏需留出左侧空间
const isMac = /Mac|iPhone|iPad/.test(navigator.userAgentData?.platform || navigator.platform || navigator.userAgent)
function applyTheme(){
  document.documentElement.dataset.theme = dark.value?'dark':'light'
  // 终端 xterm 主题不随 CSS 变量变，需显式通知各终端重刷
  try{ dispatchEvent(new CustomEvent('lmdesk:theme',{ detail:{ dark: dark.value }})) }catch{}
}
function applyThemeSetting(v){
  if(v==='dark'||v==='light') dark.value = v==='dark'
  else if(v==='system') dark.value = matchMedia('(prefers-color-scheme: dark)').matches
  else return
  localStorage.setItem('hx-theme',dark.value?'dark':'light'); applyTheme()
}
function commitThemeToggle(){
  dark.value=!dark.value
  localStorage.setItem('hx-theme',dark.value?'dark':'light')
  applyTheme()
  if(inTauriEnv()) settingSet('theme',dark.value?'dark':'light').catch(()=>{})
}
function themeRippleOrigin(e){
  const x = e?.clientX
  const y = e?.clientY
  if(typeof x === 'number' && typeof y === 'number') return { x, y }
  return { x: Math.max(8, window.innerWidth - 48), y: 20 }
}
function themeRippleRadius(x, y){
  return Math.hypot(Math.max(x, window.innerWidth - x), Math.max(y, window.innerHeight - y))
}
function runThemeRippleFallback(x, y, goingDark, onDone){
  const r = themeRippleRadius(x, y)
  const layer = document.createElement('div')
  layer.className = 'theme-ripple-layer'
  let done = false
  const finish = () => {
    if(done) return
    done = true
    layer.removeEventListener('transitionend', finish)
    layer.remove()
  }
  if(goingDark){
    // 暗色从点击处扩散覆盖浅色，结束后切主题
    layer.style.cssText = [
      'position:fixed','inset:0','z-index:100000','pointer-events:none',
      'background:#222427',
      `clip-path:circle(0px at ${x}px ${y}px)`,
      'transition:clip-path .48s cubic-bezier(.4,0,.2,1)',
    ].join(';')
    document.documentElement.appendChild(layer)
    requestAnimationFrame(() => {
      requestAnimationFrame(() => { layer.style.clipPath = `circle(${r}px at ${x}px ${y}px)` })
    })
    const end = () => { finish(); onDone() }
    layer.addEventListener('transitionend', end)
    setTimeout(end, 560)
    return
  }
  // 切回浅色：先切主题，暗色遮罩从左下角收回
  onDone()
  layer.style.cssText = [
    'position:fixed','inset:0','z-index:100000','pointer-events:none',
    'background:#222427',
    `clip-path:circle(${r}px at ${x}px ${y}px)`,
    'transition:clip-path .48s cubic-bezier(.4,0,.2,1)',
  ].join(';')
  document.documentElement.appendChild(layer)
  requestAnimationFrame(() => {
    requestAnimationFrame(() => { layer.style.clipPath = `circle(0px at ${x}px ${y}px)` })
  })
  layer.addEventListener('transitionend', finish)
  setTimeout(finish, 560)
}
function toggleTheme(e){
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches
  const goingDark = !dark.value
  if(reduce){ commitThemeToggle(); return }
  const root = document.documentElement
  // 进暗色：从按钮扩散；回浅色：暗色收回到按钮（左下先空出，最后收入按钮）
  const { x, y } = themeRippleOrigin(e)
  const endR = themeRippleRadius(x, y)
  root.style.setProperty('--theme-ripple-x', x + 'px')
  root.style.setProperty('--theme-ripple-y', y + 'px')
  root.style.setProperty('--theme-ripple-r', endR + 'px')
  root.classList.remove('theme-to-dark', 'theme-to-light')
  root.classList.add(goingDark ? 'theme-to-dark' : 'theme-to-light')
  const clearRipple = () => {
    root.classList.remove('theme-to-dark', 'theme-to-light')
    root.style.removeProperty('--theme-ripple-x')
    root.style.removeProperty('--theme-ripple-y')
    root.style.removeProperty('--theme-ripple-r')
  }
  if(typeof document.startViewTransition === 'function'){
    const vt = document.startViewTransition(() => commitThemeToggle())
    vt.finished.catch(()=>{}).finally(clearRipple)
    return
  }
  runThemeRippleFallback(x, y, goingDark, () => commitThemeToggle())
  setTimeout(clearRipple, 560)
}
applyTheme()
// accent 配色启动恢复：与设置页共用 accent 键（--primary / --primary-soft）。
// 连接库未解锁时读不到，解锁后 doUnlock 再调一次；浏览器读 localStorage 设置包。
function applyAccent(c){
  if(!c || !/^#[0-9a-fA-F]{6}$/.test(String(c).trim())) return
  const color = String(c).trim()
  document.documentElement.style.setProperty('--primary',color)
  document.documentElement.style.setProperty('--primary-soft',color+'1F')
  try{ localStorage.setItem('hx-accent',color) }catch{}
}
applyAccent(localStorage.getItem('hx-accent'))
async function loadAppearanceSettings(){
  if(inTauriEnv()){
    try{ applyThemeSetting(await settingGet('theme')) }catch{}
    try{ applyAccent(await settingGet('accent')) }catch{}
  }else{
    try{
      const blob = JSON.parse(localStorage.getItem('lmdesk-settings')||'{}')
      if(blob.theme) applyThemeSetting(blob.theme)
      if(blob.accent) applyAccent(blob.accent)
    }catch{}
  }
}
const toast = ref(''); let toastTimer=null
function showToast(msg){ toast.value=msg; clearTimeout(toastTimer); toastTimer=setTimeout(()=>toast.value='',2600) }
const confirmBox = ref(null)
// 关闭窗口询问对话框（仅真模式后端 emit 触发，浏览器模拟不会弹出）
const closeAskOpen = ref(false)
const closeAskChoice = ref('tray')
const closeAskTrayOk = ref(true)
const closeAskRemember = ref(false)
async function confirmCloseAsk(){
  const choice = closeAskChoice.value
  closeAskOpen.value = false
  if(closeAskRemember.value) await saveCloseBehavior(choice).catch(()=>{})
  if(choice === 'quit') await appQuit().catch(()=>{})
  else if(choice === 'destroy') await appDestroyWindow().catch(()=>{})
  else await appHideToTray().catch(()=>{})
}
return { dark, isMac, applyThemeSetting, toggleTheme, loadAppearanceSettings, toast, showToast, confirmBox, closeAskOpen, closeAskChoice, closeAskTrayOk, closeAskRemember, confirmCloseAsk }
}
