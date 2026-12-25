<template>
  <!-- 项目知识库：搜索 + 添加（ai_fusion_knowledge_search/add） -->
  <section class="af-sec">
    <h3 class="af-sec-t">{{ $t('项目知识库') }}</h3>
    <div class="af-row" style="margin-bottom:12px">
      <input v-model="query" class="lm-input grow" :placeholder="$t('搜索知识库')"
        @keyup.enter="search">
      <button class="lm-btn primary" :disabled="searching" @click="search">
        <v-icon size="14">mdi-magnify</v-icon>{{ searching ? $t('搜索中…') : $t('搜索') }}</button>
    </div>
    <div v-if="error" class="af-err" role="alert">{{ $t('知识库搜索失败：{0}', [error]) }}</div>
    <div v-else-if="searched && !results.length" class="af-empty"><v-icon size="20">mdi-book-open-outline</v-icon>{{ $t('没有找到相关材料') }}</div>
    <div v-else-if="results.length" style="display:flex;flex-direction:column;gap:8px;margin-bottom:16px">
      <div v-for="r in results" :key="r.id" class="af-card">
        <div class="af-row"><b>{{ r.title || r.id }}</b>
          <span v-for="t in r.tags" :key="t" class="af-chip">{{ t }}</span>
          <span style="flex:1"></span>
          <button class="lm-btn ghost" @click="askAbout(r)">
            <v-icon size="14">mdi-creation-outline</v-icon>{{ $t('问 AI') }}</button></div>
        <p v-if="r.body" style="margin:7px 0 0;line-height:1.65;color:var(--text-2)">{{ r.body }}</p>
        <div v-if="r.source || r.verified || r.version || r.updatedAtMs"
          class="muted" style="margin-top:6px">
          <span v-if="r.source">{{ r.source }}</span>
          <span v-if="r.verified">{{ r.source ? ' · ' : '' }}{{ $t('已验证') }}</span>
          <span v-if="r.version">{{ (r.source || r.verified) ? ' · ' : '' }}v{{ r.version }}</span>
          <span v-if="r.updatedAtMs">{{ (r.source || r.verified || r.version) ? ' · ' : '' }}{{ fmtTime(r.updatedAtMs) }}</span></div>
      </div>
    </div>
    <div class="af-card">
      <b>{{ $t('添加材料') }}</b>
      <div style="display:flex;flex-direction:column;gap:9px;margin-top:10px">
        <input v-model="form.title" class="lm-input" :placeholder="$t('标题')">
        <textarea v-model="form.body" class="lm-input" rows="5"
          :placeholder="$t('内容（不要粘贴密钥或业务数据）')"></textarea>
        <input v-model="form.tags" class="lm-input" :placeholder="$t('标签（逗号分隔）')">
        <div class="af-row">
          <button class="lm-btn primary"
            :disabled="!form.title.trim() || !form.body.trim() || adding" @click="add">
            {{ adding ? $t('添加中…') : $t('添加到知识库') }}</button>
          <span v-if="selectedAsset" class="muted">
            {{ $t('关联连接：{0}', [selectedAsset.name]) }}</span>
        </div>
        <div v-if="addError" class="af-err" role="alert">{{ addError }}</div>
      </div>
    </div>
  </section>
</template>
<script setup>
import { onMounted, reactive, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { fusionKnowledgeSearch, fusionKnowledgeAdd, errText, fmtTime }
  from '../../api/ai-fusion.js'

const props = defineProps({
  selectedAsset: { type: Object, default: null },
  ask: { type: Function, required: true },
  toast: { type: Function, required: true },
})
const query = ref(''); const results = ref([])
const searching = ref(false); const searched = ref(false); const error = ref('')
const form = reactive({ title: '', body: '', tags: '' })
const adding = ref(false); const addError = ref('')
async function search() {
  searching.value = true; error.value = ''
  try {
    results.value = await fusionKnowledgeSearch(query.value.trim())
    searched.value = true
  } catch (e) { error.value = errText(e); results.value = []; searched.value = true }
  finally { searching.value = false }
}
onMounted(search)
function askAbout(r) {
  props.ask('knowledge',
    $t('参考知识库材料「{0}」，结合当前连接的真实状态给我处理建议，并标注引用',
      [r.title || r.id]),
    props.selectedAsset, { knowledge_id: r.id })
}
async function add() {
  adding.value = true; addError.value = ''
  try {
    await fusionKnowledgeAdd({ title: form.title.trim(),
      body: form.body.trim(),
      tags: form.tags.split(/[,，]/).map(s => s.trim()).filter(Boolean),
      assetId: props.selectedAsset?.id ?? null })
    props.toast($t('已添加到知识库'))
    form.title = ''; form.body = ''; form.tags = ''
    query.value = ''; await search()
  } catch (e) { addError.value = $t('添加失败：{0}', [errText(e)]) }
  finally { adding.value = false }
}
</script>
