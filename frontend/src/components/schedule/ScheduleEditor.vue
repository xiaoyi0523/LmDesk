<template>
  <div class="se">
    <div class="se-steps">
      <button v-for="(s,i) in SECTIONS" :key="s.v" class="se-step" :class="{on:section===s.v}"
              @click="section=s.v">
        <span class="se-step-n">{{ i+1 }}</span>
        <v-icon size="15">{{ s.icon }}</v-icon>{{ $t(s.label) }}
      </button>
    </div>
    <div class="se-body">
      <div v-if="error" class="lm-msg warn" style="margin-bottom:12px">{{ error }}</div>

      <div v-if="section==='basic'" class="sc-rise">
        <div class="sc-section"><v-icon size="16">mdi-file-document-outline</v-icon>{{ $t('基本信息') }}</div>
        <div class="sc-grid2">
          <LmField :label="$t('任务名称')" required>
            <input v-model="draft.name" class="lm-input" :placeholder="$t('如：订单库每日备份')"></LmField>
          <LmField :label="$t('分组')" :hint="$t('面板与列表按分组归类')">
            <input v-model="spec.group" class="lm-input" list="sc-groups" :placeholder="$t('如：数据库 / 运维 / 网络')">
            <datalist id="sc-groups"><option v-for="g in groups" :key="g" :value="g"></option></datalist></LmField>
        </div>
        <div class="sc-grid3">
          <LmField :label="$t('危险等级')">
            <select v-model="spec.danger_level" class="lm-input">
              <option value="normal">{{ $t('普通') }}</option>
              <option value="sensitive">{{ $t('敏感（首次确认）') }}</option>
              <option value="high">{{ $t('高危（每次审批）') }}</option></select></LmField>
          <LmField :label="$t('任务超时（秒）')" :hint="$t('0 为不限')">
            <input v-model.number="draft.timeout_secs" type="number" min="0" class="lm-input"></LmField>
          <LmField :label="$t('状态')">
            <label class="se-check"><label class="sc-switch">
              <input v-model="draft.enabled" type="checkbox"><i></i></label>
              {{ draft.enabled ? $t('启用调度') : $t('停用') }}</label></LmField>
        </div>
        <label class="se-check"><input v-model="spec.important" type="checkbox">
          <v-icon size="15" color="var(--warning)">mdi-star</v-icon>
          {{ $t('重要任务（失败升级为要紧提醒）') }}</label>
      </div>

      <EditorCron v-else-if="section==='schedule'" :draft="draft" class="sc-rise" />
      <EditorTargets v-else-if="section==='targets'" :draft="draft" :assets="assets" class="sc-rise" />
      <EditorSteps v-else-if="section==='steps'" :draft="draft" class="sc-rise" />

      <div v-else-if="section==='triggers'" class="sc-rise">
        <div class="sc-section"><v-icon size="16">mdi-lightning-bolt-outline</v-icon>{{ $t('触发器') }}
          <span class="sc-tag">{{ $t('时间调度始终生效，可叠加事件触发') }}</span></div>
        <div v-for="(tr,i) in spec.triggers" :key="i" class="se-trigger sc-card sc-rise" :style="{'--i':i}">
          <div class="se-trigger-head">
            <v-icon size="16" color="var(--primary)">{{ triggerOf(tr.type).icon }}</v-icon>
            <select v-model="tr.type" class="lm-input" style="width:auto" @change="tr.config={}">
              <option v-for="t in TRIGGER_TYPES" :key="t.v" :value="t.v">{{ $t(t.label) }}</option></select>
            <span class="sp"></span>
            <button class="lm-icon-btn" :title="$t('删除触发器')" @click="spec.triggers.splice(i,1)">
              <v-icon size="14">mdi-delete-outline</v-icon></button>
          </div>
          <div v-if="triggerOf(tr.type).fields.length" class="sc-grid3" style="margin-top:10px">
            <LmField v-for="fld in triggerOf(tr.type).fields" :key="fld.k" :label="$t(fld.label)">
              <select v-if="fld.type==='select'" v-model="tr.config[fld.k]" class="lm-input">
                <option v-for="o in fld.options" :key="o.v" :value="o.v">{{ $t(o.l) }}</option></select>
              <input v-else v-model="tr.config[fld.k]" class="lm-input" :class="{mono:fld.mono}"
                :type="fld.type==='num' ? 'number' : 'text'" :placeholder="fld.ph || ''">
            </LmField>
          </div>
          <p v-if="tr.type==='heartbeat'" class="sc-hint">
            {{ $t('外部脚本定期 ping 专属地址，超时未报到触发本任务告警') }}</p>
          <p v-if="tr.type==='webhook'" class="sc-hint">
            {{ $t('外部系统 POST 到本机端点并带令牌即可触发，可传参') }}</p>
        </div>
        <div v-if="!spec.triggers.length" class="sc-empty">{{ $t('暂无事件触发器，仅按时间调度') }}</div>
        <button class="lm-btn" @click="spec.triggers.push({type:'file',config:{}})">
          <v-icon size="15">mdi-plus</v-icon>{{ $t('添加触发器') }}</button>
      </div>

      <div v-else-if="section==='policies'" class="sc-rise">
        <div class="sc-section"><v-icon size="16">mdi-shield-outline</v-icon>{{ $t('可靠性策略') }}</div>
        <div class="sc-grid3">
          <LmField :label="$t('上次未跑完时')">
            <select v-model="spec.policies.overlap" class="lm-input" @change="syncOverlap">
              <option value="skip">{{ $t('跳过本次') }}</option>
              <option value="queue">{{ $t('排队等待') }}</option>
              <option value="parallel">{{ $t('并行执行') }}</option></select></LmField>
          <LmField :label="$t('错过补跑')">
            <select v-model="spec.policies.miss" class="lm-input" @change="draft.missed=spec.policies.miss">
              <option value="skip">{{ $t('不补') }}</option>
              <option value="run_once">{{ $t('补最近一次') }}</option>
              <option value="run_all">{{ $t('全部补（封顶）') }}</option></select></LmField>
          <LmField :label="$t('目标并发上限')">
            <input v-model.number="spec.policies.concurrency" type="number" min="1" class="lm-input"></LmField>
          <LmField :label="$t('资源锁')" :hint="$t('同锁任务互斥，如同一库只跑一个备份')">
            <input v-model="spec.policies.lock_key" class="lm-input mono" :placeholder="$t('如：db:orders')"></LmField>
          <LmField :label="$t('请求限流 QPS')" :hint="$t('0 为不限')">
            <input v-model.number="spec.policies.rate_qps" type="number" min="0" class="lm-input"></LmField>
          <LmField :label="$t('批量目标每批个数')" :hint="$t('0 为不分批')">
            <input v-model.number="spec.policies.batch_size" type="number" min="0" class="lm-input"></LmField>
          <LmField :label="$t('每日运行配额')" :hint="$t('0 为不限，超限暂停并告警')">
            <input v-model.number="spec.policies.quota_daily" type="number" min="0" class="lm-input"></LmField>
        </div>
        <div class="sc-section" style="margin-top:14px"><v-icon size="16">mdi-cog-outline</v-icon>{{ $t('维护窗口') }}</div>
        <div class="se-inline">
          <label class="se-check"><input v-model="spec.policies.maintenance.enabled" type="checkbox">
            {{ $t('维护时段内自动跳过') }}</label>
          <input v-model="spec.policies.maintenance.from" type="time" class="lm-input" style="width:auto"
            :disabled="!spec.policies.maintenance.enabled">
          <span class="muted">–</span>
          <input v-model="spec.policies.maintenance.to" type="time" class="lm-input" style="width:auto"
            :disabled="!spec.policies.maintenance.enabled">
        </div>
        <div class="sc-section" style="margin-top:16px"><v-icon size="16">mdi-bell-alert-outline</v-icon>{{ $t('通知策略') }}</div>
        <div class="se-inline">
          <label class="se-check"><input v-model="spec.policies.notify.on_failure" type="checkbox"
            @change="draft.notify_on_failure=spec.policies.notify.on_failure">{{ $t('失败通知') }}</label>
          <label class="se-check"><input v-model="spec.policies.notify.on_success" type="checkbox">{{ $t('成功也通知') }}</label>
          <span class="muted">{{ $t('连续失败') }}</span>
          <input v-model.number="spec.policies.notify.consecutive" type="number" min="1"
            class="lm-input" style="width:64px">
          <span class="muted">{{ $t('次才通知') }}</span>
        </div>
        <LmField :label="$t('通知渠道')" style="margin-top:12px">
          <div class="se-inline">
            <label v-for="ch in CHANNELS" :key="ch.v" class="se-check">
              <input type="checkbox" :checked="spec.policies.notify.channels.includes(ch.v)"
                @change="toggleChannel(ch.v, $event.target.checked)">{{ $t(ch.label) }}</label>
          </div>
        </LmField>
        <div class="sc-grid2">
          <LmField v-if="spec.policies.notify.channels.includes('webhook')" :label="$t('Webhook 地址')"
            :hint="$t('留空用设置页的 Webhook 默认地址')">
            <input v-model="spec.policies.notify.webhook_url" class="lm-input mono" :placeholder="$t('留空用全局默认地址')"></LmField>
          <LmField v-if="spec.policies.notify.channels.includes('email')" :label="$t('通知邮箱')"
            :hint="$t('SMTP 在设置页「邮件通知」统一配置，这里只覆盖收件人')">
            <input v-model="spec.policies.notify.email.to" class="lm-input mono" :placeholder="$t('留空用默认收件人')"></LmField>
          <LmField v-if="spec.policies.notify.channels.includes('email') && spec.policies.notify.email.host"
            :label="$t('SMTP 服务器（旧任务自带）')" :hint="$t('清空后改用设置页统一配置')">
            <input v-model="spec.policies.notify.email.host" class="lm-input mono" placeholder="smtp.example.com"></LmField>
        </div>
        <div class="sc-section" style="margin-top:14px"><v-icon size="16">mdi-bell-outline</v-icon>{{ $t('系统通知') }}</div>
        <div class="se-inline">
          <label class="se-check"><input type="checkbox"
            :checked="spec.policies.notify.system.enabled"
            @change="toggleSystemNotify($event.target.checked)">{{ $t('启用系统通知') }}</label>
          <label class="se-check"><input v-model="spec.policies.notify.system.only_failure" type="checkbox"
            :disabled="!spec.policies.notify.system.enabled">{{ $t('仅失败时通知') }}</label>
          <label class="se-check"><input v-model="spec.policies.notify.system.sound" type="checkbox"
            :disabled="!spec.policies.notify.system.enabled">{{ $t('提示音') }}</label>
        </div>
        <div class="sc-grid2" style="margin-top:12px">
          <LmField :label="$t('标题模板')" :hint="$t('留空用默认标题，可用变量见下方')">
            <input v-model="spec.policies.notify.system.title_template" class="lm-input"
              :disabled="!spec.policies.notify.system.enabled"
              :placeholder="$t('留空用默认标题')"></LmField>
          <LmField :label="$t('点击跳转')">
            <select v-model="spec.policies.notify.system.target" class="lm-input"
              :disabled="!spec.policies.notify.system.enabled">
              <option value="run">{{ $t('本次运行日志') }}</option>
              <option value="schedule">{{ $t('任务编辑') }}</option>
              <option value="home">{{ $t('智能动态首页') }}</option>
              <option value="none">{{ $t('不跳转') }}</option></select></LmField>
          <LmField :label="$t('正文模板')" :hint="$t('变量：task.name / status / error / duration / run.id（双花括号）')">
            <input v-model="spec.policies.notify.system.body_template" class="lm-input"
              :disabled="!spec.policies.notify.system.enabled"
              :placeholder="$t('留空用默认正文')"></LmField>
        </div>
      </div>

      <div v-else-if="section==='vars'" class="sc-rise">
        <div class="sc-section"><v-icon size="16">mdi-code-tags</v-icon>{{ $t('任务变量') }}
          <span class="sc-tag">{{ $t('覆盖全局变量，密钥加密不回显') }}</span></div>
        <div v-for="(v,i) in spec.variables" :key="i" class="se-var-row sc-rise" :style="{'--i':i}">
          <input v-model="v.key" class="lm-input mono" :placeholder="$t('变量名')">
          <input v-model="v.value" class="lm-input mono" :type="v.secret ? 'password' : 'text'"
            :placeholder="$t('变量值')">
          <label class="se-check"><input v-model="v.secret" type="checkbox">{{ $t('密钥') }}</label>
          <button class="lm-icon-btn" :title="$t('删除变量')" @click="spec.variables.splice(i,1)">
            <v-icon size="14">mdi-delete-outline</v-icon></button>
        </div>
        <button class="lm-btn" @click="spec.variables.push({key:'',value:'',secret:false})">
          <v-icon size="15">mdi-plus</v-icon>{{ $t('添加变量') }}</button>
        <p class="sc-hint" style="margin-top:10px">
          {{ $t('内置变量：') }}<span class="mono">『now』『date』『target.name』『target.host』『task.name』『run.id』</span>
          {{ $t('（实际写作双花括号）') }}</p>
        <div class="sc-section" style="margin-top:18px"><v-icon size="16">mdi-graph-outline</v-icon>{{ $t('任务依赖') }}</div>
        <div v-for="(dep,i) in spec.dependencies" :key="i" class="se-var-row sc-rise" :style="{'--i':i}">
          <select v-model="dep.task_id" class="lm-input">
            <option value="">{{ $t('选择前置任务') }}</option>
            <option v-for="t in otherTasks" :key="t.id" :value="t.id">{{ t.name }}</option></select>
          <select v-model="dep.on" class="lm-input" style="width:auto">
            <option value="success">{{ $t('成功后执行') }}</option>
            <option value="failure">{{ $t('失败后执行') }}</option>
            <option value="always">{{ $t('完成后执行') }}</option></select>
          <button class="lm-icon-btn" :title="$t('删除依赖')" @click="spec.dependencies.splice(i,1)">
            <v-icon size="14">mdi-delete-outline</v-icon></button>
        </div>
        <div v-if="!spec.dependencies.length" class="sc-empty" style="padding:14px">{{ $t('暂无依赖，独立调度') }}</div>
        <button class="lm-btn" @click="spec.dependencies.push({task_id:'',on:'success'})">
          <v-icon size="15">mdi-plus</v-icon>{{ $t('添加依赖') }}</button>
        <div v-if="depCheck.edges.length" class="se-dep-graph">
          <span v-for="(e,i) in depCheck.edges" :key="i" class="sc-tag">
            {{ e.fromName }} → {{ e.toName }}</span>
        </div>
        <div v-for="(e,i) in depCheck.errors" :key="'de'+i" class="lm-msg warn" role="alert">
          {{ e.message }}</div>
      </div>
    </div>
    <div class="se-foot">
      <button class="lm-btn" @click="emit('cancel')">{{ $t('取消') }}</button>
      <span class="sp"></span>
      <button class="lm-btn" @click="validate() && emit('dry')"><v-icon size="15">mdi-play-circle-outline</v-icon>{{ $t('模拟运行') }}</button>
      <button class="lm-btn primary" @click="validate() && emit('save')">
        <v-icon size="15">mdi-content-save-outline</v-icon>{{ $t('保存任务') }}</button>
    </div>
  </div>
