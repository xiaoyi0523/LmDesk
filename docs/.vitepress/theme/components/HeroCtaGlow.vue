<script setup lang="ts">
import { ref, onMounted } from 'vue'

defineProps<{
  href: string
  label: string
  arrow?: string
}>()

const rootRef = ref<HTMLElement | null>(null)

onMounted(() => {
  requestAnimationFrame(() => {
    rootRef.value?.classList.add('is-ready')
  })
})
</script>

<template>
  <div ref="rootRef" class="glow-cta-button">
    <div class="border-glow glow-cta-button__glow" aria-hidden="true">
      <span class="border-glow__ring" />
      <span class="border-glow__laser" />
    </div>
    <div class="border-glow__content">
      <a class="glow-cta-button__link" :href="href">
        <span class="glow-cta-button__label">{{ label }}</span>
        <span class="glow-cta-button__arrow" aria-hidden="true">{{ arrow ?? '→' }}</span>
      </a>
    </div>
  </div>
</template>
