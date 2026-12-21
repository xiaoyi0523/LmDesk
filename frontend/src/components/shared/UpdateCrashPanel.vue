<template>
  <div class="uc-panel">
    <!-- 自动更新 -->
    <div class="items-wrapper">
      <div class="sec-title"><span class="mdi mdi-arrow-up-circle-outline" aria-hidden="true"></span>{{ $t('软件更新') }}</div>
      <div class="uc-card">
        <div class="uc-row">
          <div class="uc-main">
            <div class="uc-name">LmDesk <span class="mono">v{{ currentVersion || '—' }}</span></div>
            <div class="uc-tip">{{ $t('自动更新走 GitHub Releases 稳定通道，下载包经签名校验后才安装') }}</div>
          </div>
          <button class="lm-btn" :disabled="checking || downloading" @click="onCheck">
            {{ checking ? $t('正在检查…') : $t('检查更新') }}
          </button>
        </div>
        <div v-if="updateStatus" class="uc-status" :class="{ err: updateError }">{{ updateStatus }}</div>
        <template v-if="update">
          <div class="uc-row">
            <div class="uc-main">
              <div class="uc-name">{{ $t('发现新版本') }} <span class="mono">v{{ update.version }}</span>
                <span v-if="update.date" class="uc-date">{{ update.date.slice(0, 10) }}</span></div>
            </div>
            <button v-if="!installed" class="lm-btn primary" :disabled="downloading" @click="onDownload">
              {{ downloading ? $t('下载中…') : $t('下载并安装') }}
            </button>
            <button v-else class="lm-btn primary" @click="onRelaunch">{{ $t('立即重启') }}</button>
          </div>
          <pre v-if="update.notes" class="uc-notes">{{ update.notes }}</pre>
          <div v-if="downloading || installed" class="uc-progress">
            <div class="uc-bar"><div class="uc-fill" :style="{ width: (progress.percent ?? 0) + '%' }"></div></div>
            <span class="uc-tip">{{ progressText }}</span>
          </div>
        </template>
      </div>
    </div>

    <!-- 崩溃日志 -->
    <div class="items-wrapper">
      <div class="sec-title"><span class="mdi mdi-bug-outline" aria-hidden="true"></span>{{ $t('崩溃日志') }}</div>
      <div class="uc-card">
        <div class="uc-row">
          <div class="uc-main">
            <div class="uc-name">{{ $t('本地崩溃日志') }}<span class="uc-date">{{ $t('共 {0} 份', [logs.length]) }}</span></div>
            <div class="uc-tip">{{ $t('只存本机、已脱敏、不会自动上传；反馈问题时可复制或导出后自行发送') }}</div>
          </div>
          <button class="lm-btn" :disabled="logsLoading" @click="loadLogs">{{ $t('刷新') }}</button>
          <button class="lm-btn" :disabled="!logs.length" @click="exportLogs(null)">{{ $t('导出全部') }}</button>
          <button class="lm-btn" :disabled="!logs.length" @click="clearLogs">{{ $t('清空') }}</button>
        </div>
        <div v-if="logStatus" class="uc-status" :class="{ err: logError }">{{ logStatus }}</div>
        <div v-if="!logs.length && !logsLoading" class="uc-tip uc-empty">{{ $t('暂无崩溃日志') }}</div>
        <div v-for="log in logs" :key="log.name" class="uc-log">
          <button class="uc-log-name mono" @click="toggleLog(log)">{{ log.name }}</button>
          <span class="uc-tip">{{ formatBytes(log.size) }}<template v-if="log.modified"> · {{ fmtTime(log.modified) }}</template></span>
          <span class="uc-log-actions">
            <button class="lm-btn ghost" @click="copyLog(log)">{{ $t('复制') }}</button>
            <button class="lm-btn ghost" @click="exportLogs(log)">{{ $t('导出') }}</button>
          </span>
        </div>
        <pre v-if="viewing" class="uc-notes uc-log-body">{{ viewingText }}</pre>
      </div>
    </div>
  </div>
</template>

<script setup>
import { ref, computed, onMounted } from 'vue'
import { inTauriEnv, invoke } from '../../api/invoke.js'
import { checkForUpdate, downloadAndInstall, closeUpdate, relaunchApp, formatBytes } from '../../api/updater.js'
import { friendlyError } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

