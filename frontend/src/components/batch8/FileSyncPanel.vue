<template>
  <div class="file-panel-c">
    <div v-if="err" class="err">{{ err }}</div>
    <div v-if="notice" class="notice">{{ notice }}</div>

    <!-- FILE02 传输设置 -->
    <div class="sec">{{ $t('传输设置') }}</div>
    <div class="tools">
      <label>{{ $t('自动重试上限') }}<input v-model.number="settings.maxAutoRetries" type="number" class="lm-input num"></label>
      <label>{{ $t('带宽 MB/s（0 不限）') }}<input v-model.number="settings.bandwidthMbps" type="number" class="lm-input num"></label>
      <label>{{ $t('并发') }}<input v-model.number="settings.concurrency" type="number" class="lm-input num"></label>
      <label>{{ $t('同名冲突默认策略') }}<select v-model="settings.conflictPolicy" class="lm-input">
        <option value="skip">{{ $t('跳过') }}</option>
        <option value="overwrite">{{ $t('覆盖') }}</option>
        <option value="rename">{{ $t('自动改名') }}</option>
        <option value="newer">{{ $t('仅更新较新文件') }}</option>
      </select></label>
      <label class="chk"><input type="checkbox" v-model="settings.conflictPolicyRemember">{{ $t('同名直接按默认策略处理') }}</label>
      <button class="lm-btn" @click="saveSettings">{{ $t('保存设置') }}</button>
    </div>
    <div class="muted small">{{ $t('暂停保留临时文件可继续，取消清理临时文件；失败可手动重试，自动重试按上限退避') }}</div>

    <!-- FILE01/04 可续传拷贝与校验 -->
    <div class="sec">{{ $t('断点续传拷贝（本机）') }}</div>
    <input v-model="copySource" class="lm-input" :placeholder="$t('源文件路径')">
    <input v-model="copyTarget" class="lm-input" :placeholder="$t('目标文件路径')">
    <div class="tools">
      <button class="lm-btn primary" :disabled="busy || !copySource || !copyTarget" @click="resumableCopy">
        {{ $t('开始 / 继续传输') }}</button>
      <button class="lm-btn" :disabled="busy || !copyTarget" @click="resumeStatus">{{ $t('续传状态') }}</button>
    </div>
    <div class="muted small">{{ $t('先写临时文件并记录源身份与已确认偏移；源文件变化时拒绝拼接；SHA-256 校验通过后才替换原文件') }}</div>
    <pre v-if="copyResult" class="log mono">{{ copyResult }}</pre>

    <!-- FILE03 目录对比与同步 -->
    <div class="sec">{{ $t('目录对比与同步') }}</div>
    <input v-model="syncSource" class="lm-input" :placeholder="$t('源目录（本机）')">
    <input v-model="syncTarget" class="lm-input" :placeholder="$t('目标目录（本机）')">
    <div class="tools">
      <select v-model="syncMode" class="lm-input">
        <option value="one_way">{{ $t('单向增量') }}</option>
        <option value="two_way">{{ $t('双向同步') }}</option>
      </select>
      <label class="chk"><input type="checkbox" v-model="firstSync">{{ $t('首次同步（保留双方）') }}</label>
      <button class="lm-btn primary" :disabled="busy || !syncSource || !syncTarget" @click="makePlan">{{ $t('生成对比计划') }}</button>
      <button class="lm-btn" :disabled="busy || !plan" @click="executePlan">{{ $t('执行同步') }}</button>
      <button class="lm-btn ghost" :disabled="!plan" @click="aiSync">
        <v-icon size="13">mdi-creation-outline</v-icon>{{ $t('同步差异') }}</button>
    </div>
    <div v-if="plan" class="muted">
      {{ $t('新增 {0} · 覆盖 {1} · 删除 {2} · 冲突 {3} · 一致 {4}',
        [summary.add, summary.overwrite, summary.delete, summary.conflict, summary.skip]) }}
      <div v-for="n in plan.notes" :key="n" class="small">{{ n }}</div>
    </div>
    <div v-for="item in planItems" :key="item.rel_path" class="row-card">
      <div class="row-main">
        <span :class="'tag ' + item.action">{{ actionLabel(item.action) }}</span>
        <span class="mono">{{ item.rel_path }}</span>
        <span class="muted small">{{ $t(item.reason || '') }}</span>
      </div>
      <div v-if="item.action === 'conflict'" class="tools">
        <label class="chk"><input type="radio" v-model="item.choice" value="skip">{{ $t('跳过（保留双方）') }}</label>
        <label class="chk"><input type="radio" v-model="item.choice" value="rename">{{ $t('改名保留') }}</label>
        <label class="chk"><input type="radio" v-model="item.choice" value="overwrite">{{ $t('覆盖') }}</label>
      </div>
    </div>
    <pre v-if="syncResult" class="log mono">{{ syncResult }}</pre>

    <!-- FILE05 草稿与大日志 -->
    <div class="sec">{{ $t('远程编辑草稿') }}</div>
    <input v-model="draftPath" class="lm-input" :placeholder="$t('远端文件路径')">
    <textarea v-model="draftContent" class="lm-input area mono" rows="5"
      :placeholder="$t('草稿内容（自动保存到本机，含旧版本）')"></textarea>
    <div class="tools">
      <button class="lm-btn" :disabled="busy || !draftPath" @click="autosaveDraft">{{ $t('保存草稿') }}</button>
      <button class="lm-btn" :disabled="busy || !draftPath" @click="loadDraft">{{ $t('读取草稿') }}</button>
      <button class="lm-btn" :disabled="busy || !draft?.versions?.length" @click="restoreDraft">{{ $t('恢复上一版') }}</button>
    </div>
    <div v-if="draft" class="muted small">
      {{ $t('草稿更新于 {0}，旧版本 {1} 个', [fmtTime(draft.updated_at), draft.versions?.length || 0]) }}
    </div>
    <div class="sec">{{ $t('大日志分块查看') }}</div>
    <input v-model="bigLogPath" class="lm-input" :placeholder="$t('本机日志文件路径')">
    <div class="tools">
      <input v-model="bigLogKeyword" class="lm-input grow" :placeholder="$t('搜索关键词')">
      <button class="lm-btn" :disabled="busy || !bigLogPath" @click="readChunk">{{ $t('读下一块') }}</button>
      <button class="lm-btn" :disabled="busy || !bigLogPath || !bigLogKeyword" @click="searchLog">{{ $t('搜索定位') }}</button>
    </div>
    <div v-if="chunkInfo" class="muted small">{{ chunkInfo }}</div>
    <pre v-if="chunkText" class="log mono">{{ chunkText }}</pre>

    <!-- FILE06 服务器间传输 -->
    <div class="sec">{{ $t('服务器间传输') }}</div>
    <div class="muted small">
      {{ $t('当前连接为源服务器；直传需源端已配密钥免密，否则由你选择是否经本机中转（不会静默中转）') }}
    </div>
    <input v-model="relaySource" class="lm-input" :placeholder="$t('源服务器文件路径')">
    <input v-model="relayTargetPath" class="lm-input" :placeholder="$t('目标服务器文件路径')">
    <div class="tools">
      <input v-model="relayTargetHost" class="lm-input grow" :placeholder="$t('目标主机（直传）')">
      <input v-model="relayTargetUser" class="lm-input" :placeholder="$t('目标用户')">
      <input v-model.number="relayTargetPort" type="number" class="lm-input num" :placeholder="$t('端口')">
    </div>
    <div class="tools">
      <select v-model="relayTargetId" class="lm-input grow" @focus="loadTargetAssets">
        <option value="">{{ $t('中转目标连接（点开加载）') }}</option>
        <option v-for="a in targetAssets" :key="a.id" :value="a.id">{{ a.name }}（{{ a.host }}）</option>
      </select>
    </div>
    <div class="tools">
      <label class="chk"><input type="checkbox" v-model="sourceKeyAuth">{{ $t('源端已配密钥免密（直传）') }}</label>
      <label class="chk"><input type="checkbox" v-model="chooseRelay">{{ $t('选择本机中转') }}</label>
      <button class="lm-btn" :disabled="busy || !relaySource || !relayTargetPath" @click="makeTransferPlan">
        {{ $t('传输计划') }}</button>
      <button class="lm-btn primary" :disabled="busy || !real || !transferPlan" @click="runTransfer">
        {{ $t('执行传输') }}</button>
    </div>
    <pre v-if="transferResult" class="log mono">{{ transferResult }}</pre>
  </div>
