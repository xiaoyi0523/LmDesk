<template>
  <div class="uc-panel">
    <!-- 自动更新 -->
    <div class="items-wrapper">
      <div class="sec-title"><span class="mdi mdi-arrow-up-circle-outline sec-ico" aria-hidden="true"></span>{{ $t('软件更新') }}</div>
      <div class="uc-card">
        <div class="uc-row">
          <div class="uc-main">
            <div class="uc-name">LmDesk <span class="mono">v{{ currentVersion || '—' }}</span>
              <span class="lm-tag">{{ channelLabel }}</span></div>
            <div class="uc-tip mono" :title="$t('下载包经签名校验后才安装')">{{ buildSummary }}</div>
          </div>
          <button class="lm-btn" :disabled="checking || downloading" @click="onCheck">
            {{ checking ? $t('正在检查…') : $t('检查更新') }}
          </button>
        </div>
        <div v-if="postUpdateNote" class="uc-row">
          <div class="uc-main uc-status">{{ postUpdateNote }}</div>
          <button v-if="postUpdateNotes" class="lm-icon-btn" :title="$t('变更摘要')"
            @click="aiUpdateSummary(postUpdateNotes)">
            <v-icon size="15">mdi-creation-outline</v-icon>
          </button>
        </div>
        <div v-if="updateStatus" class="uc-status" :class="{ err: updateError }">{{ updateStatus }}</div>
        <template v-if="update">
          <div class="uc-row">
            <div class="uc-main">
              <div class="uc-name">{{ $t('发现新版本') }} <span class="mono">v{{ update.version }}</span>
                <span v-if="update.date" class="uc-date">{{ update.date.slice(0, 10) }}</span></div>
            </div>
            <button v-if="update.notes" class="lm-icon-btn" :title="$t('变更摘要')"
              @click="aiUpdateSummary(update.notes)">
              <v-icon size="15">mdi-creation-outline</v-icon>
            </button>
            <button v-if="downloading" class="lm-btn" @click="onCancelDownload">{{ $t('取消下载') }}</button>
            <button v-else-if="!installed && info?.install_kind === 'deb'" class="lm-btn primary" @click="onDownloadDeb">
              {{ $t('下载 .deb 安装包') }}
            </button>
            <button v-else-if="!installed" class="lm-btn primary" @click="onDownload">
              {{ updateError ? $t('重试下载并安装') : $t('下载并安装') }}
            </button>
            <button v-else class="lm-btn primary" @click="onRelaunch">{{ $t('立即重启') }}</button>
          </div>
          <div v-if="info?.install_kind === 'deb'" class="uc-tip">{{ $t('当前为 deb 安装形态：下载后执行 sudo apt install ./文件名.deb 升级，不用 AppImage 覆盖') }}</div>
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
      <div class="sec-title"><span class="mdi mdi-bug-outline sec-ico" aria-hidden="true"></span>{{ $t('崩溃日志') }}</div>
      <div class="uc-card">
        <div class="uc-row">
          <div class="uc-main">
            <div class="uc-name">{{ $t('本地崩溃日志') }}<span class="uc-date">{{ $t('共 {0} 份', [logs.length]) }}</span></div>
            <div class="uc-tip">{{ $t('只存本机、已脱敏、不会自动上传') }}</div>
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
            <button class="lm-icon-btn" :title="$t('崩溃分类')" @click="aiCrash(log)">
              <v-icon size="15">mdi-creation-outline</v-icon>
            </button>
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
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { inTauriEnv, invoke } from '../../api/invoke.js'
import { relaunchApp, formatBytes, progressPercent } from '../../api/updater.js'
import { appSettings } from '../../api/app-settings.js'
import { onEvent } from '../../api/tauri.js'
import { friendlyError } from '../../utils/errors.js'
import { buildInfoSummary } from '../../api/build-info.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

