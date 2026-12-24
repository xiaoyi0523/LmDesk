<template>
  <div class="metrics">
    <div v-for="m in items" :key="m.label" class="metric lm-card">
      <div class="lb">{{ $t(m.label || '') }}</div>
      <div class="val">{{ m.value }}<span v-if="m.unit" class="unit">{{ m.unit }}</span></div>
      <div v-if="m.percent!==undefined" class="bar"><i :style="{width:m.percent+'%',background:m.color||'var(--primary)'}"></i></div>
      <div v-if="m.sub" class="sub muted">{{ m.sub }}</div>
    </div>
  </div>
</template>
<script setup>
defineProps({ items:{type:Array,required:true} })
</script>
<style scoped>
.metrics{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:12px}
.metric{padding:12px 14px}
.lb{font-size:12px;color:var(--muted)}
.val{font-size:20px;font-family:Roboto,sans-serif;font-weight:650;margin:4px 0}
.unit{font-size:12px;color:var(--muted);margin-left:3px;font-weight:400}
.bar{height:6px;border-radius:3px;background:var(--surface-2);overflow:hidden}
.bar i{display:block;height:100%;border-radius:3px}
.sub{font-size:11px;margin-top:6px}
</style>
