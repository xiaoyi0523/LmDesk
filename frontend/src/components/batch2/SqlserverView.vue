<template>
  <!-- 真入口：委托 DbGenericView（SQLServer 配置），不再保留独立模拟视图 -->
  <DbGenericView :asset="assetWithType" :preview="preview" />
</template>
<script setup>
import { computed } from 'vue'
import DbGenericView from './DbGenericView.vue'
const props = defineProps({ asset: { type: Object, default: null }, preview: { type: Boolean, default: false } })
const assetWithType = computed(() => props.asset ? { ...props.asset, type: props.asset.type || 'SQLServer' } : props.asset)
</script>
