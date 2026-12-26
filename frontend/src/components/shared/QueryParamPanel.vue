<template>
<div v-if="wb.showDraftBar.value" class="qpp-draft">
  <v-icon size="14">mdi-history</v-icon>
  <span>{{ $t('已恢复未保存草稿') }}</span>
  <span v-if="wb.dirty.value" class="qpp-dot" :title="$t('有未保存修改')"></span>
  <span class="sp"></span>
  <button class="lm-btn ghost" @click="wb.keepDraft()">{{ $t('保留') }}</button>
  <button class="lm-btn ghost" @click="wb.discardDraft()">{{ $t('丢弃草稿') }}</button>
</div>
<div v-if="wb.hasParams.value" class="qpp">
  <div class="qpp-head">
    <v-icon size="14">mdi-variable</v-icon><b>{{ $t('查询参数') }}</b>
    <span class="muted">{{ wb.paramDefs.value.length }}</span>
    <span class="sp"></span>
    <button class="lm-btn ghost" @click="preview = !preview">
      <v-icon size="13">mdi-eye-outline</v-icon>{{ $t('替换预览') }}</button>
  </div>
  <div class="qpp-rows">
    <label v-for="d in wb.paramDefs.value" :key="d.key" class="qpp-row">
      <span class="mono qpp-name" :title="d.occurrences > 1 ? $t('出现 {0} 次', [d.occurrences]) : ''">{{ d.key }}</span>
      <select v-model="pv[d.key].type" class="lm-input qpp-type">
        <option value="text">{{ $t('文本') }}</option>
        <option value="number">{{ $t('数字') }}</option>
        <option value="date">{{ $t('日期') }}</option>
        <option value="boolean">{{ $t('布尔') }}</option>
      </select>
      <select v-if="pv[d.key].type === 'boolean'"
              v-model="pv[d.key].value" class="lm-input qpp-val">
        <option value="">{{ $t('未填写') }}</option>
        <option value="true">true</option><option value="false">false</option>
      </select>
      <input v-else v-model="pv[d.key].value" class="lm-input qpp-val"
             :type="pv[d.key].type === 'date' ? 'date' : 'text'"
             :inputmode="pv[d.key].type === 'number' ? 'decimal' : undefined"
             :list="'qpp-hist-' + d.key.replace(/[^A-Za-z0-9]/g, '')"
             :placeholder="$t('参数值')">
      <datalist :id="'qpp-hist-' + d.key.replace(/[^A-Za-z0-9]/g, '')">
        <option v-for="h in (wb.paramHistory.value[d.name] || [])" :key="h.value + h.at" :value="h.value"></option>
      </datalist>
    </label>
  </div>
  <div v-if="preview" class="qpp-preview">
    <div v-if="wb.boundPreview.value.error" class="qpp-err">{{ wb.boundPreview.value.error }}</div>
    <pre v-else class="lm-sql">{{ wb.boundPreview.value.sql }}</pre>
  </div>
</div>
</template>
<script setup>
// 草稿恢复条 + 查询参数面板（:name / ?）：值/类型/历史值/替换预览。
// 预览与执行共用 wb.boundSql，预览即实际执行的 SQL。
import { ref, computed } from 'vue'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ wb: { type: Object, required: true } })
const pv = computed(() => props.wb.paramValues.value)
const preview = ref(false)
</script>
<style scoped>
.qpp-draft,.qpp{flex:none;border-bottom:1px solid var(--border-soft);background:var(--surface-2);font-size:12px}
.qpp-draft{display:flex;align-items:center;gap:8px;padding:5px 10px}
.qpp-dot{width:7px;height:7px;border-radius:50%;background:var(--warning)}
.sp{flex:1}
.muted{color:var(--muted)}
.mono{font-family:var(--mono)}
.qpp-head{display:flex;align-items:center;gap:7px;padding:5px 10px 2px}
.qpp-rows{display:flex;flex-wrap:wrap;gap:6px 16px;padding:4px 10px 8px}
.qpp-row{display:inline-flex;align-items:center;gap:6px}
.qpp-name{color:var(--primary);font-size:12px}
.qpp-type{width:auto;height:26px}
.qpp-val{width:170px;height:26px}
.qpp-preview{padding:0 10px 8px}
.qpp-preview pre{margin:0;white-space:pre-wrap;word-break:break-all}
.qpp-err{color:var(--danger)}
</style>