</template>
<script setup>
// 编辑器外壳：基本→调度→目标→动作/流水线→触发器→策略→变量与依赖 分步表单。
// draft 为父级 reactive 任务对象；保存/模拟/取消经 emit 交父级（父级做 diff 预览）。
import { computed, ref } from 'vue'
import './schedule.css'
import LmField from '../shared/LmField.vue'
import EditorCron from './EditorCron.vue'
import EditorTargets from './EditorTargets.vue'
import EditorSteps from './EditorSteps.vue'
import { parseCron } from '../../api/schedule.js'
import { TRIGGER_TYPES, triggerOf } from './schedule-meta.js'
import { checkDependencies } from './schedule-insights.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ draft: { type: Object, required: true },
  assets: { type: Array, default: () => [] }, tasks: { type: Array, default: () => [] } })
const emit = defineEmits(['save', 'dry', 'cancel'])
const draft = props.draft
const spec = computed(() => draft.payload.spec)
const section = ref('basic')
const error = ref('')
const SECTIONS = [
  { v: 'basic', label: '基本', icon: 'mdi-file-document-outline' },
  { v: 'schedule', label: '调度', icon: 'mdi-clock-outline' },
  { v: 'targets', label: '目标', icon: 'mdi-target' },
  { v: 'steps', label: '动作/流水线', icon: 'mdi-sitemap-outline' },
  { v: 'triggers', label: '触发器', icon: 'mdi-lightning-bolt-outline' },
  { v: 'policies', label: '策略', icon: 'mdi-shield-outline' },
  { v: 'vars', label: '变量与依赖', icon: 'mdi-code-tags' },
]
const CHANNELS = [
  { v: 'feed', label: '智能动态' }, { v: 'toast', label: '应用内提示' },
  { v: 'webhook', label: 'Webhook' }, { v: 'email', label: '邮件' }, { v: 'system', label: '系统通知' },
]
const groups = computed(() => [...new Set(props.tasks.map(t => t.payload?.spec?.group).filter(Boolean))])
const otherTasks = computed(() => props.tasks.filter(t => t.id && t.id !== draft.id))
// 依赖检查含当前草稿：循环/缺失/自依赖保存前即报错（validate 拦截）
const depCheck = computed(() => checkDependencies(
  [...props.tasks.filter(t => t.id !== draft.id), draft]))
