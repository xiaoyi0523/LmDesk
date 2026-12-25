<template>
  <!-- 模型控制台：模型分工 / 用量 / 数据范围 / 隐私（ai_fusion_model_console） -->
  <section class="af-sec">
    <h3 class="af-sec-t">{{ $t('模型控制台') }}
      <span style="flex:1"></span>
      <button class="lm-btn" @click="jump({ kind: 'open-settings', settingPage: 'ai-model' }, null, 'model-console')">
        <v-icon size="14">mdi-cog-outline</v-icon>{{ $t('模型配置') }}</button>
      <button class="lm-btn ghost" :disabled="loading" @click="load">
        <v-icon size="14">mdi-refresh</v-icon>{{ loading ? $t('加载中…') : $t('刷新') }}</button>
    </h3>
    <div v-if="error" class="af-err" role="alert">{{ $t('模型控制台加载失败：{0}', [error]) }}</div>
    <div v-else-if="loading && !data" class="af-empty">{{ $t('正在加载模型与用量…') }}</div>
    <template v-else-if="data">
      <div v-if="data.modelsNote" class="af-err" role="alert"
        style="margin-bottom:10px">{{ data.modelsNote }}</div>
      <h4 class="af-sec-t">{{ $t('模型分工') }}</h4>
      <div v-if="!data.models.length" class="af-empty">{{ $t('暂无模型分工') }}</div>
      <table v-else class="af-table">
        <thead><tr><th>{{ $t('模型') }}</th><th>model</th>
          <th>{{ $t('服务商') }}</th><th>{{ $t('密钥') }}</th></tr></thead>
        <tbody>
          <tr v-for="m in data.models" :key="m.id">
            <td><b>{{ m.name || m.id }}</b></td><td>{{ m.model || '—' }}</td>
            <td>{{ m.provider || '—' }}</td>
            <td><span class="af-sev" :class="m.hasApiKey ? 'ok' : 'warning'">
              {{ m.hasApiKey ? $t('已配置') : $t('未配置') }}</span></td>
          </tr>
        </tbody>
      </table>
      <h4 class="af-sec-t" style="margin-top:18px">{{ $t('模型路由') }}</h4>
      <div v-if="!data.routing.length" class="af-empty">{{ $t('后端未返回路由策略') }}</div>
      <table v-else class="af-table">
        <thead><tr><th>{{ $t('任务') }}</th><th>{{ $t('层级') }}</th>
          <th>{{ $t('模型') }}</th><th>{{ $t('原因') }}</th>
          <th>{{ $t('输出上限') }}</th><th>{{ $t('超时') }}</th></tr></thead>
        <tbody>
          <tr v-for="(r, i) in data.routing" :key="i">
            <td>{{ r.taskKind }}<span class="muted">
              · {{ $t('复杂度') }} {{ r.complexity }} · {{ $t('证据') }}
              {{ r.evidenceCount }}</span></td>
            <td><span class="af-sev"
              :class="r.tier === 'rule' ? 'warning' : 'ok'">{{ r.tier }}</span></td>
            <td>{{ r.modelId || '—' }}</td><td>{{ r.reason }}</td>
            <td>{{ r.maxOutputTokens || '—' }}</td>
            <td>{{ r.timeoutMs ? `${r.timeoutMs} ms` : '—' }}</td>
          </tr>
        </tbody>
      </table>
      <h4 class="af-sec-t" style="margin-top:18px">{{ $t('用量') }}
        <span v-if="data.budgetWindow" class="muted">
          {{ $t('预算窗口') }}：{{ data.budgetWindow }}{{
            data.budget?.windowDay ? `（${data.budget.windowDay}）` : '' }}</span>
        <button class="lm-icon-btn" :title="$t('用量解读')" @click="aiUsage">
          <v-icon size="15">mdi-creation-outline</v-icon>
        </button></h4>
      <div class="af-kv">
        <div v-for="u in data.usageRows" :key="u.key" class="cell">
          <div class="k">{{ $t(u.key) }}</div><div class="v">{{ u.value }}</div></div>
      </div>
      <div v-if="data.usage.todayByModel.length" class="af-row muted"
        style="margin-top:8px">
        <span v-for="m in data.usage.todayByModel" :key="m.modelId" class="af-chip">
          {{ m.modelId }} · {{ m.tokens }} tokens · {{ m.calls }} {{ $t('次') }}</span>
      </div>
      <div class="af-split" style="margin-top:18px">
        <div class="af-card">
          <h4 class="af-sec-t">{{ $t('数据范围') }}</h4>
          <div v-if="!data.dataScope.length" class="muted">{{ $t('暂无数据范围') }}</div>
          <ul v-else class="tight"><li v-for="(x, i) in data.dataScope" :key="i">{{ x }}</li></ul>
        </div>
        <div class="af-card">
          <h4 class="af-sec-t">{{ $t('隐私策略') }}</h4>
          <div v-if="!data.privacy.length" class="muted">{{ $t('暂无隐私策略') }}</div>
          <ul v-else class="tight"><li v-for="(x, i) in data.privacy" :key="i">{{ x }}</li></ul>
        </div>
      </div>
    </template>
  </section>
</template>
<script setup>
import { onMounted, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { fusionModelConsole, errText } from '../../api/ai-fusion.js'
import { runAiAction } from '../ai-inline/ai-inline.js'

defineProps({ jump: { type: Function, required: true } })
const data = ref(null); const error = ref(''); const loading = ref(false)
async function load() {
  loading.value = true; error.value = ''
  try { data.value = await fusionModelConsole() }
  catch (e) { error.value = errText(e); data.value = null }
  finally { loading.value = false }
}
function aiUsage() {
  if (!data.value) return
  runAiAction('usage.interpret', { usage: data.value.usage,
    budget: data.value.budget, title: '用量解读', objectName: $t('模型控制台'),
    evidence: data.value.usageRows.map(u => ({ label: $t(u.key), value: u.value })) })
}
onMounted(load)
</script>
