<template>
  <!-- 四旗舰入口：整卡可点打开，问 AI 图标悬停；计划校验默认折叠 -->
  <section class="flags">
    <div class="grid">
      <div v-for="f in FLAGSHIPS" :key="f.key" class="card" role="button" tabindex="0"
        :title="$t(f.openLabel)" @click="openFlagship(f)" @keyup.enter="openFlagship(f)">
        <div class="card-top">
          <span class="ico"><v-icon size="19">{{ f.icon }}</v-icon></span>
          <button class="ask" :title="$t('问 AI')" @click.stop="askFlagship(f)">
            <v-icon size="16">mdi-creation-outline</v-icon></button>
        </div>
        <div class="card-t">{{ $t(f.title) }}</div>
        <div class="card-open">{{ $t(f.openLabel) }}
          <v-icon size="14">mdi-arrow-right</v-icon></div>
      </div>
    </div>

    <div class="plan">
      <button class="plan-head" :title="planOpen ? $t('收起') : $t('展开')"
        @click="planOpen = !planOpen">
        <span class="ico sm"><v-icon size="16">mdi-clipboard-check-outline</v-icon></span>
        <span class="plan-t">{{ $t('计划校验') }}</span>
        <span v-if="result && result.valid != null" class="pill"
          :class="result.valid ? 'ok' : 'bad'">
          {{ result.valid ? $t('校验通过') : $t('校验未通过') }}</span>
        <span class="sp"></span>
        <v-icon size="17" class="chev">{{ planOpen ? 'mdi-chevron-up' : 'mdi-chevron-down' }}</v-icon>
      </button>
      <div v-if="planOpen" class="plan-body">
        <textarea v-model="planText" class="lm-input plan-text" rows="4"
          :placeholder="$t('粘贴计划 JSON')"></textarea>
        <div class="plan-actions">
          <button class="lm-btn primary" :disabled="!planText.trim() || validating" @click="validate">
            {{ validating ? $t('校验中…') : $t('校验计划') }}</button>
          <span v-if="result?.requiresApproval" class="pill warn">{{ $t('执行前需审批') }}</span>
          <span v-if="result?.maxRisk" class="pill" :class="risk(result.maxRisk).tone">
            {{ $t('最高风险') }}：{{ riskLabel(result.maxRisk) }}</span>
          <span v-if="result?.proposal?.steps" class="chip">
            {{ $t('{0} 个步骤', [result.proposal.steps.length]) }}</span>
        </div>
        <div v-if="error" class="af-err" role="alert">{{ error }}</div>
        <template v-if="result">
          <p v-if="result.summary" class="lead">{{ result.summary }}</p>
          <div v-for="(e, i) in result.errors" :key="'e' + i" class="msg bad">
            <v-icon size="15">mdi-alert-octagon-outline</v-icon><span>{{ e }}</span></div>
          <div v-for="(w, i) in result.warnings" :key="'w' + i" class="msg warn">
            <v-icon size="15">mdi-alert-outline</v-icon><span>{{ w }}</span></div>
        </template>
      </div>
    </div>
  </section>
