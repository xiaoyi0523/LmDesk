// 全局悬停提示：把全站 title / 纯图标按钮的 aria-label 渲染成自绘 tooltip。
// 桌面端 WebView（尤其 macOS WKWebView）不显示原生 title 悬停提示，
// 代码里写了 :title 用户也看不到，图标就成了谜；这里统一接管显示，
// 复用 theme.css 的 .tooltip-element/.tooltip-body/.tooltip-arrow 规格。
// 显示期间临时摘掉 title 属性防浏览器原生提示叠加，隐藏时恢复，
// Vue 动态改 :title 不受影响（下次悬停重新读取）。

const GAP = 8
const MARGIN = 8

// 纯定位：优先贴目标上方居中，上方放不下翻到下方，横向钳制在视口内。
export function computeTipPosition(rect, tip, viewport) {
  const cx = rect.left + rect.width / 2
  let placement = 'top'
  let top = rect.top - GAP - tip.height
  if (top < MARGIN) {
    placement = 'bottom'
    top = rect.bottom + GAP
    if (top + tip.height > viewport.height - MARGIN && rect.top - GAP - tip.height >= MARGIN) {
      placement = 'top'
      top = rect.top - GAP - tip.height
    }
  }
  top = Math.max(MARGIN, Math.min(top, viewport.height - MARGIN - tip.height))
  const left = Math.max(MARGIN, Math.min(cx - tip.width / 2, viewport.width - MARGIN - tip.width))
  const arrowLeft = Math.max(10, Math.min(cx - left, tip.width - 10))
  return { left, top, placement, arrowLeft }
}

let installed = false

export function installGlobalTooltip({ delay = 350 } = {}) {
  if (installed || typeof document === 'undefined') return
  installed = true

  let tipEl = null
  let bodyEl = null
  let arrowEl = null
  let current = null // { el, title } title 为被摘掉的原值，null 表示来自 aria-label
  let suppressed = null // 点击后同元素内不再弹，直到鼠标离开
  let timer = 0

  const ensureEl = () => {
    if (tipEl) return
    tipEl = document.createElement('div')
    tipEl.className = 'tooltip-element lm-global-tip'
    tipEl.setAttribute('role', 'tooltip')
    bodyEl = document.createElement('div')
    bodyEl.className = 'tooltip-body'
    arrowEl = document.createElement('div')
    arrowEl.className = 'tooltip-arrow top'
    tipEl.append(bodyEl, arrowEl)
    tipEl.style.display = 'none'
    document.body.appendChild(tipEl)
  }

  const restore = () => {
    if (current && current.title != null && current.el.isConnected
      && !current.el.hasAttribute('title')) {
      current.el.setAttribute('title', current.title)
    }
  }

  const hide = () => {
    clearTimeout(timer)
    timer = 0
    restore()
    current = null
    if (tipEl) tipEl.style.display = 'none'
  }

  const show = () => {
    if (!current || !current.el.isConnected) return hide()
    ensureEl()
    bodyEl.textContent = current.text
    tipEl.style.display = ''
    tipEl.style.visibility = 'hidden'
    const rect = current.el.getBoundingClientRect()
    const tipRect = tipEl.getBoundingClientRect()
    const pos = computeTipPosition(rect, { width: tipRect.width, height: tipRect.height },
      { width: window.innerWidth, height: window.innerHeight })
    tipEl.style.left = `${pos.left}px`
    tipEl.style.top = `${pos.top}px`
    arrowEl.className = `tooltip-arrow ${pos.placement}`
    arrowEl.style.left = `${pos.arrowLeft}px`
    arrowEl.style.marginLeft = '-4px'
    tipEl.style.visibility = ''
  }

  // 找悬停目标：最近的带 title 的祖先；无 title 时纯图标按钮退到 aria-label
  const findTarget = (node) => {
    if (!(node instanceof Element)) return null
    const titled = node.closest('[title]')
    if (titled && titled.getAttribute('title')?.trim()) return { el: titled, text: titled.getAttribute('title').trim(), fromTitle: true }
    const labelled = node.closest('button[aria-label], a[aria-label], [role="button"][aria-label]')
    if (labelled && labelled.getAttribute('aria-label')?.trim()) {
      return { el: labelled, text: labelled.getAttribute('aria-label').trim(), fromTitle: false }
    }
    return null
  }

  const arm = (found, wait) => {
    if (found.el.hasAttribute('data-no-tip') || found.el === suppressed) return
    if (current?.el === found.el) {
      // Vue 在悬停期间把 title 写回来了，再摘掉防原生提示叠加
      if (found.fromTitle) found.el.removeAttribute('title')
      return
    }
    hide()
    current = { el: found.el, text: found.text, title: found.fromTitle ? found.text : null }
    if (found.fromTitle) found.el.removeAttribute('title')
    timer = setTimeout(show, wait)
  }

  document.addEventListener('mouseover', (e) => {
    const found = findTarget(e.target)
    if (found) arm(found, delay)
    else if (current && !current.el.contains(e.target)) hide()
  }, true)
  document.addEventListener('mouseout', (e) => {
    if (suppressed && !suppressed.contains(e.relatedTarget)) suppressed = null
    if (current && !current.el.contains(e.relatedTarget)) hide()
  }, true)
  document.addEventListener('focusin', (e) => {
    const found = findTarget(e.target)
    if (found && found.el === e.target) arm(found, 100)
  }, true)
  document.addEventListener('focusout', hide, true)
  document.addEventListener('mousedown', () => { suppressed = current?.el || null; hide() }, true)
  document.addEventListener('wheel', hide, { capture: true, passive: true })
  document.addEventListener('scroll', hide, true)
  document.addEventListener('keydown', hide, true)
  window.addEventListener('blur', hide)
  window.addEventListener('resize', hide)
}
