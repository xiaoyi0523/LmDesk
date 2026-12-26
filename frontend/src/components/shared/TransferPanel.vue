<template>
  <!-- 参考实现传输面板：560×474 浮层，状态页签 + 名称/连接/状态/信息 表 -->
  <Transition name="tp-pop">
    <div v-if="open" class="tp-mask" @click.self="emit('close')">
      <div class="tp-panel">
        <div class="tp-tabs">
          <div class="tp-tablist">
            <button v-for="t in tabs" :key="t.key" class="tp-tab" :class="{ on: tab === t.key }" @click="tab = t.key">
              {{ $t(t.label || '') }}<span v-if="count(t.key)" class="tp-count">{{ count(t.key) }}</span>
            </button>
          </div>
          <button class="tp-clear" :title="$t('清除已完成/失败')" @click="clearFinishedTransfers">{{ $t('清除') }}</button>
        </div>
        <div class="tp-head"><span class="c-name">{{ $t('名称') }}</span><span class="c-asset">{{ $t('连接') }}</span><span class="c-status">{{ $t('状态') }}</span><span class="c-info">{{ $t('信息') }}</span></div>
        <div class="tp-body">
          <div v-if="!rows.length" class="tp-empty">
            <v-icon size="64" class="tp-cloud">mdi-cloud-outline</v-icon>
            <div>{{ $t('暂无数据') }}</div>
          </div>
          <div v-for="t in rows" :key="t.id" class="tp-row"
            :class="{ hl: t.id === focusId }">
            <span class="c-name" :title="routeOf(t)">
              <v-icon size="15">{{ t.direction === 'upload' ? 'mdi-upload-outline' : 'mdi-download-outline' }}</v-icon>
              <span class="tp-namecol">
                <span class="tp-fname">{{ t.name }}</span>
                <span class="tp-route mono">{{ routeOf(t) }}</span>
              </span>
            </span>
            <span class="c-asset">{{ t.assetName }}</span>
            <span class="c-status">{{ statusText(t) }}
              <span v-if="t.snapshot?.conflictPolicy" class="tp-policy"
                :title="$t('同名冲突策略')">{{ policyText(t.snapshot.conflictPolicy) }}</span>
            </span>
            <span class="c-info">
              <template v-if="t.status === 'running'">
                <span class="tp-bar"><i :style="{ width: pct(t) + '%' }"></i></span>
                {{ pct(t) }}% · {{ fmtSize(t.transferred) }}/{{ fmtSize(t.total) }}<template v-if="t.speed"> · {{ fmtSize(t.speed) }}/s</template>
              </template>
              <template v-else-if="t.status === 'failed'"><span class="tp-err" :title="t.error">{{ t.error || $t('失败') }}</span></template>
              <template v-else-if="['paused','interrupted','cancelled'].includes(t.status) && t.error"><span :title="t.error">{{ t.error }}</span></template>
              <template v-else>{{ fmtSize(t.total || t.transferred) }}</template>
              <button v-if="t.status === 'running' || t.status === 'queued'" class="tp-act" :title="$t('暂停（可继续）')" @click="pauseTransfer(t)">
                <v-icon size="14">mdi-pause</v-icon>
              </button>
              <button v-if="speedAnomaly(t)" class="tp-act" :title="$t('速度解读')" @click="aiSpeed(t)">
                <v-icon size="14">mdi-creation-outline</v-icon>
              </button>
              <input v-if="['running','paused','interrupted'].includes(t.status)" type="number" min="0"
                class="lm-input tp-rate-in" :title="$t('单任务限速 KB/s（0 不限）')"
                :value="rateDraft[t.id] ?? Math.round((t.rateBps||0)/1024)"
                @change="e => applyRate(t, e.target.value)">
              <button v-if="['paused','interrupted','cancelled'].includes(t.status)" class="tp-act" :title="$t('继续（.part 续传）')" @click="resumeTransfer(t)">
                <v-icon size="14">mdi-play</v-icon>
              </button>
              <template v-if="t.status === 'failed'">
                <button class="tp-act" :title="$t('失败原因')" @click="aiFail(t)">
                  <v-icon size="14">mdi-creation-outline</v-icon>
                </button>
                <button class="tp-act" :title="$t('改目标路径后重试')"
                  @click="openRetarget(t)">
                  <v-icon size="14">mdi-folder-move-outline</v-icon>
                </button>
                <button v-for="a in transferFailureActions(t)" :key="a.key"
                  class="tp-act" :title="$t(a.label || '')" @click="failAction(t, a)">
                  <v-icon size="14">{{ a.icon }}</v-icon>
                </button>
              </template>
              <button v-if="['running','queued','paused','interrupted'].includes(t.status)" class="tp-act" :title="$t('取消（询问半成品去留）')" @click="cancelTransfer(t)">
                <v-icon size="14">mdi-close</v-icon>
              </button>
            </span>
          </div>
        </div>
      </div>
    </div>
  </Transition>
  <LmDialog v-if="retargetTask" :title="$t('改目标路径后重试')" :width="520"
    @close="retargetTask = null">
    <div class="tp-route mono" :title="routeOf(retargetTask)">{{ routeOf(retargetTask) }}</div>
    <label class="tp-field">{{ retargetTask.direction === 'download'
      ? $t('新本地目标路径') : $t('新远程目标路径（绝对路径）') }}
      <input v-model="retargetPath" class="lm-input mono" @keyup.enter="doRetarget">
    </label>
    <div v-if="retargetErr" class="tp-err">{{ retargetErr }}</div>
    <template #footer>
      <button class="lm-btn" @click="retargetTask = null">{{ $t('取消') }}</button>
      <button class="lm-btn primary" @click="doRetarget">{{ $t('改目标并重试') }}</button>
    </template>
  </LmDialog>
