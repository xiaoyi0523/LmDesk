// ER 图渲染性能纯函数：视口裁剪、LOD 判定、边路径。
// ErDiagram 只渲染视口（含外扩边距）内的表与边；缩放很小或同屏表太多时
// 进入 LOD（只画表头框，不画字段行/箭头/提示），DOM 节点数随之降一个量级。

export const ER_NODE_W = 236
export const ER_HEAD = 32
export const ER_ROW = 21
export const ER_MAXROW = 16

export const erNodeHeight = (colCount) =>
  ER_HEAD + Math.min(colCount, ER_MAXROW) * ER_ROW + (colCount > ER_MAXROW ? ER_ROW : 0) + 8

export const erColAnchorY = (colIndex) =>
  ER_HEAD + Math.min(colIndex < 0 ? 0 : colIndex, ER_MAXROW - 1) * ER_ROW + ER_ROW / 2

/** 世界坐标下当前视口矩形，marginRatio 为按视口尺寸外扩的比例（平移时预留）。 */
export function erViewportRect(view, size, marginRatio = 0.6) {
  const w = (size?.w || 800) / view.k
  const h = (size?.h || 500) / view.k
  const x = (0 - view.x) / view.k
  const y = (0 - view.y) / view.k
  return { x0: x - w * marginRatio, y0: y - h * marginRatio,
    x1: x + w * (1 + marginRatio), y1: y + h * (1 + marginRatio) }
}

export const erRectIntersects = (r, x, y, w, h) =>
  x + w >= r.x0 && x <= r.x1 && y + h >= r.y0 && y <= r.y1

/** 缩放小到字段字看不清、或同屏表太多时省略字段行。 */
export const erIsLod = (k, culledCount) => k < 0.5 || culledCount > 90

/** 边两端锚点与贝塞尔路径；fromY/toY 为列锚点在节点内的偏移。 */
export function erEdgeGeometry(fromPos, toPos, fromY, toY) {
  const fromRight = toPos.x >= fromPos.x
  const x1 = fromPos.x + (fromRight ? ER_NODE_W : 0)
  const y1 = fromPos.y + fromY
  const x2 = toPos.x + (fromRight ? 0 : ER_NODE_W)
  const y2 = toPos.y + toY
  const dx = Math.max(50, Math.abs(x2 - x1) / 2) * (fromRight ? 1 : -1)
  return { x1, y1, x2, y2, dx,
    d: `M${x1},${y1} C${x1 + dx},${y1} ${x2 - dx},${y2} ${x2},${y2}` }
}

/** 边包围盒（含贝塞尔控制点外扩）是否与视口相交。 */
export function erEdgeIntersects(rect, g) {
  const minX = Math.min(g.x1, g.x2, g.x1 + g.dx, g.x2 - g.dx)
  const maxX = Math.max(g.x1, g.x2, g.x1 + g.dx, g.x2 - g.dx)
  const minY = Math.min(g.y1, g.y2)
  const maxY = Math.max(g.y1, g.y2)
  return maxX >= rect.x0 && minX <= rect.x1 && maxY >= rect.y0 && minY <= rect.y1
}
