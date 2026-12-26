<template>
  <div class="wu">
    <div class="sc-section" style="margin-top:16px">
      <v-icon size="15">mdi-robot-outline</v-icon>{{ $t('无人值守 Worker') }}
      <span class="sc-tag" :class="{ ok: trust.level==='online',
          warn: trust.level!=='online' }" :title="heartbeatText">
        {{ $t(trust.label) }}</span>
      <span v-if="trust.heartbeatAt" class="muted wu-sync">
        {{ $t('最后心跳 {0}', [fmtMs(trust.heartbeatAt)]) }}</span>
      <span class="sp"></span>
      <span v-if="lastSyncAt" class="muted wu-sync">
        {{ $t('上次同步 {0}', [fmtMs(lastSyncAt)]) }}</span>
      <button class="lm-btn ghost" :disabled="busy" @click="refresh">
        <v-icon size="14">mdi-refresh</v-icon>{{ $t('刷新') }}</button>
    </div>
    <div v-if="refreshStale" class="wu-stale" role="alert">
      <v-icon size="15">mdi-alert-outline</v-icon>
      <span>{{ lastSyncAt
        ? $t('状态可能已过期：刷新失败（{0}），以下为上次同步（{1}）的数据',
          [refreshError, fmtMs(lastSyncAt)])
        : $t('状态可能已过期：刷新失败（{0}），尚未成功同步过', [refreshError]) }}</span>
      <span class="sp"></span>
      <button class="lm-btn ghost" :disabled="busy" @click="refresh">
        <v-icon size="14">mdi-refresh</v-icon>{{ $t('重试') }}</button>
    </div>
    <p class="sc-hint">{{ $t('桌面应用关闭后，已发布且已授权的任务由独立 Worker 执行；未授权任务不跑，任务改版后授权自动失效，须重新发布并授权') }}</p>
    <p class="sc-hint wu-warn">{{ $t('需连接凭证的动作（B 档）暂不执行：授权只把凭证子集加密保管，Worker 尚未接入凭证执行引擎；含这类动作的任务会跳过该步并在结果里标明，混合任务记 partial') }}</p>

    <!-- 安装/启动入口 -->
    <div class="sc-card ac-panel" style="margin-top:12px">
      <div class="sc-section"><v-icon size="15">mdi-power</v-icon>
        {{ $t('后台 Worker 开关') }}
        <span class="sc-tag" :class="{ ok: install.installed, warn: !install.installed }">
          {{ install.installed ? $t('已安装') : $t('未安装') }}</span>
        <span v-if="install.installed" class="sc-tag"
          :class="{ ok: install.install_verified, warn: !install.install_verified }">
          {{ install.install_verified ? $t('已验证心跳') : $t('未验证心跳') }}</span>
        <span class="sp"></span>
        <button v-if="!install.installed" class="lm-btn primary"
          :disabled="busy" @click="installWorker">
          {{ $t('开启无人值守 Worker') }}</button>
        <button v-else class="lm-btn ghost danger"
          :disabled="busy" @click="uninstallWorker">
          {{ $t('关闭并卸载 Worker') }}</button>
      </div>
      <div class="ac-row wu-meta">
        <span class="muted">{{ $t('系统单元') }}</span>
        <code>{{ install.unit_path || '—' }}</code>
        <span class="muted">{{ $t('Worker 程序') }}</span>
        <code>{{ install.program || '—' }}</code>
      </div>
      <p v-if="install.program_error" class="wu-err">{{ install.program_error }}</p>
      <p v-if="install.last_error" class="wu-err">{{ install.last_error }}</p>
      <p class="sc-hint">{{ installHint }}</p>
    </div>
    <p v-if="isMock" class="sc-hint wu-warn">
      {{ $t('浏览器模拟数据：状态/任务/结果为示例，安装与授权仅模拟，桌面端真执行') }}</p>
    <p v-if="error" class="wu-err">{{ error }}</p>

    <!-- 状态卡 -->
    <div class="wu-stats">
      <div class="sc-card wu-stat">
        <b>{{ $t(trust.label) }}</b>
        <span>{{ $t('Worker 心跳') }}</span>
        <small>{{ heartbeatText }}</small>
      </div>
      <div class="sc-card wu-stat">
        <b>{{ learnState }}</b>
        <span>{{ $t('智能动态学习') }}</span>
        <small>{{ learnText }}</small>
      </div>
      <div class="sc-card wu-stat">
        <b>{{ status.active_grant_count ?? 0 }} / {{ status.grant_count ?? 0 }}</b>
        <span>{{ $t('有效授权 / 授权总数') }}</span>
        <small>{{ $t('已发布 {0} 个版本 · 已吊销 {1} 条', [status.published_count ?? 0, status.revoked_count ?? 0]) }}</small>
      </div>
      <div class="sc-card wu-stat">
        <b>{{ status.outbox_pending ?? 0 }}</b>
        <span>{{ $t('通知待发送（outbox）') }}</span>
        <small>{{ status.worker_dir || '—' }}</small>
      </div>
    </div>
    <p v-if="status.task_source === 'published_grants'" class="sc-hint wu-warn">
      {{ $t('连接库未解锁，任务列表来自已发布版本与授权记录；解锁后可发布与授权新任务') }}</p>

    <!-- 任务授权列表 -->
    <div class="sc-card ac-panel" style="margin-top:12px">
      <div class="sc-section"><v-icon size="15">mdi-shield-key-outline</v-icon>
        {{ $t('任务发布与授权') }}</div>
      <div v-for="task in status.tasks || []" :key="task.task_id" class="wu-task">
        <div class="ac-row">
          <b class="wu-name">{{ task.name }}</b>
          <code>{{ task.task_id }}</code>
          <span class="sc-tag" :class="grantClass(task.grant_state)">
            {{ $t(grantLabel(task.grant_state)) }}</span>
          <span v-if="task.published" class="sc-tag" :class="{ warn: task.published.drifted }">
            {{ $t('已发布 v{0}', [task.published.version]) }}
            <template v-if="task.published.drifted">· {{ $t('内容已变更，待重新发布') }}</template>
          </span>
          <span v-else class="sc-tag warn">{{ $t('未发布') }}</span>
          <span v-if="task.secretless" class="sc-tag ok">{{ $t('无密钥任务，可直跑') }}</span>
          <span v-if="(task.credential_actions || []).length" class="sc-tag warn">
            {{ $t('含需凭证动作 {0}，Worker 暂不执行', [(task.credential_actions || []).join('、')]) }}</span>
          <span v-if="task.grant?.expires_at_ms" class="muted">
            {{ $t('授权到期 {0}', [fmtMs(task.grant.expires_at_ms)]) }}</span>
          <span class="sp"></span>
          <button class="lm-btn ghost" :disabled="busy || task.source !== 'schedule'"
            @click="openCheck(task, true)">{{ $t('发布版本') }}</button>
          <button class="lm-btn ghost" :disabled="busy || task.source !== 'schedule'"
            @click="openCheck(task)">{{ $t('差异预览') }}</button>
          <button class="lm-btn primary" :disabled="busy || !canAuthorize(task)"
            @click="authorize(task)">{{ $t('授权无人值守') }}</button>
          <button v-if="task.grant" class="lm-btn ghost danger"
            :disabled="busy" @click="revoke(task)">{{ $t('吊销') }}</button>
        </div>
        <div class="ac-row wu-meta">
          <span class="muted">{{ $t('动作') }}</span>
          <code v-for="a in task.actions || []" :key="a"
            :class="{ 'wu-danger-code': (task.dangerous_actions || []).includes(a) }">{{ a }}</code>
          <span v-if="!(task.actions || []).length" class="muted">—</span>
          <span class="muted">{{ $t('目标连接') }}</span>
          <span>{{ (task.asset_ids || []).length
            ? task.asset_ids.map(assetName).join('、') : $t('无（无密钥任务）') }}</span>
        </div>
        <div v-if="(task.credential_manifest || []).length" class="wu-manifest">
          <span class="muted">{{ $t('授权将交出的凭证清单') }}：</span>
          <span v-for="(m, i) in task.credential_manifest" :key="i" class="sc-tag">
            {{ manifestText(m) }}</span>
          <span class="muted">{{ $t('加密存入授权包，不交出主密码、不解锁整个连接库') }}</span>
        </div>
        <label v-if="task.needs_dangerous_confirm" class="wu-danger-check">
          <input v-model="dangerChecked[task.task_id]" type="checkbox">
          <span>{{ $t('单独确认危险动作：{0}。勾选后才可授权，确认状态与普通授权分开记录',
            [(task.dangerous_actions || []).join('、')]) }}</span>
        </label>
        <div class="ac-row" style="margin-top:6px">
          <span class="muted">{{ $t('授权有效期（天，默认 90）') }}</span>
          <input v-model.number="grantDays[task.task_id]" type="number" min="1" max="365"
            class="lm-input" style="width:80px">
        </div>
      </div>
      <DataState v-if="!(status.tasks || []).length"
        :state="refreshStale ? 'conn-failed' : 'empty'"
        :title="refreshStale ? $t('任务列表读取失败') : $t('暂无可发布的任务')"
        :detail="refreshStale ? refreshError : $t('先在定时任务里创建任务，再回来发布与授权')"
        @retry="refresh" />
    </div>

    <!-- 执行结果 recap -->
    <div class="sc-card ac-panel" style="margin-top:12px">
      <div class="sc-section"><v-icon size="15">mdi-clipboard-check-outline</v-icon>
        {{ $t('无人值守执行结果') }}
        <span class="muted">{{ $t('共 {0} 条', [results.total ?? 0]) }}</span></div>
      <div class="wu-recap">
        <span v-for="k in RECAP_KEYS" :key="k" class="sc-tag" :class="recapClass(k)">
          {{ k }} = {{ results.recap?.[k] ?? 0 }}</span>
      </div>
      <div v-for="(r, i) in results.results || []" :key="i" class="wu-result">
        <div class="ac-row">
          <span class="sc-tag" :class="recapClass(resultStatus(r))">{{ resultStatus(r) }}</span>
          <span class="wu-name">{{ r.task_name || r.name || r.task_id || $t('未知任务') }}</span>
          <span v-if="r.version" class="muted">v{{ r.version }}</span>
          <span class="muted">{{ fmtMs(r.finished_at_ms || r.started_at_ms || r.ts_ms) }}</span>
          <span v-if="r.error || r.message" class="wu-err">{{ r.error || r.message }}</span>
        </div>
        <div v-if="r.reason" class="wu-reason">{{ r.reason }}</div>
        <details v-if="(r.steps || []).length" class="wu-steps-detail">
          <summary>{{ $t('步骤明细（{0} 步）', [r.steps.length]) }}</summary>
          <div v-for="(s, j) in r.steps" :key="j" class="ac-row">
            <span class="sc-tag" :class="recapClass(s.status)">{{ s.status }}</span>
            <code>{{ s.action || '—' }}</code>
            <span class="muted">{{ s.message }}</span>
          </div>
        </details>
      </div>
      <DataState v-if="!(results.results || []).length"
        :state="refreshStale ? 'conn-failed' : 'empty'"
        :title="refreshStale ? $t('执行结果读取失败') : $t('暂无无人值守执行结果')"
        :detail="refreshStale ? refreshError : $t('Worker 跑完已授权任务后，结果会汇总到这里')"
        @retry="refresh" />
    </div>

    <!-- outbox 通知明细 -->
    <div class="sc-card ac-panel" style="margin-top:12px">
      <div class="sc-section"><v-icon size="15">mdi-bell-outline</v-icon>
        {{ $t('通知 outbox') }}
        <span class="muted">{{ $t('共 {0} 条', [status.outbox_pending ?? 0]) }}</span></div>
      <div v-for="(o, i) in status.outbox || []" :key="o.id || i" class="wu-result">
        <div class="ac-row">
          <span class="sc-tag" :class="outboxClass(o.level)">{{ o.level || 'info' }}</span>
          <span class="wu-name">{{ o.title || $t('无标题通知') }}</span>
          <code v-if="o.task_id">{{ o.task_id }}</code>
          <span class="muted">{{ fmtMs(o.created_at_ms) }}</span>
          <span v-if="!o.delivered" class="sc-tag warn">{{ $t('待发送/待补看') }}</span>
        </div>
        <div v-if="o.body" class="wu-reason">{{ o.body }}</div>
        <div v-if="o.note" class="wu-reason">{{ o.note }}</div>
      </div>
      <div v-if="!(status.outbox || []).length" class="sc-empty">
        {{ $t('暂无 outbox 通知：Worker 的失败、未授权与待补发通知会列在这里') }}</div>
    </div>

    <!-- 远程部署计划 -->
    <div class="sc-card ac-panel" style="margin-top:12px">
      <div class="sc-section"><v-icon size="15">mdi-server-network-outline</v-icon>
        {{ $t('远程部署计划') }}
        <span class="sc-tag warn">{{ $t('仅生成计划，未真部署') }}</span></div>
      <p class="sc-hint">{{ $t('把已发布且已授权的任务部署到远程服务器由那边的 Worker 执行；这里先生成计划预览，真部署经 SSH 上传并安装单元，须确认后再执行') }}</p>
      <div class="wu-form">
        <label>{{ $t('部署任务') }}
          <select v-model="remote.taskId" class="lm-input">
            <option value="">{{ $t('全部已发布任务') }}</option>
            <option v-for="task in status.tasks || []" :key="task.task_id"
              :value="task.task_id">{{ task.name }}</option>
          </select></label>
        <label>{{ $t('目标连接（SSH）') }}
          <select v-model="remote.assetId" class="lm-input">
            <option value="">{{ $t('手动填写主机') }}</option>
            <option v-for="a in assets" :key="a.id" :value="a.id">
              {{ a.name }}{{ a.host ? `（${a.host}）` : '' }}</option>
          </select></label>
        <label>{{ $t('目标主机') }}
          <input v-model="remote.host" class="lm-input" :placeholder="$t('如 192.168.1.10')"></label>
        <label>{{ $t('端口') }}
          <input v-model.number="remote.port" type="number" class="lm-input" style="width:80px"></label>
        <label>{{ $t('用户名') }}
          <input v-model="remote.username" class="lm-input"></label>
        <label>{{ $t('远端安装目录') }}
          <input v-model="remote.remoteDir" class="lm-input"></label>
        <button class="lm-btn primary" :disabled="busy" @click="makeRemotePlan">
          {{ $t('一键生成部署计划') }}</button>
      </div>
      <div v-if="remotePlan" class="wu-plan">
        <div class="ac-row">
          <span class="sc-tag warn">{{ $t('计划已生成，未部署') }}</span>
          <span>{{ remotePlan.target?.username ? remotePlan.target.username + '@' : '' }}{{ remotePlan.target?.host }}:{{ remotePlan.target?.port }}</span>
          <code>{{ remotePlan.target?.remote_dir }}</code>
          <span class="muted">{{ $t(remotePlan.unit?.mechanism || '') }}</span>
        </div>
        <p class="sc-hint">{{ $t(remotePlan.deploy_note || '') }}</p>
        <div v-for="tp in remotePlan.tasks || []" :key="tp.task_id" class="ac-row">
          <code>{{ tp.task_id }}</code>
          <span v-if="tp.published_version" class="sc-tag">v{{ tp.published_version }}</span>
          <span class="sc-tag" :class="{ ok: tp.authorized, warn: !tp.authorized }">
            {{ tp.authorized ? $t('已授权') : $t('未授权') }}</span>
          <span class="muted">{{ $t(tp.diff || '') }}</span>
        </div>
        <div class="sc-section" style="margin-top:10px">{{ $t('待上传文件') }}</div>
        <div v-for="(f, i) in remotePlan.files || []" :key="i" class="ac-row">
          <code>{{ f.local }}</code><span class="muted">→</span>
          <code>{{ f.remote }}</code><span class="sc-tag">{{ f.mode }}</span>
          <span v-if="f.note" class="muted">{{ $t(f.note) }}</span>
        </div>
        <div class="sc-section" style="margin-top:10px">{{ $t('部署步骤') }}</div>
        <ol class="wu-steps">
          <li v-for="(s, i) in remotePlan.steps || []" :key="i">{{ $t(s) }}</li>
        </ol>
        <p v-for="(w, i) in remotePlan.warnings || []" :key="'w' + i" class="sc-hint wu-warn">
          {{ $t(w) }}</p>
        <details>
          <summary>{{ $t('查看 systemd 单元内容') }}</summary>
          <pre class="sc-output">{{ remotePlan.unit?.service_content }}</pre>
          <pre class="sc-output">{{ remotePlan.unit?.cron_line }}</pre>
        </details>
      </div>
    </div>

    <!-- 差异预览弹窗 -->
    <div v-if="check" class="wu-mask" @click.self="check = null" @keydown.esc="check = null">
      <div class="wu-dialog sc-card">
        <div class="sc-section"><v-icon size="15">mdi-file-compare</v-icon>
          {{ $t('配置差异预览') }} · {{ checkTaskName }}
          <span class="sp"></span>
          <button class="lm-btn ghost" @click="check = null">{{ $t('关闭') }}</button>
        </div>
        <p class="sc-hint">{{ $t(check.note || '') }}</p>
        <div class="ac-row">
          <span class="sc-tag" :class="{ warn: check.drifted, ok: !check.drifted }">
            {{ check.drifted ? $t('与已发布版本有差异') : $t('与已发布版本一致') }}</span>
          <span v-if="check.published_version" class="muted">
            {{ $t('已发布 v{0}', [check.published_version]) }}</span>
          <code class="wu-hash">{{ shortHash(check.current_hash) }}</code>
        </div>
        <div v-for="(w, i) in check.warnings || []" :key="'cw' + i" class="wu-warn-line">
          {{ w }}</div>
        <div class="sc-section" style="margin-top:10px">{{ $t('字段差异') }}</div>
        <div v-for="(d, i) in check.field_diffs || []" :key="'fd' + i" class="ac-row">
          <span class="sc-tag" :class="stepChangeClass(d.kind)">
            {{ $t(stepChangeLabel(d.kind)) }}</span>
          <code>{{ d.path }}</code>
          <span v-if="d.secret" class="muted">{{ $t('密钥将变更（不显示值）') }}</span>
          <template v-else>
            <span class="wu-before">{{ d.before ?? '—' }}</span>
            <span class="muted">→</span><span>{{ d.after ?? '—' }}</span>
          </template>
        </div>
        <div v-if="!(check.field_diffs || []).length" class="sc-empty">{{ $t('无字段差异') }}</div>
        <div class="sc-section" style="margin-top:10px">{{ $t('步骤差异') }}</div>
        <div v-for="(d, i) in check.step_diffs || []" :key="'sd' + i" class="ac-row">
          <span class="sc-tag" :class="stepChangeClass(d.change)">
            {{ $t(stepChangeLabel(d.change)) }}</span>
          <code>{{ d.step_id }}</code><code>{{ d.action }}</code>
        </div>
        <div v-if="!(check.step_diffs || []).length" class="sc-empty">{{ $t('无步骤差异') }}</div>
        <div class="ac-row" style="margin-top:8px">
          <span class="muted">{{ $t('动作变化') }}</span>
          <span>+{{ (check.actions_delta?.added || []).join('、') || '—' }}
            / -{{ (check.actions_delta?.removed || []).join('、') || '—' }}</span>
          <span class="muted">{{ $t('目标变化') }}</span>
          <span>+{{ (check.assets_delta?.added || []).join('、') || '—' }}
            / -{{ (check.assets_delta?.removed || []).join('、') || '—' }}</span>
        </div>
        <div class="sc-section" style="margin-top:10px">{{ $t('预演声明（零副作用）') }}</div>
        <div v-for="(d, i) in check.declarations || []" :key="'dc' + i" class="ac-row">
          <code>{{ d.step_id }}</code><code>{{ d.action }}</code>
          <span class="sc-tag">{{ d.check_support }}</span>
          <span class="sc-tag" :class="recapClass(d.predicted)">{{ d.predicted }}</span>
          <span v-if="d.dangerous" class="sc-tag danger">{{ $t('危险') }}</span>
          <span class="muted">{{ $t(d.note || '') }}</span>
        </div>
        <div v-if="!(check.declarations || []).length" class="sc-empty">
          {{ $t('该任务没有流水线步骤，按单动作任务处理') }}</div>
        <div v-if="checkPublishTask" class="ac-row" style="margin-top:12px">
          <span class="sp"></span>
          <button class="lm-btn" @click="check = null; checkPublishTask = null">{{ $t('取消') }}</button>
          <button class="lm-btn primary" :disabled="busy"
            @click="confirmPublish">{{ $t('确认发布') }}</button>
        </div>
      </div>
    </div>
  </div>
