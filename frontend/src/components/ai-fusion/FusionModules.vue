<template>
  <!-- 34 项模块：搜索 + 分组瓷砖，整块可点，问 AI 图标悬停 -->
  <section class="mods">
    <div class="head">
      <h3>{{ $t('全模块融合') }}<span class="count">{{ matchedCount }}</span></h3>
      <span class="sp"></span>
      <div class="search">
        <v-icon size="15" class="search-ico">mdi-magnify</v-icon>
        <input v-model="kw" class="lm-input search-in" :placeholder="$t('搜索模块…')">
        <button v-if="kw" class="clear" :title="$t('清除')" @click="kw = ''">
          <v-icon size="14">mdi-close</v-icon></button>
      </div>
    </div>

    <div v-if="!visibleGroups.length" class="af-empty">
      <v-icon size="22">mdi-magnify</v-icon>{{ $t('没有匹配的模块') }}
      <button class="lm-btn" @click="kw = ''">{{ $t('清除') }}</button>
    </div>

    <div v-for="g in visibleGroups" :key="g.key" class="group">
      <div class="group-head">
        <v-icon size="15">{{ g.icon }}</v-icon>
        <span class="group-t">{{ $t(g.label) }}</span>
        <span class="count">{{ g.items.length }}</span>
        <span class="line"></span>
      </div>
      <div class="grid">
        <div v-for="m in g.items" :key="m.no" class="tile" role="button" tabindex="0"
          @click="m.jump ? openModule(m) : askModule(m)"
          @keyup.enter="m.jump ? openModule(m) : askModule(m)">
          <span class="ico"><v-icon size="17">{{ m.icon }}</v-icon></span>
          <span class="tile-t">{{ $t(m.title) }}</span>
          <button class="ask" :class="{ always: !m.jump }" :title="$t('问 AI')"
            @click.stop="askModule(m)">
            <v-icon size="15">mdi-creation-outline</v-icon></button>
        </div>
      </div>
    </div>
  </section>
</template>
<script setup>
import { computed, ref } from 'vue'
import { t as $t } from '../../locales/index.js'
import { FUSION_GROUPS, FUSION_MODULES, pickAssetForModule } from './modules.js'

const props = defineProps({
  assets: { type: Array, default: () => [] },
  selectedAsset: { type: Object, default: null },
  ask: { type: Function, required: true },
  jump: { type: Function, required: true },
  action: { type: Function, required: true },
  toast: { type: Function, required: true },
})
const kw = ref('')
const visibleGroups = computed(() => {
  const q = kw.value.trim().toLowerCase()
  return FUSION_GROUPS.map(g => ({
    ...g,
    items: FUSION_MODULES.filter(m => m.group === g.key && (!q
      || m.title.toLowerCase().includes(q)
      || $t(m.title).toLowerCase().includes(q))),
  })).filter(g => g.items.length)
})
const matchedCount = computed(() =>
  visibleGroups.value.reduce((n, g) => n + g.items.length, 0))
const assetFor = (m) => pickAssetForModule(m, props.assets, props.selectedAsset)
function openModule(m) {
  if (m.jump?.action) { props.action(m.jump.action); return }
  const asset = assetFor(m)
  const needsAsset = ['open-conn', 'open-query', 'open-designer',
    'open-terminal', 'open-files'].includes(m.jump?.kind)
  if (needsAsset && !asset) {
    props.toast($t('暂无匹配的连接，请先添加后再打开')); return
  }
  props.jump(m.jump, asset, m.scene)
}
function askModule(m) {
  props.ask(m.scene, $t(m.ask), assetFor(m),
    { module_no: m.no, module: m.scene })
}
</script>
<style scoped>
.mods{margin-bottom:8px}
.head{display:flex;align-items:center;gap:10px;margin-bottom:6px}
.head h3{display:flex;align-items:baseline;gap:8px;margin:0;font-size:15px;font-weight:650}
.count{font-size:11.5px;font-weight:400;color:var(--muted)}
.sp{flex:1}
.search{position:relative;width:230px;flex:none}
.search-ico{position:absolute;left:9px;top:50%;transform:translateY(-50%);color:var(--muted);pointer-events:none}
.search-in{height:32px;padding:0 30px;border-radius:9px}
.clear{position:absolute;right:4px;top:50%;transform:translateY(-50%);width:24px;height:24px;border:0;border-radius:6px;background:transparent;color:var(--muted);cursor:pointer;display:inline-flex;align-items:center;justify-content:center}
.clear:hover{background:var(--hover);color:var(--text)}
.group{margin-top:20px}
.group-head{display:flex;align-items:center;gap:7px;margin-bottom:10px;color:var(--muted)}
.group-t{font-size:12.5px;font-weight:600;color:var(--text-2,var(--text))}
.line{flex:1;border-top:1px solid var(--border-soft);margin-left:6px}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(215px,1fr));gap:10px}
.tile{display:flex;align-items:center;gap:11px;border:1px solid var(--border-soft);border-radius:12px;padding:12px 14px;background:var(--surface);cursor:pointer;transition:border-color .15s,box-shadow .15s}
.tile:hover{border-color:var(--border);box-shadow:0 4px 16px rgba(20,30,50,.07)}
.tile:focus-visible{outline:2px solid var(--primary);outline-offset:1px}
.ico{flex:none;width:34px;height:34px;border-radius:9px;display:inline-flex;align-items:center;justify-content:center;background:var(--primary-soft);color:var(--primary)}
.tile-t{flex:1;min-width:0;font-size:13px;font-weight:550;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.ask{flex:none;width:28px;height:28px;border:0;border-radius:7px;background:transparent;color:var(--muted);cursor:pointer;display:inline-flex;align-items:center;justify-content:center;opacity:0;transition:opacity .15s,background .15s,color .15s}
.tile:hover .ask,.ask:focus-visible{opacity:1}
.ask.always{opacity:.55}
.tile:hover .ask.always{opacity:1}
.ask:hover{background:var(--primary-soft);color:var(--primary)}
</style>
