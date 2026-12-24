<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'

const props = withDefaults(
  defineProps<{
    lines: string[]
    startDelay?: number
    charInterval?: number
    sentencePause?: number
  }>(),
  {
    startDelay: 980,
    charInterval: 38,
    sentencePause: 360,
  },
)

const displayed = ref('')
const isDone = ref(false)

let delayTimer = 0
let cancelled = false

function prefersReducedMotion(): boolean {
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches
}

const emit = defineEmits<{ complete: [] }>()

function finish(fullText: string, notify = true) {
  displayed.value = fullText
  isDone.value = true
  if (!notify) return
  requestAnimationFrame(() => {
    emit('complete')
  })
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => {
    delayTimer = window.setTimeout(resolve, ms)
  })
}

async function typeText() {
  const fullText = props.lines.join(' ')
  if (prefersReducedMotion()) {
    finish(fullText, false)
    return
  }

  for (const char of fullText) {
    if (cancelled) return
    displayed.value += char
    await sleep(char === '。' ? props.sentencePause : props.charInterval)
    if (cancelled) return
  }

  finish(fullText)
}

onMounted(() => {
  if (prefersReducedMotion()) {
    finish(props.lines.join(' '), false)
    return
  }

  delayTimer = window.setTimeout(() => {
    void typeText()
  }, props.startDelay)
})

onUnmounted(() => {
  cancelled = true
  window.clearTimeout(delayTimer)
})
</script>

<template>
  <p class="hero-subtitle hero-subtitle--typewriter" :class="{ 'is-done': isDone }">
    <span class="hero-subtitle__content">{{ displayed }}<span
      v-if="!isDone"
      class="hero-subtitle__cursor"
      aria-hidden="true"
    /></span>
  </p>
</template>
