// Mac 顶栏对齐回归：红绿灯中心线必须与 logo/标题中心线重合。
// tao 的 trafficLightPosition.y 即红绿灯中心距窗口顶部的距离，
// 顶栏高 40px 时 y 必须为 20；左 padding 须给红绿灯组留出协调间距。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const conf = JSON.parse(readFileSync(
  new URL('../../src-tauri/tauri.conf.json', import.meta.url), 'utf8'))
// App.vue 的 scoped 样式已拆到同目录 app.css（单文件行数规范），从那里读顶栏尺寸
const appVue = readFileSync(new URL('./app.css', import.meta.url), 'utf8')

test('红绿灯中心与顶栏中心线重合', () => {
  const win = conf.app.windows[0]
  assert.equal(win.titleBarStyle, 'Overlay')
  const topbarH = Number(appVue.match(/\.topbar\{height:(\d+)px/)[1])
  assert.equal(win.trafficLightPosition.y * 2, topbarH)
})

test('Mac 顶栏左间距与红绿灯组协调', () => {
  const win = conf.app.windows[0]
  const padLeft = Number(
    appVue.match(/\.app\.mac \.topbar\{padding-left:(\d+)px\}/)[1])
  // 红绿灯组：视觉左缘 = x+1（14px 按钮框内缩 1px），组宽 52px（3×12+2×8）
  const groupRight = win.trafficLightPosition.x + 1 + 52
  const gap = padLeft - groupRight
  assert.ok(gap >= 12 && gap <= 16, `logo 与红绿灯组间距 ${gap}px 不协调`)
  // 与红绿灯左侧内缩对称
  assert.equal(gap, win.trafficLightPosition.x + 1)
})
