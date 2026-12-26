<template>
  <LmDialog :title="$t('编辑远程文件') + ' · ' + entry.name" :width="720"
    @close="emit('close')">
    <div class="route mono" :title="path">{{ path }}</div>
    <div v-if="error" class="err">{{ error }}</div>
    <textarea v-model="content" class="lm-input editor mono" rows="16"
      :disabled="loading || saving" :placeholder="loading ? $t('加载中…') : ''"></textarea>
    <div v-if="conflict" class="conflict">
      <b>{{ $t('文件已被他人修改') }}</b>
      <span>{{ $t('打开时 {0} · {1}；现在 {2} · {3}',
        [fmtBytes(conflict.opened.bytes), fmtTime(conflict.opened.mtimeUnix),
         fmtBytes(conflict.current.bytes), fmtTime(conflict.current.mtimeUnix)]) }}</span>
    </div>
    <div v-else-if="unknownStat && !loading" class="hint">
      {{ $t('后端未返回大小/修改时间，保存前无法做冲突检测') }}</div>
    <template #footer>
      <button class="lm-btn ghost" @click="emit('terminal-vi')">
        {{ $t('改用终端 vi') }}</button>
      <span class="sp"></span>
      <template v-if="conflict">
        <button class="lm-btn" @click="emit('close')">{{ $t('放弃修改') }}</button>
        <button class="lm-btn" :disabled="saving" @click="saveAs">
          {{ $t('另存为冲突副本') }}</button>
        <button class="lm-btn danger" :disabled="saving" @click="save(true)">
          {{ $t('仍然覆盖') }}</button>
      </template>
      <template v-else>
        <button class="lm-btn" @click="emit('close')">{{ $t('取消') }}</button>
        <button class="lm-btn primary" :disabled="loading || saving"
          @click="save(false)">{{ saving ? $t('保存中…') : $t('保存') }}</button>
      </template>
    </template>
  </LmDialog>
</template>
<script setup>
import { ref, computed, onMounted } from 'vue'
import LmDialog from '../shared/LmDialog.vue'
import { rawOf } from '../../api/real.js'
import { sshExec, remoteFileOp } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'
import { editConflict, conflictCopyName } from './ssh-file-features.js'
import { quote } from './shell-files.js'

const props = defineProps({
  asset: { type: Object, default: null },
  real: Boolean,
  entry: { type: Object, required: true },
  // 模拟模式当前条目提供者：保存前再查，模拟他人改动也能检出
  mockCurrent: { type: Function, default: null },
})
const emit = defineEmits(['close', 'saved', 'terminal-vi'])
const path = computed(() => props.entry.path || props.entry.name)
const content = ref('')
const loading = ref(true)
const saving = ref(false)
const error = ref('')
const conflict = ref(null)
const unknownStat = ref(false)
let openedStat = {}

const fmtBytes = (n) => n == null ? $t('查不到') : n + ' B'
const fmtTime = (sec) => sec == null ? $t('查不到')
  : new Date(sec * 1000).toLocaleString('zh-CN', { hour12: false })

async function statNow() {
  if (!props.real) {
    const cur = props.mockCurrent?.() || props.entry
    return { bytes: cur.bytes ?? null, mtimeUnix: cur.mtimeUnix ?? null }
  }
  const raw = await remoteFileOp(rawOf(props.asset), 'stat', path.value)
  try {
    const e = JSON.parse(raw)
    return { bytes: e.size ?? null, mtimeUnix: e.mtime_unix ?? null }
  } catch { return { bytes: null, mtimeUnix: null } }
}
const b64decode = (s) => {
  const bin = atob(String(s).replace(/\s/g, ''))
  return new TextDecoder().decode(
    Uint8Array.from(bin, (c) => c.charCodeAt(0)))
}
const b64encode = (s) => {
  const bytes = new TextEncoder().encode(s)
  let bin = ''
  bytes.forEach((b) => { bin += String.fromCharCode(b) })
  return btoa(bin)
}
async function writeTo(targetPath) {
  if (!props.real) return
  const cmd = `printf %s ${quote(b64encode(content.value))}`
    + ` | base64 -d > ${quote(targetPath)}`
  const r = await sshExec(rawOf(props.asset), cmd)
  if (r?.exit_code !== 0)
    throw new Error((r?.stderr || $t('保存失败')).trim())
}
async function save(force) {
  saving.value = true; error.value = ''
  try {
    if (!force) {
      const check = editConflict(openedStat, await statNow())
      unknownStat.value = check.unknown
      if (check.conflict) { conflict.value = check; return }
    }
    await writeTo(path.value)
    emit('saved', { name: props.entry.name, path: path.value,
      bytes: new TextEncoder().encode(content.value).length,
      mtimeUnix: Math.floor(Date.now() / 1000) })
    emit('close')
  } catch (e) { error.value = String(e?.message || e) }
  finally { saving.value = false }
}
async function saveAs() {
  saving.value = true; error.value = ''
  try {
    const name = conflictCopyName(props.entry.name)
    const dir = path.value.slice(0, path.value.length
      - props.entry.name.length)
    await writeTo(dir + name)
    emit('saved', { name, path: dir + name, saveAs: true,
      bytes: new TextEncoder().encode(content.value).length,
      mtimeUnix: Math.floor(Date.now() / 1000) })
    emit('close')
  } catch (e) { error.value = String(e?.message || e) }
  finally { saving.value = false }
}
onMounted(async () => {
  try {
    openedStat = await statNow()
    unknownStat.value = openedStat.bytes == null
      && openedStat.mtimeUnix == null
    if ((openedStat.bytes || 0) > 1024 * 1024)
      throw new Error($t('文件超过 1MB，不在内置编辑器打开，请用终端 vi'))
    if (props.real) {
      const r = await sshExec(rawOf(props.asset),
        `base64 -- ${quote(path.value)}`)
      if (r?.exit_code !== 0)
        throw new Error((r?.stderr || $t('读取远程文件失败')).trim())
      content.value = b64decode(r.stdout || '')
    } else {
      content.value = `# ${props.entry.name}\n`
        + $t('# 浏览器模拟内容，桌面版读取远程真文件\n')
    }
  } catch (e) { error.value = String(e?.message || e) }
  finally { loading.value = false }
})
</script>
<style scoped>
.route{font-size:12px;color:var(--text-2);word-break:break-all;margin-bottom:8px}
.editor{width:100%;font-size:12.5px;line-height:1.6;resize:vertical}
.err{color:var(--danger);font-size:12px;margin-bottom:8px;word-break:break-all}
.conflict{display:flex;flex-direction:column;gap:2px;margin-top:10px;
  padding:10px;border:1px solid var(--warning);border-radius:8px;
  font-size:12px;color:var(--text)}
.hint{font-size:12px;color:var(--text-2);margin-top:8px}
.sp{flex:1}
</style>