const realEnv = inTauriEnv()
const currentVersion = ref('')
const buildSummary = ref(buildInfoSummary({}, { preview: !inTauriEnv() }))
const checking = ref(false)
const downloading = ref(false)
const installed = ref(false)
const update = ref(null)
const updateStatus = ref('')
const updateError = ref(false)
const progress = ref({ downloaded: 0, total: 0, percent: null })
const info = ref(null)
const postUpdateNote = ref('')
const postUpdateNotes = ref('')
const channel = computed(() => appSettings['general/基本/更新通道'] || 'stable')
const channelLabel = computed(() => channel.value === 'beta' ? $t('测试版 (beta)') : $t('稳定版 (stable)'))
// 通道切换立即按新通道重查（审计四-5）
watch(channel, () => { if (realEnv) onCheck() })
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
    if (!realEnv) {
      update.value = null; info.value = null
      updateStatus.value = $t('浏览器预览不检查更新，桌面版按 GitHub Releases 拉取')
      return
    }
    const r = await invoke('check_update', { channel: channel.value })
    info.value = r
    if (r.current_version) currentVersion.value = r.current_version
    updateStatus.value = r.message || ''
    update.value = r.has_update
      ? { version: r.latest_version, notes: r.notes || '', tag: r.tag || '' }
      : null
  } catch (e) {
    update.value = null
    updateError.value = true
    updateStatus.value = $t('检查更新失败：') + friendlyError(e)
  } finally {
    checking.value = false
  }
}