</template>
<script setup>
import { ref, computed, watch } from 'vue'
import { transferTasks, cancelTransfer, pauseTransfer, resumeTransfer, retryTransfer, retargetAndRetryTransfer, clearFinishedTransfers, fmtSize, restorePersistedTransfers, setTransferRate } from '../../api/transfers.js'
import LmDialog from './LmDialog.vue'
import { storage } from '../../utils/storage.js'
import { validateRetarget } from '../batch8/ssh-file-features.js'
import { t as $t } from '../../locales/index.js'
import { transferFailureActions } from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { auditAppend } from '../../api/safety-tasks.js'
import { runAiAction } from '../ai-inline/ai-inline.js'
const props = defineProps({ open: { type: Boolean, default: false } })
const focusId = ref('')
watch(() => props.open, (v) => {
  if (!v) return
  restorePersistedTransfers().catch(() => {})
  // 阶段 2 open-transfer 高亮：切失败页签并高亮目标行
  try {
    const f = storage.read('lmdesk-transfer-focus', null)
    if (f && Date.now() - (f.at || 0) < 60000) {
      if (f.transferId) { tab.value = 'failed'; focusId.value = f.transferId }
      else if (f.volumePath) tab.value = 'running'
    }
  } catch {}
}, { immediate: true })
// 阶段 2 传输失败三角：重试 confirm+审计 / 打开目标目录 / 问 AI
// 原位 AI：失败原因与重试策略草稿，应用仍走重试确认+审计
function aiFail(t) {
  runAiAction('transfer.failure', { title: $t('失败原因'), objectName: t.name, task: t,
    evidence: [{ label: $t('连接'), value: t.assetName || '—' }],
    applyLabel: $t('按策略重试'), onApply: () => failAction(t, { key: 'retry' }) })
}
function failAction(t, a) {
  if (a.key === 'retry') {
    dispatchEvent(new CustomEvent('lmdesk:confirm', { detail: {
      title: $t('重试传输'),
      msg: $t('重试「{0}」（{1} → {2}）。目标文件可能被覆盖，半成品会续传或重传。',
        [t.name, t.localPath || '-', t.remotePath || '-']),
      ok: () => {
        auditAppend({ project: '', asset_id: String(t.assetId || ''),
          asset_name: t.assetName || '', env: '', target: t.name,
          entrypoint: 'scene', action: 'transfer-retry',
          result: 'unknown', task_id: String(t.id || ''),
          source: 'transfer-panel:传输失败',
          detail: 'confirm-execute 已确认重试传输' }).catch(() => {})
        retryTransfer(t)
      },
    } }))
    return
  }
  if (a.intent) { dispatchSceneIntent(a.intent); emit('close') }
}
const rateDraft = ref({})
const speedAnomaly = (t) => t.status === 'running'
  && ((t.rateBps > 0 && t.speed >= t.rateBps * 0.9) || !t.speed || t.speed < 50 * 1024)
