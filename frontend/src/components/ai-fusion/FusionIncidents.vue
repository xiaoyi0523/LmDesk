<template>
  <!-- 事故工作台：状态/严重度筛选 + 列表/详情，层级靠布局表达 -->
  <section class="inc">
    <div class="bar">
      <div class="seg" role="tablist">
        <button v-for="f in stateFilters" :key="f.key" class="seg-it"
          :class="{ on: stateFilter === f.key }" @click="stateFilter = f.key">
          {{ f.label }}<span v-if="f.count" class="seg-n">{{ f.count }}</span>
        </button>
      </div>
      <div class="seg" role="tablist">
        <button v-for="f in sevFilters" :key="f.key" class="seg-it"
          :class="{ on: sevFilter === f.key }" @click="sevFilter = f.key">
          {{ f.label }}<span v-if="f.count" class="seg-n">{{ f.count }}</span>
        </button>
      </div>
      <span class="sp"></span>
      <button class="icon-btn" :title="$t('刷新')" :disabled="loading" @click="load">
        <v-icon size="16" :class="{ spin: loading }">mdi-refresh</v-icon></button>
    </div>

    <div v-if="error" class="af-err" role="alert">
      {{ $t('事故列表加载失败：{0}', [error]) }}</div>
    <template v-else>
      <div v-for="(n, i) in notes" :key="i" class="note">
        <v-icon size="15">mdi-information-outline</v-icon><span>{{ n }}</span></div>

      <div v-if="loading && !items.length" class="af-empty">
        <v-icon size="22" class="spin">mdi-loading</v-icon></div>
      <div v-else-if="!items.length" class="af-empty">
        <v-icon size="22">mdi-bell-outline</v-icon>{{ $t('暂无事故') }}</div>
      <div v-else-if="!shown.length" class="af-empty">
        <v-icon size="22">mdi-bell-outline</v-icon>{{ $t('暂无') }}</div>

      <div v-else class="split">
        <div class="list">
          <button v-for="it in shown" :key="it.id" class="item"
            :class="{ on: current?.id === it.id }" @click="select(it)">
            <span class="st-ico" :class="iconTone(it)">
              <v-icon size="16">{{ stateIcon(it.state) }}</v-icon></span>
            <span class="item-main">
              <span class="item-t">{{ it.title || it.id }}</span>
              <span class="chips">
                <span v-if="it.severity" class="pill" :class="sevTone(it.severity)">
                  {{ sevLabel(it.severity) }}</span>
                <span v-if="it.assetName" class="chip">
                  <v-icon size="12">mdi-link-variant</v-icon>{{ it.assetName }}</span>
                <span v-if="it.sources.length" class="chip">
                  <v-icon size="12">mdi-broadcast</v-icon>{{ sourceText(it.sources) }}</span>
                <span v-if="it.count > 1" class="chip">{{ $t('出现 {0} 次', [it.count]) }}</span>
                <span class="chip"><v-icon size="12">mdi-clock-outline</v-icon>
                  {{ fmtTime(it.updatedAtMs || it.startedAtMs) }}</span>
              </span>
            </span>
          </button>
        </div>

        <article v-if="current" class="detail">
          <header class="d-head">
            <span class="st-ico lg" :class="iconTone(current)">
              <v-icon size="20">{{ stateIcon(current.state) }}</v-icon></span>
            <div class="d-title">
              <h3>{{ current.title || current.id }}</h3>
              <div class="chips">
                <span v-if="current.state" class="pill" :class="stateTone(current.state)">
                  {{ stateLabel(current.state) }}</span>
                <span v-if="current.severity" class="pill" :class="sevTone(current.severity)">
                  {{ sevLabel(current.severity) }}</span>
                <span v-if="current.scene" class="chip">{{ sceneLabel(current.scene) }}</span>
                <span v-if="current.assetId" class="chip">
                  <v-icon size="12">mdi-link-variant</v-icon>
                  {{ current.assetName || current.assetId }}</span>
                <span v-if="current.sources.length" class="chip">
                  <v-icon size="12">mdi-broadcast</v-icon>{{ sourceText(current.sources) }}</span>
                <span class="chip" :title="$t('开始')">
                  <v-icon size="12">mdi-calendar-clock</v-icon>{{ fmtTime(current.startedAtMs) }}</span>
                <span class="chip" :title="$t('更新')">
                  <v-icon size="12">mdi-refresh</v-icon>{{ fmtTime(current.updatedAtMs) }}</span>
                <span v-if="current.count" class="chip">
                  {{ $t('出现 {0} 次', [current.count]) }}</span>
              </div>
            </div>
            <div class="d-actions">
              <button class="lm-btn primary" :disabled="diagnosing" @click="diagnose">
                <v-icon size="15" :class="{ spin: diagnosing }">
                  {{ diagnosing ? 'mdi-loading' : 'mdi-stethoscope' }}</v-icon>
                {{ diagnosing ? $t('诊断中…') : $t('AI 诊断') }}</button>
              <button class="lm-btn" :disabled="creatingRun" @click="createRun">
                <v-icon size="15">mdi-plus</v-icon>
                {{ creatingRun ? $t('创建中…') : $t('创建运行记录') }}</button>
            </div>
          </header>

          <p v-if="current.detail" class="lead">{{ current.detail }}</p>

          <!-- A03：可见的资产/时区/起止范围，诊断实际发送与预览一致 -->
          <div class="range">
            <div class="range-row">
              <span class="chip">
                <v-icon size="12">mdi-link-variant</v-icon>
                {{ current.assetId ? (current.assetName || current.assetId) : $t('全部') }}</span>
              <span class="chip" :title="$t('时区')">
                <v-icon size="12">mdi-earth</v-icon>{{ timeZone }}</span>
              <span class="sp"></span>
              <button class="lm-btn ghost" @click="presetRange(24)">{{ $t('24 小时') }}</button>
              <button class="lm-btn ghost" @click="presetRange(24 * 7)">{{ $t('7 天') }}</button>
              <label class="allow" :title="$t('确认范围后发送给模型')">
                <input type="checkbox" v-model="allowModel">{{ $t('发送给 AI') }}</label>
            </div>
            <div class="range-row">
              <label class="field">{{ $t('开始') }}
                <input type="datetime-local" class="lm-input" v-model="rangeFrom"></label>
              <label class="field">{{ $t('结束日期') }}
                <input type="datetime-local" class="lm-input" v-model="rangeTo"></label>
              <span class="preview">
                <v-icon size="13">mdi-send-outline</v-icon>
                {{ current.assetId || $t('全部') }} ·
                {{ $t('时间范围：{0} ~ {1}', [fmtTime(rangeFromMs),
                  rangeToMs ? fmtTime(rangeToMs) : $t('现在')]) }} ({{ timeZone }})
              </span>
            </div>
          </div>

          <div v-if="current.evidence.length" class="block">
            <div class="block-t">{{ $t('证据') }}
              <span class="block-n">{{ current.evidence.length }}</span></div>
            <div class="ev-grid">
              <div v-for="e in current.evidence" :key="e.id" class="ev">
                <v-icon size="16" class="ev-ico">mdi-file-check-outline</v-icon>
                <div class="ev-main">
                  <div class="ev-t">{{ e.title || e.id }}</div>
                  <div v-if="e.detail" class="ev-d">{{ e.detail }}</div>
                </div>
              </div>
            </div>
          </div>

          <div v-if="diagError" class="af-err" role="alert">
            {{ $t('诊断失败：{0}', [diagError]) }}</div>

          <div v-if="diagnosis" class="diag">
            <div class="diag-head">
              <span class="st-ico run"><v-icon size="16">mdi-creation-outline</v-icon></span>
              <h4>{{ $t('诊断结果') }}</h4>
              <span v-if="diagnosis.severity" class="pill"
                :class="sevTone(diagnosis.severity)">{{ sevLabel(diagnosis.severity) }}</span>
              <span v-if="diagnosis.isFallback" class="pill warn">{{ $t('规则兜底') }}</span>
              <span v-else-if="diagnosis.generatedBy" class="pill ok">
                {{ genLabel(diagnosis.generatedBy) }}{{ diagnosis.modelId
                  ? ` · ${diagnosis.modelId}` : '' }}</span>
            </div>
            <div v-if="diagnosis.fallbackReason" class="risk">
              <v-icon size="15">mdi-alert-outline</v-icon>
              <span>{{ $t('兜底原因：{0}', [diagnosis.fallbackReason]) }}</span></div>
            <p v-if="diagnosis.summary" class="lead">{{ diagnosis.summary }}</p>

            <div v-if="diagnosis.facts.length" class="block">
              <div class="block-t">{{ $t('事实（有证据）') }}
                <span class="block-n">{{ diagnosis.facts.length }}</span></div>
              <div class="rows">
                <div v-for="(f, i) in diagnosis.facts" :key="i" class="row">
                  <v-icon size="15" class="row-ico ok">mdi-check-circle-outline</v-icon>
                  <div class="row-main">{{ f.text }}
                    <span v-if="f.evidenceIds.length" class="ids">
                      <span v-for="id in f.evidenceIds" :key="id" class="id-chip">{{ id }}</span>
                    </span>
                  </div>
                </div>
              </div>
            </div>

            <div v-if="diagnosis.hypotheses.length" class="block">
              <div class="block-t">{{ $t('假设（待验证）') }}
                <span class="block-n">{{ diagnosis.hypotheses.length }}</span></div>
              <div class="rows">
                <div v-for="(h, i) in diagnosis.hypotheses" :key="i" class="row">
                  <v-icon size="15" class="row-ico warn">mdi-help-circle-outline</v-icon>
                  <div class="row-main">{{ h.text }}
                    <span v-if="h.evidenceIds.length" class="ids">
                      <span v-for="id in h.evidenceIds" :key="id" class="id-chip">{{ id }}</span>
                    </span>
                    <div v-if="h.verification" class="row-sub">
                      <v-icon size="13">mdi-check</v-icon>{{ h.verification }}</div>
                  </div>
                </div>
              </div>
            </div>

            <div v-if="diagnosis.recommendations.length" class="block">
              <div class="block-t">{{ $t('建议下一步') }}
                <span class="block-n">{{ diagnosis.recommendations.length }}</span></div>
              <div class="rows">
                <div v-for="(r, i) in diagnosis.recommendations" :key="r.id || i" class="row">
                  <v-icon size="15" class="row-ico run">mdi-lightbulb-outline</v-icon>
                  <div class="row-main">
                    <span class="row-t">{{ r.title }}</span>
                    <span v-if="r.risk" class="pill" :class="sevTone(r.risk)">
                      {{ riskLabel(r.risk) }}</span>
                    <span v-if="r.actionKind" class="chip">{{ actionLabel(r.actionKind) }}</span>
                    <span v-if="r.evidenceIds.length" class="ids">
                      <span v-for="id in r.evidenceIds" :key="id" class="id-chip">{{ id }}</span>
                    </span>
                    <div v-if="r.rationale" class="row-sub">{{ r.rationale }}</div>
                  </div>
                </div>
              </div>
            </div>

            <div v-if="diagnosis.missingEvidence.length" class="block">
              <div class="block-t">{{ $t('缺失证据') }}
                <span class="block-n">{{ diagnosis.missingEvidence.length }}</span></div>
              <div class="rows">
                <div v-for="(m, i) in diagnosis.missingEvidence" :key="i" class="row">
                  <v-icon size="15" class="row-ico bad">mdi-alert-outline</v-icon>
                  <div class="row-main">{{ m }}</div>
                </div>
              </div>
            </div>

            <div v-if="diagnosis.proposal?.steps?.length" class="block">
              <div class="block-t">{{ $t('计划（审批后执行）') }}
                <span class="block-n">{{ diagnosis.proposal.steps.length }}</span></div>
              <ol class="tl">
                <li v-for="st in diagnosis.proposal.steps" :key="st.id" class="tl-it">
                  <span class="tl-dot" :class="sideTone(st.side_effect)">
                    <v-icon size="12">{{ sideIcon(st.side_effect) }}</v-icon></span>
                  <div class="tl-main">
                    <div class="tl-t">{{ st.title || st.tool || st.id }}
                      <span class="pill" :class="sideTone(st.side_effect)">
                        {{ sideLabel(st.side_effect) }}</span>
                      <span v-if="st.tool" class="id-chip">{{ st.tool }}</span>
                    </div>
                    <div v-if="st.expected_effect" class="tl-d">{{ st.expected_effect }}</div>
                  </div>
                  <label v-if="st.side_effect === 'write'
                      || st.side_effect === 'destructive'"
                    class="check" :class="{ on: confirmedSteps.includes(st.id) }">
                    <input type="checkbox" :value="st.id" v-model="confirmedSteps">
                    {{ $t('确认执行') }}</label>
                </li>
              </ol>
              <div class="plan-foot">
                <button class="lm-btn primary" :disabled="executing" @click="executePlan">
                  <v-icon size="15" :class="{ spin: executing }">
                    {{ executing ? 'mdi-loading' : 'mdi-play-circle-outline' }}</v-icon>
                  {{ executing ? $t('执行中…') : $t('执行计划') }}</button>
              </div>
              <div v-if="planResult" class="outcome">
                <div class="block-t">{{ $t('执行结果') }}
                  <span v-if="planStatus" class="pill" :class="planTone(planStatus)">
                    {{ planLabel(planStatus) }}</span></div>
                <div class="rows">
                  <div v-for="o in (planResult.outcomes || planResult.steps || [])"
                    :key="o.step_id" class="row">
                    <v-icon size="15" class="row-ico" :class="planTone(o.status)">
                      {{ planIcon(o.status) }}</v-icon>
                    <div class="row-main">
                      <span class="id-chip">{{ o.step_id }}</span>
                      <span class="pill" :class="planTone(o.status)">
                        {{ planLabel(o.status) }}</span>
                      <span v-if="o.detail" class="row-sub inline">{{ o.detail }}</span>
                    </div>
                  </div>
                </div>
              </div>
              <div v-if="planError" class="af-err" role="alert">{{ planError }}</div>
            </div>

            <div v-if="diagnosis.coverage?.length" class="block">
              <div class="block-t">{{ $t('采集') }}</div>
              <div class="chips">
                <span v-for="c in diagnosis.coverage" :key="c.source" class="chip">
                  {{ sourceLabel(c.source) }} {{ c.returned }}/{{ c.total }}
                  <span v-if="c.truncated" class="pill warn">{{ $t('已截断') }}</span>
                  <span v-if="c.error" class="cov-err">{{ $t('错误') }}: {{ c.error }}</span>
                </span>
              </div>
            </div>

            <div v-if="diagnosis.evidence.length" class="block">
              <div class="block-t">{{ $t('证据') }}
                <span class="block-n">{{ diagnosis.evidence.length }}</span></div>
              <template v-for="part in evidencePartitions" :key="part.key">
                <template v-if="part.items.length">
                  <div class="part-t">
                    <v-icon size="13">{{ part.icon }}</v-icon>
                    {{ $t(part.label) }}<span class="block-n">{{ part.items.length }}</span>
                  </div>
                  <div class="ev-grid">
                    <div v-for="e in part.items" :key="e.id" class="ev col">
                      <div class="ev-head">
                        <v-icon size="16" class="ev-ico">mdi-file-check-outline</v-icon>
                        <span class="ev-t grow">{{ e.title || e.id }}</span>
                        <span v-if="e.status" class="pill" :class="evTone(e.status)">
                          {{ evLabel(e.status) }}</span>
                        <button v-if="canJump(e)" class="icon-btn sm"
                          :title="$t('跳转到来源')" @click="jumpEvidence(e)">
                          <v-icon size="14">mdi-arrow-right</v-icon></button>
                      </div>
                      <div v-if="e.detail" class="ev-d">{{ e.detail }}</div>
                      <div class="chips">
                        <span v-if="e.source" class="chip">
                          <v-icon size="12">mdi-broadcast</v-icon>{{ evSourceText(e) }}</span>
                        <span v-if="e.eventAtMs" class="chip">
                          {{ $t('事件') }} {{ fmtTime(e.eventAtMs) }}</span>
                        <span v-if="e.sampledAtMs" class="chip">
                          {{ $t('采样时间') }} {{ fmtTime(e.sampledAtMs) }}</span>
                        <span class="chip">{{ $t('采集') }} {{ fmtTime(e.collectedAtMs) }}</span>
                        <span v-if="e.redactionLevel" class="chip">
                          <v-icon size="12">mdi-shield-outline</v-icon>
                          {{ redactLabel(e.redactionLevel) }}</span>
                      </div>
                    </div>
                  </div>
                </template>
              </template>
            </div>

            <div v-if="diagnosis.routing || diagnosis.usage" class="chips">
              <span v-if="diagnosis.routing" class="chip" :title="$t('模型路由')">
                <v-icon size="12">mdi-sitemap-outline</v-icon>
                {{ tierLabel(diagnosis.routing.tier) }}{{ diagnosis.routing.modelId
                  ? ` · ${diagnosis.routing.modelId}` : '' }}
                <template v-if="diagnosis.routing.reason">
                  — {{ diagnosis.routing.reason }}</template></span>
              <span v-if="diagnosis.usage" class="chip" :title="$t('用量')">
                <v-icon size="12">mdi-chart-line</v-icon>
                {{ diagnosis.usage.totalTokens }} tokens{{
                  diagnosis.usage.estimated ? ` (${$t('估算')})` : '' }}</span>
            </div>

            <details v-if="diagnosis.outboundPreview" class="outbound">
              <summary>
                <v-icon size="14">mdi-eye-outline</v-icon>
                {{ $t('出站预览（脱敏后）') }}
                <span class="chip">{{ destLabel(diagnosis.outboundPreview.destination) }}</span>
                <span class="chip">{{ diagnosis.outboundPreview.sentBytes }}/{{
                  diagnosis.outboundPreview.originalBytes }} B</span>
                <span v-if="diagnosis.outboundPreview.truncated" class="pill warn">
                  {{ $t('已截断') }}</span>
                <span v-for="r in diagnosis.outboundPreview.redactions" :key="r.kind"
                  class="chip">{{ redactKindLabel(r.kind) }}×{{ r.count }}</span>
              </summary>
              <div class="af-json">{{ diagnosis.outboundPreview.text }}</div>
            </details>
          </div>
        </article>
      </div>
    </template>
  </section>
