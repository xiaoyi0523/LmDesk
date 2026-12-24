<template>
  <Transition name="lm-pop" @after-leave="emit('close')"><div v-if="shown" class="lm-mask" @click.self="close">
    <div class="lm-dialog scan-dialog">
      <div class="scan-head">
        <h3><v-icon size="18">mdi-radar</v-icon>{{ $t('扫描本机服务') }}</h3>
        <button class="lm-icon-btn" :title="$t('关闭')" @click="close"><v-icon size="17">mdi-close</v-icon></button>
      </div>
      <p class="muted scan-desc"> {{ $t('一键发现当前设备安装/运行的 MySQL、Docker、Redis 等本地服务。只扫描 127.0.0.1 与本机服务列表， 不扫描局域网，结果不上传。') }}{{ simulated ? $t('（浏览器模拟数据，真扫描在桌面端进行）') : '' }}
      </p>

      <div v-if="scanning" class="scan-progress">
        <div class="scan-stage"><span class="spinner"></span>{{ stage }}…</div>
        <div class="scan-bar"><div class="scan-bar-fill" :style="{width:percent+'%'}"></div></div>
        <div class="muted scan-pct">{{ percent }}%</div>
      </div>

      <p v-if="scanErr" class="lm-err" role="alert">{{ scanErr }}</p>

      <template v-if="!scanning && scanned">
        <div class="scan-summary muted"> {{ $t('共发现 {0} 个服务 · 运行中 {1} · 已安装未启动 {2}', [results.length, runningCount, results.length - runningCount]) }}
        </div>
        <div v-if="!results.length" class="scan-empty">
          <v-icon size="34" color="#9aa3ad">mdi-radar</v-icon>
          <p>{{ $t('没有发现本机服务') }}</p>
          <p class="muted">{{ $t('常见端口无应答、系统服务与配置文件里也没有匹配项。装好 MySQL / Redis / Docker 等服务后再扫一次。') }}</p>
        </div>
        <div v-else class="scan-list">
          <div v-for="(s,i) in results" :key="s.kind+'-'+(s.port||s.host)" class="scan-card lm-card">
            <v-icon size="26" :color="typeColor[displayType(s)]||'#888'">{{ typeIcon[displayType(s)]||'mdi-database' }}</v-icon>
            <div class="scan-main">
              <div class="scan-name">
                {{ s.display_name }}
                <span v-if="s.version" class="muted mono">{{ s.version }}</span>
                <span class="lm-tag" :class="s.status==='running'?'ok':'off'">{{ s.status==='running'?$t('运行中'):$t('已安装未启动') }}</span>
                <span v-if="s.confidence==='confirmed'" class="lm-tag ok">{{ $t('协议已确认') }}</span>
                <span v-else-if="s.confidence==='probable'" class="lm-tag warn">{{ $t('疑似') }}</span>
                <span v-if="s.existing_asset_name" class="lm-tag">{{ $t('已导入：{0}', [s.existing_asset_name]) }}</span>
              </div>
              <div class="muted scan-meta mono">{{ s.host }}{{ s.port?':'+s.port:'' }}<template v-if="s.default_username"> {{ $t('· 用户 {0}', [s.default_username]) }}</template></div>
              <div v-if="s.detail" class="muted scan-detail">{{ $t(s.detail || '') }}</div>
              <div class="scan-sources">
                <span v-for="src in s.sources" :key="src" class="lm-tag">{{ src }}</span>
              </div>
            </div>
            <div class="scan-actions">
              <input v-if="!s.existing_asset_name && needsPassword(s)" v-model="passwords[i]" type="password"
                     class="lm-input scan-pwd" :placeholder="$t('密码（可选）')" autocomplete="off">
              <button v-if="s.existing_asset_name" class="lm-btn" disabled>{{ $t('已存在') }}</button>
              <button v-else-if="imported[i]" class="lm-btn" disabled><v-icon size="14">mdi-check</v-icon>{{ $t('已导入') }}</button>
              <button v-else class="lm-btn primary" :disabled="importing===i" @click="importOne(s,i)">
                {{ importing===i?$t('导入中…'):$t('一键导入') }}
              </button>
            </div>
          </div>
        </div>
      </template>

      <div class="lm-actions scan-foot">
        <button class="lm-btn" :disabled="scanning" @click="startScan">
          <v-icon size="15">mdi-refresh</v-icon>{{ scanned?$t('重新扫描'):$t('开始扫描') }}
        </button>
        <button v-if="importableCount" class="lm-btn primary" :disabled="scanning || importingAll" @click="importAll">
          {{ importingAll?$t('导入中…'):$t('全部导入（{0}）', [importableCount]) }}
        </button>
        <button class="lm-btn" @click="close">{{ $t('关闭') }}</button>
      </div>
    </div>
  </div></Transition>
