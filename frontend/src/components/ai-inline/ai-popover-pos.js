// 悬浮弹窗定位：贴选区/触发点下方，空间不足翻到上方，横向夹紧视口。
export function popoverPos(anchor, vw, vh, w = 380, estH = 340) {
  const width = Math.min(w, vw - 16)
  const left = Math.max(8, Math.min(anchor.left, vw - width - 8))
  const below = anchor.bottom + 8
  if (below + estH <= vh - 8 || anchor.top < estH) {
    return { left, top: below, width, above: false,
      maxHeight: Math.max(160, vh - below - 8) }
  }
  return { left, top: anchor.top - 8, width, above: true,
    maxHeight: Math.max(160, anchor.top - 16) }
}
