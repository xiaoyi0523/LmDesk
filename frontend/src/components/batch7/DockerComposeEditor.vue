<template>
  <div class="docker-compose-editor">
    <div class="docker-compose-editor-toolbar">
      <div class="title">
        <v-icon size="18" color="#2496ED">mdi-docker</v-icon>
        <span :title="$t('Compose 绑定上方所选 Docker 连接（远程连接自动走 ssh/tcp 上下文，registry 代理同步注入）；未绑定时走本机 CLI 上下文。取消 up 会回滚本次新建资源。')">Docker Compose</span>
        <template v-if="real">
          <input v-model="filePath" class="lm-input mono compose-file-select" :placeholder="$t('compose 文件路径，如 /opt/app/docker-compose.yml')" @keyup.enter="loadFile">
          <button class="lm-btn" :disabled="loading || !filePath.trim()" @click="loadFile"><v-icon size="15">mdi-folder-open-outline</v-icon>{{ loading ? $t('载入中…') : $t('载入') }}</button>
        </template>
        <select v-else v-model="file" class="lm-input compose-file-select" @change="loadFile">
          <option v-for="f in files" :key="f" :value="f">{{ f }}</option>
        </select>
        <span v-if="dirty" class="dirty-dot" :title="$t('未保存')"></span>
      </div>
      <div class="btn-group">
        <button class="lm-btn" :disabled="saving || (!dirty && !real)" @click="save"><v-icon size="15">mdi-content-save-outline</v-icon>{{ saving ? $t('保存中…') : $t('保存') }}</button>
        <button class="lm-btn primary" :disabled="running" @click="run('up')"><v-icon size="15">mdi-play-circle-outline</v-icon>up</button>
        <button class="lm-btn" :disabled="running" @click="run('down')"><v-icon size="15">mdi-power</v-icon>down</button>
        <button class="lm-btn" :disabled="running" @click="run('restart')"><v-icon size="15">mdi-restart</v-icon>restart</button>
        <button class="lm-btn" :disabled="running" @click="run('stop')"><v-icon size="15">mdi-stop-circle-outline</v-icon>stop</button>
        <button class="lm-btn" :disabled="running" @click="run('pull')"><v-icon size="15">mdi-download-box-outline</v-icon>pull</button>
        <button class="lm-btn" :disabled="running" @click="run('build')">build</button>
        <button class="lm-btn" :disabled="running" @click="run('ps')">ps</button>
        <button class="lm-btn" :disabled="running" @click="run('logs')">logs</button>
        <button class="lm-btn" :disabled="running" @click="run('config')">{{ $t('校验') }}</button>
        <button class="lm-btn" :disabled="!dirty" :title="$t('保存前查看修改差异')" @click="showDiff">
          <v-icon size="15">mdi-file-compare</v-icon>{{ $t('差异预览') }}</button>
        <button class="lm-btn" :title="$t('配置审查')" @click="reviewCompose">
          <v-icon size="15">mdi-creation-outline</v-icon>{{ $t('配置审查') }}</button>
      </div>
    </div>

    <div class="compose-params">
      <input v-model="params.project_name" class="lm-input mono" :placeholder="$t('项目名（可选）')">
      <input v-model="params.servicesText" class="lm-input mono" :placeholder="$t('服务（逗号分隔，可选）')">
      <input v-model="params.profilesText" class="lm-input mono" :placeholder="$t('profiles（逗号分隔）')">
      <input v-model="params.extraFilesText" class="lm-input mono" :placeholder="$t('额外 compose 文件（逗号分隔）')">
      <input v-model="params.env_file" class="lm-input mono" :placeholder="$t('env 文件路径（可选）')">
      <select v-model="params.build_policy" class="lm-input">
        <option value="">{{ $t('构建：自动') }}</option><option value="always">{{ $t('构建：总是') }}</option><option value="never">{{ $t('构建：从不') }}</option>
      </select>
      <select v-model="params.pull_policy" class="lm-input">
        <option value="">{{ $t('拉取：自动') }}</option><option value="always">{{ $t('拉取：总是') }}</option><option value="missing">{{ $t('拉取：缺失时') }}</option><option value="never">{{ $t('拉取：从不') }}</option>
      </select>
      <label><input type="checkbox" v-model="params.remove_volumes"> {{ $t('down 删卷') }}</label>
      <select v-model="params.remove_images" class="lm-input">
        <option value="">{{ $t('down 不删镜像') }}</option><option value="local">{{ $t('down 删本地镜像') }}</option><option value="all">{{ $t('down 删全部镜像') }}</option>
      </select>
      <label><input type="checkbox" v-model="params.remove_orphans"> {{ $t('移除孤儿') }}</label>
      <label><input type="checkbox" v-model="params.log_follow"> {{ $t('logs 跟随') }}</label>
      <input v-model.number="params.log_tail" type="number" class="lm-input mono" :placeholder="$t('logs 行数')">
    </div>
    <LmDialog v-if="diffOpen" :title="$t('Compose 修改差异')" :width="760"
      @close="closeDiff(false)">
      <div class="diff-summary">{{ $t('新增 {0} 行 · 删除 {1} 行', [diff.added, diff.removed]) }}
        <span v-if="diff.truncated" class="muted">{{ $t('（文件过大，整段对比）') }}</span></div>
      <div class="diff-body mono">
        <template v-for="(r, i) in displayRows" :key="i">
        <div v-if="r.kind === 'gap'" class="diff-row gap">
          <span class="diff-no"></span><span class="diff-no"></span>
          <span class="diff-sign">…</span>
          <span class="diff-text muted">{{ $t('省略 {0} 行未改动', [r.count]) }}</span>
        </div>
        <div v-else class="diff-row" :class="r.kind">
          <span class="diff-no">{{ r.oldNo ?? '' }}</span>
          <span class="diff-no">{{ r.newNo ?? '' }}</span>
          <span class="diff-sign">{{ r.kind === 'add' ? '+' : r.kind === 'del' ? '−' : ' ' }}</span>
          <span class="diff-text">{{ r.text }}</span>
        </div>
        </template>
        <div v-if="!diff.added && !diff.removed" class="muted">{{ $t('与已保存内容无差异') }}</div>
      </div>
      <template #footer>
        <button class="lm-btn" @click="closeDiff(false)">{{ $t('返回编辑') }}</button>
        <button class="lm-btn primary" :disabled="!diff.added && !diff.removed"
          @click="closeDiff(true)">{{ $t('确认保存') }}</button>
      </template>
    </LmDialog>
    <div class="docker-compose-editor-container lm-card">
      <div ref="editorEl" class="code-editor"></div>
    </div>

    <div class="divider" :title="$t('拖动调整日志高度')" @mousedown="startDrag"></div>

    <div class="log-view lm-card" :style="{ height: logHeight + 'px' }">
      <div class="log-head">
        <span><v-icon size="15">mdi-text-box-outline</v-icon> {{ $t('执行日志') }}</span>
        <span v-if="running" class="muted">{{ $t('正在执行 docker compose {0}…', [currentCmd]) }}</span>
        <span v-else-if="lastResult" class="muted">{{ lastResult }}</span>
        <span class="spacer"></span>
        <button class="lm-btn sm-btn" :disabled="!running" @click="cancelRun">{{ $t('取消') }}</button>
        <button class="lm-icon-btn" :title="$t('清空日志')" @click="logs = []"><v-icon size="15">mdi-trash-can-outline</v-icon></button>
      </div>
      <div ref="logBody" class="log-body mono">
        <div v-for="(l, i) in logs" :key="i" :class="l.kind">{{ l.text }}</div>
        <div v-if="!logs.length" class="muted">{{ real ? $t('填好 compose 文件路径点载入，up / down 输出在此查看') : $t('点击 up / down / restart / stop / pull 后在此查看输出') }}</div>
      </div>
    </div>
  </div>
