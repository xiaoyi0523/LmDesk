<template>
  <div class="hx-field" :class="{row}">
    <label v-if="label" class="lb">{{ label }}<span v-if="required" class="req">*</span></label>
    <div class="ctl"><slot /></div>
    <div v-if="hint" class="hint">{{ hint }}</div>
  </div>
</template>
<script setup>
defineProps({ label:String, hint:String, required:Boolean, row:Boolean })
</script>
<style scoped>
.hx-field{margin-bottom:12px}
.hx-field.row{display:flex;align-items:center;gap:10px}
.hx-field.row .lb{width:96px;flex:none;text-align:right;margin:0}
.hx-field.row .ctl{flex:1}
.lb{display:block;font-size:12px;color:var(--text-2);padding:0 0 6px 2px}
.req{color:var(--danger);margin-left:2px}
.hint{font-size:12px;line-height:25px;color:var(--muted)}
</style>
