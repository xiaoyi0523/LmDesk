<template>
  <!-- 五闭环入口：事故工作台在页签里，这里是其余四个旗舰入口 + 计划校验 -->
  <section class="af-sec">
    <h3 class="af-sec-t"><v-icon size="16">mdi-target</v-icon>{{ $t('旗舰闭环') }}
      <span class="muted">{{ $t('发现 → 证据 → 诊断 → 计划 → 审批 → 执行 → 验证 → 复盘') }}</span></h3>
    <div class="af-grid">
      <div v-for="f in FLAGSHIPS" :key="f.key" class="af-mod">
        <div class="af-mod-h"><v-icon size="16">{{ f.icon }}</v-icon>{{ $t(f.title) }}</div>
        <p>{{ $t(f.desc) }}</p>
        <div class="af-mod-f">
          <button class="lm-btn primary" @click="openFlagship(f)">{{ $t(f.openLabel) }}</button>
          <button class="lm-btn" @click="askFlagship(f)">
            <v-icon size="14">mdi-creation-outline</v-icon>{{ $t('问 AI') }}</button>
        </div>
      </div>
    </div>
    <div class="af-card" style="margin-top:10px">
      <div class="af-row">
        <b>{{ $t('计划校验') }}</b>
        <span class="muted">{{ $t('粘贴计划 JSON（Proposal 形状或含 steps）或逐行纯文本，先经 ai_fusion_plan_validate 校验再执行') }}</span>
      </div>
      <textarea v-model="planText" class="lm-input" rows="4" style="margin-top:8px;font-family:var(--mono,monospace)"
        :placeholder="$t('粘贴计划 JSON（title/steps，步骤含 title/tool/asset_id）或逐行写步骤')"></textarea>
      <div class="af-row" style="margin-top:8px">
        <button class="lm-btn primary" :disabled="!planText.trim() || validating" @click="validate">
          {{ validating ? $t('校验中…') : $t('校验计划') }}</button>
        <span v-if="result && result.valid != null" class="af-sev" :class="result.valid ? 'ok' : 'failed'">
          {{ result.valid ? $t('校验通过') : $t('校验未通过') }}</span>
        <span v-if="result?.requiresApproval" class="af-sev warning">
          {{ $t('执行前需审批') }}</span>
        <span v-if="result?.maxRisk" class="af-sev" :class="result.maxRisk">
          {{ $t('最高风险') }}: {{ result.maxRisk }}</span>
        <span v-if="result?.proposal?.steps" class="muted">
          {{ $t('{0} 个步骤', [result.proposal.steps.length]) }}</span>
      </div>
      <div v-if="error" class="af-err" role="alert" style="margin-top:8px">{{ error }}</div>
      <template v-if="result">
        <p v-if="result.summary" style="margin:8px 0 0;color:var(--text-2)">{{ result.summary }}</p>
        <ul v-if="result.errors.length" class="tight">
          <li v-for="(e, i) in result.errors" :key="'e' + i" style="color:var(--danger)">{{ e }}</li></ul>
        <ul v-if="result.warnings.length" class="tight">
          <li v-for="(w, i) in result.warnings" :key="'w' + i">{{ w }}</li></ul>
      </template>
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
    desc: '选中查询 → 实际方言与索引 → 执行计划 → 索引或改写候选 → 隔离验证等价与耗时',
    ask: '进入 SQL 优化实验室：先看执行计划和现有索引，再给改写或索引候选并说明验证方法' },
  { key: 'disk', title: '磁盘诊断', icon: 'mdi-harddisk', scene: 'disk-diagnose',
    assetKinds: 'any', jump: { kind: 'open-monitor', monitorTab: 'disk' }, openLabel: '打开磁盘分析',
    desc: '读取已完成扫描与历史增量，本地计算可回收候选，AI 解释用途与风险',
    ask: '帮我做磁盘空间诊断：先看扫描结果和历史增长，再列可释放候选及风险' },
  { key: 'automation', title: '自动化设计', icon: 'mdi-clock-plus-outline', scene: 'automation-design',
    assetKinds: 'any', jump: { kind: 'open-automation-draft' }, openLabel: '打开自动化',
    desc: '自然语言 → 任务草稿 → 注册表与目标校验 → 预演冻结 → 授权后确定性执行',
    ask: '把我的需求设计成自动化任务草稿，校验动作、目标和失败处理，不要直接启用' },
  { key: 'deploy', title: '部署变更', icon: 'mdi-upload-network-outline', scene: 'deploy-change',
    assetKinds: 'docker', jump: { kind: 'open-conn' }, openLabel: '打开容器连接',
    desc: '读取部署差异与依赖 → 冻结变更窗口与回滚计划 → 批准 → 健康验证',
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
</script>
