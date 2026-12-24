<script setup lang="ts">
import { ref, onMounted, onUnmounted } from 'vue'
import { ditherVertexShader, ditherFragmentShader } from './dither-shaders'

const props = withDefaults(
  defineProps<{
    waveSpeed?: number
    waveFrequency?: number
    waveAmplitude?: number
    waveColor?: [number, number, number]
    waveColor2?: [number, number, number]
    colorNum?: number
    pixelSize?: number
    mouseRadius?: number
    colorBias?: number
    enableMouseInteraction?: boolean
  }>(),
  {
    waveSpeed: 0.028,
    waveFrequency: 5.4,
    waveAmplitude: 0.14,
    waveColor: () => [0.05, 0.38, 0.98] as [number, number, number],
    waveColor2: () => [0.35, 0.72, 1.0] as [number, number, number],
    colorNum: 5,
    pixelSize: 3,
    mouseRadius: 0.55,
    colorBias: 0.14,
    enableMouseInteraction: true,
  },
)

const containerRef = ref<HTMLDivElement | null>(null)

let renderer: InstanceType<typeof import('ogl').Renderer> | null = null
let gl: WebGLRenderingContext | null = null
let program: InstanceType<typeof import('ogl').Program> | null = null
let mesh: InstanceType<typeof import('ogl').Mesh> | null = null
let rafId = 0
let visible = true
let pageVisible = true
let disableAnimation = false
let mouseEnabled = false
let stageEl: HTMLElement | null = null
let observer: IntersectionObserver | null = null
let targetMouse: [number, number] = [0, 0]
let smoothMouse: [number, number] = [0, 0]
let lastFrame = 0

function getDpr() {
  const raw = window.devicePixelRatio || 1
  const narrow = window.matchMedia('(max-width: 960px)').matches
  return Math.min(raw, narrow ? 1.15 : 1.5)
}

function resize() {
  if (!containerRef.value || !renderer || !program || !gl) return
  const { clientWidth, clientHeight } = containerRef.value
  renderer.setSize(clientWidth, clientHeight)
  program.uniforms.resolution.value[0] = clientWidth
  program.uniforms.resolution.value[1] = clientHeight
}

function onMouseMove(event: MouseEvent) {
  if (!mouseEnabled || !containerRef.value || !gl) return
  const rect = containerRef.value.getBoundingClientRect()
  targetMouse = [
    ((event.clientX - rect.left) / rect.width) * gl.canvas.width,
    ((event.clientY - rect.top) / rect.height) * gl.canvas.height,
  ]
}

function onMouseLeave() {
  if (!gl) return
  targetMouse = [gl.canvas.width / 2, gl.canvas.height * 0.38]
}

function onVisibilityChange() {
  pageVisible = document.visibilityState === 'visible'
  if (pageVisible && visible) startLoop()
  else stopLoop()
}

function tick(time: number) {
  rafId = 0
  if (!renderer || !program || !mesh || !visible || !pageVisible || disableAnimation) return

  // 约 30fps 即可保持流动感，显著降低 GPU 压力
  if (time - lastFrame < 32) {
    rafId = requestAnimationFrame(tick)
    return
  }
  lastFrame = time

  if (mouseEnabled) {
    smoothMouse[0] += 0.045 * (targetMouse[0] - smoothMouse[0])
    smoothMouse[1] += 0.045 * (targetMouse[1] - smoothMouse[1])
    program.uniforms.mousePos.value[0] = smoothMouse[0]
    program.uniforms.mousePos.value[1] = smoothMouse[1]
  }

  program.uniforms.time.value = time * 0.001
  renderer.render({ scene: mesh })
  rafId = requestAnimationFrame(tick)
}

function startLoop() {
  if (rafId || disableAnimation || !visible || !pageVisible) return
  rafId = requestAnimationFrame(tick)
}

function stopLoop() {
  if (!rafId) return
  cancelAnimationFrame(rafId)
  rafId = 0
}

function destroy() {
  stopLoop()
  observer?.disconnect()
  observer = null
  window.removeEventListener('resize', resize)
  document.removeEventListener('visibilitychange', onVisibilityChange)
  stageEl?.removeEventListener('mousemove', onMouseMove)
  stageEl?.removeEventListener('mouseleave', onMouseLeave)
  stageEl = null

  containerRef.value?.querySelector('canvas')?.remove()
  gl?.getExtension('WEBGL_lose_context')?.loseContext()
  renderer = null
  gl = null
  program = null
  mesh = null
}

async function init() {
  if (!containerRef.value || typeof window === 'undefined') return

  destroy()
  disableAnimation = window.matchMedia('(prefers-reduced-motion: reduce)').matches
  mouseEnabled = props.enableMouseInteraction && window.matchMedia('(hover: hover) and (pointer: fine)').matches

  const { Renderer, Program, Mesh, Triangle, Color } = await import('ogl')

  renderer = new Renderer({ alpha: true, dpr: getDpr() })
  gl = renderer.gl
  gl.clearColor(0, 0, 0, 0)

  program = new Program(gl, {
    vertex: ditherVertexShader,
    fragment: ditherFragmentShader,
    uniforms: {
      time: { value: 0 },
      resolution: { value: new Float32Array([1, 1]) },
      waveSpeed: { value: props.waveSpeed },
      waveFrequency: { value: props.waveFrequency },
      waveAmplitude: { value: props.waveAmplitude },
      waveColor: { value: new Color(...props.waveColor) },
      waveColor2: { value: new Color(...props.waveColor2) },
      colorBias: { value: props.colorBias },
      mousePos: { value: new Float32Array([0, 0]) },
      enableMouseInteraction: { value: mouseEnabled ? 1 : 0 },
      mouseRadius: { value: props.mouseRadius },
      colorNum: { value: props.colorNum },
      pixelSize: { value: props.pixelSize },
    },
  })
  mesh = new Mesh(gl, { geometry: new Triangle(gl), program })

  const canvas = gl.canvas as HTMLCanvasElement
  canvas.style.width = '100%'
  canvas.style.height = '100%'
  canvas.style.display = 'block'
  containerRef.value.appendChild(canvas)

  stageEl = containerRef.value.closest('.hero-stage')
  onMouseLeave()

  window.addEventListener('resize', resize, { passive: true })
  document.addEventListener('visibilitychange', onVisibilityChange)

  if (mouseEnabled) {
    stageEl?.addEventListener('mousemove', onMouseMove, { passive: true })
    stageEl?.addEventListener('mouseleave', onMouseLeave, { passive: true })
  }

  observer = new IntersectionObserver(
    ([entry]) => {
      visible = entry?.isIntersecting ?? true
      if (visible && pageVisible && !disableAnimation) startLoop()
      else stopLoop()
    },
    { threshold: 0.08, rootMargin: '80px 0px' },
  )
  observer.observe(containerRef.value)

  resize()
  if (!disableAnimation) startLoop()
}

onMounted(init)
onUnmounted(destroy)
</script>

<template>
  <div ref="containerRef" class="dither-canvas" />
</template>