const realEnv = inTauriEnv()
const currentVersion = ref('')
const checking = ref(false)
const downloading = ref(false)
const installed = ref(false)
const update = ref(null)
const updateStatus = ref('')
const updateError = ref(false)
const progress = ref({ downloaded: 0, total: 0, percent: null })
const progressText = computed(() => {
  const p = progress.value
  if (installed.value) return $t('安装完成，重启后生效')
  const size = p.total ? `${formatBytes(p.downloaded)} / ${formatBytes(p.total)}` : formatBytes(p.downloaded)
  return p.percent == null ? size : `${p.percent}% · ${size}`
})

async function onCheck() {
  checking.value = true
  updateError.value = false
  updateStatus.value = $t('正在检查更新…')
  installed.value = false
  try {
    const r = await checkForUpdate()
    if (r.status === 'preview') {
      update.value = null
      updateStatus.value = $t('浏览器预览不检查更新，桌面版按 GitHub Releases 拉取')
    } else if (r.status === 'latest') {
      update.value = null
      updateStatus.value = $t('已是最新版本')
    } else {
      if (update.value) await closeUpdate(update.value)
      update.value = r.update
      if (r.update.currentVersion) currentVersion.value = r.update.currentVersion
      updateStatus.value = ''
    }
  } catch (e) {
    update.value = null
    updateError.value = true
    updateStatus.value = $t('检查更新失败：') + friendlyError(e)
  } finally {
    checking.value = false
  }
}

async function onDownload() {
  if (!update.value) return
  downloading.value = true
  updateError.value = false
  progress.value = { downloaded: 0, total: 0, percent: null }
  try {
    await downloadAndInstall(update.value, (p) => { progress.value = p })
    installed.value = true
    updateStatus.value = $t('新版本已安装，重启后生效')
  } catch (e) {
    updateError.value = true
    updateStatus.value = $t('下载或安装失败：') + friendlyError(e)
  } finally {
    downloading.value = false
  }
}

async function onRelaunch() {
  try {
    if (!(await relaunchApp()))
      updateStatus.value = $t('浏览器预览无法重启，桌面版将自动重启')
  } catch (e) {
    updateError.value = true
    updateStatus.value = $t('重启失败，请手动退出后重新打开：') + friendlyError(e)
  }
}

// ---- 崩溃日志 ----
const logs = ref([])
const logsLoading = ref(false)
const logStatus = ref('')
const logError = ref(false)
const viewing = ref('')
const viewingText = ref('')

function fmtTime(secs) {
  return new Date(secs * 1000).toLocaleString()
}
function setLogStatus(msg, err = false) {
  logStatus.value = msg
  logError.value = err
}

async function loadLogs() {
  logsLoading.value = true
  try {
    if (realEnv) {
      logs.value = (await invoke('crash_log_list')) || []
    } else {
      // 浏览器预览：展示本地缓冲的模拟条目，不崩
      let preview = []
      try { preview = JSON.parse(localStorage.getItem('lmdesk-crash-preview') || '[]') } catch { preview = [] }
      logs.value = preview.map((p, i) => ({
        name: `crash-preview-${i + 1}.log`,
        size: (p.message || '').length + (p.stack || '').length,
        modified: Math.floor((p.at || Date.now()) / 1000),
        _text: `${p.kind}\n${p.message}\n${p.stack || ''}`,
      }))
    }
  } catch (e) {
    setLogStatus($t('读取崩溃日志失败：') + friendlyError(e), true)
  } finally {
    logsLoading.value = false
  }
}

async function readLog(log) {
  if (!realEnv) return log._text || ''
  return (await invoke('crash_log_read', { name: log.name })) || ''
}

async function toggleLog(log) {
  if (viewing.value === log.name) { viewing.value = ''; viewingText.value = ''; return }
  try {
    viewingText.value = await readLog(log)
    viewing.value = log.name
  } catch (e) {
    setLogStatus($t('读取崩溃日志失败：') + friendlyError(e), true)
  }
}

async function copyLog(log) {
  try {
    const text = await readLog(log)
    await navigator.clipboard.writeText(text)
    setLogStatus($t('已复制到剪贴板'))
  } catch (e) {
    setLogStatus($t('复制失败：') + friendlyError(e), true)
  }
}

