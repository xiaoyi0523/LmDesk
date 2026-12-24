<template>
  <div class="setting-page">
    <div class="setting-main">
      <!-- 左分区导航 -->
      <nav class="setting-nav">
        <button v-if="returnTo" class="nav-item nav-back" @click="goBack">
          <v-icon size="15">mdi-arrow-left</v-icon>{{ $t('返回上一页') }}
        </button>
        <template v-for="g in nav" :key="g.title">
          <div class="nav-group">{{ $t(g.title) }}</div>
          <div class="nav-items">
            <button v-for="item in g.items" :key="item.key" class="nav-item" :class="{on:active===item.key}" @click="active=item.key">
              {{ $t(item.label) }}
            </button>
          </div>
        </template>
      </nav>

      <!-- 右表单区 -->
      <div class="setting-body">
        <!-- 外观 / 基础：应用预览 + 基础配置（参考实现设置页样式） -->
        <template v-if="active==='appearance'">
          <div class="appearance-basic-setting">
            <div class="appearance-preview">
              <AppearancePreview :font="previewFont" />
            </div>
            <div class="appearance-controls">
              <div class="items-wrapper">
                <div class="title">{{ $t('基础') }}</div>
                <div class="appearance-field-grid">
                  <div class="appearance-field">
                    <div class="name">{{ $t('主题模式') }}</div>
                    <div class="value">
                      <label class="pv-select-wrap">
                        <span>{{ themeLabel }}</span>
                        <v-icon size="16">mdi-chevron-down</v-icon>
                        <select class="pv-select" :value="theme" @change="setTheme($event.target.value)">
                          <option v-for="t in themes" :key="t.key" :value="t.key">{{ t.label }}</option>
                        </select>
                      </label>
                    </div>
                  </div>
                  <div class="appearance-field">
                    <div class="name">{{ $t('主题配色') }}</div>
                    <div class="value">
                      <label class="pv-select-wrap">
                        <span>{{ accentLabel }}</span>
                        <v-icon size="16">mdi-chevron-down</v-icon>
                        <select class="pv-select" :value="accent" @change="setAccent($event.target.value)">
                          <option v-for="p in palettes" :key="p.value" :value="p.value">{{ p.label }}</option>
                        </select>
                      </label>
                    </div>
                  </div>
                  <div v-for="row in appearanceRows" :key="row.name" class="appearance-field" :title="row.tip || ''">
                    <div class="name">{{ $t(row.name) }}</div>
                    <div class="value">
                      <label v-if="row.type==='select'" class="pv-select-wrap">
                        <span>{{ optionLabel(row) }}</span>
                        <v-icon size="16">mdi-chevron-down</v-icon>
                        <select class="pv-select" :value="row.value" @change="onRowSelect(row,$event)">
                          <option v-for="o in row.options" :key="optionValue(o)" :value="optionValue(o)">{{ $t(optionText(o)) }}</option>
                        </select>
                      </label>
                      <label v-else-if="row.type==='switch'" class="switch">
                        <input type="checkbox" :checked="row.value" @change="onRowSwitch(row,$event)">
                        <span class="track"></span>
                      </label>
                      <span v-else class="ctl-text">{{ $t(row.value) }}</span>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </template>

        <!-- 外观 / 终端：终端 + 文件列表预览，终端显示 / 文件列表显示（参考实现设置页样式） -->
        <template v-else-if="active==='appearance-terminal'">
          <div class="appearance-basic-setting terminal-appearance-setting">
            <div class="appearance-preview">
              <TerminalFilePreview :settings="terminalPreview" />
            </div>
            <div class="appearance-controls">
              <SettingSections :sections="currentSections" />
            </div>
          </div>
        </template>

        <!-- AI 模型 / MCP：走后端 ai_* 命令，密钥绝不走通用 setting: 明文持久化 -->
        <AiSettings v-else-if="active==='ai-model'" section="model" />
        <AiSettings v-else-if="active==='ai-mcp'" section="mcp" />
        <!-- 关于与更新：自动更新（GitHub Releases）+ 本地崩溃日志 -->
        <UpdateCrashPanel v-else-if="active==='about'" />
        <SettingSections v-else :sections="currentSections" />

        <!-- 快捷键分区附加说明 -->
        <div v-if="active.startsWith('hotkey')" class="hotkey-foot">
          <div class="muted foot-note">{{ $t('点击右侧快捷键标签后按下新组合键即可修改，Esc 取消，Backspace/Delete 清除绑定。不同分组的相同快捷键按当前视图生效；改完即时生效。') }}</div>
          <button class="lm-btn" @click="resetHotkeys">{{ $t('恢复默认快捷键') }}</button>
        </div>
      </div>
    </div>

    <!-- 驱动管理 / CLI 状态结果弹窗 -->
    <div v-if="infoModal" class="info-overlay" @click.self="infoModal=null">
      <div class="info-modal">
        <div class="info-head"><span>{{ infoModal.title }}</span>
          <button class="lm-icon-btn" :title="$t('关闭')" @click="infoModal=null"><v-icon size="16">mdi-close</v-icon></button></div>
        <div v-if="infoModal.loading" class="info-empty">{{ $t('检测中…') }}</div>
        <table v-else class="info-table">
          <thead><tr><th v-for="head in infoModal.head" :key="head">{{ head }}</th></tr></thead>
          <tbody><tr v-for="(r,i) in infoModal.rows" :key="i"><td v-for="(c,j) in r" :key="j" :class="{mono:j>0}">{{ c }}</td></tr></tbody>
        </table>
      </div>
    </div>

    <div class="setting-actions">
      <span class="tips">{{ note || $t('修改设置后如未生效，请重载页面或重启应用') }}</span>
      <button class="lm-btn" @click="resetAll">{{ $t('恢复默认设置') }}</button>
      <button class="lm-btn primary" :disabled="!dirty" @click="apply">{{ $t('应用（⌘+S）') }}</button>
      <span v-if="applied" class="applied"><v-icon size="15">mdi-check</v-icon>{{ $t('已应用') }}</span>
    </div>
  </div>
</template>

<script setup>
defineOptions({ name: 'SettingView' })
import { ref, reactive, computed, h, defineComponent, onMounted, onUnmounted } from 'vue'
import { inTauriEnv, invoke, settingGet, settingSet, appDataDir, clearCache, openDataDir } from '../../api/tauri.js'
import { getSetting, setSetting } from '../../api/tools.js'
import AiSettings from '../shared/AiSettings.vue'
import UpdateCrashPanel from '../shared/UpdateCrashPanel.vue'
import AppearancePreview from '../shared/AppearancePreview.vue'
import TerminalFilePreview from '../shared/TerminalFilePreview.vue'
import { healthState, HEALTH_INTERVAL_KEY, parseInterval, setHealthIntervalMinutes, checkAllHealth } from '../../api/health.js'
import { setAppSetting, loadAppSettings } from '../../api/app-settings.js'
import { t as $t } from '../../locales/index.js'
import { traySetEnabled } from '../../api/monitor.js'
import { notifySystem, systemNotifyPermission, setNotifyProhibited } from '../../api/system-notify.js'
import { createSettingPages } from './setting-pages.js'
import { CLOSE_BEHAVIOR_OPTIONS, loadCloseBehavior, saveCloseBehavior } from '../../api/close-behavior.js'
import { GROUPS, getBindings, loadBindings, setBinding, resetBindings,
  findConflicts, findCrossGroupConflicts, eventToCombo, formatComboKeys,
  onBindingsChange, setHotkeyRecording } from '../../utils/hotkeys.js'
defineProps({ asset:{type:Object,default:null}, preview:Boolean })

