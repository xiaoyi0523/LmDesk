// 弹窗焦点管理统一层（第 4 批）：打开聚焦首个可聚焦元素（优先
// [data-autofocus]/输入框/主按钮）、Tab 焦点圈定在弹窗内、
// 关闭恢复打开前焦点、Esc 关闭、Enter 确认（输入法组字/多行
// 文本/下拉/按钮自身不拦截）。LmDialog 与 App 确认框共用。

export const FOCUSABLE = 'button:not([disabled]), input:not([disabled]),'
  + ' select:not([disabled]), textarea:not([disabled]),'
  + ' [tabindex]:not([tabindex="-1"]), a[href]'

export function focusableIn(root) {
  if (!root?.querySelectorAll) return []
  return [...root.querySelectorAll(FOCUSABLE)]
    .filter(el => el.offsetParent !== null || el === document?.activeElement)
}

/** 打开时聚焦目标：autofocus > 首个输入 > 主按钮 > 首个可聚焦 */
export function initialFocusTarget(root) {
  if (!root?.querySelector) return null
  return root.querySelector('[data-autofocus]')
    || root.querySelector('input:not([disabled]), textarea:not([disabled])')
    || root.querySelector('.lm-btn.primary:not([disabled])')
    || focusableIn(root)[0] || null
}

/** Tab 圈定：返回应聚焦的元素（需拦截时），否则 null 放行 */
export function trapTabTarget(root, active, shiftKey) {
  const list = focusableIn(root)
  if (!list.length) return root
  const i = list.indexOf(active)
  if (i === -1) return shiftKey ? list[list.length - 1] : list[0]
  if (!shiftKey && i === list.length - 1) return list[0]
  if (shiftKey && i === 0) return list[list.length - 1]
  return null
}

/** Enter 是否应触发确认：组字/多行/下拉/按钮/链接不拦截 */
export function shouldConfirmOnEnter(e) {
  if (!e || e.key !== 'Enter' || e.isComposing) return false
  const t = e.target
  const tag = t?.tagName
  if (tag === 'TEXTAREA' || tag === 'SELECT' || tag === 'BUTTON'
    || tag === 'A') return false
  if (t?.isContentEditable) return false
  return true
}

/**
 * 挂载焦点管理：返回卸载函数（恢复焦点）。
 * opts: { onClose, onConfirm }（Esc/Enter 回调，缺省不处理）
 */
export function mountDialogFocus(root, opts = {}) {
  if (!root || typeof document === 'undefined') return () => {}
  const prev = document.activeElement
  const target = initialFocusTarget(root)
  ;(target || root).focus?.()
  const onKey = (e) => {
    if (e.key === 'Escape' && opts.onClose) {
      e.preventDefault(); e.stopPropagation(); opts.onClose()
    } else if (e.key === 'Tab') {
      const next = trapTabTarget(root, document.activeElement, e.shiftKey)
      if (next) { e.preventDefault(); next.focus?.() }
    } else if (opts.onConfirm && shouldConfirmOnEnter(e)) {
      e.preventDefault(); opts.onConfirm()
    }
  }
  root.addEventListener('keydown', onKey)
  return () => {
    root.removeEventListener('keydown', onKey)
    if (prev && prev !== document.body && prev.focus) prev.focus()
  }
}
