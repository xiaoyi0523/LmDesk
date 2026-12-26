<template>
  <div v-if="visible" class="ecb" :class="tone">
    <span v-if="env" class="ecb-env">{{ env }}</span>
    <span class="ecb-conn">{{ asset?.name }}</span>
    <span v-if="ctx?.database" class="ecb-seg mono">{{ ctx.database }}</span>
    <span v-else-if="ctx?.path" class="ecb-seg mono" :title="ctx.path">{{ ctx.path }}</span>
    <span v-if="ctx?.query" class="ecb-query mono" :title="ctx.query">{{ ctx.query }}</span>
    <span class="sp"></span>
    <span v-if="status.sshDisconnected" class="ecb-tag danger">
      <v-icon size="13">mdi-lan-disconnect</v-icon>{{ $t('已断线') }}</span>
    <span v-else-if="ctx?.connected" class="ecb-tag ok">
      <span class="ecb-dot"></span>{{ $t('已连接') }}</span>
    <span v-if="readonly" class="ecb-tag">
      <v-icon size="13">mdi-lock-outline</v-icon>{{ $t('只读') }}</span>
    <span v-if="ctx?.inTransaction" class="ecb-tag warn">{{ $t('事务中') }}</span>
    <span v-if="status.running" class="ecb-tag">
      <v-icon size="13" class="mdi-spin">mdi-loading</v-icon>{{ elapsed }}</span>
    <span v-else-if="ctx?.lastMs != null" class="ecb-tag mono">{{ ctx.lastMs }}ms</span>
  </div>
</template>
<script setup>
// 工作区顶部执行上下文条：环境色 + 连接/库或路径/当前查询 +
// 连接态/只读/事务/耗时。布局表达，不堆二级说明文字。
import { computed, onBeforeUnmount, ref } from 'vue'
import { contextOfTab, statusOfTab, envTone } from '../../utils/tab-status.js'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ asset: { type: Object, default: null },
  assetId: { type: [String, Number], default: '' } })
const ctx = computed(() => contextOfTab(props.assetId))
const status = computed(() => statusOfTab(props.assetId))
const env = computed(() => ctx.value?.env || props.asset?.env
  || props.asset?.group || '')
const tone = computed(() => envTone(env.value))
const readonly = computed(() => status.value.readonly
  || props.asset?.raw?.extra?.config?.readonly === true
  || props.asset?.extra?.readonly === true)
const visible = computed(() => !!props.asset
  && (ctx.value || status.value.sshDisconnected || readonly.value))
const now = ref(Date.now())
const timer = setInterval(() => { now.value = Date.now() }, 1000)
onBeforeUnmount(() => clearInterval(timer))
const elapsed = computed(() => status.value.startedAt
  ? `${Math.max(0, Math.round((now.value - status.value.startedAt) / 1000))}s`
  : '')
</script>
<style scoped>
.ecb{display:flex;align-items:center;gap:8px;padding:5px 12px;flex:none;
  font-size:12px;border-bottom:1px solid var(--border-soft);
  border-left:3px solid var(--border);background:var(--surface-2);
  white-space:nowrap;overflow:hidden}
.ecb.prod{border-left-color:var(--danger)}
.ecb.staging,.ecb.test{border-left-color:var(--warning)}
.ecb.dev{border-left-color:var(--success)}
.ecb-env{font-weight:650}
.ecb.prod .ecb-env{color:var(--danger)}
.ecb.staging .ecb-env,.ecb.test .ecb-env{color:var(--warning)}
.ecb.dev .ecb-env{color:var(--success)}
.ecb-conn{font-weight:600}
.ecb-seg{color:var(--muted)}
.ecb-query{color:var(--muted);overflow:hidden;text-overflow:ellipsis;max-width:360px}
.ecb .sp{flex:1}
.ecb-tag{display:inline-flex;align-items:center;gap:4px;color:var(--muted)}
.ecb-tag.ok{color:var(--success)}
.ecb-tag.warn{color:var(--warning)}
.ecb-tag.danger{color:var(--danger)}
.ecb-dot{width:7px;height:7px;border-radius:50%;background:var(--success)}
</style>