async function exportLogs(log) {
  try {
    if (!realEnv) {
      const text = log ? await readLog(log)
        : (await Promise.all(logs.value.map(readLog))).join('\n\n')
      const url = URL.createObjectURL(new Blob([text], { type: 'text/plain' }))
      const a = document.createElement('a')
      a.href = url
      a.download = log ? log.name : 'lmdesk-crash-logs.log'
      a.click()
      URL.revokeObjectURL(url)
      setLogStatus($t('已导出（浏览器模拟下载）'))
      return
    }
    const { save } = await import('@tauri-apps/plugin-dialog')
    const dest = await save({
      defaultPath: log ? log.name : 'lmdesk-crash-logs.log',
      filters: [{ name: $t('日志文件'), extensions: ['log', 'txt'] }],
    })
    if (!dest) return
    const bytes = await invoke('crash_log_export', { name: log ? log.name : null, dest })
    setLogStatus($t('已导出到 {0}（{1}）', [dest, formatBytes(bytes || 0)]))
  } catch (e) {
    setLogStatus($t('导出失败：') + friendlyError(e), true)
  }
}

async function clearLogs() {
  if (!confirm($t('清空全部崩溃日志？此操作不可恢复'))) return
  try {
    if (realEnv) {
      const n = await invoke('crash_log_clear')
      setLogStatus($t('已清空 {0} 份崩溃日志', [n ?? logs.value.length]))
    } else {
      localStorage.removeItem('lmdesk-crash-preview')
      setLogStatus($t('已清空（浏览器模拟）'))
    }
    viewing.value = ''
    viewingText.value = ''
    await loadLogs()
  } catch (e) {
    setLogStatus($t('清空失败：') + friendlyError(e), true)
  }
}

onMounted(async () => {
  if (realEnv) {
    try { currentVersion.value = (await invoke('app_info'))?.version || '' } catch { /* 版本显示非关键 */ }
  } else {
    currentVersion.value = '0.1.0'
  }
  loadLogs()
})
</script>

<style scoped>
.uc-panel{display:flex;flex-direction:column}
.lm-btn{display:inline-flex;align-items:center;justify-content:center;gap:5px;height:28px;min-width:50px;padding:0 12px;border-radius:4px;border:1px solid var(--input-border);background:var(--surface);font-size:12px;white-space:nowrap;transition:background-color .2s var(--ease),color .2s var(--ease)}
.lm-btn:hover{background:var(--hover)}
.lm-btn.primary{background:var(--primary);border-color:var(--primary);color:#fff}
.lm-btn.primary:hover{filter:brightness(1.07)}
.lm-btn.ghost{border-color:transparent;background:transparent;min-width:0}
.lm-btn:active{filter:brightness(.96)}
.lm-btn:disabled{opacity:.55;cursor:not-allowed}
.uc-card{border:1px solid var(--border-soft);border-radius:6px;background:var(--surface-2);padding:6px 12px;margin-bottom:10px}
.uc-row{display:flex;align-items:center;gap:10px;padding:8px 0}
.uc-main{flex:1;min-width:0}
.uc-name{font-size:13px;font-weight:600}
.uc-date{color:var(--muted);font-size:11.5px;font-weight:400;margin-left:8px}
.uc-tip{color:var(--muted);font-size:11.5px;line-height:1.5}
.uc-status{font-size:12.5px;padding:2px 0 8px;color:var(--success,#2e9e5b)}
.uc-status.err{color:var(--danger,#d82c20)}
.uc-notes{white-space:pre-wrap;word-break:break-word;font-size:12px;line-height:1.6;background:var(--surface);border:1px solid var(--border-soft);border-radius:6px;padding:10px 12px;margin:0 0 10px;max-height:260px;overflow:auto}
.uc-progress{display:flex;align-items:center;gap:10px;padding:2px 0 10px}
.uc-bar{flex:1;height:6px;border-radius:3px;background:var(--border-soft);overflow:hidden}
.uc-fill{height:100%;background:var(--primary);transition:width .2s}
.uc-empty{padding:4px 0 10px}
.uc-log{display:flex;align-items:center;gap:10px;padding:5px 0;border-top:1px solid var(--border-soft);font-size:12.5px}
.uc-log-name{flex:1;min-width:0;text-align:left;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--text)}
.uc-log-name:hover{color:var(--primary)}
.uc-log-actions{display:flex;gap:2px;flex:none}
.uc-log-body{margin-top:8px}
.mono{font-family:ui-monospace,Menlo,Consolas,monospace}
</style>