</template>

<script setup>
import { friendlyError } from '../../utils/errors.js'
import { ref, computed, onMounted, onUnmounted, nextTick } from 'vue'
import { inTauriEnv, composeRead, composeWrite, composeAction, composeCancel } from '../../api/tauri.js'
import { onComposeOutput } from '../../api/remote-ext.js'
import { rawOf } from '../../api/real.js'
import { EditorView, lineNumbers, highlightActiveLine, highlightActiveLineGutter, keymap } from '@codemirror/view'
import { EditorState } from '@codemirror/state'
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { StreamLanguage, syntaxHighlighting, HighlightStyle, indentOnInput, bracketMatching } from '@codemirror/language'
import { tags } from '@lezer/highlight'
import { t as $t } from '../../locales/index.js'
import { runAiAction } from '../ai-inline/ai-inline.js'
import LmDialog from '../shared/LmDialog.vue'
import { diffLines } from './docker-features.js'

const props = defineProps({ asset: Object, preview: Boolean })
const real = computed(() => inTauriEnv())
const filePath = ref('/opt/lmdesk/docker-compose.yml')
const loading = ref(false); const saving = ref(false)

const files = ['/opt/lmdesk/docker-compose.yml', '/opt/lmdesk/docker-compose.override.yml', '/srv/order/docker-compose.prod.yml']
const file = ref(files[0])
const contents = {
  [files[0]]: `services:
  web:
    image: nginx:1.27-alpine
    container_name: lmdesk-web
    restart: unless-stopped
    ports:
      - "80:80"
      - "443:443"
    volumes:
      - ./nginx/conf.d:/etc/nginx/conf.d:ro
      - lmdesk-uploads:/usr/share/nginx/html/uploads
    depends_on:
      - api
    networks:
      - lmdesk-net

  api:
    image: order-api:2.1.6
    container_name: order-api
    restart: unless-stopped
    environment:
      TZ: Asia/Shanghai
      DB_HOST: mysql-main
      REDIS_HOST: redis-cache
    ports:
      - "8080:8080"
    depends_on:
      - mysql
      - redis
    networks:
      - lmdesk-net

  mysql:
    image: mysql:8.0.36
    container_name: mysql-main
    restart: unless-stopped
    command: --default-authentication-plugin=mysql_native_password
    environment:
      MYSQL_ROOT_PASSWORD: "******"
    volumes:
      - mysql-data:/var/lib/mysql
    networks:
      - lmdesk-net

  redis:
    image: redis:7.2-alpine
    container_name: redis-cache
    restart: unless-stopped
    command: redis-server --appendonly yes
    volumes:
      - redis-data:/data
    networks:
      - lmdesk-net

volumes:
  mysql-data:
  redis-data:
  lmdesk-uploads:

networks:
  lmdesk-net:
    driver: bridge
`,
  [files[1]]: `services:
  api:
    environment:
      LOG_LEVEL: debug
    ports:
      - "18080:8080"
`,
  [files[2]]: `services:
  worker:
    image: order-worker:2.1.6
    container_name: worker-1
    restart: "no"
    environment:
      TZ: Asia/Shanghai
      QUEUE: orders
    networks:
      - lmdesk-net

networks:
  lmdesk-net:
    external: true
`,
}

