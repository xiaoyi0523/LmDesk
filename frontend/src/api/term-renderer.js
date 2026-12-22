// 终端渲染器切换（审计四-4）：WebGL 开关真实生效——开则加载 WebglAddon，
// 关则卸载回 Canvas；上下文丢失自动回退 Canvas 并一次性提示；
// 设置变更时对已打开终端即时 apply。
import { CanvasAddon } from '@xterm/addon-canvas'
import { WebglAddon } from '@xterm/addon-webgl'
import { t as $t } from '../locales/index.js'

let fallbackNotified = false

export function createRendererManager(getTerm, notify) {
  let addon = null
  let kind = ''
  function dispose() {
    try { addon?.dispose() } catch {}
    addon = null; kind = ''
  }
  function loadCanvas(term) {
    try {
      addon = new CanvasAddon()
      term.loadAddon(addon); kind = 'canvas'
    } catch { addon = null; kind = 'dom' }
  }
  function apply(wantWebgl) {
    const term = getTerm()
    if (!term) return kind
    const want = wantWebgl ? 'webgl' : 'canvas'
    if (kind === want) return kind
    dispose()
    if (want === 'webgl') {
      try {
        const webgl = new WebglAddon()
        webgl.onContextLoss(() => {
          // 上下文丢失：回退 Canvas，一次性提示（不反复打扰）
          dispose()
          loadCanvas(term)
          if (!fallbackNotified) {
            fallbackNotified = true
            notify?.($t('WebGL 上下文丢失，已自动回退到 Canvas 渲染'))
          }
          try { term.refresh(0, term.rows - 1) } catch {}
        })
        term.loadAddon(webgl)
        addon = webgl; kind = 'webgl'
      } catch {
        loadCanvas(term)
        if (!fallbackNotified) {
          fallbackNotified = true
          notify?.($t('WebGL 不可用，已自动回退到 Canvas 渲染'))
        }
      }
    } else {
      loadCanvas(term)
    }
    try { term.refresh(0, term.rows - 1) } catch {}
    return kind
  }
  return { apply, dispose, kind: () => kind }
}