const settingDefs = createSettingPages()
const { nav, themes, palettes } = settingDefs
const active = ref((()=>{ try{ const p=localStorage.getItem('lmdesk-setting-page'); localStorage.removeItem('lmdesk-setting-page'); return p||'general' }catch{ return 'general' } })())
// 阶段 2 设置深链：#/setting/<page>/<row> 直达对应项并高亮滚动
const highlightRow = ref('')
function applySettingDeepLink(){
  let page = '', row = ''
  try{
    const parts = location.hash.replace(/^#\/?/, '').split('/')
      .map(x=>{ try{ return decodeURIComponent(x) }catch{ return x } })
    if(parts[0]==='setting'){ page = parts[1]||''; row = parts.slice(2).join('/') }
    if(!page){ page = localStorage.getItem('lmdesk-setting-page')||'' }
    if(!row){ row = localStorage.getItem('lmdesk-setting-row')||'' }
    localStorage.removeItem('lmdesk-setting-page')
    localStorage.removeItem('lmdesk-setting-row')
  }catch{}
  if(page) active.value = page
  highlightRow.value = row || ''
  if(row) setTimeout(()=>{
    document.querySelector('.setting-hl')
      ?.scrollIntoView({ block:'center', behavior:'smooth' })
  }, 120)
}
// 从 AI「添加模型」等入口跳来时带返回地址，左上给返回入口（全功能测试问题 5）
const returnTo = ref((()=>{ try{ return sessionStorage.getItem('lmdesk-setting-return') || '' }catch{ return '' } })())
function goBack(){
  const target = returnTo.value || '#/list'
  try{ sessionStorage.removeItem('lmdesk-setting-return') }catch{}
  location.hash = target
}
const theme = ref('light')
const accent = ref('#3671E8')
const themeLabel = computed(()=> themes.find(t=>t.key===theme.value)?.label || theme.value)
const accentLabel = computed(()=> palettes.find(p=>p.value.toLowerCase()===String(accent.value).toLowerCase())?.label || accent.value)
const dirty = ref(false); const applied = ref(false); const note = ref('')
const infoModal = ref(null)
/* 真数据：Tauri 环境走 setting_get/setting_set（键 setting:<页>/<分区>/<名称>，值 JSON 字符串；
   主题键 theme 与 App 顶栏共用、强调色键 accent）；浏览器降级 localStorage 模拟持久化。 */
const realEnv = inTauriEnv()
function applyThemeValue(v){
  const dark = v==='dark' || (v==='system' && matchMedia('(prefers-color-scheme: dark)').matches)
  document.documentElement.dataset.theme = dark?'dark':'light'
  localStorage.setItem('lm-theme',dark?'dark':'light')
}
function applyAccentValue(c){
  document.documentElement.style.setProperty('--primary',c)
  document.documentElement.style.setProperty('--primary-soft',c+'1F')
  // 同步启动缓存：App 启动（连接库解锁前）先按缓存恢复，解锁后再读 accent 键校准
  try{ localStorage.setItem('lm-accent',c) }catch{}
}
function persistKV(key,value){
  if(realEnv) return settingSet(key,typeof value==='string'?value:JSON.stringify(value)).catch(e=>{ note.value=$t('设置保存失败（连接库未解锁？）：')+e })
  try{
    const blob = JSON.parse(localStorage.getItem('lmdesk-settings')||'{}')
    blob[key]=value; localStorage.setItem('lmdesk-settings',JSON.stringify(blob))
  }catch{}
  return Promise.resolve()
}
function setTheme(v){ theme.value=v; applyThemeValue(v); persistKV('theme',v); dirty.value=true; applied.value=false }
function setAccent(c){ accent.value=c; applyAccentValue(c); persistKV('accent',c); dirty.value=true; applied.value=false }
const optionValue = o => (o && typeof o === 'object' ? o.value : o)
const optionText = o => (o && typeof o === 'object' ? o.label : o)
function optionLabel(row){
  const o = (row.options||[]).find(x=>optionValue(x)===row.value)
  return o ? $t(optionText(o)) : $t(row.value)
}
function onRowSelect(row,e){ row.value=e.target.value; markDirty(row) }
function onRowSwitch(row,e){ row.value=e.target.checked; markDirty(row) }
const persistTimers = {}
let cliApplyTimer=null, backupApplyTimer=null
function applyCliSettings(){
  if(!realEnv) return
  clearTimeout(cliApplyTimer)
  cliApplyTimer=setTimeout(async()=>{
    try{
      const r=await invoke('cli_apply',{enabled:!!findRow('cli','启用 CLI')?.value,
        alias:String(findRow('cli','命令别名')?.value||'lmdesk'),
        claim:!!findRow('cli','允许 CLI 认领连接')?.value,
        logLevel:String(findRow('cli','日志级别')?.value||'info')})
      if(r) note.value=r
    }catch(e){ note.value=$t('CLI 设置生效失败：')+e }
  },500)
}
function applyBackupSettings(){
  if(!realEnv) return
  clearTimeout(backupApplyTimer)
  backupApplyTimer=setTimeout(async()=>{
    try{
      const r=await invoke('backup_schedule_apply',{enabled:!!findRow('storage','自动备份连接')?.value,
        keep:Number(findRow('storage','备份保留份数')?.value)||7,
        dir:String(findRow('storage','备份目录')?.value||'~/Downloads'),
        time:String(findRow('storage','备份时间')?.value||'03:00')})
      if(r) note.value=r
    }catch(e){ note.value=$t('自动备份设置生效失败：')+e }
  },500)
}
let autostartTimer=null
function applyAutostart(){
  if(!realEnv) return
  clearTimeout(autostartTimer)
  autostartTimer=setTimeout(async()=>{
    try{
      const st=await invoke('autostart_set',{enabled:!!findRow('general','开机自启')?.value,
        hidden:!!findRow('general','静默启动到托盘')?.value})
      const row=findRow('general','开机自启'); if(row) row.value=!!st?.enabled
      note.value=st?.enabled ? $t('开机自启已开启') : $t('开机自启已关闭')
    }catch(e){ note.value=$t('开机自启设置失败：')+e }
  },400)
}
function applyTrayMetrics(){
  if(!realEnv) return
  traySetEnabled(!!findRow('general','托盘显示指标')?.value)
    .then(()=>{ note.value=findRow('general','托盘显示指标')?.value ? $t('托盘指标已开启') : $t('托盘指标已关闭') })
    .catch(e=>{ note.value=$t('托盘指标设置失败：')+e })
}
/* 锁屏配置双写：连接库 setting: 键供 UI 回显，~/.lmdesk/lock.json 供
   未解锁/镜像丢失时启动锁与自动锁真生效（LockScreen 以后端为准）。 */
let lockHasPassword = false
let lockConfigTimer = null
function lockAutoMinutes(){
  const n = Number(findRow('general','自动锁屏')?.value)
  return [5,15,30,60].includes(n) ? n : 0
}
function applyLockConfig(){
  const startup = !!findRow('general','启动时锁屏')?.value
  const auto = lockAutoMinutes()
  if((startup || auto > 0) && !lockHasPassword)
    note.value = $t('尚未设置锁屏密码，启动时锁屏/自动锁屏不会生效，请先在下方设置锁屏密码')
  if(!realEnv) return
  clearTimeout(lockConfigTimer)
  lockConfigTimer = setTimeout(async()=>{
    try{ await invoke('lock_config_set',{startup, autoMinutes:auto}) }
    catch(e){ note.value=$t('锁屏配置保存失败：')+e }
  },300)
}
let mailHasPassword = false
function persistRow(row){
  // SMTP 密码绝不走明文 setting: 键，后端加密密钥表存储；留空=不改，
  // 清除走「清除 SMTP 密码」按钮，避免误清
  if(row?.name==='SMTP 密码'){
    clearTimeout(persistTimers.mailpwd)
    if(!row.value) return
    persistTimers.mailpwd=setTimeout(async()=>{
      try{
        if(realEnv) await invoke('mail_notify_password_set',{password:row.value})
        mailHasPassword = true
        row.value = ''
        row.tip = $t('已设置（输入新密码修改，留空不改）')
        note.value = realEnv ? $t('SMTP 密码已加密保存') : $t('SMTP 密码已保存（浏览器模拟，未真正保存）')
      }catch(e){ note.value=$t('SMTP 密码保存失败：')+e }
    },600)
    return
  }
  // 锁屏密码绝不走明文 setting: 键，后端哈希存储；清空输入框=清除密码（确认后禁用锁屏）
  if(row?.name==='锁屏密码'){
    clearTimeout(persistTimers.lockpwd)
    if(!row.value){
      if(!lockHasPassword) return
      persistTimers.lockpwd=setTimeout(async()=>{
        if(row.value) return
        if(!confirm($t('清除锁屏密码？清除后启动时锁屏/自动锁屏将不再验证（配置保留，重新设置密码后恢复）'))) return
        try{
          if(realEnv) await invoke('lock_password_clear')
          else localStorage.removeItem('lmdesk-lock-hash')
          lockHasPassword = false
          note.value=$t('锁屏密码已清除，锁屏已禁用')
        }catch(e){ note.value=$t('清除锁屏密码失败：')+e }
      },1200)
      return
    }
    persistTimers.lockpwd=setTimeout(async()=>{
      try{
        if(realEnv) await invoke('lock_password_set',{password:row.value})
        else { const buf=await crypto.subtle.digest('SHA-256',new TextEncoder().encode(row.value));
          localStorage.setItem('lmdesk-lock-hash',[...new Uint8Array(buf)].map(b=>b.toString(16).padStart(2,'0')).join('')) }
        lockHasPassword = true
        note.value=$t('锁屏密码已设置')
      }catch(e){ note.value=$t('锁屏密码设置失败：')+e }
    },600)
    return
  }
  // 快捷键行不走 setting: 键，统一由 hotkeys 模块存 "hotkeys" 键，避免双份
  if(!row?._key || row.disabled || row.type==='button' || row.type==='text' || row.type==='hotkey') return
  clearTimeout(persistTimers[row._key])
  persistTimers[row._key] = setTimeout(()=>persistKV('setting:'+row._key,row.value), ['input','password','number'].includes(row.type) ? 600 : 0)
}
function markDirty(row){
  dirty.value=true; applied.value=false
  // 同步设置中心即时生效（不重复写库，persistRow 负责落库）；锁屏密码绝不进设置中心/镜像
  if(row?._key && row.name!=='锁屏密码') setAppSetting(row._key,row.value,{persist:false})
  persistRow(row)
  // 需后端配合的设置：CLI 安装/别名/日志、自动备份调度、锁屏配置
  if(row?._key?.startsWith('general/锁屏设置/')) applyLockConfig()
  if(row?._key?.startsWith('cli/')) applyCliSettings()
  if(row?.name==='开机自启' || row?.name==='静默启动到托盘') applyAutostart()
  if(row?.name==='托盘显示指标') applyTrayMetrics()
  if(row?.name==='语言' && realEnv) invoke('tray_set_language',{lang:row.value}).catch(()=>{})
  // 禁止系统通知：开关/时长变更即重算截止时刻（到期自动恢复）
  if(row?._key==='general/系统通知/禁止系统通知')
    setNotifyProhibited(!!row.value, findRow('general','禁止时长')?.value)
  if(row?._key==='general/系统通知/禁止时长'
      && findRow('general','禁止系统通知')?.value)
    setNotifyProhibited(true, row.value)
  if(row?._key?.startsWith('storage/储存仓库/')) applyBackupSettings()
}
function retentionRow(){ return findRow('database','历史保留天数') }
function healthIntervalRow(){ return findRow('general','定时巡检间隔') }
function closeBehaviorRow(){ return findRow('general','关闭窗口行为') }
async function apply(){
  await Promise.all([persistKV('theme',theme.value),persistKV('accent',accent.value),
    setSetting('query_history_retention_days',retentionRow()?.value ?? ''),
    setHealthIntervalMinutes(healthIntervalRow()?.value || 0).catch(()=>{}),
    saveCloseBehavior(closeBehaviorRow()?.value || 'tray').catch(()=>{}),
    ...allRows().map(r=>persistKV('setting:'+r._key,r.value))])
  applyLockConfig() // 锁屏配置同步到 ~/.lmdesk/lock.json（恢复默认时一并关掉启动/自动锁）
  dirty.value=false; applied.value=true
  note.value = realEnv ? $t('已写入连接库设置') : $t('已保存（浏览器模拟，未写入连接库）')
}
async function resetAll(){
  // 恢复默认全链路（审计四-7）：先列变更项确认，再走与手动改设置相同的
  // apply 管线——设置中心、主题、CLI、备份调度、锁屏、巡检、快捷键当场生效。
  const changed = allRows().filter(r=>JSON.stringify(r.value)!==JSON.stringify(r._default))
  const lines = changed.slice(0,30).map(r=>`${$t(r.name)}: ${r.value} → ${r._default}`)
  if(changed.length>30) lines.push($t('…共 {0} 项', [changed.length]))
  if(!confirm($t('恢复默认设置？将变更以下 {0} 项：\n{1}', [changed.length, lines.join('\n')]))) return
  const failures = []
  for(const r of allRows()) r.value = r._default
  if(retentionRow()) retentionRow().value = ''
  if(healthIntervalRow()) healthIntervalRow().value = ''
  if(closeBehaviorRow()) closeBehaviorRow().value = 'tray'
  resetBindings(); refreshHotkeyRows()
  theme.value='light'; accent.value='#3671E8'
  applyThemeValue('light'); applyAccentValue('#3671E8')
  // 设置中心逐项同步（即时生效消费方）
  for(const r of allRows()) if(r._key && r.name!=='锁屏密码') setAppSetting(r._key, r.value, {persist:false})
  dirty.value=true; applied.value=false
  try{ await apply() }catch(e){ failures.push(String(e)) }
  // 后端调度类逐项重建：CLI / 备份 / 锁屏 / 巡检 / 关闭行为 / 自启 / 托盘
  try{ applyCliSettings() }catch(e){ failures.push('CLI: '+e) }
  try{ applyBackupSettings() }catch(e){ failures.push($t('备份')+': '+e) }
  try{ applyLockConfig() }catch(e){ failures.push($t('锁屏')+': '+e) }
  try{ await setHealthIntervalMinutes(0) }catch(e){ failures.push($t('巡检')+': '+e) }
  try{ await saveCloseBehavior('tray') }catch(e){ failures.push($t('关闭行为')+': '+e) }
  try{ applyAutostart() }catch(e){ failures.push($t('开机自启')+': '+e) }
  try{ applyTrayMetrics() }catch(e){ failures.push($t('托盘指标')+': '+e) }
  note.value = failures.length
    ? $t('已恢复默认设置，但有 {0} 项失败：{1}', [failures.length, failures.join('；')])
    : $t('已恢复默认设置')
}

function hotkeyRows(){
  const rows=[]
  for(const g of GROUPS) for(const sec of (pages[g.page]||[])) for(const col of sec.cols) rows.push(...col)
  return rows
}
/* 同步行显示与跨组同键提示（跨组允许，按当前视图生效） */
function refreshHotkeyRows(){
  const b = getBindings()
  const cross = findCrossGroupConflicts(b)
  for(const row of hotkeyRows()){
    row.value = b[row.actionId]||''
    const c = cross[row.actionId]
    row._warn = c ? $t('与「{0}」相同，按当前视图生效', [c.label]) : ''
  }
}
function resetHotkeys(){
  resetBindings(); refreshHotkeyRows()
  for(const row of hotkeyRows()) row._conflict=''
  note.value=$t('已恢复默认快捷键')
}

const appearanceSections = reactive(settingDefs.appearanceSections)
const appearanceRows = computed(()=> (appearanceSections[0]?.cols || []).flat())
const previewFont = computed(()=> appearanceRows.value.find(r=>r.name==='UI 字体')?.value || 'system-ui')
const pages = reactive(settingDefs.pages)
// 「关闭按钮位置」只对 Win/Linux 桌面自定义标题栏有意义（Mac 用原生红绿灯，Web 无窗口按钮）
const showCloseBtnPos = inTauriEnv() && !/Mac|iPhone|iPad/.test(navigator.userAgentData?.platform || navigator.platform || navigator.userAgent)
if(!showCloseBtnPos){
  for(const sec of pages.general||[]) for(const col of sec.cols) for(const row of col)
    if(row.name==='关闭按钮位置') row.hidden = true
}
const currentSections = computed(()=> pages[active.value] || [])

/* 给每行分配持久化键并记默认值（同名行靠页/分区区分） */
function tagRows(page,sections){
  for(const sec of sections) for(const col of sec.cols) for(const row of col){
    if(['hotkey','retention','health-interval','close-behavior','theme-mode','theme-color'].includes(row.type)) continue // 快捷键/历史保留/巡检间隔/关闭行为/外观主题各存专用位置，不打 setting: 键
    if(row.name==='锁屏密码' || row.name==='SMTP 密码') continue // 密码只存后端加密/哈希，绝不打 setting: 键（否则「应用」会明文落库）
    row._key = `${page}/${sec.title}/${row.name}`
    row._default = row.value
  }
}
tagRows('appearance',appearanceSections)
for(const [page,sections] of Object.entries(pages)) tagRows(page,sections)
function allRows(){
  const rows=[]
  const collect=sections=>{ for(const sec of sections) for(const col of sec.cols) for(const row of col)
    if(row._key && !row.disabled && row.type!=='button' && row.type!=='text' && row.type!=='hotkey') rows.push(row) }
  collect(appearanceSections)
  for(const sections of Object.values(pages)) collect(sections)
  return rows
}
async function loadSettings(){
  const rows = allRows()
  // 关闭窗口行为不进连接库：真模式走命令（未解锁也能读），浏览器读 localStorage
  loadCloseBehavior().then(v=>{ if(closeBehaviorRow()) closeBehaviorRow().value = v }).catch(()=>{})
  // 锁屏配置以 ~/.lmdesk/lock.json 为准回显；密码行永不回填明文
  if(realEnv){
    invoke('lock_config_get').then(cfg=>{
      if(!cfg) return
      lockHasPassword = !!cfg.has_password
      const s = findRow('general','启动时锁屏'); if(s) s.value = !!cfg.startup
      const a = findRow('general','自动锁屏')
      if(a) a.value = cfg.auto_minutes ? String(cfg.auto_minutes) : 'off'
      const p = findRow('general','锁屏密码')
      if(p) p.tip = lockHasPassword ? $t('已设置（输入新密码修改，清空输入框可清除）') : $t('设置后启动/自动锁屏时验证')
    }).catch(()=>{})
    // SMTP 密码只问有无，永不回填明文
    invoke('mail_notify_status').then(st=>{
      mailHasPassword = !!st?.has_password
      const p = findRow('general','SMTP 密码')
      if(p && mailHasPassword) p.tip = $t('已设置（输入新密码修改，留空不改）')
    }).catch(()=>{})
  }else{
    lockHasPassword = !!localStorage.getItem('lmdesk-lock-hash')
    // 清理旧版锁屏密码明文镜像残留
    try{ const blob=JSON.parse(localStorage.getItem('lmdesk-settings')||'{}')
      if('setting:general/锁屏设置/锁屏密码' in blob){ delete blob['setting:general/锁屏设置/锁屏密码']
        localStorage.setItem('lmdesk-settings',JSON.stringify(blob)) } }catch{}
  }
  if(realEnv){
    try{
      const [t,a,...vals] = await Promise.all([settingGet('theme'),settingGet('accent'),
        ...rows.map(r=>settingGet('setting:'+r._key))])
      if(t){ theme.value=t; applyThemeValue(t) }
      if(a){ accent.value=a; applyAccentValue(a) }
      rows.forEach((r,i)=>{
        const v = vals[i]
        if(v===null||v===undefined) return
        try{ r.value = JSON.parse(v) }catch{ r.value = v }
      })
      note.value=$t('设置已从连接库加载')
      const rv = await getSetting('query_history_retention_days').catch(()=>null)
      if(retentionRow()) retentionRow().value = rv == null ? '' : String(rv)
      await loadHealthIntervalRow()
    }catch(e){ note.value=$t('设置加载失败（连接库未解锁时保留默认值）：')+e }
  }else{
    try{
      const blob = JSON.parse(localStorage.getItem('lmdesk-settings')||'{}')
      if(blob.theme){ theme.value=blob.theme; applyThemeValue(blob.theme) }
      if(blob.accent){ accent.value=blob.accent; applyAccentValue(blob.accent) }
      for(const r of rows) if(('setting:'+r._key) in blob) r.value = blob['setting:'+r._key]
      const rv = await getSetting('query_history_retention_days').catch(()=>null)
      if(retentionRow()) retentionRow().value = rv == null ? '' : String(rv)
      await loadHealthIntervalRow()
    }catch{}
  }
}
/* 巡检间隔存专用键 health_check_interval_minutes（数字字符串，0/空=关），与 App 定时巡检共用 health 模块状态 */
async function loadHealthIntervalRow(){
  const row = healthIntervalRow(); if(!row) return
  const v = await getSetting(HEALTH_INTERVAL_KEY).catch(()=>null)
  const minutes = v == null ? healthState.intervalMinutes : parseInterval(v)
  row.value = minutes > 0 ? String(minutes) : ''
  // 巡检状态说明（审计四-17）：未解锁暂停原因/下次巡检时间如实展示
  const patrol = healthState.patrol
  if (v == null && realEnv) row.tip = $t('连接库未解锁，巡检已暂停；解锁后立即首检。间隔单位分钟，0 或空为关闭')
  else if (patrol?.state === 'paused') row.tip = patrol.reason || $t('巡检已暂停')
  else if (patrol?.next_at) row.tip = $t('后端巡检，隐藏到托盘也继续；下次巡检 {0}', [new Date(patrol.next_at * 1000).toLocaleTimeString()])
  else row.tip = $t('后端巡检，隐藏到托盘也继续；解锁后立即首检，不等一个间隔')
}
function findRow(page,name){
  for(const sec of (pages[page]||[])) for(const col of sec.cols) for(const row of col)
    if(row.name===name) return row
  return null
}
/* 外观 / 终端预览：终端与远程文件预览随设置实时变化 */
const terminalPreview = computed(()=>{
  const value = name => findRow('appearance-terminal',name)?.value
  return {
    font: value('终端字体') || 'monospace',
    fontSize: value('终端字号') || '13px',
    lineHeight: Number(value('终端行高')) || 1,
    spacing: Number(value('终端间距')) || 0,
    striped: value('条纹背景') !== false,
    highlight: value('终端高亮增强') !== false,
    columns: value('远程文件显示列') || 'name,size',
    showHidden: value('显示隐藏文件') !== false,
  }
})
function formatBytes(n){
  if(!n) return '0 B'
  const units=['B','KB','MB','GB']; let i=0, v=n
  while(v>=1024 && i<units.length-1){ v/=1024; i++ }
  return (i===0? v : v.toFixed(1))+' '+units[i]
}
async function loadDataDir(){
  if(!realEnv) return
  const row = findRow('storage','本地数据目录')
  try{ const dir = await appDataDir(); if(row && dir) row.value = dir }
  catch(e){ if(row) row.value=$t('获取失败'); note.value=$t('数据目录获取失败：')+e }
  // 旧目录迁移提示（审计四-1）：确认复制到标准目录，拒绝则继续用旧目录
  try{
    const st = await invoke('data_dir_status')
    if(st?.needs_migration){
      if(confirm($t('检测到旧数据目录 {0}，是否迁移到平台标准目录 {1}？迁移复制数据并校验，旧目录保留备份，重启后生效', [st.legacy, st.standard]))){
        note.value = await invoke('data_dir_migrate',{target:''})
      }else{
        await invoke('data_dir_decline_migration')
        note.value = $t('已保留旧数据目录，不再提示迁移')
      }
    }
  }catch{}
  try{
    const bs = await invoke('backup_status')
    if(bs && findRow('storage','自动备份连接'))
      findRow('storage','自动备份连接').tip = bs.enabled
        ? $t('每天 {0} 备份；上次 {1} {2}；下次 {3}', [bs.time, bs.last_kind||'', bs.last_run_at||$t('尚未备份'), bs.next_run||''])
        : $t('每天到设定时刻自动备份，错过将在下次启动补做')
  }catch{}
  try{
    const as = await invoke('autostart_status')
    const row = findRow('general','开机自启'); if(row) row.value = !!as?.enabled
    const hrow = findRow('general','静默启动到托盘'); if(hrow) hrow.value = !!as?.hidden
  }catch{}
}
async function loadStorageStats(){
  if(!realEnv) return
  try{
    const st = await invoke('storage_stats')
    const sizeRow = findRow('storage','占用空间'); if(sizeRow) sizeRow.value = formatBytes(st?.data_dir_bytes||0)
    const cacheRow = findRow('storage','缓存大小'); if(cacheRow) cacheRow.value = formatBytes(st?.cache_bytes||0)
  }catch(e){ note.value=$t('占用空间统计失败：')+e }
}
let offBindingsChange = null
onMounted(()=>{
  applySettingDeepLink()
  addEventListener('hashchange', applySettingDeepLink)
  loadSettings().then(()=>loadAppSettings()); loadDataDir(); loadStorageStats()
  refreshHotkeyRows()
  loadBindings().then(refreshHotkeyRows)
  offBindingsChange = onBindingsChange(refreshHotkeyRows)
})
onUnmounted(()=>{ offBindingsChange?.(); setHotkeyRecording(false); removeEventListener('hashchange', applySettingDeepLink) })

/* 分区渲染子组件（本文件内） */
const SettingSections = defineComponent({
  props:{ sections:{type:Array,default:()=>[]} },
  setup(props){
    const capturing = ref(null)
    function stopCapture(row){
      capturing.value=null; setHotkeyRecording(false)
      if(row) row._conflict=''
    }
    function onHotkeyKey(e,row){
      e.preventDefault(); e.stopPropagation()
      if (e.key==='Escape'){ stopCapture(row); return }
      if (['Meta','Control','Alt','Shift'].includes(e.key)) return
      // 裸 Backspace/Delete 清除绑定；带修饰键的（如 Mod+Backspace）正常录制
      if ((e.key==='Backspace'||e.key==='Delete') && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey){
        setBinding(row.actionId,''); stopCapture(row); refreshHotkeyRows()
        note.value=$t('已清除「{0}」的绑定', [row.name])
        return
      }
      const combo = eventToCombo(e)
      if(!combo) return
      // 同组冲突：红色提示且不保存本次录制，保持录制状态可换一个组合
      const candidate = { ...getBindings(), [row.actionId]:combo }
      const conflict = findConflicts(candidate)[row.actionId]
      if(conflict){ row._conflict = conflict; return }
      setBinding(row.actionId,combo); stopCapture(row); refreshHotkeyRows()
      note.value=$t('「{0}」已改为 {1}，即时生效', [row.name, formatComboKeys(combo).join(' ')])
    }
    /* 下拉框统一做成参考实现 SimpleSelect 的样式：当前值文字 + 下拉箭头，原生 select 透明覆盖 */
    function lmSelect(options, value, disabled, onChange){
      const current = options.find(o=>o.value===value)
      return h('label',{class:['lm-select',{disabled}]},[
        h('span',{class:'lm-select-label'}, current ? current.label : value),
        h('span',{class:['mdi','mdi-chevron-down','lm-select-chevron'],'aria-hidden':'true'}),
        h('select',{class:'lm-select-native',value,disabled,
          onChange:e=>onChange(e.target.value)},
          options.map(o=>h('option',{value:o.value},o.label))),
      ])
    }
    function control(row){
      if (row.type==='switch' || row.type==='switch-label')
        return h('span',{class:'ctl-wrap'},[
          row.label?h('span',{class:'ctl-label'},row.label):null,
          h('label',{class:['switch',{disabled:row.disabled}]},[
            h('input',{type:'checkbox',checked:row.value,disabled:row.disabled,
              onChange:e=>{row.value=e.target.checked;markDirty(row)}}),
            h('span',{class:'track'}),
          ]),
        ])
      if (row.type==='theme-mode')
        return lmSelect(themes.map(t=>({value:t.key,label:t.label})), theme.value, false, v=>setTheme(v))
      if (row.type==='theme-color')
        return lmSelect(palettes.map(p=>({value:p.value,label:p.label})), accent.value, false, v=>setAccent(v))
      if (row.type==='number')
        return h('input',{class:['ctl-input','number-input',{wide:row.wide}],type:'number',
          min:row.min,max:row.max,step:row.step,value:row.value,disabled:row.disabled,
          onInput:e=>{row.value=e.target.value;markDirty(row)}})
      if (row.type==='retention'){
        const setVal = v=>{ row.value=v; dirty.value=true; applied.value=false
          setSetting('query_history_retention_days',v).catch(e=>{ note.value=$t('保留设置保存失败：')+e }) }
        const presets = ['7','30','90','180','365']
        return h('div',{class:'setting-seg-stack'},[
          h('div',{class:'lm-seg'},[
            ...presets.map(d=>h('button',{type:'button',class:{on:row.value===d},onClick:()=>setVal(d)},d+$t(' 天'))),
            h('button',{type:'button',class:{on:row.value===''||row.value==='0'},onClick:()=>setVal('')},$t('永久')),
          ]),
          h('div',{class:'setting-seg-custom'},[
            h('span',{class:'muted'},$t('自定义')),
            h('input',{class:'ctl-input',type:'number',min:'1',
              value:presets.includes(row.value)?'':row.value,placeholder:$t('天数'),
              onInput:e=>{ if(e.target.value) setVal(String(e.target.value)) }}),
          ]),
        ])
      }
      if (row.type==='close-behavior'){
        const setVal = v=>{
          const prev = row.value
          row.value=v; dirty.value=true; applied.value=false
          // 真模式写 ~/.lmdesk/close-behavior（未解锁也行）；浏览器存 localStorage 并标注模拟
          saveCloseBehavior(v).then(saved=>{
            row.value = saved
            const label = CLOSE_BEHAVIOR_OPTIONS.find(o=>o.value===saved)?.label || saved
            note.value = realEnv
              ? (saved==='tray' ? $t('关闭窗口时最小化到托盘，隧道 / MCP / 健康巡检继续后台运行')
                : saved==='destroy' ? $t('关闭窗口时销毁窗口释放内存，隧道 / MCP / 健康巡检继续后台运行，从托盘打开时页面重新加载、后端连接不中断')
                : saved==='quit' ? $t('关闭窗口时彻底退出') : $t('关闭窗口时每次询问'))
              : $t('关闭窗口行为已保存为「{0}」（浏览器模拟，未写入桌面版设置）', [label])
          }).catch(e=>{ row.value = prev; note.value=$t('关闭窗口行为保存失败：')+e })
        }
        return lmSelect(CLOSE_BEHAVIOR_OPTIONS, row.value, false, v=>setVal(v))
      }
      if (row.type==='health-interval'){
        const setVal = v=>{
          row.value=v; dirty.value=true; applied.value=false
          // 改完即时生效：持久化专用键并重排 App 的定时巡检（浏览器只存模拟值、不真巡检）
          setHealthIntervalMinutes(v || 0).then(()=>{
            note.value = !realEnv ? $t('巡检间隔已保存（浏览器模拟，不真巡检）')
              : v ? $t('定时巡检已开启：后端每 {0} 分钟检测全部连接（隐藏到托盘也继续）', [v]) : $t('定时巡检已关闭')
          }).catch(e=>{
            row.value = healthState.intervalMinutes > 0 ? String(healthState.intervalMinutes) : ''
            note.value=$t('巡检间隔保存失败（连接库未解锁？）：')+e
          })
        }
        const presets = ['1','5','10','30']
        return h('div',{class:'setting-seg-stack'},[
          h('div',{class:'lm-seg'},[
            h('button',{type:'button',class:{on:row.value===''||row.value==='0'},onClick:()=>setVal('')},$t('关闭')),
            ...presets.map(m=>h('button',{type:'button',class:{on:row.value===m},onClick:()=>setVal(m)},m+$t(' 分钟'))),
          ]),
          h('div',{class:'setting-seg-custom'},[
            h('span',{class:'muted'},$t('自定义')),
            h('input',{class:'ctl-input',type:'number',min:'1',max:'10080',
              value:presets.includes(row.value)?'':row.value,placeholder:$t('分钟'),
              onChange:e=>{
                const v = parseInterval(e.target.value)
                if(!v){ e.target.value = presets.includes(row.value)?'':row.value
                  note.value=$t('自定义间隔请输入 1–10080 之间的分钟数'); return }
                setVal(String(v))
              }}),
          ]),
        ])
      }
      if (row.type==='select')
        return lmSelect(row.options.map(o=>({value:optionValue(o),label:$t(optionText(o))})), row.value, row.disabled,
          v=>{row.value=v;markDirty(row)})
      if (row.type==='password')
        return h('span',{class:'ctl-pwd'},[
          h('button',{type:'button',class:'ctl-eye',disabled:row.disabled,
            title:row._showPwd?$t('隐藏密码'):$t('显示密码'),
            onClick:()=>{ row._showPwd=!row._showPwd }},
            h('span',{class:['mdi',row._showPwd?'mdi-eye-off':'mdi-eye'],'aria-hidden':'true'})),
          h('input',{class:'ctl-input',type:row._showPwd?'text':'password',value:row.value,disabled:row.disabled,
            placeholder:'••••••••',
            onInput:e=>{row.value=e.target.value;markDirty(row)}}),
        ])
      if (row.type==='input')
        return h('input',{class:'ctl-input',type:'text',value:row.value,disabled:row.disabled,
          onInput:e=>{row.value=e.target.value;markDirty(row)}})
      if (row.type==='button')
        return h('button',{class:'lm-btn',onClick:async()=>{
          if(row.action){ dispatchEvent(new CustomEvent('lmdesk:open-dialog',{detail:row.action})); note.value=$t('已打开')+row.name+$t('弹窗'); return }
          if(row.cmd==='healthCheckAll'){
            if(healthState.checkingAll){ note.value=$t('正在检测全部连接…'); return }
            note.value=$t('正在检测全部连接…')
            try{
              const s = await checkAllHealth()
              note.value = s ? $t('检测完成：在线 {0} · 离线 {1}{2}', [s.online, s.offline, realEnv?'':$t('（浏览器模拟）')]) : $t('正在检测全部连接…')
            }catch(e){ note.value=$t('检测全部失败：')+e }
            return
          }
          if(row.cmd==='clearCache'){
            if(!realEnv){ note.value=$t('清理缓存（浏览器模拟，未真正清理）'); return }
            try{
              const freed = await clearCache()
              const sizeRow = findRow('storage','缓存大小'); if(sizeRow) sizeRow.value='0 B'
              note.value=$t('缓存已清理，释放 {0}（{1} 字节）', [formatBytes(freed||0), freed||0]); loadStorageStats()
            }catch(e){ note.value=$t('清理缓存失败：')+e }
            return
          }
          if(row.cmd==='openDataDir'){
            if(!realEnv){ note.value=$t('打开数据目录（浏览器模拟，未真正打开）'); return }
            try{ await openDataDir(); note.value=$t('已在文件管理器打开数据目录') }
            catch(e){ note.value=$t('打开数据目录失败：')+e }
            return
          }
          if(row.cmd==='driverList'){
            if(!realEnv){ note.value=$t('驱动管理（浏览器模拟，桌面版显示内置驱动列表）'); return }
            infoModal.value={title:$t('驱动管理'),head:[$t('驱动'),'kind',$t('版本')],rows:[],loading:true}
            try{
              const list = await invoke('driver_list') || []
              infoModal.value={title:$t('驱动管理（')+list.length+$t(' 个内置驱动）'),head:[$t('驱动'),'kind',$t('版本')],
                rows:list.map(d=>[d.name,d.kind,d.version])}
            }catch(e){ infoModal.value=null; note.value=$t('驱动列表获取失败：')+e }
            return
          }
          if(row.cmd==='cliStatus'){
            if(!realEnv){ note.value=$t('CLI 状态（浏览器模拟，桌面版检测本机 CLI）'); return }
            infoModal.value={title:$t('CLI 状态'),head:[$t('工具'),$t('状态'),$t('版本 / 路径')],rows:[],loading:true}
            try{
              const list = await invoke('cli_status') || []
              infoModal.value={title:$t('CLI 状态'),head:[$t('工具'),$t('状态'),$t('版本 / 路径')],
                rows:list.map(c=>[c.name, c.available?$t('可用'):$t('未找到'),
                  c.available ? [c.version,c.path].filter(Boolean).join('  ·  ') : (c.error||'')])}
            }catch(e){ infoModal.value=null; note.value=$t('CLI 状态检测失败：')+e }
            return
          }
          if(row.cmd==='historyCleanup'){
            if(!realEnv){ note.value=$t('清理过期历史（浏览器模拟，未真正清理）'); return }
            try{
              const n = await invoke('history_cleanup')
              note.value = $t('过期查询历史已清理') + (typeof n==='number' ? $t('，删除 {0} 条', [n]) : '')
            }catch(e){ note.value=$t('清理失败：')+e }
            return
          }
          if(row.cmd==='backupNow'){
            if(!realEnv){ note.value=$t('立即备份（浏览器模拟，未真正备份）'); return }
            const dir = findRow('storage','备份目录')?.value || ''
            try{ const path = await invoke('backup_now',{dir}); note.value=$t('备份完成：')+path; loadStorageStats() }
            catch(e){ note.value=$t('备份失败：')+e }
            return
          }
          if(row.cmd==='systemNotifyTest'){
            const perm = await systemNotifyPermission(true)
            if(perm==='denied'){ note.value=$t('系统通知权限被拒绝，请到系统设置里打开 LmDesk 的通知权限'); return }
            const r = await notifySystem({ category:'automation', level:'urgent',
              title:$t('LmDesk 系统通知测试'),
              body:$t('看到这条说明系统通知已通，点击可回到 LmDesk'),
              target:{ kind:'setting' } })
            note.value = r.sent ? $t('测试通知已发送，没看到请检查系统设置里的 LmDesk 通知开关')
              : $t('测试通知未发送：')+r.reason
            return
          }
          if(row.cmd==='mailTest'){
            if(!realEnv){ note.value=$t('测试邮件（浏览器模拟，未真正发送）'); return }
            // 先等设置落库再测，避免测到旧配置
            await Promise.all(allRows().filter(r=>r._key?.startsWith('general/邮件通知/'))
              .map(r=>persistKV('setting:'+r._key,r.value)))
            try{ note.value = await invoke('mail_notify_test',{to:null}) }
            catch(e){ note.value=$t('测试邮件发送失败：')+e }
            return
          }
          if(row.cmd==='mailPasswordClear'){
            if(!confirm($t('清除已保存的 SMTP 密码？清除后邮件通知将无法登录发送'))) return
            try{
              if(realEnv) await invoke('mail_notify_password_clear')
              mailHasPassword = false
              const p = findRow('general','SMTP 密码')
              if(p){ p.value=''; p.tip=$t('加密保存，不回显') }
              note.value=$t('SMTP 密码已清除')
            }catch(e){ note.value=$t('清除 SMTP 密码失败：')+e }
            return
          }
          if(row.cmd==='testSearch'){
            const tpl = (findRow('ai-search','搜索地址')?.value||'').trim()
            if(!/^https?:\/\//i.test(tpl)){ note.value=$t('搜索地址需以 http:// 或 https:// 开头'); return }
            const url = tpl.includes('{keyword}')
              ? tpl.replaceAll('{keyword}',encodeURIComponent('LmDesk'))
              : tpl + encodeURIComponent('LmDesk')
            try{
              if(realEnv) await invoke('plugin:shell|open',{path:url})
              else window.open(url,'_blank','noopener')
              note.value=$t('已打开测试搜索：')+url
            }catch(e){ note.value=$t('打开搜索地址失败：')+e }
            return
          }
        }},$t(row.btn))
      if (row.type==='hotkey')
        return h('span',{class:'hotkey-wrap'},[
          row._conflict
            ? h('span',{class:'hotkey-conflict'},$t('与「{0}」冲突', [row._conflict]))
            : (row._warn ? h('span',{class:'hotkey-warn'},row._warn) : null),
          h('button',{class:['hotkey-btn',{capturing:capturing.value===row,conflict:!!row._conflict}],
            onClick:()=>{ capturing.value=row; row._conflict=''; setHotkeyRecording(true) },
            onKeydown:e=>capturing.value===row&&onHotkeyKey(e,row),
            onBlur:()=>{ if(capturing.value===row) stopCapture(row) }},
            capturing.value===row
              ? (row._conflict?$t('换一个组合键…'):$t('请按下组合键…'))
              : formatComboKeys(row.value).map(k=>h('kbd',{class:'key'},k))),
        ])
      return h('span',{class:'ctl-text'},$t(row.value))
    }
    return ()=> h('div', props.sections.map(sec=>
      h('div',{class:'items-wrapper',key:sec.title},[
        h('div',{class:'sec-title'},[
          sec.icon ? h('span',{class:['mdi',sec.icon],'aria-hidden':'true'}) : null,
          $t(sec.title),
        ]),
        h('div',{class:'item-group'}, sec.cols.map((col,ci)=>
          h('div',{class:'item-col',key:ci}, col.filter(row=>!row.hidden).map(row=>{
            const stacked = row.type==='health-interval' || row.type==='retention' || row.layout==='stack'
            return h('div',{class:['item',{stack:stacked,
              'setting-hl': highlightRow.value
                && (row._key === highlightRow.value
                  || row.name === highlightRow.value
                  || row._key?.endsWith('/' + highlightRow.value))}],
              key:row.name,'data-setting-key':row._key || row.name}, stacked
              ? [
                  h('div',{class:'item-head'},[
                    h('span',{class:['name',{disabled:row.disabled}]},$t(row.name)),
                    row.tip?h('span',{class:'setting-tip'},$t(row.tip)):null,
                  ]),
                  h('div',{class:'item-body'}, control(row)),
                ]
              : [
                  h('span',{class:['name',{disabled:row.disabled}]},$t(row.name)),
                  h('span',{class:'value'},[
                    row.tip?h('span',{class:'setting-tip'},$t(row.tip)):null,
                    control(row),
                  ]),
                ])
          })))),
      ])))
  }
})
</script>

<style scoped>
.setting-page{display:flex;flex-direction:column;height:100%;min-height:560px;background:var(--bg);border-radius:8px;overflow:hidden;--switch-track-off:rgba(49,49,49,.6)}
:global(html[data-theme="dark"] .setting-page){--switch-track-off:rgba(255,255,255,.32)}
.setting-main{flex:1;min-height:0;display:flex}
:deep(.setting-hl){outline:2px solid var(--primary,#3671e8);outline-offset:2px;border-radius:6px;background:var(--hover,rgba(54,113,232,.08))}
.setting-nav{width:218px;flex:none;padding:14px 10px;overflow:auto}
.nav-group{font-size:13px;color:var(--muted);padding:12px 12px 5px}
.nav-group:first-child{padding-top:2px}
.nav-items{display:flex;flex-direction:column;gap:4px}
.nav-item{display:block;width:100%;text-align:left;padding:6px 12px 6px 30px;border-radius:6px;font-size:13px;color:var(--text)}
.nav-item:hover{background:var(--hover)}
.nav-item.on{background:var(--active);font-weight:600}
.nav-back{display:flex;align-items:center;gap:6px;padding-left:12px;margin-bottom:8px;color:var(--primary);font-weight:600}
.setting-body{flex:1;min-width:0;overflow:auto;background:var(--surface);border-radius:8px;margin:6px 6px 0 0;padding:10px 18px 18px}
:deep(.sec-title){display:flex;align-items:center;gap:4px;font-size:12px;line-height:30px;color:var(--text)}
:deep(.sec-title .mdi){font-size:14px}
:deep(.items-wrapper){padding-bottom:6px}
:deep(.item-group){display:flex;align-items:flex-start}
:deep(.item-col){flex:1;border-radius:6px;overflow:hidden;border:1px solid var(--border-soft);margin-right:20px;background:var(--surface-2)}
:deep(.item-col):last-child{margin-right:0}
:deep(.item){display:flex;justify-content:space-between;align-items:center;min-height:40px;padding:4px 10px;border-bottom:1px solid var(--border-soft);font-size:12.5px}
:deep(.item:last-child){border-bottom:none}
:deep(.item .name){flex:none;margin-right:10px;font-weight:500;white-space:nowrap}
:deep(.item .name).disabled{color:var(--muted)}
:deep(.item .value){flex:1;min-width:0;display:flex;align-items:center;justify-content:flex-end;gap:8px}
:deep(.setting-tip){color:var(--text);opacity:.7;font-size:11.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;text-align:right}
/* 上下布局：标题+说明在上，控件在下（巡检间隔等宽控件） */
:deep(.item.stack){flex-direction:column;align-items:stretch;gap:8px;padding:10px}
:deep(.item.stack .item-head){display:flex;flex-direction:column;align-items:flex-start;gap:2px;min-width:0}
:deep(.item.stack .item-head .name){margin-right:0}
:deep(.item.stack .item-head .setting-tip){text-align:left;white-space:normal;opacity:.65;line-height:1.4}
:deep(.item.stack .item-body){display:flex;flex-wrap:wrap;align-items:center;gap:8px;min-width:0}
:deep(.setting-seg-stack){display:flex;flex-direction:column;align-items:flex-start;gap:8px;width:100%}
:deep(.setting-seg-stack .lm-seg){display:inline-flex;align-items:stretch;flex-wrap:nowrap;height:28px;gap:0;border:1px solid var(--border-soft);border-radius:6px;overflow:hidden;background:var(--surface)}
:deep(.setting-seg-stack .lm-seg button){display:inline-flex;align-items:center;justify-content:center;height:100%;padding:0 10px;line-height:1;font-size:12px;border:none;border-right:1px solid var(--border-soft);background:transparent;color:var(--text-2);cursor:pointer;box-sizing:border-box}
:deep(.setting-seg-stack .lm-seg button:last-child){border-right:none}
:deep(.setting-seg-stack .lm-seg button:hover){background:var(--hover)}
:deep(.setting-seg-stack .lm-seg button.on){background:var(--primary);color:#fff}
:deep(.setting-seg-custom){display:inline-flex;align-items:center;gap:8px}
:deep(.setting-seg-custom .ctl-input){width:84px}
:deep(.setting-seg-custom .muted){font-size:12px;color:var(--muted)}
:deep(.ctl-wrap){display:inline-flex;align-items:center;gap:8px}
:deep(.ctl-label){font-size:12px}
:deep(.switch){position:relative;display:inline-block;width:40px;height:24px;flex:none;cursor:pointer}
:deep(.switch) input{opacity:0;width:0;height:0;position:absolute}
:deep(.switch) .track{position:absolute;left:2px;top:5px;width:36px;height:14px;border-radius:7px;background:var(--switch-track-off);transition:.18s}
:deep(.switch) .track::after{content:"";position:absolute;left:-2px;top:-3px;width:20px;height:20px;border-radius:50%;background:#fff;box-shadow:0 2px 4px -1px rgba(0,0,0,.2),0 4px 5px 0 rgba(0,0,0,.14),0 1px 10px 0 rgba(0,0,0,.12);transition:.18s}
:deep(.switch) input:checked + .track{background:color-mix(in srgb, var(--primary) 60%, transparent)}
:deep(.switch) input:checked + .track::after{transform:translateX(16px);background:var(--primary)}
:deep(.switch).disabled{opacity:.38;cursor:not-allowed}
:deep(.lm-select){position:relative;display:inline-flex;align-items:center;gap:2px;min-width:0;max-width:240px;cursor:pointer;line-height:inherit}
:deep(.lm-select-label){overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
:deep(.lm-select-chevron){flex:none;font-size:16px;color:var(--text);opacity:.9}
:deep(.lm-select-native){position:absolute;inset:0;width:100%;height:100%;opacity:0;cursor:pointer;border:none;background:transparent;font-size:12.5px}
:deep(.lm-select.disabled){opacity:.5;cursor:not-allowed}
:deep(.lm-select.disabled .lm-select-native){cursor:not-allowed}
:deep(.ctl-input){border:1px solid var(--border-soft);background:var(--surface);border-radius:4px;height:29px;width:min(320px,100%);padding:0 8px;font-size:12.5px;outline:none}
:deep(.ctl-input):focus{border-color:var(--primary)}
:deep(.ctl-input):disabled{opacity:.5}
:deep(.number-input){width:64px;text-align:right;padding:0 10px 0 6px;background:var(--surface-2);appearance:textfield;-moz-appearance:textfield}
:deep(.number-input.wide){width:92px}
:deep(.number-input::-webkit-outer-spin-button),
:deep(.number-input::-webkit-inner-spin-button){-webkit-appearance:none;margin:0}
:deep(.ctl-pwd){display:inline-flex;align-items:center;gap:6px;min-width:0;max-width:100%}
:deep(.ctl-pwd .ctl-input){width:200px;max-width:100%}
:deep(.ctl-eye){display:inline-flex;align-items:center;justify-content:center;width:26px;height:26px;border-radius:6px;color:var(--muted);flex:none}
:deep(.ctl-eye:hover:not(:disabled)){background:var(--hover);color:var(--text)}
:deep(.ctl-eye:disabled){opacity:.38;cursor:not-allowed}
:deep(.ctl-eye .mdi){font-size:18px}
:deep(.ctl-text){font-size:12.5px}
:deep(.hotkey-btn){display:inline-flex;gap:4px;align-items:center;padding:3px 6px;border-radius:6px}
:deep(.hotkey-btn):hover{background:var(--hover)}
:deep(.hotkey-btn).capturing{outline:2px solid var(--primary);color:var(--primary);font-size:12px}
:deep(.hotkey-btn).conflict{outline:2px solid var(--danger,#d82c20);color:var(--danger,#d82c20)}
:deep(.hotkey-wrap){display:inline-flex;align-items:center;gap:8px;min-width:0}
:deep(.hotkey-conflict){color:var(--danger,#d82c20);font-size:11.5px;white-space:nowrap}
:deep(.hotkey-warn){color:var(--muted);font-size:10.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.hotkey-foot{display:flex;align-items:center;gap:12px}
.hotkey-foot .foot-note{flex:1}
.hotkey-foot .lm-btn{flex:none}
/* 外观 / 基础：应用预览 + 基础字段（还原参考实现设置页） */
.appearance-basic-setting{display:flex;flex-direction:column;gap:16px;height:100%;min-height:0}
.appearance-preview{flex:0 1 510px;height:510px;min-height:280px;display:flex;min-width:0}
.appearance-preview > *{flex:1;min-width:0}
.appearance-controls{flex:none}
.terminal-appearance-setting{height:auto;min-height:0}
.terminal-appearance-setting .appearance-preview{flex:0 0 510px;min-height:0;padding:0 4px 10px;box-sizing:border-box}
.terminal-appearance-setting :deep(.items-wrapper){padding:0 4px 10px}
.terminal-appearance-setting :deep(.item){font-size:12px}
.terminal-appearance-setting :deep(.number-input){font-size:12px}
.appearance-controls .title{font-size:12px;line-height:30px}
.appearance-controls .items-wrapper{padding:0 4px 10px}
.appearance-field-grid{display:grid;grid-template-columns:1fr 1fr;border:1px solid var(--border-soft);border-radius:6px;overflow:hidden}
.appearance-field{display:flex;align-items:center;justify-content:space-between;gap:10px;height:40px;padding:0 8px;box-sizing:border-box;background:var(--surface-2);font-size:12px;line-height:40px;min-width:0;border-bottom:1px solid var(--border-soft);border-right:1px solid var(--border-soft)}
.appearance-field:nth-child(2n){border-right:none}
.appearance-field:nth-last-child(-n+2){border-bottom:none}
.appearance-field .name{flex:none;font-weight:500;white-space:nowrap}
.appearance-field .value{flex:1;min-width:0;display:flex;align-items:center;justify-content:flex-end;gap:6px;overflow:hidden}
.appearance-field .value > span:first-child{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.pv-select-wrap{position:relative;display:inline-flex;align-items:center;gap:2px;min-width:0;cursor:pointer;line-height:40px}
.pv-select-wrap > span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.pv-select{position:absolute;inset:0;width:100%;height:100%;opacity:0;cursor:pointer;border:none;background:transparent;font-size:12px}
.appearance-field .switch{flex:none}
.foot-note{font-size:12px;padding:8px 2px}
.info-overlay{position:fixed;inset:0;z-index:60;display:flex;align-items:center;justify-content:center;background:rgba(0,0,0,.38)}
.info-modal{width:min(640px,92vw);max-height:82vh;overflow:auto;background:var(--surface);border-radius:10px;padding:14px 18px 18px;box-shadow:0 12px 40px rgba(0,0,0,.28)}
.info-head{display:flex;align-items:center;justify-content:space-between;font-size:14px;font-weight:600;padding-bottom:10px}
.info-empty{color:var(--muted);font-size:12.5px;padding:18px 2px}
.info-table{width:100%;border-collapse:collapse;font-size:12.5px}
.info-table th{text-align:left;color:var(--muted);font-weight:500;padding:6px 8px;border-bottom:1px solid var(--border-soft)}
.info-table td{padding:6px 8px;border-bottom:1px solid var(--border-soft);word-break:break-all}
.setting-actions{display:flex;align-items:center;justify-content:flex-end;gap:10px;height:52px;padding:0 16px}
.setting-actions .tips{color:var(--muted);font-size:12px;margin-right:6px}
.setting-actions .lm-btn.primary:disabled{opacity:.45;cursor:not-allowed}
.applied{display:inline-flex;align-items:center;gap:3px;color:var(--success);font-size:12.5px}
@media (max-width:900px){
  :deep(.item-group){flex-direction:column}:deep(.item-col){width:100%;margin:0 0 10px}
  .appearance-field-grid{grid-template-columns:1fr}
  .appearance-field{border-right:none}
  .appearance-field:nth-last-child(2){border-bottom:1px solid var(--border-soft)}
}
</style>