</template>
<script setup>
import { ref, computed } from 'vue'
import { isReal, rawOf } from '../../api/real.js'
import { assetList } from '../../api/tauri.js'
import {
  fileRoadmap, loadTransferSettings, saveTransferSettings, summarizeSyncPlan,
} from '../../api/roadmap-c.js'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'
const props = defineProps({ asset: { type: Object, default: null } })
const real = computed(() => isReal(props.asset))
const busy = ref(false), err = ref(''), notice = ref('')
async function call(action, payload = {}) {
  busy.value = true; err.value = ''; notice.value = ''
  try { return await fileRoadmap(action, payload) }
  catch (e) { err.value = String(e?.message || e); throw e }
  finally { busy.value = false }
}
const fmtTime = ts => ts ? new Date(ts * 1000).toLocaleString('zh-CN', { hour12: false }) : '—'

// FILE02
const settings = ref(loadTransferSettings())
function saveSettings() {
  settings.value = saveTransferSettings(settings.value)
  notice.value = $t('传输设置已保存')
}
// FILE01/04
const copySource = ref(''), copyTarget = ref(''), copyResult = ref('')
async function resumableCopy() {
  const r = await call('resumable_copy', {
    source: copySource.value, target: copyTarget.value,
    bandwidth_bps: settings.value.bandwidthMbps * 1024 * 1024,
  }).catch(() => null)
  copyResult.value = r ? JSON.stringify(r, null, 2) : ''
}
async function resumeStatus() {
  const r = await call('resume_status', { target: copyTarget.value }).catch(() => null)
  copyResult.value = r ? JSON.stringify(r, null, 2) : ''
}
// FILE03
const syncSource = ref(''), syncTarget = ref(''), syncMode = ref('one_way'), firstSync = ref(true)
const plan = ref(null), syncResult = ref('')
const summary = computed(() => summarizeSyncPlan(plan.value))
const planItems = computed(() => (plan.value?.items || []).filter(i => i.action !== 'skip').slice(0, 200))
// 原位 AI：同步差异解读只读，冲突合并建议不自动改选择
function aiSync() {
  runAiAction('sync.diff', { title: $t('同步差异'),
    objectName: `${syncSource.value} → ${syncTarget.value}`,
    summary: summary.value, items: planItems.value,
    evidence: [{ label: $t('模式'), value: syncMode.value }] })
}
const actionLabel = a => ({
  add: $t('新增'), overwrite: $t('覆盖'), delete: $t('删除'), conflict: $t('冲突'), skip: $t('一致'),
}[a] || a)
async function makePlan() {
  plan.value = await call('sync_plan', {
    source_dir: syncSource.value, target_dir: syncTarget.value,
    mode: syncMode.value, first_sync: firstSync.value,
  }).catch(() => null)
}
async function executePlan() {
  const r = await call('sync_execute_local', {
    source_dir: syncSource.value, target_dir: syncTarget.value, plan: plan.value,
  }).catch(() => null)
  syncResult.value = r ? r.results.map(x => `${x.ok ? '✓' : '✗'} ${x.rel_path} ${x.detail}`).join('\n') : ''
}
// FILE05
const draftPath = ref(''), draftContent = ref(''), draft = ref(null)
const draftKey = computed(() => `${props.asset?.id || props.asset?.raw?.id || 'local'}:${draftPath.value}`)
async function autosaveDraft() {
  draft.value = await call('draft_autosave', {
    key: draftKey.value, remote_path: draftPath.value, base_sha256: '', content: draftContent.value,
  }).catch(() => null)
  if (draft.value) notice.value = $t('草稿已自动保存')
}
async function loadDraft() {
  draft.value = await call('draft_get', { key: draftKey.value }).catch(() => null)
  if (draft.value) draftContent.value = draft.value.content
  else err.value = $t('暂无该文件草稿')
}
async function restoreDraft() {
  draft.value = await call('draft_restore',
    { key: draftKey.value, index: (draft.value.versions.length - 1) }).catch(() => null)
  if (draft.value) draftContent.value = draft.value.content
}
const bigLogPath = ref(''), bigLogKeyword = ref(''), chunkText = ref(''), chunkInfo = ref('')
const chunkOffset = ref(0)
async function readChunk() {
  const r = await call('log_chunk',
    { path: bigLogPath.value, offset: chunkOffset.value, max_bytes: 256 * 1024 }).catch(() => null)
  if (r) {
    chunkText.value = r.text
    chunkOffset.value = r.eof ? 0 : r.next_offset
    chunkInfo.value = $t('偏移 {0} / 共 {1} 字节{2}', [r.offset, r.total_size, r.eof ? $t('（已到末尾，下次从头）') : ''])
  }
}
async function searchLog() {
  const r = await call('log_search',
    { path: bigLogPath.value, keyword: bigLogKeyword.value, limit: 100 }).catch(() => null)
  chunkInfo.value = r ? $t('命中 {0} 处，字节偏移：{1}', [r.offsets.length, r.offsets.join('、')]) : ''
}
// FILE06
const relaySource = ref(''), relayTargetPath = ref(''), relayTargetHost = ref('')
const relayTargetUser = ref(''), relayTargetPort = ref(22)
const sourceKeyAuth = ref(false), chooseRelay = ref(false)
const transferPlan = ref(null), transferResult = ref('')
const targetAssets = ref([]), relayTargetId = ref('')
async function loadTargetAssets() {
  if (targetAssets.value.length) return
  const list = await assetList(null).catch(() => null)
  targetAssets.value = (list || []).filter(a => a.kind === 'ssh')
}
async function makeTransferPlan() {
  transferPlan.value = await call('server_transfer_plan', {
    source_label: props.asset?.name || $t('源服务器'), source_path: relaySource.value,
    target_label: relayTargetHost.value || $t('目标服务器'), target_user: relayTargetUser.value,
    target_host: relayTargetHost.value, target_port: relayTargetPort.value,
    target_path: relayTargetPath.value,
    source_has_key_auth: sourceKeyAuth.value, user_chose_relay: chooseRelay.value,
  }).catch(() => null)
  transferResult.value = transferPlan.value ? JSON.stringify(transferPlan.value, null, 2) : ''
}
async function runTransfer() {
  if (transferPlan.value.mode === 'direct') {
    const r = await call('server_transfer_direct', {
      source_asset: rawOf(props.asset), source_path: relaySource.value,
      target_label: relayTargetHost.value, target_user: relayTargetUser.value,
      target_host: relayTargetHost.value, target_port: relayTargetPort.value,
      target_path: relayTargetPath.value,
    }).catch(() => null)
    transferResult.value = r ? JSON.stringify(r, null, 2) : ''
  } else {
    const target = targetAssets.value.find(a => a.id === relayTargetId.value)
    if (!target) { err.value = $t('请先选择中转目标连接'); return }
    const r = await call('server_transfer_relay', {
      source_asset: rawOf(props.asset), target_asset: target,
      source_path: relaySource.value, target_path: relayTargetPath.value,
    }).catch(() => null)
    transferResult.value = r ? JSON.stringify(r, null, 2) : ''
  }
}
</script>
<style scoped>
.file-panel-c{display:flex;flex-direction:column;gap:8px;font-size:12px}
.sec{font-weight:650;margin-top:8px}
.tools{display:flex;align-items:center;gap:6px;flex-wrap:wrap}
.grow{flex:1;min-width:100px}
.num{width:76px}
.area{width:100%;resize:vertical;padding:6px 8px}
.row-card{border:1px solid var(--border-soft);border-radius:8px;padding:7px 9px;display:flex;flex-direction:column;gap:3px}
.row-main{display:flex;gap:8px;align-items:center;flex-wrap:wrap}
.tag{padding:1px 7px;border-radius:8px;font-size:11px;background:var(--surface-2)}
.tag.add{color:#2E9E5B}.tag.overwrite{color:#3671E8}.tag.delete{color:var(--danger)}.tag.conflict{color:#D9930D}
.log{max-height:260px;overflow:auto;background:var(--surface-2);border-radius:8px;padding:8px;white-space:pre-wrap;word-break:break-all;font-size:11px}
.err{color:var(--danger);word-break:break-all}
.notice{color:#2E9E5B}
.chk{display:flex;align-items:center;gap:4px;color:var(--muted)}
.small{font-size:11px}
.mono{font-family:ui-monospace,Menlo,Consolas,monospace}
</style>