</template>
<script setup>
// 无人值守 Worker GUI 侧：状态卡/任务发布与逐任务授权/执行结果
// recap/差异预览弹窗/远程部署计划。只走 worker_* 命令，浏览器
// 预览如实标注未连接，不编造状态。
import { computed, onMounted, reactive, ref } from 'vue'
import { invoke, inTauriEnv } from '../../api/invoke.js'
import { mockWorkerCall } from '../../mock/worker.js'
import { friendlyError } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
import DataState from '../shared/DataState.vue'
import { workerTrust } from './schedule-insights.js'

const props = defineProps({ assets: { type: Array, default: () => [] } })
const emit = defineEmits(['toast'])
const inTauri = inTauriEnv()
const isMock = !inTauri
const busy = ref(false)
const error = ref('')
// 刷新失败时保留旧状态展示，但必须明示过期 + 最后同步时间 + 可重试，
// 不能把旧数据装成当前状态（refreshStale/refreshError/lastSyncAt）
const refreshStale = ref(false)
const refreshError = ref('')
const lastSyncAt = ref(null)
const status = ref({ tasks: [] })
const results = ref({ recap: {}, results: [] })
const check = ref(null)
const checkTaskName = ref('')
const checkPublishTask = ref(null)
const trust = computed(() => workerTrust(status.value,
  { stale: refreshStale.value, lastSyncAt: lastSyncAt.value }))
