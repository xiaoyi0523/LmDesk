<template>
  <span v-if="links.length" class="trace-links">
    <span class="tl-label">{{ $t('来源') }}</span>
    <button v-for="l in links" :key="l.key" class="tl-link"
            :title="$t(l.detail || '')" @click="go(l)">
      <v-icon size="12">{{ ICONS[l.key] || 'mdi-link-variant' }}</v-icon>
      {{ $t(l.label || '') }}<span v-if="l.detail" class="tl-detail">{{ $t(l.detail || '') }}</span>
    </button>
    <span v-if="revision" class="tl-rev">{{ revision }}</span>
  </span>
</template>
<script setup>
// 来源回溯链接组（审计五第三节-2）：告警面板、运行复盘、草稿落点
// 共用——每条链接点回原始 run/asset/监控/告警，revision 原样展示。
import { computed } from 'vue'
import { traceLinks, revisionLabel } from '../../api/trace-chain.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ trace: { type: Object, default: null } })
const ICONS = { run: 'mdi-play-circle-outline', asset: 'mdi-database-outline',
  monitor: 'mdi-monitor-dashboard', incident: 'mdi-bell-alert-outline' }
const links = computed(() => traceLinks(props.trace))
const revision = computed(() => revisionLabel(props.trace))
function go(link) { dispatchSceneIntent(link.intent) }
</script>
<style scoped>
.trace-links{display:inline-flex;align-items:center;gap:6px;flex-wrap:wrap;font-size:11px}
.tl-label{color:var(--muted)}
.tl-link{display:inline-flex;align-items:center;gap:3px;padding:1px 7px;
  border:1px solid var(--border);border-radius:999px;background:var(--surface-2,var(--surface));
  color:var(--text-2);font-size:11px;cursor:pointer;max-width:320px}
.tl-link:hover{color:var(--text);border-color:var(--accent,#4c8dff)}
.tl-detail{color:var(--muted);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.tl-rev{color:var(--muted);font-family:ui-monospace,monospace}
</style>
