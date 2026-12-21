// App 主题/提示/关闭询问（自 App.vue 拆分，逻辑逐字搬移）
import { ref } from 'vue'
import { inTauriEnv, settingGet, settingSet, appHideToTray, appDestroyWindow, appQuit } from './api/tauri.js'
import { saveCloseBehavior } from './api/close-behavior.js'

export function useAppTheme(){
const dark = ref(localStorage.getItem('hx-theme')==='dark')
// macOS Overlay 标题栏：红绿灯悬浮在顶栏左上角，顶栏需留出左侧空间
const isMac = /Mac|iPhone|iPad/.test(navigator.userAgentData?.platform || navigator.platform || navigator.userAgent)
function applyTheme(){ document.documentElement.dataset.theme = dark.value?'dark':'light' }
function applyThemeSetting(v){
  if(v==='dark'||v==='light') dark.value = v==='dark'
  else if(v==='system') dark.value = matchMedia('(prefers-color-scheme: dark)').matches
  else return
  localStorage.setItem('hx-theme',dark.value?'dark':'light'); applyTheme()
}
function toggleTheme(){
  dark.value=!dark.value; localStorage.setItem('hx-theme',dark.value?'dark':'light'); applyTheme()
  if(inTauriEnv()) settingSet('theme',dark.value?'dark':'light').catch(()=>{})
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
