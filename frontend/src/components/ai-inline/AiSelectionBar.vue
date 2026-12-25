<template>
  <div v-if="actions.length" class="ai-bar">
    <button v-for="a in actions" :key="a.id" :title="$t(a.label)"
      @click="$emit('action', a.id)">
      <v-icon size="14">{{ a.icon }}</v-icon><span>{{ $t(a.label) }}</span>
    </button>
  </div>
</template>

<script setup>
defineProps({ actions: { type: Array, default: () => [] } })
defineEmits(['action'])
</script>

<style scoped>
.ai-bar { display: inline-flex; gap: 2px; padding: 3px; border-radius: 10px;
  background: var(--lm-surface, #fff); border: 1px solid var(--lm-border, #e5e5e5);
  box-shadow: 0 4px 16px rgba(0,0,0,.12); }
.ai-bar button { display: inline-flex; align-items: center; gap: 4px; border: 0;
  background: transparent; padding: 5px 9px; border-radius: 7px; cursor: pointer;
  font-size: 12px; color: inherit; }
.ai-bar button:hover { background: var(--lm-surface-2, #f0f0f0); }
</style>