</template>
<script setup>
import { ref, reactive, computed, onMounted, onUnmounted } from 'vue'
import { typeIcon, typeColor } from '../../mock/data.js'
import { friendlyError } from '../../utils/errors.js'
import { inTauriEnv, localServiceScan, assetCreate, onEvent } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ existing: { type: Array, default: () => [] } })
const emit = defineEmits(['close', 'imported'])
const shown = ref(true)
function close(){ shown.value = false } // 退场后 after-leave 才 emit close

const simulated = !inTauriEnv()
const scanning = ref(false)
const scanned = ref(false)
const stage = ref('')
const percent = ref(0)
const scanErr = ref('')
const results = ref([])
const passwords = reactive({})
const imported = reactive({})
const importing = ref(-1)
const importingAll = ref(false)

const runningCount = computed(() => results.value.filter(s => s.status === 'running').length)
const importableCount = computed(() =>
  results.value.filter((s, i) => !s.existing_asset_name && !imported[i]).length)

const kindType = {mysql:'MySQL',postgres:'PostgreSQL',redis:'Redis',mongo:'MongoDB',sql_server:'SQLServer',clickhouse:'ClickHouse',elasticsearch:'Elasticsearch',cassandra:'Cassandra',doris:'Doris',starrocks:'StarRocks',tdengine:'TDengine',docker:'Docker',ssh:'SSH',ftp:'SFTP',telnet:'Telnet'}
function displayType(s){ return s.display_name === 'MariaDB' ? 'MariaDB' : (kindType[s.kind] || s.display_name) }
function needsPassword(s){ return !['docker','ssh','ftp'].includes(s.kind) && s.status === 'running' }

// 已存在兜底标注：后端未解锁时用前端已有连接比对
function annotateExisting(list){
  return list.map(s => {
    if (s.existing_asset_name) return s
    const found = props.existing.find(a => {
      const raw = a.raw || a
      if (raw.kind !== s.kind) return false
      return s.port ? raw.port === s.port : raw.host === s.host
    })
    return found ? { ...s, existing_asset_name: (found.raw || found).name } : s
  })
}

const mockResults = [
  {kind:'mysql',display_name:'MySQL',version:'8.0.46',host:'127.0.0.1',port:3306,status:'running',confidence:'confirmed',sources:[$t('端口探测'),$t('系统服务'),$t('进程')],detail:$t('MySQL 协议握手，版本 8.0.46'),default_username:'root',existing_asset_name:null},
  {kind:'redis',display_name:'Redis',version:'7.2.4',host:'127.0.0.1',port:6379,status:'running',confidence:'confirmed',sources:[$t('端口探测'),$t('配置文件')],detail:$t('Redis PING 应答 PONG'),default_username:null,existing_asset_name:null},
  {kind:'docker',display_name:'Docker',version:'24.0.7',host:'/var/run/docker.sock',port:null,status:'running',confidence:'confirmed',sources:['Docker Socket',$t('系统服务')],detail:$t('Docker socket /var/run/docker.sock，API 应答'),default_username:null,existing_asset_name:null},
  {kind:'postgres',display_name:'PostgreSQL',version:null,host:'127.0.0.1',port:5432,status:'installed',confidence:'installed',sources:[$t('系统服务'),$t('配置文件')],detail:$t('系统服务 postgresql（未启动）'),default_username:'postgres',existing_asset_name:null},
]

let offProgress = null
onMounted(async () => {
  if (inTauriEnv()) {
    offProgress = await onEvent('local-scan-progress', p => {
      if (p) { stage.value = p.stage || ''; percent.value = p.percent || 0 }
    }).catch(() => null)
  }
  startScan()
})
onUnmounted(() => offProgress?.())

async function startScan(){
  if (scanning.value) return
  scanning.value = true; scanErr.value = ''; percent.value = 0; stage.value = $t('准备扫描')
  Object.keys(imported).forEach(k => delete imported[k])
  try {
    if (!inTauriEnv()) {
      for (const [st, pct] of [[$t('读取配置文件'),5],[$t('探测本机端口'),15],[$t('检查 Docker 本地 socket'),55],[$t('读取系统服务列表'),70],[$t('匹配运行进程'),85],[$t('扫描完成'),100]]) {
        stage.value = st; percent.value = pct
        await new Promise(r => setTimeout(r, 180))
      }
      results.value = annotateExisting(JSON.parse(JSON.stringify(mockResults)))
    } else {
      results.value = annotateExisting(await localServiceScan() || [])
    }
    scanned.value = true
  } catch (e) {
    scanErr.value = friendlyError(e, $t('扫描失败'))
  } finally {
    scanning.value = false; percent.value = 100
  }
}