function aiSpeed(t) {
  runAiAction('transfer.speed', { task: t, peers: transferTasks, title: '速度解读',
    objectName: t.name, selection: t.error || '',
    evidence: [
      { label: $t('方向'), value: t.direction === 'upload' ? $t('上传') : $t('下载') },
      { label: $t('连接'), value: t.assetName || '—' },
      { label: $t('速度'), value: t.speed ? fmtSize(t.speed) + '/s' : '0 B/s' },
      { label: $t('限速'), value: t.rateBps ? fmtSize(t.rateBps) + '/s' : $t('不限速') },
      { label: $t('已传'), value: fmtSize(t.transferred) + ' / ' + fmtSize(t.total) },
    ],
    applyLabel: $t('预填限速框'),
    onApply: () => { rateDraft.value = { ...rateDraft.value, [t.id]: 0 } } })
}
async function applyRate(t, kb) {
  try { await setTransferRate(t, Math.max(0, Number(kb) || 0) * 1024) } catch {}
  const { [t.id]: _gone, ...rest } = rateDraft.value; rateDraft.value = rest
}
const routeOf = (t) => {
  const snap = t.snapshot
  const src = snap?.sourcePath || (t.direction === 'download' ? t.remotePath : t.localPath) || t.name
  const dst = snap?.targetPath || (t.direction === 'download' ? t.localPath : t.remotePath) || ''
  return dst ? `${src} → ${dst}` : src
}
const policyText = (p) => ({ skip: $t('跳过'), overwrite: $t('覆盖'),
  rename: $t('自动改名'), newer: $t('仅较新') })[p] || p
