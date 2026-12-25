<template>
  <LmDialog v-model="open" :width="760" :preview="preview" hide-close @close="emit('close')">
    <div class="dd">
      <div class="dd-h">
        <v-icon size="16">mdi-book-open-variant-outline</v-icon>
        <b>{{ $t('数据字典') }}</b>
        <span v-if="cov" class="dd-sub">{{ cov.database || $t('默认库') }}</span>
        <span style="flex:1"></span>
        <button class="lm-btn" :disabled="loading" @click="load">
          <v-icon size="14">mdi-refresh</v-icon>{{ $t('重新拉取结构') }}</button>
        <button class="lm-btn" :disabled="!schema" @click="copyMd">
          <v-icon size="14">mdi-content-copy</v-icon>{{ $t('复制 Markdown') }}</button>
        <button class="lm-btn primary" :disabled="!schema" @click="downloadMd">
          <v-icon size="14">mdi-download-outline</v-icon>{{ $t('导出 Markdown') }}</button>
      </div>
      <div v-if="loading" class="dd-empty">{{ $t('正在拉取表结构…') }}</div>
      <div v-else-if="err" class="dd-err">{{ err }}</div>
      <template v-else-if="cov">
        <div class="dd-stats">
          <div class="dd-stat"><div class="dd-num">{{ cov.tables }}</div>
            <div class="dd-sub">{{ $t('表') }} · {{ $t('缺表注释 {0}（{1}%）', [cov.missingTables, cov.tableMissingRate]) }}</div></div>
          <div class="dd-stat"><div class="dd-num">{{ cov.columns }}</div>
            <div class="dd-sub">{{ $t('字段') }} · {{ $t('缺字段注释 {0}（{1}%）', [cov.missingColumns, cov.columnMissingRate]) }}</div></div>
          <div class="dd-stat"><div class="dd-num" :class="{ warn: cov.overallMissingRate > 0 }">
            {{ cov.overallMissingRate }}%</div>
            <div class="dd-sub">{{ $t('总体注释缺失率') }}</div></div>
        </div>
        <div class="dd-bar"><i :style="{ width: (100 - cov.overallMissingRate) + '%' }"></i></div>
        <div v-if="!cov.tables" class="dd-empty">{{ $t('该库下暂无表（或结构拉取为空），无字典可导出') }}</div>
        <div v-else class="lm-grid-wrap dd-scroll">
          <table class="lm-grid">
            <thead><tr><th>{{ $t('表') }}</th><th>{{ $t('表注释') }}</th>
              <th>{{ $t('字段数') }}</th><th>{{ $t('缺注释字段') }}</th><th>{{ $t('缺失率') }}</th></tr></thead>
            <tbody>
              <tr v-for="t in cov.perTable" :key="t.name">
                <td class="dd-mono">{{ t.name }}</td>
                <td><span v-if="t.tableMissing" class="dd-miss">⚠ {{ $t('缺失') }}</span>
                  <template v-else>{{ t.comment }}</template></td>
                <td>{{ t.columns }}</td><td>{{ t.missingColumns }}</td>
                <td><span :class="{ 'dd-miss': t.missingRate > 0 }">{{ t.missingRate }}%</span></td>
              </tr>
            </tbody>
          </table>
        </div>
        <div class="dd-sub">{{ $t('导出含逐表字段明细（类型/可空/主键/注释），缺失注释如实标记，不用猜测填充') }}</div>
      </template>
      <div v-if="note" class="dd-note">{{ note }}</div>
    </div>
    <template #footer>
      <button class="lm-btn ghost" @click="open = false">{{ $t('关闭') }}</button>
    </template>
  </LmDialog>
</template>
<script setup>
// 数据库智能治理（审计五第三节-3）：基于已有 db_schema 结构拉取的
// 注释缺失率统计与数据字典 Markdown 导出。优先复用上层已拉结构
// （schemaData prop），无则按 asset+schema+database 显式拉取。
import { ref, computed, onMounted } from 'vue'
import LmDialog from './LmDialog.vue'
import { dbSchema, inTauriEnv } from '../../api/tauri.js'
import { rawOf, isReal } from '../../api/real.js'
import { commentCoverage, dataDictionaryMarkdown, dictionaryFileName }
  from '../../api/data-dictionary.js'
import { t as $t } from '../../locales/index.js'
import { mockSchema } from '../../api/tools.js'

const props = defineProps({
  asset: { type: Object, default: null },
  schema: { type: String, default: '' },
  database: { type: String, default: '' },
  schemaData: { type: Object, default: null },
  preview: Boolean,
})
const emit = defineEmits(['close'])
const open = ref(true)
const loading = ref(false)
const err = ref('')
const note = ref('')
const schema = ref(props.schemaData || null)
const cov = computed(() => schema.value ? commentCoverage(schema.value) : null)

async function load() {
  err.value = ''; note.value = ''
  if (!isReal(props.asset) || !inTauriEnv()) {
    // 浏览器预览：模拟结构生成字典并标注，桌面端拉真实结构
    if (!schema.value) {
      schema.value = mockSchema(props.database || undefined)
      note.value = $t('浏览器模拟结构，桌面端打开真实连接后拉取真实结构')
    }
    return
  }
  loading.value = true
  try {
    schema.value = await dbSchema(rawOf(props.asset),
      props.schema || null, props.database || null)
  } catch (e) {
    err.value = $t('拉取结构失败：{0}', [String(e?.message || e)])
  } finally { loading.value = false }
}
function markdown() {
  return dataDictionaryMarkdown(schema.value || {}, {
    assetName: props.asset?.name || '', generatedAt: Date.now() })
}
async function copyMd() {
  try {
    await navigator.clipboard.writeText(markdown())
    note.value = $t('数据字典 Markdown 已复制')
  } catch { note.value = $t('复制失败，请用导出 Markdown') }
}
function downloadMd() {
  const blob = new Blob([markdown()], { type: 'text/markdown;charset=utf-8' })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = dictionaryFileName(schema.value || {})
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
  note.value = $t('已导出 {0}', [a.download])
}
onMounted(() => { if (!schema.value) load() })
</script>
<style scoped>
/* LmDialog 无 title 时 body 为 flush 零边距，内边距由本容器承担，
   与带标题弹窗（head 16px / body 16px）保持一致 */
.dd{display:flex;flex-direction:column;gap:12px;padding:16px 20px}
.dd-h{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
:deep(.lm-dialog-foot){padding:10px 20px}
.dd-sub{font-size:12px;color:var(--muted)}
.dd-stats{display:grid;grid-template-columns:repeat(3,1fr);gap:10px}
.dd-stat{border:1px solid var(--border);border-radius:10px;padding:12px 14px}
.dd-num{font-size:22px;font-weight:700}
.dd-num.warn{color:var(--warning,#d98a1f)}
.dd-bar{height:6px;border-radius:99px;background:var(--surface-2);overflow:hidden}
.dd-bar i{display:block;height:100%;background:var(--primary,#4c8dff);transition:width .3s}
.dd-scroll{max-height:320px;overflow:auto;border-radius:8px}
.dd-scroll table.lm-grid th{padding:2px 12px}
.dd-scroll table.lm-grid td{padding:0 12px}
.dd-mono{font-family:ui-monospace,monospace}
.dd-miss{color:var(--warning,#d98a1f);font-weight:600}
.dd-empty,.dd-err{padding:24px;text-align:center;color:var(--muted);font-size:13px}
.dd-err{color:var(--danger)}
.dd-note{text-align:center;color:var(--muted);font-size:12px}
</style>
