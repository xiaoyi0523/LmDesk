// 悬浮弹窗定位：贴选区/触发点下方且不盖原文；下方不够翻上方，
// 上下都不够放侧边（可收窄），实在没空间选可用高度最大的一侧并限高滚动。
export function popoverPos(anchor, vw, vh, w = 380, estH = 340) {
  const gap = 8, margin = 8
  const a = {
    left: anchor.left ?? margin, top: anchor.top ?? margin,
    right: anchor.right ?? anchor.left ?? margin,
    bottom: anchor.bottom ?? anchor.top ?? margin,
  }
  if (a.right < a.left) a.right = a.left
  if (a.bottom < a.top) a.bottom = a.top
  const width = Math.max(160, Math.min(w, vw - margin * 2))
  const clampX = x => Math.max(margin, Math.min(x, vw - width - margin))
  const sideTop = Math.max(margin, Math.min(a.top, vh - margin - estH))
  const cands = [
    { placement: 'below', left: clampX(a.left), top: a.bottom + gap, width,
      availH: vh - margin - (a.bottom + gap), availW: width },
    { placement: 'above', left: clampX(a.left), top: a.top - gap, width,
      availH: a.top - gap - margin, availW: width },
    { placement: 'right', left: a.right + gap, top: sideTop,
      availH: vh - margin - sideTop, availW: vw - margin - (a.right + gap) },
    { placement: 'left', top: sideTop,
      availH: vh - margin - sideTop, availW: a.left - gap - margin },
  ]
  for (const c of cands) {
    // 侧边空间不足全宽时收窄到可用宽（不低于 260），仍不压选区
    c.width = c.availW >= width ? width
      : (c.placement === 'right' || c.placement === 'left') && c.availW >= 260
        ? c.availW : 0
    if (c.placement === 'left') c.left = a.left - gap - c.width
  }
  const usable = cands.filter(c => c.width > 0 && c.availH >= 120)
  const pick = usable.find(c => c.availH >= estH)
    || usable.sort((x, y) => y.availH - x.availH)[0]
    || cands[0]
  const maxHeight = Math.max(120, Math.min(pick.availH, vh - margin * 2))
  // 兜底（选区占满视口）：把弹窗收回视口内，限高滚动
  let top = pick.top
  if (pick.placement !== 'above')
    top = Math.max(margin, Math.min(top, vh - margin - maxHeight))
  return { left: pick.left, top, width: pick.width,
    placement: pick.placement, above: pick.placement === 'above', maxHeight }
}