const retargetTask = ref(null)
const retargetPath = ref('')
const retargetErr = ref('')
function openRetarget(t) {
  retargetTask.value = t
  retargetPath.value = t.snapshot?.targetPath
    || (t.direction === 'download' ? t.localPath : t.remotePath) || ''
  retargetErr.value = ''
}
async function doRetarget() {
  const t = retargetTask.value
  if (!t) return
  const check = validateRetarget(t.direction, retargetPath.value,
    t.snapshot?.targetPath)
  if (!check.ok) {
    retargetErr.value = check.reason === 'remote-absolute'
      ? $t('远程目标须为绝对路径（以 / 开头）')
      : check.reason === 'same' ? $t('新目标与原目标相同')
      : $t('目标路径不能为空')
    return
  }
  retargetTask.value = null
  tab.value = 'running'
  await retargetAndRetryTransfer(t, check.path)
}
const emit = defineEmits(['close'])
const tabs = [
  { key: 'running', label: $t('进行中') }, { key: 'queued', label: $t('队列中') },
  { key: 'paused', label: $t('已暂停') }, { key: 'interrupted', label: $t('已中断') },
  { key: 'cancelled', label: $t('已取消') }, { key: 'failed', label: $t('失败') }, { key: 'done', label: $t('已完成') },
]
const tab = ref('running')
const count = (k) => transferTasks.filter(t => t.status === k).length
const rows = computed(() => transferTasks.filter(t => t.status === tab.value))
const pct = (t) => t.total ? Math.min(100, Math.round(t.transferred / t.total * 100)) : 0
const statusText = (t) => ({ running: $t('传输中'), queued: $t('队列中'), paused: $t('已暂停'), interrupted: $t('已中断'), cancelled: $t('已取消'), failed: $t('失败'), done: $t('已完成') })[t.status]
</script>
<style scoped>
.tp-mask{position:fixed;inset:0;z-index:1200}
.tp-panel{position:absolute;top:36px;right:12px;width:560px;height:474px;max-width:calc(100vw - 24px);
  background:var(--surface,#fff);border:1px solid var(--border);border-radius:8px;box-shadow:0 8px 32px rgba(0,0,0,.18);
  display:flex;flex-direction:column;padding:10px 12px;font-size:12px;color:var(--text);transform-origin:top right}
.tp-tabs{display:flex;align-items:center;gap:8px;padding:2px 0 10px}
.tp-tablist{flex:1;min-width:0;display:flex;align-items:center;gap:2px;flex-wrap:nowrap;overflow-x:auto;scrollbar-width:none}
.tp-tablist::-webkit-scrollbar{display:none}
.tp-tab{flex:none;white-space:nowrap;border:0;background:transparent;padding:5px 10px;border-radius:6px;font-size:12px;color:var(--text-2);cursor:pointer}
.tp-tab.on{background:var(--hover,rgba(0,0,0,.06));color:var(--text);font-weight:600}
.tp-count{margin-left:4px;font-size:11px;opacity:.7}
.tp-rate-in{width:64px;padding:2px 4px;font-size:11px}
.tp-clear{flex:none;white-space:nowrap;border:0;background:transparent;font-size:12px;color:var(--text-2);cursor:pointer}
.tp-head,.tp-row{display:flex;align-items:center;gap:8px;padding:0 8px}
.tp-head{height:30px;background:var(--surface-2,#f7f7f8);color:var(--text-2);border-radius:4px}
.tp-body{flex:1;overflow-y:auto}
.tp-row{min-height:36px;border-bottom:1px solid var(--border)}
.tp-row.hl{background:var(--hover,rgba(54,113,232,.08))}
.c-name{flex:1.6;min-width:0;display:flex;align-items:center;gap:6px}
.tp-fname{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.tp-namecol{flex:1;min-width:0;display:flex;flex-direction:column}
.tp-route{font-size:11px;color:var(--text-2);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.tp-policy{display:block;font-size:11px;color:var(--text-2)}
.tp-field{display:flex;flex-direction:column;gap:6px;font-size:12px;margin-top:10px}
.c-asset{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.c-status{width:64px;flex:none}
.c-info{flex:1.4;white-space:nowrap;font-size:11px;min-width:0;display:flex;align-items:center;gap:6px;color:var(--text-2)}
.tp-bar{width:64px;height:5px;border-radius:3px;background:var(--hover,rgba(0,0,0,.08));overflow:hidden;flex:none}
.tp-bar i{display:block;height:100%;background:var(--primary,#3671e8);transition:width .2s}
.tp-err{color:#d33;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.tp-act{border:0;background:transparent;cursor:pointer;color:var(--text-2);padding:2px}
.tp-empty{height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:8px;color:var(--text-2)}
.tp-cloud{opacity:.35}
</style>
<!-- 与右键菜单同款 keyframes；html.no-anim 下靠 theme 白名单恢复时长 -->
<style>
@keyframes tp-pop-in{from{opacity:0;transform:translateY(-8px) scale(.96)}to{opacity:1;transform:none}}
@keyframes tp-pop-out{from{opacity:1;transform:none}to{opacity:0;transform:translateY(-8px) scale(.96)}}
@keyframes tp-mask-fade-in{from{opacity:0}to{opacity:1}}
@keyframes tp-mask-fade-out{from{opacity:1}to{opacity:0}}
.tp-pop-enter-active{animation:tp-mask-fade-in .16s ease both}
.tp-pop-enter-active .tp-panel{animation:tp-pop-in .2s cubic-bezier(0,0,.2,1) both}
.tp-pop-leave-active{animation:tp-mask-fade-out .14s ease both;pointer-events:none}
.tp-pop-leave-active .tp-panel{animation:tp-pop-out .16s cubic-bezier(0,0,.2,1) both}
</style>