let offProgress = null, offDone = null
async function onDownload() {
  if (!update.value) return
  downloading.value = true
  updateError.value = false
  progress.value = { downloaded: 0, total: 0, percent: null }
  try {
    offProgress?.(); offDone?.()
    offProgress = await onEvent('update-progress', (p) => {
      progress.value = { downloaded: p.downloaded || 0, total: p.total || 0,
        percent: progressPercent(p.downloaded || 0, p.total || 0) }
    })
    offDone = await onEvent('update-install-done', (r) => {
      downloading.value = false
      if (r?.ok) {
        installed.value = true
        updateStatus.value = $t('新版本已安装，重启后生效')
        try { localStorage.setItem('lmdesk-pending-update-notes',
          JSON.stringify({ version: update.value?.version || r.version || '', notes: update.value?.notes || '' })) } catch {}
      } else {
        updateError.value = true
        updateStatus.value = $t('下载或安装失败：') + (r?.error || '')
      }
    })
    await invoke('update_install_channel', { channel: channel.value, tag: update.value.tag || '' })
  } catch (e) {
    downloading.value = false
    updateError.value = true
    updateStatus.value = $t('下载或安装失败：') + friendlyError(e)
  }
}
async function onCancelDownload() {
  try { await invoke('update_install_cancel') } catch {}
  downloading.value = false
  updateStatus.value = $t('已取消下载')
}
async function onDownloadDeb() {
  const url = info.value?.asset_url
  if (!url) { updateStatus.value = $t('该发布没有 .deb 资产，请到 GitHub Releases 手动下载'); updateError.value = true; return }
  try { await invoke('open_external_url', { url }) }
  catch { window.open(url, '_blank', 'noopener') }
  updateStatus.value = $t('已打开下载，完成后执行 sudo apt install ./文件名.deb')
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

function usedTypes() {
  try {
    const rows = JSON.parse(localStorage.getItem('lmdesk-gs-recent') || '[]')
    return [...new Set((Array.isArray(rows) ? rows : []).map(r => r.type).filter(Boolean))]
  } catch { return [] }
}
function aiUpdateSummary(notes) {
  const used = usedTypes()
  runAiAction('update.summary', { notes, usedTypes: used, title: '变更摘要',
    objectName: 'v' + (update.value?.version || currentVersion.value || '—'),
    evidence: [
      { label: $t('版本'), value: 'v' + (update.value?.version || currentVersion.value || '—') },
      { label: $t('通道'), value: channelLabel.value },
      { label: $t('最近使用类型'), value: used.length ? used.join('、') : $t('无记录') },
    ] })
}
async function aiCrash(log) {
  let text
  try { text = await readLog(log) }
  catch (e) { setLogStatus($t('读取崩溃日志失败：') + friendlyError(e), true); return }
  runAiAction('crash.classify', { text, name: log.name, title: '崩溃分类',
    objectName: log.name, selection: text.slice(0, 500),
    evidence: [
      { label: $t('大小'), value: formatBytes(log.size) },
      { label: $t('修改时间'), value: log.modified ? fmtTime(log.modified) : '—' },
    ],
    applyLabel: $t('复制反馈草稿'),
    onApply: async (draft) => {
      try { await navigator.clipboard.writeText(draft); setLogStatus($t('反馈草稿已复制，确认内容后自行发送')) }
      catch { setLogStatus($t('复制失败，请手动复制'), true) }
    } })
}
onMounted(async () => {
  if (realEnv) {
    try {
      const appInfo = await invoke('app_info')
      currentVersion.value = appInfo?.version || ''
      buildSummary.value = buildInfoSummary(appInfo || {})
    } catch { /* 版本显示非关键 */ }
  } else {
    currentVersion.value = '0.1.0'
  }
  // 更新后首启：变更摘要 + 数据自检（审计四-14）
  try {
    const last = localStorage.getItem('lmdesk-last-version') || ''
    if (currentVersion.value && last && last !== currentVersion.value) {
      let notes = ''
      try { notes = JSON.parse(localStorage.getItem('lmdesk-pending-update-notes') || '{}').notes || '' } catch {}
      let selfCheck = ''
      if (realEnv) {
        try { const st = await invoke('data_dir_status'); selfCheck = st?.current ? $t('数据目录正常') : $t('数据目录异常') } catch { selfCheck = $t('数据自检未完成') }
      }
      postUpdateNotes.value = notes
      postUpdateNote.value = $t('已更新到 v{0}（{1}）', [currentVersion.value, selfCheck])
        + (notes ? '\n' + notes.slice(0, 600) : '')
      localStorage.removeItem('lmdesk-pending-update-notes')
    }
    if (currentVersion.value) localStorage.setItem('lmdesk-last-version', currentVersion.value)
  } catch {}
  loadLogs()
})
onUnmounted(() => { offProgress?.(); offDone?.() })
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
.uc-card{border:1px solid var(--border-soft);border-radius:12px;background:var(--surface-2);padding:10px 18px}
.uc-row{display:flex;align-items:center;gap:12px;padding:12px 0}
.uc-main{flex:1;min-width:0}
.uc-name{font-size:15px;font-weight:600;display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.uc-date{color:var(--muted);font-size:11.5px;font-weight:400;margin-left:8px}
.uc-tip{color:var(--muted);font-size:11.5px;line-height:1.5}
.uc-status{font-size:12.5px;padding:2px 0 8px;color:var(--success,#2e9e5b)}
.uc-status.err{color:var(--danger,#d82c20)}
.uc-notes{white-space:pre-wrap;word-break:break-word;font-size:12px;line-height:1.6;background:var(--surface);border:1px solid var(--border-soft);border-radius:10px;padding:12px 14px;margin:0 0 12px;max-height:260px;overflow:auto}
.uc-progress{display:flex;align-items:center;gap:10px;padding:2px 0 10px}
.uc-bar{flex:1;height:6px;border-radius:3px;background:var(--border-soft);overflow:hidden}
.uc-fill{height:100%;background:var(--primary);transition:width .2s}
.uc-empty{padding:4px 0 10px}
.uc-log{display:flex;align-items:center;gap:12px;padding:10px 0;border-top:1px solid var(--border-soft);font-size:12.5px}
.uc-log-name{flex:1;min-width:0;text-align:left;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--text)}
.uc-log-name:hover{color:var(--primary)}
.uc-log-actions{display:flex;gap:2px;flex:none}
.uc-log-body{margin-top:8px}
.mono{font-family:ui-monospace,Menlo,Consolas,monospace}
</style>
