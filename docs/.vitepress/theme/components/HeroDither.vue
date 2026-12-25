<script setup lang="ts">
import { ref, onMounted, onUnmounted } from 'vue'
import { ditherVertexShader, ditherFragmentShader } from './dither-shaders'

// 装饰用 WebGL 点阵。任何失败（无 WebGL、导入失败、上下文创建失败、
// 组件已离场）都静默降级，保留容器背后的 CSS 点阵，不抛控制台异常。

const containerRef = ref<HTMLDivElement | null>(null)

type Ogl = typeof import('ogl')
let renderer: InstanceType<Ogl['Renderer']> | null = null
let gl: WebGLRenderingContext | null = null
let program: InstanceType<Ogl['Program']> | null = null
let mesh: InstanceType<Ogl['Mesh']> | null = null
let rafId = 0
let visible = true
let pageVisible = true
let mouseEnabled = false
let stageEl: HTMLElement | null = null
let observer: IntersectionObserver | null = null
let motionQuery: MediaQueryList | null = null
let targetMouse: [number, number] = [0, 0]
let smoothMouse: [number, number] = [0, 0]
let lastFrame = 0
// 代号：每次 init/destroy 递增。异步导入回来后代号或节点对不上就放弃，
// 避免离场后往已清空的容器 appendChild。
let generation = 0

function getDpr() {
  const raw = window.devicePixelRatio || 1
  const narrow = window.matchMedia('(max-width: 960px)').matches
  return Math.min(raw, narrow ? 1.15 : 1.5)
}

function resize() {
  if (!containerRef.value || !renderer || !program) return
  const { clientWidth, clientHeight } = containerRef.value
  if (!clientWidth || !clientHeight) return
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
  if (!renderer || !program || !mesh || !visible || !pageVisible) return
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
  try {
    renderer.render({ scene: mesh })
  } catch {
    destroy()
    return
  }
  rafId = requestAnimationFrame(tick)
}

function startLoop() {
  if (rafId || !renderer || !visible || !pageVisible) return
  rafId = requestAnimationFrame(tick)
}

function stopLoop() {
  if (!rafId) return
  cancelAnimationFrame(rafId)
  rafId = 0
}

function destroy() {
  generation++
  stopLoop()
  observer?.disconnect()
  observer = null
  window.removeEventListener('resize', resize)
  document.removeEventListener('visibilitychange', onVisibilityChange)
  stageEl?.removeEventListener('mousemove', onMouseMove)
  stageEl?.removeEventListener('mouseleave', onMouseLeave)
  stageEl = null
  containerRef.value?.querySelectorAll('canvas').forEach((c) => c.remove())
  try {
    gl?.getExtension('WEBGL_lose_context')?.loseContext()
  } catch {
    /* 忽略 */
  }
  renderer = null
  gl = null
  program = null
  mesh = null
}

function supportsWebGL(): boolean {
  try {
    const test = document.createElement('canvas')
    const ctx = test.getContext('webgl2') || test.getContext('webgl')
    if (!ctx) return false
    ctx.getExtension('WEBGL_lose_context')?.loseContext()
    return true
  } catch {
    return false
  }
}

async function init() {
  const node = containerRef.value
  if (!node || typeof window === 'undefined') return
  // 减少动效：不导入 OGL、不申请 WebGL 上下文，只留 CSS 点阵
  if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return
  // 先预检，避免 OGL 在无 WebGL 时往控制台打 error
  if (!supportsWebGL()) return

  destroy()
  const gen = generation
  mouseEnabled = window.matchMedia('(hover: hover) and (pointer: fine)').matches

  let ogl: Ogl
  try {
    ogl = await import('ogl')
  } catch {
    return
  }
  // 导入期间组件可能已卸载或重新初始化
  if (gen !== generation || containerRef.value !== node || !node.isConnected) return

  try {
    const { Renderer, Program, Mesh, Triangle, Color } = ogl
    const nextRenderer = new Renderer({ alpha: true, dpr: getDpr() })
    const nextGl = nextRenderer.gl as WebGLRenderingContext | null
    if (!nextGl) return
    nextGl.clearColor(0, 0, 0, 0)
    const nextProgram = new Program(nextGl, {
      vertex: ditherVertexShader,
      fragment: ditherFragmentShader,
      uniforms: {
        time: { value: 0 },
        resolution: { value: new Float32Array([1, 1]) },
        waveSpeed: { value: 0.028 },
        waveFrequency: { value: 5.2 },
        waveAmplitude: { value: 0.14 },
        waveColor: { value: new Color(0.05, 0.38, 0.98) },
        waveColor2: { value: new Color(0.35, 0.72, 1.0) },
        colorBias: { value: 0.14 },
        mousePos: { value: new Float32Array([0, 0]) },
        enableMouseInteraction: { value: mouseEnabled ? 1 : 0 },
        mouseRadius: { value: 0.55 },
        colorNum: { value: 5 },
        pixelSize: { value: 3 },
      },
    })
    const nextMesh = new Mesh(nextGl, { geometry: new Triangle(nextGl), program: nextProgram })

    if (gen !== generation || containerRef.value !== node || !node.isConnected) {
      try {
        nextGl.getExtension('WEBGL_lose_context')?.loseContext()
      } catch {
        /* 忽略 */
      }
      return
    }

    renderer = nextRenderer
    gl = nextGl
    program = nextProgram
    mesh = nextMesh

    const canvas = nextGl.canvas as HTMLCanvasElement
    canvas.style.width = '100%'
    canvas.style.height = '100%'
    canvas.style.display = 'block'
    canvas.setAttribute('aria-hidden', 'true')
    // 至多一个 canvas
    node.querySelectorAll('canvas').forEach((c) => c.remove())
    node.appendChild(canvas)

    stageEl = node.closest('.hero-stage')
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
        if (visible && pageVisible) startLoop()
        else stopLoop()
      },
      { threshold: 0.08, rootMargin: '80px 0px' },
    )
    observer.observe(node)
    resize()
    // 先画一帧静态画面，再进入循环
    program.uniforms.time.value = 0
    renderer.render({ scene: mesh })
    startLoop()
  } catch {
    // WebGL 不可用或着色器编译失败：清理后保留 CSS 点阵
    destroy()
  }
}

function scheduleInit() {
  // 空闲且可见时才加载 OGL，不挡首屏内容
  const run = () => {
    if (document.visibilityState === 'visible') void init()
  }
  if ('requestIdleCallback' in window) {
    window.requestIdleCallback(run, { timeout: 1500 })
  } else {
    window.setTimeout(run, 200)
  }
}

function onMotionChange(event: MediaQueryListEvent) {
  if (event.matches) destroy()
  else scheduleInit()
}

onMounted(() => {
  motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)')
  motionQuery.addEventListener?.('change', onMotionChange)
  scheduleInit()
})

onUnmounted(() => {
  motionQuery?.removeEventListener?.('change', onMotionChange)
  motionQuery = null
  destroy()
})
</script>

<template>
  <div ref="containerRef" class="dither-canvas" aria-hidden="true" />
</template>