// overlap 与顶层 concurrency 枚举是同一防重入策略的两种写法，保持同步；
 // policies.concurrency 是目标并发数字，与之无关，不要混写（S01）
function syncOverlap() {
  draft.concurrency = { skip: 'skip_if_running', queue: 'queue',
    parallel: 'allow_parallel' }[spec.value.policies.overlap] || 'skip_if_running'
}
function toggleChannel(v, on) {
  const list = spec.value.policies.notify.channels
  const at = list.indexOf(v)
  if (on && at < 0) list.push(v)
  if (!on && at >= 0) list.splice(at, 1)
  if (v === 'system') spec.value.policies.notify.system.enabled = on
}
function toggleSystemNotify(on) {
  spec.value.policies.notify.system.enabled = on
  toggleChannel('system', on)
}
function validate() {
  error.value = ''
  if (!draft.name.trim()) { error.value = $t('请填写任务名称'); section.value = 'basic'; return false }
  if (draft.kind === 'cron' && !parseCron(spec.value.schedule.cron)) {
    error.value = $t('Cron 表达式不合法'); section.value = 'schedule'; return false
  }
  if (draft.kind === 'once' && !spec.value.schedule.run_at) {
    error.value = $t('请选择一次性执行时刻'); section.value = 'schedule'; return false
  }
  if (!spec.value.targets.length) { error.value = $t('至少选择一个执行目标'); section.value = 'targets'; return false }
  if (!spec.value.steps.length) { error.value = $t('至少添加一个动作步骤'); section.value = 'steps'; return false }
  if (!depCheck.value.ok) { error.value = depCheck.value.errors[0].message; section.value = 'vars'; return false }
  return true
}
</script>
<style scoped>
.se{display:flex;flex-direction:column;height:100%;min-height:0}
.se-steps{display:flex;gap:4px;padding:10px 12px 0;flex-wrap:wrap;flex:none}
.se-step{display:inline-flex;align-items:center;gap:6px;padding:6px 12px;border-radius:8px 8px 0 0;
  color:var(--muted);font-size:12.5px;border:1px solid transparent;border-bottom:none;
  transition:all .18s ease}
