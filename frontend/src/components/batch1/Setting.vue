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
              <span class="mdi nav-ico" :class="item.icon" aria-hidden="true"></span>{{ $t(item.label) }}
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
                <div class="sec-title"><span class="mdi mdi-palette-outline sec-ico" aria-hidden="true"></span>{{ $t('主题') }}</div>
                <div class="appearance-field-grid theme-grid">
                  <div class="appearance-field">
                    <div class="name">{{ $t('主题模式') }}</div>
                    <div class="value">
                      <div class="theme-seg" role="radiogroup" :aria-label="$t('主题模式')">
                        <button v-for="t in themes" :key="t.key" type="button" class="theme-seg-btn"
                          :class="{on:theme===t.key}" :title="t.label" @click="setTheme(t.key)">
                          <span class="mdi" :class="themeIcon(t.key)" aria-hidden="true"></span>{{ t.label }}
                        </button>
                      </div>
                    </div>
                  </div>
                  <div class="appearance-field">
                    <div class="name">{{ $t('主题配色') }}</div>
                    <div class="value">
                      <div class="accent-dots">
                        <button v-for="pal in palettes" :key="pal.value" type="button" class="accent-dot"
                          :class="{on:accent.toLowerCase()===pal.value.toLowerCase()}"
                          :style="{background:pal.value,color:pal.value}" :title="pal.label" :aria-label="pal.label"
                          @click="setAccent(pal.value)"></button>
                      </div>
                      <span class="accent-name">{{ accentLabel }}</span>
                    </div>
                  </div>
                </div>
                <div class="sec-title"><span class="mdi mdi-view-dashboard-outline sec-ico" aria-hidden="true"></span>{{ $t('界面') }}</div>
                <div class="appearance-field-grid">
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
          <button class="lm-btn" :title="$t('点击右侧快捷键标签后按下新组合键即可修改，Esc 取消，Backspace/Delete 清除绑定。不同分组的相同快捷键按当前视图生效；改完即时生效。')"
            @click="resetHotkeys"><v-icon size="14">mdi-refresh</v-icon>{{ $t('恢复默认快捷键') }}</button>
          <span v-if="registryProblems.length" class="hotkey-conflict" role="alert">
            <v-icon size="14">mdi-alert-outline</v-icon>{{ registryProblems[0].message }}</span>
          <span v-else class="muted">{{ $t('快捷键注册表无冲突') }}</span>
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
      <span v-if="note" class="tips">{{ note }}</span>
      <button class="lm-btn" @click="resetAll">{{ $t('恢复默认设置') }}</button>
      <button class="lm-btn primary" :disabled="!dirty" @click="apply">{{ $t('应用（⌘+S）') }}</button>
      <span v-if="applied" class="applied"><v-icon size="15">mdi-check</v-icon>{{ $t('已应用') }}</span>
    </div>
  </div>
</template>

<script setup>
defineOptions({ name: 'SettingView' })
import { ref, reactive, computed, onMounted, onUnmounted } from 'vue'
import { inTauriEnv, invoke, settingGet, settingSet, appDataDir } from '../../api/tauri.js'
import { getSetting, setSetting } from '../../api/tools.js'
import AiSettings from '../shared/AiSettings.vue'
import UpdateCrashPanel from '../shared/UpdateCrashPanel.vue'
import AppearancePreview from '../shared/AppearancePreview.vue'
import TerminalFilePreview from '../shared/TerminalFilePreview.vue'
import { healthState, HEALTH_INTERVAL_KEY, parseInterval, setHealthIntervalMinutes } from '../../api/health.js'
import { setAppSetting, loadAppSettings } from '../../api/app-settings.js'
import { t as $t } from '../../locales/index.js'
import { storage, readSettingsBlob, writeSettingsBlob,
  writeLockHash, clearLockHash, hasLockHash } from '../../utils/storage.js'
import { traySetEnabled } from '../../api/monitor.js'
import { setNotifyProhibited } from '../../api/system-notify.js'
import { createSettingPages } from './setting-pages.js'
import { createSettingSections } from './setting-sections.js'
import { loadCloseBehavior, saveCloseBehavior } from '../../api/close-behavior.js'
import { rememberUnlockStatus } from '../../api/tauri.js'
import { GROUPS, getBindings, loadBindings, resetBindings,
  findCrossGroupConflicts, findConflicts, auditRegistry, onBindingsChange, setHotkeyRecording } from '../../utils/hotkeys.js'
