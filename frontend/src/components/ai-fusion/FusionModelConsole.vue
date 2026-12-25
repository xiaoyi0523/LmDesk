<template>
  <!-- 模型控制台：模型分工 / 用量 / 数据范围 / 隐私（ai_fusion_model_console） -->
  <section class="af-sec">
    <h3 class="af-sec-t"><v-icon size="16">mdi-brain</v-icon>{{ $t('模型控制台') }}
      <span class="muted">{{ $t('规则先行，轻模型做分类与短解释，强模型做复杂推理') }}</span>
      <span style="flex:1"></span>
      <button class="lm-btn" @click="jump({ kind: 'open-settings', settingPage: 'ai-model' }, null, 'model-console')">
        <v-icon size="14">mdi-cog-outline</v-icon>{{ $t('模型配置') }}</button>
      <button class="lm-btn ghost" :disabled="loading" @click="load">
        <v-icon size="14">mdi-refresh</v-icon>{{ loading ? $t('加载中…') : $t('刷新') }}</button>
    </h3>
    <div v-if="error" class="af-err" role="alert">
      {{ $t('模型控制台加载失败：{0}', [error]) }}
      <div class="muted">{{ $t('仍可通过右上角「模型配置」管理模型；用量与数据范围拿到真实数据后显示') }}</div>
    </div>
    <div v-else-if="loading && !data" class="af-empty">{{ $t('正在加载模型与用量…') }}</div>
    <template v-else-if="data">
      <h4 class="af-sec-t">{{ $t('模型分工') }}</h4>
      <div v-if="!data.models.length" class="af-empty">{{ $t('后端未返回模型分工') }}</div>
      <table v-else class="af-table">
        <thead><tr><th>{{ $t('模型') }}</th><th>{{ $t('用途') }}</th>
          <th>{{ $t('服务商') }}</th><th>{{ $t('状态') }}</th></tr></thead>
        <tbody>
          <tr v-for="m in data.models" :key="m.id">
            <td><b>{{ m.name || m.id }}</b></td><td>{{ m.role || '—' }}</td>
            <td>{{ m.provider || '—' }}</td>
            <td><span v-if="m.enabled != null" class="af-sev" :class="m.enabled ? 'ok' : ''">
              {{ m.enabled ? $t('启用') : $t('停用') }}</span><span v-else>—</span></td>
          </tr>
        </tbody>
      </table>
      <h4 class="af-sec-t" style="margin-top:18px">{{ $t('用量') }}</h4>
      <div v-if="!data.usage.length" class="af-empty">{{ $t('暂无用量数据') }}</div>
      <div v-else class="af-kv">
        <div v-for="u in data.usage" :key="u.key" class="cell">
          <div class="k">{{ $t(u.key) }}</div><div class="v">{{ u.value }}</div></div>
      </div>
      <div class="af-split" style="margin-top:18px">
        <div class="af-card">
          <h4 class="af-sec-t"><v-icon size="15">mdi-database-outline</v-icon>{{ $t('数据范围') }}</h4>
          <div v-if="!data.dataScope.length" class="muted">{{ $t('后端未返回数据范围') }}</div>
          <ul v-else class="tight"><li v-for="(x, i) in data.dataScope" :key="i">{{ x }}</li></ul>
        </div>
        <div class="af-card">
          <h4 class="af-sec-t"><v-icon size="15">mdi-shield-lock-outline</v-icon>{{ $t('隐私策略') }}</h4>
          <div v-if="!data.privacy.length" class="muted">{{ $t('后端未返回隐私策略') }}</div>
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

defineProps({ jump: { type: Function, required: true } })
const data = ref(null); const error = ref(''); const loading = ref(false)
async function load() {
  loading.value = true; error.value = ''
  try { data.value = await fusionModelConsole() }
  catch (e) { error.value = errText(e); data.value = null }
  finally { loading.value = false }
}
onMounted(load)
</script>