// 轻量 YAML 流式高亮（无 lang-yaml 包时自写 tokenizer）
const yamlLang = StreamLanguage.define({
  token(stream) {
    if (stream.sol() && stream.match(/\s*#.*/)) return 'comment'
    if (stream.sol() && stream.match(/\s*(-\s+)?[A-Za-z0-9_.-]+(?=\s*:)/)) return 'propertyName'
    if (stream.match(/\s+/)) return null
    if (stream.match(/#.*/)) return 'comment'
    if (stream.match(/"([^"\\]|\\.)*"/) || stream.match(/'[^']*'/)) return 'string'
    if (stream.match(/^-{3}\b/)) return 'meta'
    if (stream.match(/:/)) return 'punctuation'
    if (stream.match(/-(?=\s)/)) return 'punctuation'
    if (stream.match(/\b(true|false|null|yes|no|on|off)\b/i)) return 'bool'
    if (stream.match(/\b\d+(\.\d+)?\b/)) return 'number'
    if (stream.match(/[*&][A-Za-z0-9_-]+/)) return 'variableName'
    stream.next()
    return null
  },
  languageData: { commentTokens: { line: '#' } },
})
const yamlHighlight = HighlightStyle.define([
  { tag: tags.propertyName, color: 'var(--primary)', fontWeight: '600' },
  { tag: tags.string, color: '#2E9E5B' },
  { tag: tags.number, color: '#D9930D' },
  { tag: tags.bool, color: '#8E44AD' },
  { tag: tags.comment, color: 'var(--muted)', fontStyle: 'italic' },
  { tag: tags.punctuation, color: 'var(--muted)' },
  { tag: tags.meta, color: 'var(--muted)' },
  { tag: tags.variableName, color: '#D64545' },
])
const editorTheme = EditorView.theme({
  '&': { height: '100%', fontSize: '12.5px', backgroundColor: 'var(--editor)', color: 'var(--text)' },
  '.cm-content': { fontFamily: '"JetBrainsMono",ui-monospace,Menlo,Consolas,monospace', padding: '10px 0', caretColor: 'var(--primary)' },
  '.cm-gutters': { backgroundColor: 'var(--surface-2)', color: 'var(--muted)', border: 'none', borderRight: '1px solid var(--border-soft)' },
  '.cm-activeLine': { backgroundColor: 'var(--hover)' },
  '.cm-activeLineGutter': { backgroundColor: 'var(--active)' },
  '&.cm-focused': { outline: 'none' },
  '.cm-selectionBackground, &.cm-focused .cm-selectionBackground': { backgroundColor: 'var(--primary-soft)' },
})

const editorEl = ref(null)
let view = null
function reviewCompose() {
  const doc = view?.state.doc.toString() || ''
  const sel = view ? view.state.sliceDoc(view.state.selection.main.from,
    view.state.selection.main.to).trim() : ''
  runAiAction('docker.compose', { text: sel || doc, asset: props.asset,
    objectName: real.value ? filePath.value : file.value, selection: sel || doc })
}
const dirty = ref(false)
const originalContent = ref('')
const diffOpen = ref(false)
const diff = ref({ rows: [], added: 0, removed: 0, truncated: false })
let diffResolver = null
// 只展示改动行 ±3 行上下文，长段未改动折叠
const displayRows = computed(() => {
  const rows = diff.value.rows
  const keep = new Set()
  rows.forEach((r, i) => {
    if (r.kind !== 'same')
      for (let j = Math.max(0, i - 3); j <= Math.min(rows.length - 1, i + 3); j++)
        keep.add(j)
  })
  if (!keep.size) return rows.slice(0, 20)
  const out = []
  let gap = 0
  rows.forEach((r, i) => {
    if (keep.has(i)) {
      if (gap) { out.push({ kind: 'gap', count: gap }); gap = 0 }
      out.push(r)
    } else gap++
  })
  if (gap) out.push({ kind: 'gap', count: gap })
  return out
})
function showDiff() {
  diff.value = diffLines(originalContent.value,
    view?.state.doc.toString() || '')
  diffOpen.value = true
  return new Promise((resolve) => { diffResolver = resolve })
}
function closeDiff(confirmed) {
  diffOpen.value = false
  diffResolver?.(confirmed)
  diffResolver = null
  if (confirmed) doSave()
}
function createEditor(doc) {
  originalContent.value = doc
  if (view) view.destroy()
  view = new EditorView({
    parent: editorEl.value,
    state: EditorState.create({
      doc,
      extensions: [
        lineNumbers(), highlightActiveLine(), highlightActiveLineGutter(),
        history(), indentOnInput(), bracketMatching(),
        keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
        yamlLang, syntaxHighlighting(yamlHighlight), editorTheme,
        EditorView.updateListener.of(u => { if (u.docChanged) dirty.value = true }),
      ],
    }),
  })
}
async function loadFile() {
  if (real.value) {
    const path = filePath.value.trim(); if (!path || loading.value) return
    loading.value = true
    try {
      const content = await composeRead(path)
      dirty.value = false
      createEditor(typeof content === 'string' ? content : String(content ?? ''))
      lastResult.value = ''
      pushLog('ok', $t('已载入 ') + path)
    } catch (e) {
      if (!view) createEditor('')
      lastResult.value = $t('载入失败')
      pushLog('err', $t('载入失败 ') + path + '：' + friendlyError(e))
    } finally { loading.value = false }
    return
  }
  dirty.value = false; createEditor(contents[file.value]); pushLog('info', $t('已打开 ') + file.value)
}
async function save() {
  // 保存前差异预览：有改动先 diff 确认，无改动直接保存
  const current = view?.state.doc.toString() || ''
  if (current !== originalContent.value) {
    const confirmed = await showDiff()
    // closeDiff(true) 已触发 doSave；此处等其结果
    return confirmed ? lastSavePromise : false
  }
  return doSave()
}
let lastSavePromise = null
function doSave() {
  lastSavePromise = doSaveInner()
  return lastSavePromise
}
async function doSaveInner() {
  if (real.value) {
    const path = filePath.value.trim(); if (!path || saving.value) return false
    saving.value = true
    try {
      await composeWrite(path, view.state.doc.toString())
      originalContent.value = view.state.doc.toString()
      dirty.value = false
      pushLog('ok', $t('已保存 ') + path)
      return true
    } catch (e) {
      lastResult.value = $t('保存失败')
      pushLog('err', $t('保存失败 ') + path + '：' + friendlyError(e))
      return false
    } finally { saving.value = false }
  }
  contents[file.value] = view.state.doc.toString()
  originalContent.value = contents[file.value]
  dirty.value = false
  pushLog('ok', $t('已保存 ') + file.value)
  return true
}

// 执行模拟
const running = ref(false); const currentCmd = ref(''); const lastResult = ref('')
const params = ref({
  project_name: '', servicesText: '', profilesText: '', extraFilesText: '',
  env_file: '', build_policy: '', pull_policy: '', remove_volumes: false,
  remove_images: '', remove_orphans: false, log_follow: false, log_tail: 200,
})
function composeOptions() {
  const split = (t) => t.split(',').map(v => v.trim()).filter(Boolean)
  return {
    project_name: params.value.project_name.trim() || null,
    services: split(params.value.servicesText),
    profiles: split(params.value.profilesText),
    extra_files: split(params.value.extraFilesText),
    env_file: params.value.env_file.trim() || null,
    build_policy: params.value.build_policy,
    pull_policy: params.value.pull_policy,
    remove_volumes: params.value.remove_volumes,
    remove_images: params.value.remove_images,
    remove_orphans: params.value.remove_orphans,
    log_follow: params.value.log_follow,
    log_tail: params.value.log_tail || 200,
    detach: true,
    rollback_on_cancel: true,
  }
}
const logs = ref([]); const logBody = ref(null); const logHeight = ref(170)
let timers = []
function pushLog(kind, text) {
  logs.value.push({ kind, text })
  nextTick(() => { if (logBody.value) logBody.value.scrollTop = logBody.value.scrollHeight })
}
const scripts = {
  up: ['[+] Running 5/5', ' ✔ Network lmdesk-net        Created', ' ✔ Container redis-cache     Started', ' ✔ Container mysql-main      Started', ' ✔ Container order-api       Started', ' ✔ Container lmdesk-web      Started'],
  down: ['[+] Running 5/5', ' ✔ Container lmdesk-web      Removed', ' ✔ Container order-api       Removed', ' ✔ Container mysql-main      Removed', ' ✔ Container redis-cache     Removed', ' ✔ Network lmdesk-net        Removed'],
  restart: ['[+] Restarting 4/4', ' ✔ Container redis-cache     Started', ' ✔ Container mysql-main      Started', ' ✔ Container order-api       Started', ' ✔ Container lmdesk-web      Started'],
  stop: ['[+] Stopping 4/4', ' ✔ Container lmdesk-web      Stopped', ' ✔ Container order-api       Stopped', ' ✔ Container mysql-main      Stopped', ' ✔ Container redis-cache     Stopped'],
  pull: ['[+] Pulling 4/4', ' ✔ web Pulled', ' ✔ api Pulled', ' ✔ mysql Pulled', ' ✔ redis Pulled'],
}
async function run(cmd) {
  if (real.value) {
    if (dirty.value && !(await save())) { pushLog('err', $t('保存失败，已取消执行 ') + cmd); return }
    const path = filePath.value.trim(); if (!path) { pushLog('err', $t('请先填写 compose 文件路径')); return }
    running.value = true; currentCmd.value = cmd; lastResult.value = ''
    pushLog('cmd', '$ docker compose -f ' + path + ' ' + cmd + (cmd === 'up' ? ' -d' : ''))
    const unlisten = await onComposeOutput((p) => pushLog(p.kind === 'stderr' ? 'err' : 'info', p.line))
    try {
      const out = await composeAction(path, cmd, { options: composeOptions(), asset: rawOf(props.asset) })
      // 流式事件已逐行显示；无事件时兜底显示全文
      if (!logs.value.length || logs.value[logs.value.length - 1].kind === 'cmd') {
        const text = typeof out === 'string' ? out : out == null ? '' : JSON.stringify(out, null, 2)
        text.split(/\r?\n/).filter(l => l.length).forEach(l => pushLog('info', l))
      }
      lastResult.value = $t('执行完毕'); pushLog('ok', $t('执行完毕'))
    } catch (e) {
      lastResult.value = $t('执行失败')
      pushLog('err', $t('执行失败：') + friendlyError(e))
    } finally { running.value = false; unlisten?.() }
    return
  }
  if (dirty.value) save()
  running.value = true; currentCmd.value = cmd; lastResult.value = ''
  pushLog('cmd', '$ docker compose -f ' + file.value.split('/').pop() + ' ' + cmd + (cmd === 'up' ? ' -d' : ''))
  const lines = scripts[cmd]
  lines.forEach((line, i) => {
    timers.push(setTimeout(() => {
      pushLog(line.includes('✔') ? 'ok' : 'info', line)
      if (i === lines.length - 1) { running.value = false; lastResult.value = $t('执行完毕'); pushLog('ok', $t('执行完毕')) }
    }, 350 * (i + 1)))
  })
}
async function cancelRun() {
  if (real.value) {
    try { await composeCancel(filePath.value.trim()) } catch (e) { pushLog('err', $t('取消失败：') + friendlyError(e)) }
    return // run() 收到取消错误后收尾
  }
  timers.forEach(clearTimeout); timers = []
  running.value = false; lastResult.value = $t('已取消')
  pushLog('err', $t('已取消'))
}
// 分隔拖动
function startDrag(e) {
  const startY = e.clientY; const startH = logHeight.value
  const move = ev => { logHeight.value = Math.min(420, Math.max(90, startH - (ev.clientY - startY))) }
  const up = () => { removeEventListener('mousemove', move); removeEventListener('mouseup', up) }
  addEventListener('mousemove', move); addEventListener('mouseup', up)
}
function onEditorHotkey(e) { if (e.detail === 'save') save() }
onMounted(() => {
  addEventListener('lmdesk:hotkey', onEditorHotkey)
  if (real.value) { createEditor(''); loadFile() } else { createEditor(contents[file.value]); pushLog('info', $t('已打开 ') + file.value) }
})
onUnmounted(() => { removeEventListener('lmdesk:hotkey', onEditorHotkey); timers.forEach(clearTimeout); if (view) view.destroy() })
</script>

<style scoped>
.docker-compose-editor{height:100%;display:flex;flex-direction:column;padding:6px 0 0;min-height:0}
.compose-params{display:flex;flex-wrap:wrap;gap:6px;align-items:center;margin:0 12px 10px;font-size:12px}
.compose-params>*{flex:none}
.compose-params label{display:inline-flex;gap:5px;align-items:center;height:28px;padding:0 11px;border-radius:100px;background:var(--surface);border:1px solid var(--border-soft);cursor:pointer;white-space:nowrap}
.compose-params .lm-input{width:150px;height:28px;border-radius:100px;padding:0 12px}
.docker-compose-editor-toolbar{display:flex;justify-content:space-between;align-items:center;min-height:44px;padding:4px 12px 8px;flex:none;flex-wrap:wrap;gap:8px 14px}
.docker-compose-editor-toolbar .title{display:flex;align-items:center;gap:8px;font-size:15px;font-weight:650;flex-wrap:wrap;min-width:0}
.compose-file-select{width:300px;max-width:46vw;height:30px;border-radius:100px;padding:0 14px}
.dirty-dot{width:8px;height:8px;border-radius:50%;background:var(--warning)}
.btn-group{display:flex;gap:6px;flex-wrap:wrap;align-items:center}
.btn-group .lm-btn{border-radius:100px;height:30px;padding:0 14px}
.docker-compose-editor-container{overflow:hidden;margin:0 12px;flex:1;min-height:180px;border-radius:12px}
.code-editor{height:100%}
.code-editor :deep(.cm-editor){height:100%}
.divider{height:9px;flex:none;cursor:row-resize;display:flex;align-items:center;justify-content:center}
.divider::after{content:'';width:52px;height:3px;border-radius:2px;background:var(--border)}
.log-view{margin:0 12px 12px;flex:none;display:flex;flex-direction:column;overflow:hidden;border-radius:12px}
.log-head{display:flex;align-items:center;gap:10px;padding:9px 14px;border-bottom:1px solid var(--border-soft);font-weight:600;flex-wrap:wrap}
.log-head span:first-child{display:flex;gap:6px;align-items:center}
.spacer{flex:1}
.sm-btn{padding:3px 12px;font-size:12px;border-radius:100px}
.log-body{flex:1;overflow:auto;padding:8px 12px;font-size:12px;line-height:1.7;background:var(--terminal)}
.log-body .cmd{font-weight:700}
.log-body .ok{color:var(--success)}
.log-body .err{color:var(--danger)}
.log-body .info{color:var(--muted)}
.diff-summary{font-size:12px;color:var(--text-2);margin-bottom:8px}
.diff-body{max-height:52vh;overflow:auto;border:1px solid var(--border-soft);
  border-radius:8px;font-size:12px;line-height:1.6;padding:6px 0}
.diff-row{display:flex;gap:6px;padding:0 8px;white-space:pre}
.diff-row.add{background:var(--success-soft, rgba(46,158,91,.12))}
.diff-row.del{background:var(--danger-soft, rgba(214,69,69,.12))}
.diff-no{width:34px;flex:none;text-align:right;color:var(--text-2);user-select:none}
.diff-sign{width:12px;flex:none;user-select:none}
.diff-row.add .diff-sign{color:var(--success)}
.diff-row.del .diff-sign{color:var(--danger)}
.diff-text{flex:1}
</style>