defineProps({ asset:{type:Object,default:null}, preview:Boolean })

const settingDefs = createSettingPages()
const { nav, themes, palettes } = settingDefs
const active = ref((()=>{ const p=storage.readString('lmdesk-setting-page'); storage.remove('lmdesk-setting-page'); return p||'general' })())
// 阶段 2 设置深链：#/setting/<page>/<row> 直达对应项并高亮滚动
const highlightRow = ref('')
function applySettingDeepLink(){
  let page = '', row = ''
  try{
    const parts = location.hash.replace(/^#\/?/, '').split('/')
      .map(x=>{ try{ return decodeURIComponent(x) }catch{ return x } })
    if(parts[0]==='setting'){ page = parts[1]||''; row = parts.slice(2).join('/') }
    if(!page){ page = storage.readString('lmdesk-setting-page')||'' }
    if(!row){ row = storage.readString('lmdesk-setting-row')||'' }
    storage.remove('lmdesk-setting-page')
    storage.remove('lmdesk-setting-row')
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
const accentLabel = computed(()=> palettes.find(p=>p.value.toLowerCase()===String(accent.value).toLowerCase())?.label || accent.value)
const themeIcon = k => k==='dark' ? 'mdi-weather-night' : k==='system' ? 'mdi-monitor' : 'mdi-weather-sunny'
const dirty = ref(false); const applied = ref(false); const note = ref('')
const infoModal = ref(null)
/* 真数据：Tauri 环境走 setting_get/setting_set（键 setting:<页>/<分区>/<名称>，值 JSON 字符串；
   主题键 theme 与 App 顶栏共用、强调色键 accent）；浏览器降级 localStorage 模拟持久化。 */
const realEnv = inTauriEnv()
function applyThemeValue(v){
  const dark = v==='dark' || (v==='system' && matchMedia('(prefers-color-scheme: dark)').matches)
  document.documentElement.dataset.theme = dark?'dark':'light'
  storage.writeString('lm-theme',dark?'dark':'light')
}
function applyAccentValue(c){
  document.documentElement.style.setProperty('--primary',c)
  document.documentElement.style.setProperty('--primary-soft',c+'1F')
  // 同步启动缓存：App 启动（连接库解锁前）先按缓存恢复，解锁后再读 accent 键校准
  storage.writeString('lm-accent',c)
}
function persistKV(key,value){
  if(realEnv) return settingSet(key,typeof value==='string'?value:JSON.stringify(value)).catch(e=>{ note.value=$t('设置保存失败（连接库未解锁？）：')+e })
  try{
    const blob = readSettingsBlob()
    blob[key]=value; writeSettingsBlob(blob)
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
// CLI 设置以 cli_apply 结构化结果为准（C06/C15）：成功才更新界面状态，
// 失败显示后端错误并把开关等行回滚到上次成功快照。
let cliSnapshot=null
function cliRowValues(){
  return { enabled:!!findRow('cli','启用 CLI')?.value,
    alias:String(findRow('cli','命令别名')?.value||'lmdesk'),
    claim:!!findRow('cli','允许 CLI 认领连接')?.value,
    logLevel:String(findRow('cli','日志级别')?.value||'info') }
}
function restoreCliRows(v){
  if(!v) return
  const set=(name,val)=>{ const r=findRow('cli',name); if(r) r.value=val }
  set('启用 CLI',v.enabled); set('命令别名',v.alias)
  set('允许 CLI 认领连接',v.claim); set('日志级别',v.logLevel)
}
async function applyCliSettings(action){
  if(!realEnv) return { ok:true }
  const cfg=cliRowValues()
  if(action==='uninstall') cfg.enabled=false
  if(action==='install' || action==='repair') cfg.enabled=true
  if(!action && cliSnapshot && JSON.stringify(cfg)===JSON.stringify(cliSnapshot))
    return { ok:true }
  try{
    const r=await invoke('cli_apply',{...cfg, ...(action?{action}:{})})
    const result = typeof r==='string' ? { ok:true, message:r } : (r||{ ok:true })
    if(result.ok===false) throw new Error(result.error||result.message||$t('CLI 设置生效失败'))
    cliSnapshot=cfg
    restoreCliRows(cfg)
    if(result.message) note.value=result.message
    return result
  }catch(e){
    restoreCliRows(cliSnapshot)
    throw e
  }
}
function scheduleCliSettings(){
  if(!realEnv) return
  clearTimeout(cliApplyTimer)
  cliApplyTimer=setTimeout(()=>{
    applyCliSettings().catch(e=>{ note.value=$t('CLI 设置生效失败：')+e })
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
const mailState = { hasPassword: false } // 与 SettingSections 共享，拆分后经 ctx 传入
function persistRow(row){
  // SMTP 密码绝不走明文 setting: 键，后端加密密钥表存储；留空=不改，
  // 清除走「清除 SMTP 密码」按钮，避免误清
  if(row?.name==='SMTP 密码'){
    clearTimeout(persistTimers.mailpwd)
    if(!row.value) return
    persistTimers.mailpwd=setTimeout(async()=>{
      try{
        if(realEnv) await invoke('mail_notify_password_set',{password:row.value})
        mailState.hasPassword = true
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
          else clearLockHash()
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
          writeLockHash([...new Uint8Array(buf)].map(b=>b.toString(16).padStart(2,'0')).join('')) }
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
  if(row?._key?.startsWith('cli/')) scheduleCliSettings()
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
async function apply(){ return applyInner(false) }
async function applyInner(rethrow){
  try{
    // 保存等待 cli_apply 完成：失败不标记已应用，开关回滚（C15）
    await Promise.all([persistKV('theme',theme.value),persistKV('accent',accent.value),
      setSetting('query_history_retention_days',retentionRow()?.value ?? ''),
      setHealthIntervalMinutes(healthIntervalRow()?.value || 0).catch(()=>{}),
      saveCloseBehavior(closeBehaviorRow()?.value || 'tray').catch(()=>{}),
      applyCliSettings(),
      ...allRows().map(r=>persistKV('setting:'+r._key,r.value))])
  }catch(e){
    note.value=$t('CLI 设置生效失败：')+e
    if(rethrow) throw e
    return
  }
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
  // apply() 内已 await cli_apply 并捕获异步错误（C15）
  try{ await applyInner(true) }catch(e){ failures.push('CLI: '+e) }
  // 后端调度类逐项重建：备份 / 锁屏 / 巡检 / 关闭行为 / 自启 / 托盘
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

const registryProblems = auditRegistry()
function hotkeyRows(){
  const rows=[]
  for(const g of GROUPS) for(const sec of (pages[g.page]||[])) for(const col of sec.cols) rows.push(...col)
  return rows
}
/* 同步行显示与跨组同键提示（跨组允许，按当前视图生效） */
function refreshHotkeyRows(){
  const b = getBindings()
  const cross = findCrossGroupConflicts(b)
  const hard = findConflicts(b)
  for(const row of hotkeyRows()){
    row.value = b[row.actionId]||''
    const c = cross[row.actionId]
    row._conflict = hard[row.actionId] || ''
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
    if(['hotkey','retention','health-interval','close-behavior','theme-mode','theme-color','remember-unlock'].includes(row.type)) continue // 快捷键/历史保留/巡检间隔/关闭行为/外观主题/记住解锁各存专用位置，不打 setting: 键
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
  // 记住解锁开关以系统钥匙串里有没有主密码为准回显
  if(realEnv) rememberUnlockStatus().then(v=>{ const r=findRow('general','记住解锁'); if(r) r.value = !!v }).catch(()=>{})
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
      mailState.hasPassword = !!st?.has_password
      const p = findRow('general','SMTP 密码')
      if(p && mailState.hasPassword) p.tip = $t('已设置（输入新密码修改，留空不改）')
    }).catch(()=>{})
  }else{
    lockHasPassword = hasLockHash()
    // 清理旧版锁屏密码明文镜像残留
    const blob=readSettingsBlob()
    if('setting:general/锁屏设置/锁屏密码' in blob){ delete blob['setting:general/锁屏设置/锁屏密码']
      writeSettingsBlob(blob) }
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
      const blob = readSettingsBlob()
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

const SettingSections = createSettingSections({ accent, allRows, applied, applyCliSettings, dirty, findRow,
  formatBytes, highlightRow, infoModal, loadStorageStats, mailState, markDirty, note,
  optionText, optionValue, palettes, persistKV, realEnv, refreshHotkeyRows, setAccent,
  setTheme, theme, themes })
</script>

<style scoped src="./setting.css"></style>