</template>
<script setup>
import { computed, onMounted, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { fusionIncidentList, fusionDiagnose, fusionRunCreate, fusionPlanExecute,
  buildContext, errText, fmtTime, requestSourceLocate } from '../../api/ai-fusion.js'

const props = defineProps({
  assets: { type: Array, default: () => [] },
  toast: { type: Function, required: true },
  action: { type: Function, required: true },
  jump: { type: Function, default: null },
})
const items = ref([]); const current = ref(null); const notes = ref([])
const loading = ref(false); const error = ref('')
const diagnosing = ref(false); const diagnosis = ref(null); const diagError = ref('')
const creatingRun = ref(false)
const confirmedSteps = ref([]); const executing = ref(false)
const planResult = ref(null); const planError = ref('')
const stateFilter = ref('all'); const sevFilter = ref('all')

// 英文枚举全中文映射（取值见后端 Incident/RiskLevel/证据组装）
const STATE = {
  open: ['告警中', 'bad', 'mdi-bell-alert-outline'],
  cooling: ['静默中', 'warn', 'mdi-bell-off-outline'],
  resolved: ['已恢复', 'ok', 'mdi-check'],
}
const SEV = {
  critical: ['严重', 'bad'], high: ['重要', 'bad'],
  medium: ['警告', 'warn'], low: ['普通', 'mute'],
}
const RISK = { critical: '最高风险', high: '高风险', medium: '中风险', low: '低风险' }
const SCENES = { incident: '事故', database: '数据库', disk: '磁盘', docker: 'Docker',
  redis: 'Redis', terminal: '终端', automation: '自动化', deploy: '部署', sql: 'SQL',
  health: '健康', audit: '操作审计', task: '任务', feed: '动态' }
const SOURCES = { feed: '动态', audit: '操作审计', health: '健康', task: '任务',
  asset: '连接', manual: '手动', monitor: '监控', automation: '自动化' }
const KINDS = { offline: '离线', failure: '失败', failed: '失败', partial: '部分失败',
  unknown: '未知', inventory: '资产', no_alert: '正常', audit: '操作审计' }
const SIDE = {
  read: ['只读', 'mute', 'mdi-eye-outline'], write: ['写入', 'warn', 'mdi-pencil-outline'],
  destructive: ['高危', 'bad', 'mdi-delete-outline'],
  none: ['手动', 'mute', 'mdi-account-outline'],
}
const ACTIONS = { inspect: '排查', draft: 'AI 草稿', execute_approved: '执行', manual: '手动' }
const EV_STATUS = { ok: ['正常', 'ok'], empty: ['暂无', 'mute'],
  unavailable: ['未知', 'warn'], failed: ['失败', 'bad'] }
const PLAN = {
  executed: ['成功', 'ok', 'mdi-check-circle-outline'],
  completed: ['已完成', 'ok', 'mdi-check-circle-outline'],
  failed: ['失败', 'bad', 'mdi-close-circle-outline'],
  skipped: ['已跳过', 'mute', 'mdi-cancel'],
  partial: ['部分失败', 'warn', 'mdi-alert-outline'],
  waiting_approval: ['待审批', 'warn', 'mdi-account-clock-outline'],
  queued: ['排队中', 'mute', 'mdi-clock-outline'],
  collecting: ['进行中', 'run', 'mdi-loading'], analyzing: ['进行中', 'run', 'mdi-loading'],
  executing: ['进行中', 'run', 'mdi-loading'], verifying: ['进行中', 'run', 'mdi-loading'],
  cancelled: ['已取消', 'mute', 'mdi-cancel'], unknown: ['未知', 'warn', 'mdi-help-circle-outline'],
}
const TIERS = { rule: '规则', light: '标准', strong: '高级' }
const REDACT = { redacted: '隐私脱敏', none: '原样' }
const REDACT_KINDS = { secret: '密钥', phone: '手机', email: '邮箱' }
const labelOf = (map, v) => (map[v] ? $t(map[v]) : (v || ''))
const stateLabel = (s) => (STATE[s] ? $t(STATE[s][0]) : (s || '—'))
const stateTone = (s) => (STATE[s] ? STATE[s][1] : 'mute')
const stateIcon = (s) => (STATE[s] ? STATE[s][2] : 'mdi-bell-outline')
// 模拟/旧数据严重度别名归一：warning→警告、info→普通
const sevKey = (s) => ({ warning: 'medium', info: 'low' })[s] || s
const sevLabel = (s) => (SEV[sevKey(s)] ? $t(SEV[sevKey(s)][0]) : (s || '—'))
const sevTone = (s) => (SEV[sevKey(s)] ? SEV[sevKey(s)][1] : 'mute')
const riskLabel = (s) => labelOf(RISK, s)
const sceneLabel = (s) => labelOf(SCENES, s)
const sourceLabel = (s) => labelOf(SOURCES, s)
const sourceText = (list) => list.map(sourceLabel).join(' / ')
const evSourceText = (e) => [sourceLabel(e.source),
  e.kind && KINDS[e.kind] ? $t(KINDS[e.kind]) : ''].filter(Boolean).join(' / ')
const sideOf = (s) => SIDE[s] || SIDE.read
const sideLabel = (s) => $t(sideOf(s)[0])
const sideTone = (s) => sideOf(s)[1]
const sideIcon = (s) => sideOf(s)[2]
const actionLabel = (s) => labelOf(ACTIONS, s)
const evLabel = (s) => (EV_STATUS[s] ? $t(EV_STATUS[s][0]) : s)
const evTone = (s) => (EV_STATUS[s] ? EV_STATUS[s][1] : 'mute')
const planLabel = (s) => (PLAN[s] ? $t(PLAN[s][0]) : (s || '—'))
const planTone = (s) => (PLAN[s] ? PLAN[s][1] : 'mute')
const planIcon = (s) => (PLAN[s] ? PLAN[s][2] : 'mdi-circle-outline')
const tierLabel = (s) => labelOf(TIERS, s)
const redactLabel = (s) => labelOf(REDACT, s)
const redactKindLabel = (s) => labelOf(REDACT_KINDS, s)
const destLabel = (s) => (s === 'model' ? $t('模型') : s)
const genLabel = (s) => (s === 'model' ? $t('模型') : labelOf(TIERS, s))
// 图标圆色调：已恢复绿、静默灰，其余按严重度
const iconTone = (it) => (it.state === 'resolved' ? 'ok'
  : it.state === 'cooling' ? 'mute' : sevTone(it.severity))

const stateFilters = computed(() => [
  { key: 'all', label: $t('全部'), count: items.value.length },
  ...Object.keys(STATE).map((k) => ({ key: k, label: stateLabel(k),
    count: items.value.filter((i) => i.state === k).length })),
])
const sevFilters = computed(() => [
  { key: 'all', label: $t('全部'), count: items.value.length },
  ...Object.keys(SEV).map((k) => ({ key: k, label: sevLabel(k),
    count: items.value.filter((i) => sevKey(i.severity) === k).length })),
])
const shown = computed(() => items.value.filter((i) =>
  (stateFilter.value === 'all' || i.state === stateFilter.value)
  && (sevFilter.value === 'all' || sevKey(i.severity) === sevKey(sevFilter.value))))
const planStatus = computed(() =>
  planResult.value?.status || planResult.value?.run?.status || '')

// A03 可见范围：默认近 24 小时至当前，时区为本机时区
const timeZone = Intl.DateTimeFormat().resolvedOptions().timeZone || 'local'
const allowModel = ref(true)
const toLocalInput = (ms) => {
  const d = new Date(ms - new Date(ms).getTimezoneOffset() * 60000)
  return d.toISOString().slice(0, 16)
}
const rangeFrom = ref(toLocalInput(Date.now() - 24 * 3600 * 1000))
const rangeTo = ref('')
const rangeFromMs = computed(() => rangeFrom.value
  ? new Date(rangeFrom.value).getTime() : 0)
const rangeToMs = computed(() => rangeTo.value
  ? new Date(rangeTo.value).getTime() : 0)
function presetRange(hours) {
  rangeFrom.value = toLocalInput(Date.now() - hours * 3600 * 1000)
  rangeTo.value = ''
}
// A01 证据分区：历史事件 / 当前快照 / 时间未知
const evidencePartitions = computed(() => {
  const list = diagnosis.value?.evidence || []
  return [
    { key: 'historical', label: '历史', icon: 'mdi-history',
      items: list.filter(e => e.timeKind === 'historical') },
    { key: 'current_snapshot', label: '实时', icon: 'mdi-pulse',
      items: list.filter(e => e.timeKind === 'current_snapshot') },
    { key: 'unknown', label: '未知', icon: 'mdi-help-circle-outline',
      items: list.filter(e => !['historical', 'current_snapshot']
        .includes(e.timeKind)) },
  ]
})
// A04 请求代号：切换事故/刷新后旧结果丢弃，不落新对象
let requestGen = 0
async function load() {
  const gen = ++requestGen
  loading.value = true; error.value = ''
  try {
    const res = await fusionIncidentList()
    if (gen !== requestGen) return
    items.value = res.items; notes.value = res.availabilityNotes
    if (!items.value.some(i => i.id === current.value?.id)) {
      // 刷新后原事故消失：切到首项并清掉旧诊断/计划勾选
      current.value = items.value[0] || null
      diagnosis.value = null; planResult.value = null
      confirmedSteps.value = []
    }
  } catch (e) {
    if (gen === requestGen) { error.value = errText(e); items.value = [] }
  } finally { if (gen === requestGen) loading.value = false }
}
onMounted(load)
function select(it) { requestGen++; diagnosing.value = false; executing.value = false; current.value = it; diagnosis.value = null; diagError.value = ''; planResult.value = null; planError.value = ''; confirmedSteps.value = [] }
function assetOf(id) {
  return props.assets.find(a => String(a.id) === String(id)) || null
}
function contextOf(it) {
  // A03：实际发送的范围与页面预览一致（资产+起止+模型同意）
  return buildContext({ scene: it.scene || 'incident',
    asset: assetOf(it.assetId),
    assetIds: it.assetId ? [it.assetId] : [],
    incidentId: it.id, evidenceRefs: it.evidenceRefs,
    timeRange: { fromMs: rangeFromMs.value, toMs: rangeToMs.value },
    allowModel: allowModel.value })
}
async function diagnose() {
  const gen = ++requestGen
  const incidentId = current.value.id
  diagnosing.value = true; diagError.value = ''; diagnosis.value = null
  confirmedSteps.value = []; planResult.value = null; planError.value = ''
  try {
    const res = await fusionDiagnose(
      { incidentId, context: contextOf(current.value) })
    if (gen !== requestGen || current.value?.id !== incidentId) return
    diagnosis.value = res
  } catch (e) {
    if (gen === requestGen) diagError.value = errText(e)
  } finally { if (gen === requestGen) diagnosing.value = false }
}
async function executePlan() {
  const gen = requestGen
  const incidentId = current.value?.id
  executing.value = true; planError.value = ''
  try {
    const res = await fusionPlanExecute(diagnosis.value.runId,
      diagnosis.value.proposal, confirmedSteps.value)
    if (gen !== requestGen || current.value?.id !== incidentId) return
    planResult.value = res
    props.toast($t('计划已执行，结果见下方'))
  } catch (e) {
    if (gen === requestGen) planError.value = errText(e)
  } finally { if (gen === requestGen) executing.value = false }
}
async function createRun() {
  creatingRun.value = true
  try {
    const run = await fusionRunCreate({
      title: current.value.title || current.value.id,
      context: contextOf(current.value) })
    props.toast($t('运行记录已创建：{0}', [run.id]))
    props.action('runs')
  } catch (e) { props.toast($t('创建运行记录失败：{0}', [errText(e)])) }
  finally { creatingRun.value = false }
}
/** A04 类型化源引用跳转：审计/任务带行 ID 到目标页定位高亮，
 * 资产/健康证据开连接页；源记录已清理时目标页如实说明过期。 */
function canJump(e) {
  return !!assetOf(e.sourceRef?.assetId || e.assetId)
    || ['audit', 'task'].includes(e.sourceRef?.source || e.source)
}
function jumpEvidence(e) {
  const ref = e.sourceRef?.id ? e.sourceRef
    : { source: e.source, id: e.jumpRef, assetId: e.assetId,
        atMs: e.eventAtMs || 0 }
  if (ref.source === 'audit' || ref.source === 'task') {
    requestSourceLocate(ref)
    props.action(ref.source === 'audit' ? 'hub:audit' : 'hub:tasks')
    return
  }
  const asset = assetOf(ref.assetId || e.assetId)
  if (asset && props.jump) props.jump({ kind: 'open-conn' }, asset, 'incident')
  else props.toast($t('该最近记录的连接已不存在'))
}
</script>
<style scoped>
.inc{display:flex;flex-direction:column;gap:14px}
.bar{display:flex;align-items:center;gap:10px;flex-wrap:wrap}
.sp{flex:1}
.seg{display:flex;gap:2px;padding:3px;border-radius:9px;background:var(--surface-2);border:1px solid var(--border-soft)}
.seg-it{display:inline-flex;align-items:center;gap:6px;height:27px;padding:0 12px;border:0;border-radius:6px;background:transparent;color:var(--muted);font-size:12.5px;cursor:pointer;transition:background .15s,color .15s}
.seg-it:hover{color:var(--text)}
.seg-it.on{background:var(--surface);color:var(--text);font-weight:600;box-shadow:0 1px 4px rgba(20,30,50,.10)}
.seg-n{font-size:11px;color:var(--muted);font-weight:400}
.icon-btn{width:30px;height:30px;border:0;border-radius:7px;background:transparent;color:var(--muted);cursor:pointer;display:inline-flex;align-items:center;justify-content:center}
.icon-btn.sm{width:26px;height:26px;flex:none}
.icon-btn:hover{background:var(--hover);color:var(--text)}
.spin{animation:spin 1s linear infinite}
@keyframes spin{to{transform:rotate(360deg)}}
.note{display:flex;gap:8px;align-items:flex-start;padding:11px 14px;border-radius:10px;line-height:1.65;background:var(--surface-2);color:var(--muted)}
.note .v-icon{flex:none;margin-top:2px}
.split{display:grid;grid-template-columns:minmax(260px,340px) 1fr;gap:16px;align-items:start}
@media (max-width:760px){.split{grid-template-columns:1fr}}
.list{display:flex;flex-direction:column;gap:8px;max-height:66vh;overflow:auto;padding:1px}
.item{display:flex;align-items:flex-start;gap:11px;text-align:left;border:1px solid var(--border-soft);border-radius:12px;padding:13px 14px;background:var(--surface);color:var(--text);cursor:pointer;width:100%;transition:border-color .15s,box-shadow .15s,background .15s}
.item:hover{border-color:var(--border);box-shadow:0 4px 16px rgba(20,30,50,.07)}
.item.on{border-color:var(--primary);background:var(--primary-soft)}
.item-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:7px}
.item-t{font-weight:600;font-size:13px;line-height:1.45;word-break:break-word}
.st-ico{flex:none;width:32px;height:32px;border-radius:50%;display:inline-flex;align-items:center;justify-content:center;background:var(--hover);color:var(--muted)}
.st-ico.lg{width:40px;height:40px}
.st-ico.ok{background:color-mix(in srgb,var(--success) 14%,transparent);color:var(--success)}
.st-ico.run{background:var(--primary-soft);color:var(--primary)}
.st-ico.warn{background:color-mix(in srgb,var(--warning) 16%,transparent);color:var(--warning)}
.st-ico.bad{background:color-mix(in srgb,var(--danger) 14%,transparent);color:var(--danger)}
.detail{border:1px solid var(--border-soft);border-radius:14px;padding:22px 24px;background:var(--surface);display:flex;flex-direction:column;gap:16px;min-width:0}
.d-head{display:flex;gap:14px;align-items:flex-start;flex-wrap:wrap}
.d-title{flex:1;min-width:200px}
.d-title h3{margin:2px 0 9px;font-size:16px;font-weight:650;line-height:1.4;word-break:break-word}
.d-actions{display:flex;gap:8px;flex-wrap:wrap}
.chips{display:flex;flex-wrap:wrap;gap:6px;align-items:center}
.pill,.chip{display:inline-flex;align-items:center;gap:4px;padding:3px 10px;border-radius:20px;font-size:11.5px;background:var(--surface-2);color:var(--muted)}
.pill{font-weight:600}
.pill.ok{background:color-mix(in srgb,var(--success) 14%,transparent);color:var(--success)}
.pill.run{background:var(--primary-soft);color:var(--primary)}
.pill.warn{background:color-mix(in srgb,var(--warning) 16%,transparent);color:var(--warning)}
.pill.bad{background:color-mix(in srgb,var(--danger) 14%,transparent);color:var(--danger)}
.lead{margin:0;font-size:13.5px;line-height:1.75;color:var(--text-2,var(--text));word-break:break-word}
.range{display:flex;flex-direction:column;gap:10px;padding:14px;border-radius:12px;background:var(--surface-2)}
.range-row{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.range .chip{background:var(--surface)}
.allow{display:inline-flex;align-items:center;gap:6px;color:var(--muted);cursor:pointer}
.field{display:inline-flex;align-items:center;gap:7px;color:var(--muted);font-size:11.5px}
.preview{display:inline-flex;align-items:center;gap:5px;color:var(--muted);font-size:11.5px}
.block{display:flex;flex-direction:column;gap:12px}
.block-t{display:flex;align-items:center;gap:7px;font-size:12px;font-weight:650;letter-spacing:.05em;color:var(--muted)}
.block-n{font-weight:400;letter-spacing:0}
.part-t{display:flex;align-items:center;gap:6px;font-size:11.5px;font-weight:600;color:var(--muted)}
.ev-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(230px,1fr));gap:10px}
.ev{display:flex;gap:10px;align-items:flex-start;border:1px solid var(--border-soft);border-radius:10px;padding:12px 14px;background:var(--surface-2)}
.ev.col{flex-direction:column;gap:8px}
.ev-head{display:flex;align-items:center;gap:8px;width:100%}
.ev-ico{flex:none;color:var(--primary);margin-top:1px}
.ev-main{flex:1;min-width:0}
.ev-t{font-weight:550;line-height:1.5;word-break:break-word}
.ev-t.grow{flex:1;min-width:0}
.ev-d{color:var(--muted);font-size:11.5px;line-height:1.6;word-break:break-word}
.diag{display:flex;flex-direction:column;gap:16px;border-top:1px solid var(--border-soft);padding-top:18px}
.diag-head{display:flex;align-items:center;gap:10px;flex-wrap:wrap}
.diag-head h4{margin:0;font-size:15px;font-weight:650}
.risk{display:flex;gap:8px;align-items:flex-start;padding:11px 14px;border-radius:10px;line-height:1.65;background:color-mix(in srgb,var(--warning) 10%,transparent);color:var(--text-2,var(--text))}
.risk .v-icon{flex:none;margin-top:2px;color:var(--warning)}
.rows{display:flex;flex-direction:column;gap:10px}
.row{display:flex;gap:10px;align-items:flex-start}
.row-ico{flex:none;margin-top:2px;color:var(--muted)}
.row-ico.ok{color:var(--success)}
.row-ico.run{color:var(--primary)}
.row-ico.warn{color:var(--warning)}
.row-ico.bad{color:var(--danger)}
.row-main{flex:1;min-width:0;line-height:1.65;word-break:break-word}
.row-t{font-weight:550;margin-right:6px}
.row-sub{color:var(--muted);line-height:1.6;margin-top:2px;display:flex;align-items:center;gap:5px}
.row-sub.inline{display:inline;margin-left:6px}
.ids{display:inline-flex;flex-wrap:wrap;gap:4px;margin-left:6px;vertical-align:middle}
.id-chip{font-family:ui-monospace,Menlo,Consolas,monospace;font-size:10.5px;padding:1px 7px;border-radius:8px;background:var(--hover);color:var(--muted);white-space:nowrap}
.tl{list-style:none;margin:0;padding:0;display:flex;flex-direction:column}
.tl-it{position:relative;display:flex;gap:12px;padding:0 0 18px;align-items:flex-start}
.tl-it:last-child{padding-bottom:2px}
.tl-it::before{content:'';position:absolute;left:10px;top:24px;bottom:0;width:2px;background:var(--border-soft)}
.tl-it:last-child::before{display:none}
.tl-dot{flex:none;width:22px;height:22px;border-radius:50%;display:inline-flex;align-items:center;justify-content:center;background:var(--hover);color:var(--muted);z-index:1}
.tl-dot.warn{background:color-mix(in srgb,var(--warning) 16%,transparent);color:var(--warning)}
.tl-dot.bad{background:color-mix(in srgb,var(--danger) 14%,transparent);color:var(--danger)}
.tl-main{flex:1;min-width:0;padding-top:2px}
.tl-t{display:flex;align-items:center;gap:7px;flex-wrap:wrap;font-weight:550;font-size:13px;line-height:1.5}
.tl-d{color:var(--muted);line-height:1.6;margin-top:2px;word-break:break-word}
.check{flex:none;display:inline-flex;align-items:center;gap:6px;padding:5px 12px;border:1px solid var(--border-soft);border-radius:20px;color:var(--muted);cursor:pointer;transition:background .15s,color .15s,border-color .15s}
.check.on{border-color:var(--warning);background:color-mix(in srgb,var(--warning) 14%,transparent);color:var(--text);font-weight:600}
.plan-foot{display:flex;justify-content:flex-end}
.outcome{display:flex;flex-direction:column;gap:12px;padding:14px;border-radius:12px;background:var(--surface-2)}
.cov-err{color:var(--danger)}
.outbound summary{display:flex;align-items:center;gap:7px;flex-wrap:wrap;cursor:pointer;color:var(--muted)}
.outbound .af-json{margin-top:10px}
</style>
