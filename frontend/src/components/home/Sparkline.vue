<template>
  <canvas ref="cv" class="spark" :width="w" :height="h"></canvas>
</template>
<script setup>
defineOptions({ name: 'SparklineChart' })
// Canvas sparkline：面积填充+折线+末点，入场从左到右描绘动画。
import { ref, onMounted, watch } from 'vue'
const props = defineProps({
  data: { type: Array, default: () => [] },
  color: { type: String, default: '#3671E8' },
  w: { type: Number, default: 132 },
  h: { type: Number, default: 36 },
})
const cv = ref(null)
let raf = 0
function draw(progress = 1) {
  const el = cv.value
  if (!el || props.data.length < 2) return
  const dpr = window.devicePixelRatio || 1
  el.width = props.w * dpr
  el.height = props.h * dpr
  const ctx = el.getContext('2d')
  ctx.scale(dpr, dpr)
  ctx.clearRect(0, 0, props.w, props.h)
  const data = props.data
  const min = Math.min(...data), max = Math.max(...data)
  const span = max - min || 1
  const px = i => 2 + (props.w - 6) * i / (data.length - 1)
  const py = v => props.h - 4 - (props.h - 10) * (v - min) / span
  const upto = Math.max(2, Math.floor(data.length * progress))
  // 面积
  ctx.beginPath()
  ctx.moveTo(px(0), props.h - 2)
  for (let i = 0; i < upto; i++) ctx.lineTo(px(i), py(data[i]))
  ctx.lineTo(px(upto - 1), props.h - 2)
  ctx.closePath()
  ctx.fillStyle = props.color + '22'
  ctx.fill()
  // 折线
  ctx.beginPath()
  for (let i = 0; i < upto; i++) {
    if (i === 0) ctx.moveTo(px(i), py(data[i]))
    else ctx.lineTo(px(i), py(data[i]))
  }
  ctx.strokeStyle = props.color
  ctx.lineWidth = 1.6
  ctx.lineJoin = 'round'
  ctx.lineCap = 'round'
  ctx.stroke()
  // 末点
  ctx.beginPath()
  ctx.arc(px(upto - 1), py(data[upto - 1]), 2.6, 0, Math.PI * 2)
  ctx.fillStyle = props.color
  ctx.fill()
}
function animate() {
  cancelAnimationFrame(raf)
  const t0 = performance.now()
  const step = now => {
    const p = Math.min(1, (now - t0) / 650)
    draw(1 - Math.pow(1 - p, 3))
    if (p < 1) raf = requestAnimationFrame(step)
  }
  raf = requestAnimationFrame(step)
}
onMounted(animate)
watch(() => props.data, animate)
</script>
<style scoped>
.spark{display:block;flex:none}
</style>