.se-step:hover{color:var(--text);transform:translateY(-1px)}
.se-step.on{color:var(--text);font-weight:650;background:var(--surface-2);border-color:var(--border-soft)}
.se-step-n{width:17px;height:17px;border-radius:50%;background:var(--surface-2);color:var(--muted);
  font-size:10.5px;display:inline-flex;align-items:center;justify-content:center}
.se-step.on .se-step-n{background:var(--primary);color:#fff}
.se-body{flex:1;overflow:auto;padding:16px;background:var(--surface-2);
  border-top:1px solid var(--border-soft)}
.se-body>*{max-width:880px}
.se-check{display:inline-flex;align-items:center;gap:6px;cursor:pointer;font-size:12.5px;min-height:30px}
.se-inline{display:flex;align-items:center;gap:14px;flex-wrap:wrap}
.se-trigger{padding:12px 14px;margin-bottom:10px}
.se-trigger-head{display:flex;align-items:center;gap:8px}
.se-var-row{display:flex;align-items:center;gap:8px;margin-bottom:8px}
.se-var-row .lm-input{flex:1}
.se-foot{flex:none;display:flex;align-items:center;gap:8px;padding:10px 12px;
  border-top:1px solid var(--border-soft)}
.sp{flex:1}
.se-dep-graph{display:flex;flex-wrap:wrap;gap:6px;margin-top:10px}
</style>
