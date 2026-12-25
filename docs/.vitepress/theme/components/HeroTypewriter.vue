<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'

// 打字机副标题（原版恢复）：服务端/无 JS 时直接渲染全文，
// reduced-motion 时不打字、全文可见；只有允许动效时才在挂载后重打一遍。
const props = withDefaults(
  defineProps<{
    lines: string[]
    startDelay?: number
    charInterval?: number
    sentencePause?: number
  }>(),
  {
    startDelay: 550,
    charInterval: 26,
    sentencePause: 320,
  },
)

const fullText = computed(() => props.lines.join(' '))
// 初始即全文：SSR 与无 JS 读者看到完整句子，不等脚本。
const displayed = ref(props.lines.join(' '))
const isDone = ref(true)

let delayTimer = 0
let cancelled = false

const emit = defineEmits<{ complete: [] }>()

function typeText() {
  displayed.value = ''
  isDone.value = false
  const text = fullText.value
  const startedAt = performance.now()
  // 按流逝时间算字数：定时器被节流时也不会把打字拖成十几秒
  const tick = () => {
    if (cancelled) return
    const elapsed = performance.now() - startedAt
    const count = Math.min(text.length, Math.floor(elapsed / props.charInterval) + 1)
    displayed.value = text.slice(0, count)
    if (count >= text.length) {
      displayed.value = text
      isDone.value = true
      requestAnimationFrame(() => emit('complete'))
      return
    }
    delayTimer = window.setTimeout(tick, 30)
  }
  tick()
}

onMounted(() => {
  if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
    displayed.value = fullText.value
    isDone.value = true
    return
  }
  delayTimer = window.setTimeout(() => {
    typeText()
  }, props.startDelay)
})

onUnmounted(() => {
  cancelled = true
  window.clearTimeout(delayTimer)
  // 离场前恢复全文，避免残留半句
  displayed.value = fullText.value
  isDone.value = true
})
</script>

<template>
  <p class="hero-subtitle hero-subtitle--typewriter" :class="{ 'is-done': isDone }" :aria-label="fullText">
    <span class="hero-subtitle__content" aria-hidden="true">{{ displayed }}<span
      v-if="!isDone"
      class="hero-subtitle__cursor"
    /></span>
  </p>
</template>