const remotePlan = ref(null)
const dangerChecked = reactive({})
const grantDays = reactive({})
const remote = reactive({ taskId: '', assetId: '', host: '', port: null,
  username: '', remoteDir: '' })
const RECAP_KEYS = ['ok', 'changed', 'failed', 'skipped', 'unknown', 'unauthorized']

const install = computed(() => status.value.install || {})
const installHint = computed(() => {
  if (isMock) return $t('浏览器模拟：开关仅模拟安装状态，桌面端真写系统单元')
  if (install.value.install_verified) {
    return $t('Worker 已由系统单元常驻拉起；桌面应用开着时已发布任务让位 Worker 调度，不会双跑')
  }
  if (install.value.installed) {
    return $t('单元已写入但心跳未验证：请看上方错误与数据目录 logs/worker.log，可关闭后重新开启')
  }
  return $t('开启后写入系统单元（LaunchAgent / systemd user / 任务计划）并立即启动，注册失败会如实报错')
})
const heartbeatText = computed(() => {
  if (!status.value.heartbeat_at_ms) return $t('尚无心跳记录')
  const age = status.value.heartbeat_age_ms ?? 0
  return $t('最后心跳 {0}（{1} 秒前）',
    [fmtMs(status.value.heartbeat_at_ms), Math.round(age / 1000)])
})
const learnState = computed(() => {
  const l = status.value.learn_status
  if (!l) return $t('未上报')
  return $t(l.state || l.status || (status.value.online ? '后台学习中' : '等待 Worker'))
})
const learnText = computed(() => {
  const l = status.value.learn_status || {}
  const parts = []
  if (status.value.learn_at_ms) {
    parts.push($t('上次学习 {0}', [fmtMs(status.value.learn_at_ms)]))
  }
  if (l.samples != null) parts.push($t('样本 {0}', [l.samples]))
  if (l.feed?.items != null) parts.push($t('动态 {0} 条', [l.feed.items]))
  if (l.new_cards != null) parts.push($t('新增动态 {0}', [l.new_cards]))
  if (l.verified_predictions != null) {
    parts.push($t('已验证预测 {0}', [l.verified_predictions]))
  }
  return parts.join(' · ') || $t('Worker 上报学习状态后在此显示')
})

