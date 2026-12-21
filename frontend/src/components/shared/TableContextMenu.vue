<template>
  <Teleport to="body">
    <div ref="el" class="td-ctx" :style="{ left: px + 'px', top: py + 'px' }" @contextmenu.prevent>
      <button @click="pick('design')"><v-icon size="15">mdi-pencil-outline</v-icon>{{ $t('设计表') }}</button>
      <button @click="pick('new')"><v-icon size="15">mdi-table-plus</v-icon>{{ $t('新建表') }}</button>
    </div>
  </Teleport>
</template>
<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { t as $t } from '../../locales/index.js'
const props = defineProps({ x: { type: Number, default: 0 }, y: { type: Number, default: 0 } })
const emit = defineEmits(['design', 'new', 'close'])
const el = ref(null)
const px = computed(() => Math.min(props.x, innerWidth - 180))
const py = computed(() => Math.min(props.y, innerHeight - 110))
function pick(k) { emit(k); emit('close') }
function onDoc(e) { if (el.value && !el.value.contains(e.target)) emit('close') }
function onKey(e) { if (e.key === 'Escape') emit('close') }
onMounted(() => { addEventListener('mousedown', onDoc, true); addEventListener('keydown', onKey) })
onUnmounted(() => { removeEventListener('mousedown', onDoc, true); removeEventListener('keydown', onKey) })
</script>
<style scoped>
.td-ctx{position:fixed;z-index:3000;min-width:164px;padding:5px;background:var(--surface);color:var(--text);
  border:1px solid var(--border-soft);border-radius:8px;box-shadow:var(--shadow);display:flex;flex-direction:column}
.td-ctx button{display:flex;align-items:center;gap:8px;padding:7px 10px;border-radius:6px;text-align:left;font-size:12.5px}
.td-ctx button:hover{background:var(--hover)}
</style>
