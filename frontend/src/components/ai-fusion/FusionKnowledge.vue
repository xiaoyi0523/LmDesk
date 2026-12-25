<template>
  <!-- 知识库：搜索 + 卡片网格 + 折叠添加，层级靠布局表达 -->
  <section class="know">
    <div class="bar">
      <div class="search">
        <button class="search-ico" :title="$t('搜索')" :disabled="searching" @click="search">
          <v-icon size="16" :class="{ spin: searching }">
            {{ searching ? 'mdi-loading' : 'mdi-magnify' }}</v-icon></button>
        <input v-model="query" :placeholder="$t('搜索知识库')"
          @keyup.enter="search" @keyup.esc="clearQuery">
        <button v-if="query" class="clear" :title="$t('清除')" @click="clearQuery">
          <v-icon size="15">mdi-close</v-icon></button>
      </div>
      <button class="lm-btn primary add-btn" :aria-expanded="addOpen"
        @click="addOpen = !addOpen">
        <v-icon size="15">mdi-plus</v-icon>{{ $t('添加材料') }}</button>
    </div>

    <form v-if="addOpen" class="form" @submit.prevent="add">
      <input v-model="form.title" class="lm-input" autofocus :placeholder="$t('标题')">
      <textarea v-model="form.body" class="lm-input" rows="5"
        :placeholder="$t('内容（不要粘贴密钥或业务数据）')"></textarea>
      <input v-model="form.tags" class="lm-input" :placeholder="$t('标签（逗号分隔）')">
      <div class="form-foot">
        <span v-if="selectedAsset" class="chip">
          <v-icon size="12">mdi-link-variant</v-icon>
          {{ $t('关联连接：{0}', [selectedAsset.name]) }}</span>
        <span class="sp"></span>
        <button type="button" class="lm-btn ghost" @click="addOpen = false">
          {{ $t('取消') }}</button>
        <button class="lm-btn primary"
          :disabled="!form.title.trim() || !form.body.trim() || adding">
          {{ adding ? $t('添加中…') : $t('添加到知识库') }}</button>
      </div>
      <div v-if="addError" class="af-err" role="alert">{{ addError }}</div>
    </form>

    <div v-if="error" class="af-err" role="alert">
      {{ $t('知识库搜索失败：{0}', [error]) }}</div>
    <div v-else-if="searching && !results.length" class="af-empty empty">
      <v-icon size="22" class="spin">mdi-loading</v-icon></div>
    <div v-else-if="searched && !results.length" class="af-empty empty">
      <v-icon size="22">mdi-book-open-outline</v-icon>{{ $t('没有找到相关材料') }}</div>

    <div v-else-if="results.length" class="grid">
      <article v-for="r in results" :key="r.id" class="card">
        <header class="card-h">
          <span class="ico"><v-icon size="18">mdi-book-open-outline</v-icon></span>
          <h3>{{ r.title || r.id }}</h3>
          <button class="ask" :title="$t('问 AI')" @click="askAbout(r)">
            <v-icon size="16">mdi-creation-outline</v-icon></button>
        </header>
        <p v-if="r.body" class="body">{{ r.body }}</p>
        <div v-if="r.tags?.length || r.source || r.verified || r.version || r.updatedAtMs"
          class="chips">
          <span v-for="t in r.tags" :key="t" class="chip">
            <v-icon size="12">mdi-tag-outline</v-icon>{{ t }}</span>
          <span v-if="r.source" class="chip">
            <v-icon size="12">mdi-link-variant</v-icon>{{ r.source }}</span>
          <span v-if="r.verified" class="chip ok">
            <v-icon size="12">mdi-shield-check-outline</v-icon>{{ $t('已验证') }}</span>
          <span v-if="r.version" class="chip">v{{ r.version }}</span>
          <span v-if="r.updatedAtMs" class="chip">
            <v-icon size="12">mdi-clock-outline</v-icon>{{ fmtTime(r.updatedAtMs) }}</span>
        </div>
      </article>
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
const adding = ref(false); const addError = ref(''); const addOpen = ref(false)
async function search() {
  searching.value = true; error.value = ''
  try {
    results.value = await fusionKnowledgeSearch(query.value.trim())
    searched.value = true
  } catch (e) { error.value = errText(e); results.value = []; searched.value = true }
  finally { searching.value = false }
}
function clearQuery() {
  if (!query.value) return
  query.value = ''; search()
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
    form.title = ''; form.body = ''; form.tags = ''; addOpen.value = false
    query.value = ''; await search()
  } catch (e) { addError.value = $t('添加失败：{0}', [errText(e)]) }
  finally { adding.value = false }
}
</script>
<style scoped>
.know{display:flex;flex-direction:column;gap:14px}
.bar{display:flex;align-items:center;gap:8px}
.sp{flex:1}
.search{flex:1;min-width:0;display:flex;align-items:center;gap:2px;height:36px;padding:0 6px 0 4px;border:1px solid var(--border-soft);border-radius:10px;background:var(--surface);transition:border-color .15s,box-shadow .15s}
.search:focus-within{border-color:var(--primary);box-shadow:0 0 0 3px var(--primary-soft)}
.search input{flex:1;min-width:0;border:0;outline:0;background:transparent;color:var(--text);font:inherit;font-size:13px}
.search input::placeholder{color:var(--muted)}
.search-ico,.clear{flex:none;width:28px;height:28px;border:0;border-radius:7px;background:transparent;color:var(--muted);cursor:pointer;display:inline-flex;align-items:center;justify-content:center}
.search-ico:hover:not(:disabled),.clear:hover{background:var(--hover);color:var(--text)}
.search-ico:disabled{cursor:default}
.add-btn{flex:none;height:36px;padding:0 16px;border-radius:9px;font-size:12.5px}
.spin{animation:spin 1s linear infinite}
@keyframes spin{to{transform:rotate(360deg)}}
.form{display:flex;flex-direction:column;gap:10px;padding:16px;border:1px solid var(--border-soft);border-radius:14px;background:var(--surface)}
.form .lm-input{height:34px;padding:0 12px;border-radius:8px;font-size:12.5px}
.form textarea.lm-input{height:auto;padding:10px 12px;line-height:1.65;resize:vertical}
.form-foot{display:flex;align-items:center;gap:8px}
.form-foot .lm-btn{height:32px;padding:0 14px;border-radius:8px;font-size:12.5px}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(320px,1fr));gap:12px;align-items:start}
@media (max-width:560px){.grid{grid-template-columns:1fr}}
.card{border:1px solid var(--border-soft);border-radius:14px;padding:18px;background:var(--surface);display:flex;flex-direction:column;gap:11px;min-width:0;transition:border-color .15s,box-shadow .15s}
.card:hover{border-color:var(--border);box-shadow:0 4px 16px rgba(20,30,50,.07)}
.card-h{display:flex;align-items:center;gap:11px}
.ico{flex:none;width:36px;height:36px;border-radius:10px;display:inline-flex;align-items:center;justify-content:center;background:var(--primary-soft);color:var(--primary)}
.card-h h3{flex:1;min-width:0;margin:0;font-size:13.5px;font-weight:650;line-height:1.45;word-break:break-word}
.ask{flex:none;width:30px;height:30px;border:0;border-radius:7px;background:transparent;color:var(--muted);cursor:pointer;display:inline-flex;align-items:center;justify-content:center;opacity:0;transition:opacity .15s,background .15s,color .15s}
.card:hover .ask,.ask:focus-visible{opacity:1}
.ask:hover{background:var(--primary-soft);color:var(--primary)}
@media (hover:none){.ask{opacity:.6}}
.body{margin:0;font-size:13px;line-height:1.75;color:var(--text-2,var(--text));white-space:pre-wrap;word-break:break-word}
.chips{display:flex;flex-wrap:wrap;gap:6px}
.chip{display:inline-flex;align-items:center;gap:4px;padding:3px 10px;border-radius:20px;font-size:11.5px;background:var(--surface-2);color:var(--muted);word-break:break-word}
.chip.ok{background:color-mix(in srgb,var(--success) 14%,transparent);color:var(--success);font-weight:600}
.empty{padding:44px 14px;border-radius:14px}
</style>