function fmtMs(ms) {
  if (!ms) return '—'
  const d = new Date(ms)
  return Number.isNaN(d.getTime()) ? '—' : d.toLocaleString()
}
function shortHash(h) { return h ? String(h).slice(0, 12) : '—' }
function assetName(id) {
  return props.assets.find(a => a.id === id)?.name || id
}
function manifestText(m) {
  if (m.type === 'asset_credential') {
    return $t('{0} 的连接凭证', [m.name || m.asset_id])
  }
  if (m.type === 'task_secrets') return $t('任务标密变量 × {0}', [m.count])
  return $t('通知渠道凭据')
}
function grantLabel(s) {
  return { active: '已授权', none: '未授权', expired: '授权已过期',
    revoked: '已吊销', stale: '授权已失效（内容变更）' }[s] || '未授权'
}
function grantClass(s) {
  return { ok: s === 'active', warn: s === 'none',
    danger: ['expired', 'revoked', 'stale'].includes(s) }
}
function recapClass(k) {
  return { ok: k === 'ok' || k === 'changed', danger: k === 'failed',
    warn: ['skipped', 'unknown', 'partial', 'unauthorized'].includes(k) }
}
function outboxClass(level) {
  return { danger: level === 'error', warn: level === 'warning',
    ok: level === 'info' }
}
function resultStatus(r) {
  // 顶层 status 优先：partial/unauthorized 不能被 recap 的
  // ok/changed 掩盖（混合任务跳过步必须可见）
  if (['partial', 'unauthorized', 'failed', 'unknown'].includes(r.status)) {
    return r.status
  }
  if (r.recap) {
    if (r.recap.failed) return 'failed'
    if (r.recap.unknown) return 'unknown'
    if (r.recap.skipped && (r.recap.ok || r.recap.changed)) return 'partial'
    if (r.recap.changed) return 'changed'
    if (r.recap.ok) return 'ok'
    if (r.recap.skipped) return 'skipped'
    return 'unknown'
  }
  const s = r.status || ''
  if (['ok', 'success', 'completed', 'succeeded'].includes(s)) return 'ok'
  if (['failed', 'failure', 'error', 'timeout'].includes(s)) return 'failed'
  if (['skipped', 'cancelled'].includes(s)) return 'skipped'
  return ['changed', 'unknown'].includes(s) ? s : 'unknown'
}
function stepChangeLabel(c) {
  return { added: '新增', removed: '删除', changed: '变更' }[c] || c
}
function stepChangeClass(c) {
  return { ok: c === 'added', danger: c === 'removed', warn: c === 'changed' }
}
function canAuthorize(task) {
  if (task.source !== 'schedule' || !task.published || task.published.drifted) {
    return false
  }
  if (task.needs_dangerous_confirm && !dangerChecked[task.task_id]) return false
  return true
}

