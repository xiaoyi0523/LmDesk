<template>
  <!-- 混合/分析数据库真入口：按 asset.type 委托 DbGenericView 对应配置，
       未知类型回退 PostgreSQL 配置并保留真连接数据通道 -->
  <DbGenericView :asset="props.asset" :preview="props.preview" />
</template>
<script setup>
import DbGenericView from './DbGenericView.vue'
const props = defineProps({ asset: { type: Object, default: null }, preview: { type: Boolean, default: false } })
</script>
