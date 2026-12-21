<template>
  <div class="view-shell">
    <div v-if="title || $slots.actions" class="vs-head">
      <div class="vs-title"><v-icon v-if="icon" size="18" :color="iconColor">{{ icon }}</v-icon>{{ title }}<span v-if="subtitle" class="muted sub">{{ subtitle }}</span></div>
      <div class="vs-actions"><slot name="actions" /></div>
    </div>
    <div v-if="tabs?.length" class="vs-tabs">
      <button v-for="t in tabs" :key="t" :class="{on:modelValue===t}" @click="$emit('update:modelValue',t)">{{ t }}</button>
    </div>
    <div class="vs-body"><slot /></div>
  </div>
</template>
<script setup>
defineProps({ title:String, subtitle:String, icon:String, iconColor:String, tabs:Array, modelValue:String })
defineEmits(['update:modelValue'])
</script>
<style scoped>
.view-shell{display:flex;flex-direction:column;height:100%;min-height:0}
.vs-head{display:flex;align-items:center;justify-content:space-between;height:40px;padding:0 12px}
.vs-title{display:flex;align-items:center;gap:7px;font-size:13px;font-weight:600}
.vs-title .sub{font-size:12px;font-weight:400}
.vs-actions{display:flex;gap:7px;align-items:center}
.vs-tabs{display:flex;gap:2px;padding:0 12px;border-bottom:1px solid var(--border-soft)}
.vs-tabs button{height:32px;padding:0 13px;font-size:12px;color:var(--muted);border-bottom:2px solid transparent;margin-bottom:-1px}
.vs-tabs button.on{color:var(--text);border-bottom-color:var(--text);font-weight:600}
.vs-body{flex:1;min-height:0;overflow:auto;padding:10px 12px;font-size:12px}
</style>