async function call(cmd, args) {
  error.value = ''
  busy.value = true
  try {
    return isMock ? await mockWorkerCall(cmd, args) : await invoke(cmd, args)
  } catch (e) {
    error.value = String(e?.message || e)
    emit('toast', error.value)
    return null
  } finally {
    busy.value = false
  }
}
let refreshSeq = 0
async function refresh() {
  const seq = ++refreshSeq
  const run = isMock ? mockWorkerCall : invoke
  const [s, r] = await Promise.allSettled([
    run('worker_status'),
    run('worker_results', { limit: 50 }),
  ])
  if (seq !== refreshSeq) return // 已有更新一轮刷新，旧结果不覆盖
  // 成功的那半照常更新；任一半失败都标过期，旧数据不冒充当前状态，
  // lastSyncAt 只记最近一次完整同步成功的时间。
  if (s.status === 'fulfilled' && s.value) status.value = s.value
  if (r.status === 'fulfilled' && r.value) results.value = r.value
  const failed = [s, r].find(x => x.status === 'rejected')
    || (!s.value || !r.value ? { reason: new Error($t('Worker 状态读取为空')) } : null)
  if (failed) {
    refreshStale.value = true
    refreshError.value = friendlyError(failed.reason)
  } else {
    refreshStale.value = false
    refreshError.value = ''
    lastSyncAt.value = Date.now()
  }
}
function confirmAction(title, msg, ok) {
  dispatchEvent(new CustomEvent('lmdesk:confirm',
    { detail: { title, msg, ok } }))
}
function installWorker() {
  confirmAction($t('开启无人值守 Worker'),
    $t('将写入系统单元 {0} 并立即启动 lm-worker daemon，登录后自动拉起。确认开启？',
      [install.value.unit_path || '']),
    async () => {
      const r = await call('worker_install')
      if (r) emit('toast', $t('Worker 已安装并验证心跳'))
      await refresh()
    })
}
function uninstallWorker() {
  confirmAction($t('关闭并卸载 Worker'),
    $t('将撤掉系统单元并停止 lm-worker，已发布任务与授权记录保留。确认关闭？'),
    async () => {
      const r = await call('worker_uninstall')
      if (r) emit('toast', $t('Worker 已关闭并卸载'))
      await refresh()
    })
}
async function publish(task) {
  const r = await call('worker_publish', { taskId: task.task_id })
  if (r) {
    emit('toast', r.unchanged
      ? $t('内容未变更，仍为已发布 v{0}', [r.version])
      : $t('已发布 v{0}，授权需单独确认', [r.version]))
    await refresh()
  }
}
async function authorize(task) {
  const r = await call('worker_authorize', {
    taskId: task.task_id,
    dangerousConfirmed: !!dangerChecked[task.task_id],
    expiresDays: grantDays[task.task_id] || 90,
  })
  if (r) {
    emit('toast', $t('已授权无人值守运行，到期 {0}', [fmtMs(r.expires_at_ms)]))
    await refresh()
  }
}
async function revoke(task) {
  if (!window.confirm($t('吊销后 Worker 将立即停止执行「{0}」，确定吊销？', [task.name]))) return
  const r = await call('worker_revoke', { taskId: task.task_id })
  if (r) {
    emit('toast', $t('已吊销授权'))
    await refresh()
  }
}
async function openCheck(task, forPublish = false) {
  checkTaskName.value = task.name
  checkPublishTask.value = forPublish ? task : null
  const r = await call('worker_check', { taskId: task.task_id })
  if (r) check.value = r
  else checkPublishTask.value = null
}
async function confirmPublish() {
  const task = checkPublishTask.value
  check.value = null; checkPublishTask.value = null
  if (task) await publish(task)
}
async function makeRemotePlan() {
  const r = await call('worker_remote_plan', {
    taskId: remote.taskId || null,
    assetId: remote.assetId || null,
    host: remote.host || null,
    port: remote.port || null,
    username: remote.username || null,
    remoteDir: remote.remoteDir || null,
  })
  if (r) remotePlan.value = r
}
onMounted(refresh)
defineExpose({ refresh })
</script>
<style scoped>
.wu { margin-top: 4px; }
.wu .sp { flex: 1; }
.wu-sync { font-size: 12px; }
.wu-stale { display: flex; align-items: center; gap: 8px; margin-top: 10px;
  padding: 8px 12px; border-radius: 8px; font-size: 13px;
  color: var(--warning, #b26a00);
  background: color-mix(in srgb, var(--warning, #b26a00) 10%, transparent); }
.wu-stats { display: grid; grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
  gap: 12px; margin-top: 10px; }
.wu-stat { padding: 12px 14px; display: flex; flex-direction: column; gap: 2px; }
.wu-stat b { font-size: 18px; }
.wu-stat span { color: var(--text-secondary, #888); font-size: 12px; }
.wu-stat small { color: var(--text-secondary, #888); font-size: 11px;
  word-break: break-all; }
.wu-task { padding: 10px 0; border-bottom: 1px solid var(--border, rgba(128,128,128,.18)); }
.wu-task:last-child { border-bottom: none; }
.wu-name { font-weight: 600; }
.wu-meta { flex-wrap: wrap; gap: 6px; margin-top: 6px; }
.wu-danger-code { color: var(--danger, #d33); }
.wu-manifest { display: flex; flex-wrap: wrap; gap: 6px; align-items: center;
  margin-top: 6px; font-size: 12px; }
.wu-danger-check { display: flex; gap: 8px; align-items: flex-start;
  margin-top: 8px; padding: 8px 10px; border-radius: 8px; cursor: pointer;
  background: rgba(211, 47, 47, .08); font-size: 13px; }
.wu-recap { display: flex; gap: 8px; flex-wrap: wrap; margin: 6px 0 10px; }
.wu-form { display: flex; flex-wrap: wrap; gap: 10px; align-items: end; margin-top: 8px; }
.wu-form label { display: flex; flex-direction: column; gap: 4px; font-size: 12px;
  color: var(--text-secondary, #888); }
.wu-plan { margin-top: 12px; }
.wu-steps { margin: 6px 0 6px 18px; padding: 0; font-size: 13px; }
.wu-err { color: var(--danger, #d33); font-size: 13px; }
.wu-warn { color: var(--warning, #b26a00); }
.wu-warn-line { color: var(--warning, #b26a00); font-size: 13px; margin-top: 4px; }
.wu-mask { position: fixed; inset: 0; z-index: 1200; display: flex;
  align-items: center; justify-content: center; padding: 20px;
  background: rgba(0, 0, 0, .45); }
.wu-dialog { width: min(760px, 100%); max-height: 86vh; overflow: auto;
  padding: 16px 18px; }
.wu-result { padding: 6px 0; border-bottom: 1px solid var(--border, rgba(128,128,128,.18)); }
.wu-result:last-child { border-bottom: none; }
.wu-reason { margin-top: 4px; font-size: 12px; color: var(--warning, #b26a00);
  word-break: break-all; }
.wu-steps-detail { margin-top: 4px; font-size: 12px; }
.wu-steps-detail summary { cursor: pointer; color: var(--text-secondary, #888); }
.wu-before { text-decoration: line-through; opacity: .7; word-break: break-all; }
.wu-hash { font-size: 11px; }
</style>