function buildAsset(s, i){
  const isSocket = s.kind === 'docker' && !s.port
  return {
    id: '', name: $t('本机 {0}{1}', [s.display_name, s.port && s.port !== defaultPort(s.kind) ? ' ' + s.port : '']),
    kind: s.kind, group: $t('本机服务'),
    host: s.host, port: s.port || null,
    username: s.default_username || null,
    password: passwords[i] || null,
    database: null,
    favorite: false, tags: [],
    extra: {
      discovered_by: 'local_scan',
      ...(s.version ? { discovered_version: s.version } : {}),
      ...(isSocket ? { socket_path: s.host } : {}),
    },
    created_at: 0, updated_at: 0, last_connected_at: null,
  }
}
function defaultPort(kind){
  return {mysql:3306,postgres:5432,redis:6379,mongo:27017,sql_server:1433,clickhouse:8123,elasticsearch:9200,cassandra:9042,doris:9030,starrocks:9030,tdengine:6030,docker:2375,ssh:22,ftp:21,telnet:23}[kind]
}

async function importOne(s, i){
  if (s.status !== 'running'
    && !confirm($t('「{0}」已安装但未启动，导入后需先启动该服务才能连接。仍要导入吗？', [s.display_name]))) return
  importing.value = i; scanErr.value = ''
  try {
    if (inTauriEnv()) await assetCreate(buildAsset(s, i))
    imported[i] = true
    emit('imported')
  } catch (e) {
    scanErr.value = $t('导入 {0} 失败：', [s.display_name]) + friendlyError(e)
  } finally { importing.value = -1 }
}

async function importAll(){
  importingAll.value = true; scanErr.value = ''
  const fails = []
  for (let i = 0; i < results.value.length; i++) {
    const s = results.value[i]
    if (s.existing_asset_name || imported[i]) continue
    try {
      if (inTauriEnv()) await assetCreate(buildAsset(s, i))
      imported[i] = true
    } catch (e) { fails.push(s.display_name) }
  }
  importingAll.value = false
  emit('imported')
  const stopped = results.value.filter((s, i) => imported[i] && s.status !== 'running').map(s => s.display_name)
  if (stopped.length) scanErr.value = $t('已导入但未启动的服务：{0}，启动后才能连接', [stopped.join('、')])
  if (fails.length) scanErr.value = $t('以下服务导入失败：{0}（连接库未解锁时请先解锁）', [fails.join('、')])
}
</script>
<style scoped>
.lm-mask{position:fixed;inset:0;background:rgba(0,0,0,.32);display:flex;align-items:center;justify-content:center;z-index:200;animation:lm-mask-in 225ms cubic-bezier(0,0,.2,1) both}
html[data-theme="dark"] .lm-mask{background:rgba(0,0,0,.18)}
.lm-dialog{background:var(--surface);color:var(--text);border-radius:6px;box-shadow:var(--shadow);animation:lm-dialog-in 225ms cubic-bezier(0,0,.2,1) both;padding:16px;display:flex;flex-direction:column;gap:12px}
.lm-actions{display:flex;gap:8px;justify-content:flex-end}
.lm-err{color:var(--danger);font-size:12px;white-space:pre-wrap;margin:0}
.scan-dialog{width:680px;max-width:calc(100vw - 48px);max-height:calc(100vh - 48px)}
.scan-head{display:flex;align-items:center;justify-content:space-between}
.scan-head h3{display:flex;align-items:center;gap:7px;margin:0;font-size:15px;font-weight:600}
.scan-desc{font-size:12px;line-height:1.6;margin:2px 0 4px}
.scan-progress{display:flex;align-items:center;gap:12px;padding:14px 4px}
.scan-stage{display:flex;align-items:center;gap:8px;font-size:13px;white-space:nowrap}
.scan-bar{flex:1;height:6px;border-radius:3px;background:var(--surface-2);overflow:hidden}
.scan-bar-fill{height:100%;background:var(--primary);border-radius:3px;transition:width .25s}
.scan-pct{font-size:12px;min-width:38px;text-align:right}
.spinner{width:15px;height:15px;border:2px solid var(--border-soft);border-top-color:var(--primary);border-radius:50%;animation:scan-spin .8s linear infinite;flex:none}
@keyframes scan-spin{to{transform:rotate(360deg)}}
.scan-summary{font-size:12px;padding:2px 0 8px}
.scan-empty{display:flex;flex-direction:column;align-items:center;gap:6px;padding:34px 20px;text-align:center}
.scan-empty p{margin:0}
.scan-list{display:flex;flex-direction:column;gap:8px;overflow:auto;padding-right:2px}
.scan-card{display:flex;gap:12px;align-items:flex-start;padding:12px 14px}
.scan-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:3px}
.scan-name{display:flex;align-items:center;gap:7px;flex-wrap:wrap;font-weight:600;font-size:13.5px}
.scan-meta{font-size:12px}
.scan-detail{font-size:12px;line-height:1.5;word-break:break-all}
.scan-sources{display:flex;gap:5px;flex-wrap:wrap;margin-top:2px}
.lm-tag.ok{color:var(--success);border-color:var(--success)}
.lm-tag.off{color:var(--muted)}
.lm-tag.warn{color:#d9930d;border-color:#d9930d}
.scan-actions{display:flex;flex-direction:column;gap:6px;align-items:stretch;flex:none}
.scan-pwd{width:130px}
.scan-foot{margin-top:6px}
.mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
</style>
