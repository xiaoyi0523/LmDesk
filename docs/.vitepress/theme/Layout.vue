<script setup lang="ts">
import DefaultTheme from 'vitepress/theme'
import { useData } from 'vitepress'
import LmDeskHome from './LmDeskHome.vue'

const { frontmatter } = useData()
const DefaultLayout = DefaultTheme.Layout
</script>

<template>
  <LmDeskHome v-if="frontmatter.layout === 'lmdesk-home'" />
  <DefaultLayout v-else />
</template>