</template>
<script setup>
import { ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { fusionPlanValidate, buildContext, errText } from '../../api/ai-fusion.js'
import { pickAssetForModule } from './modules.js'

const props = defineProps({
  assets: { type: Array, default: () => [] },
  selectedAsset: { type: Object, default: null },
  ask: { type: Function, required: true },
  jump: { type: Function, required: true },
  toast: { type: Function, required: true },
})
const FLAGSHIPS = [
  { key: 'sql-lab', title: 'SQL 优化实验室', icon: 'mdi-database-search', scene: 'sql-optimize',
    assetKinds: 'db', jump: { kind: 'open-query' }, openLabel: '打开查询',
    ask: '进入 SQL 优化实验室：先看执行计划和现有索引，再给改写或索引候选并说明验证方法' },
  { key: 'disk', title: '磁盘诊断', icon: 'mdi-harddisk', scene: 'disk-diagnose',
    assetKinds: 'any', jump: { kind: 'open-monitor', monitorTab: 'disk' }, openLabel: '打开磁盘分析',
    ask: '帮我做磁盘空间诊断：先看扫描结果和历史增长，再列可释放候选及风险' },
  { key: 'automation', title: '自动化设计', icon: 'mdi-clock-plus-outline', scene: 'automation-design',
    assetKinds: 'any', jump: { kind: 'open-automation-draft' }, openLabel: '打开自动化',
    ask: '把我的需求设计成自动化任务草稿，校验动作、目标和失败处理，不要直接启用' },
  { key: 'deploy', title: '部署变更', icon: 'mdi-upload-network-outline', scene: 'deploy-change',
    assetKinds: 'docker', jump: { kind: 'open-conn' }, openLabel: '打开容器连接',
    ask: '帮我准备一次部署变更：列差异、依赖、备份、健康验证和回滚计划' },
]
function assetFor(f) {
  return pickAssetForModule({ assetKinds: f.assetKinds }, props.assets, props.selectedAsset)
}
function openFlagship(f) {
  const asset = assetFor(f)
  if (f.assetKinds !== 'any' && !asset) {
    props.toast($t('暂无匹配的连接，请先添加后再打开')); return
  }
  props.jump(f.jump, asset, f.scene)
}
function askFlagship(f) {
  props.ask(f.scene, $t(f.ask), assetFor(f), { flagship: f.key })
}
const planOpen = ref(false)
const planText = ref(''); const validating = ref(false)
const result = ref(null); const error = ref('')
async function validate() {
  error.value = ''; result.value = null
  // JSON 计划按 Proposal 组装；非 JSON 按逐行纯文本步骤组装，不直接报错
  let plan
  try { plan = JSON.parse(planText.value) } catch { plan = null }
  validating.value = true
  try {
    const context = buildContext({
      scene: plan?.scene || 'incident', asset: props.selectedAsset,
      scope: 'propose' })
    result.value = await fusionPlanValidate(plan, planText.value, context)
  } catch (e) { error.value = $t('计划校验失败：{0}', [errText(e)]) }
  finally { validating.value = false }
}

const RISK = {
  low: ['低风险', 'ok'], medium: ['中风险', 'warn'],
  high: ['高风险', 'bad'], critical: ['严重', 'bad'],
}
const risk = (r) => ({ tone: RISK[r]?.[1] || 'mute' })
const riskLabel = (r) => (RISK[r] ? $t(RISK[r][0]) : r)
</script>
<style scoped>
.flags{margin-bottom:28px;display:flex;flex-direction:column;gap:12px}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(230px,1fr));gap:12px}
.card{border:1px solid var(--border-soft);border-radius:14px;padding:18px;background:var(--surface);cursor:pointer;display:flex;flex-direction:column;gap:14px;transition:border-color .15s,box-shadow .15s}
.card:hover{border-color:var(--border);box-shadow:0 4px 16px rgba(20,30,50,.07)}
.card:focus-visible{outline:2px solid var(--primary);outline-offset:1px}
.card-top{display:flex;align-items:flex-start;justify-content:space-between}
.ico{flex:none;width:40px;height:40px;border-radius:11px;display:inline-flex;align-items:center;justify-content:center;background:var(--primary-soft);color:var(--primary)}
.ico.sm{width:32px;height:32px;border-radius:9px}
.ask{flex:none;width:30px;height:30px;border:0;border-radius:7px;background:transparent;color:var(--muted);cursor:pointer;display:inline-flex;align-items:center;justify-content:center;opacity:0;transition:opacity .15s,background .15s,color .15s}
.card:hover .ask,.ask:focus-visible{opacity:1}
.ask:hover{background:var(--primary-soft);color:var(--primary)}
.card-t{font-size:14.5px;font-weight:650;line-height:1.4}
.card-open{display:flex;align-items:center;gap:5px;font-size:12px;color:var(--muted);transition:color .15s}
.card:hover .card-open{color:var(--primary)}
.plan{border:1px solid var(--border-soft);border-radius:14px;background:var(--surface);overflow:hidden}
.plan-head{display:flex;align-items:center;gap:11px;width:100%;padding:13px 16px;border:0;background:transparent;color:var(--text);cursor:pointer;text-align:left;transition:background .15s}
.plan-head:hover{background:var(--hover)}
.plan-t{font-size:13.5px;font-weight:600}
.sp{flex:1}
.chev{color:var(--muted)}
.plan-body{padding:2px 16px 16px;display:flex;flex-direction:column;gap:12px}
.plan-text{font-family:var(--mono,monospace);line-height:1.65;padding:10px 12px;border-radius:10px}
.plan-actions{display:flex;align-items:center;flex-wrap:wrap;gap:8px}
.pill,.chip{display:inline-flex;align-items:center;gap:5px;padding:3px 10px;border-radius:20px;font-size:11.5px;background:var(--surface-2);color:var(--muted);white-space:nowrap}
.pill{font-weight:600}
.pill.ok{background:color-mix(in srgb,var(--success) 14%,transparent);color:var(--success)}
.pill.warn{background:color-mix(in srgb,var(--warning) 16%,transparent);color:var(--warning)}
.pill.bad{background:color-mix(in srgb,var(--danger) 14%,transparent);color:var(--danger)}
.lead{margin:0;font-size:13px;line-height:1.7;color:var(--muted)}
.msg{display:flex;gap:8px;align-items:flex-start;padding:11px 14px;border-radius:10px;line-height:1.65;color:var(--text-2,var(--text))}
.msg .v-icon{flex:none;margin-top:2px}
.msg.bad{background:color-mix(in srgb,var(--danger) 10%,transparent)}
.msg.bad .v-icon{color:var(--danger)}
.msg.warn{background:color-mix(in srgb,var(--warning) 10%,transparent)}
.msg.warn .v-icon{color:var(--warning)}
</style>
