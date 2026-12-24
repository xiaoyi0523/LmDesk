// 磁盘矩形树图纯逻辑：取数聚合、入场动画时长、高亮描边几何。
// 从 DiskTreemap.vue 抽出便于单测，组件只负责 Canvas 绘制与交互。

export const TREEMAP_LIMIT = 80
export const ENTRY_STAGGER_MS = 16
export const ENTRY_STAGGER_CAP = 24
export const ENTRY_BLOCK_MS = 340

// 入场总时长必须覆盖最后一块的错峰延迟 + 单块动画，
// 否则后面的块没播完动画就被截停（旧版固定 380/560ms < 724ms）。
export function entryAnimDuration(count, minDur = 0) {
  const staggered = Math.min(Math.max(count - 1, 0), ENTRY_STAGGER_CAP)
  return Math.max(minDur, staggered * ENTRY_STAGGER_MS + ENTRY_BLOCK_MS)
}

// 单块入场延迟，与 entryAnimDuration 同一口径
export function entryDelay(index) {
  return Math.min(index, ENTRY_STAGGER_CAP) * ENTRY_STAGGER_MS
}

// 只画最大的 limit 项，其余合并成一块「其他」，
// 面积按真实占用算，不让前 limit 项铺满整图导致比例失真。
// makeOther(count) 返回合成项的 { name, title }（文案由组件走 i18n）。
export function buildTreemapItems(items, limit = TREEMAP_LIMIT, makeOther = null) {
  const positive = (items || [])
    .filter(c => c && c.allocated > 0)
    .slice()
    .sort((a, b) => b.allocated - a.allocated)
  if (positive.length <= limit) return positive
  const top = positive.slice(0, limit)
  const rest = positive.slice(limit)
  const restBytes = rest.reduce((s, c) => s + c.allocated, 0)
  if (restBytes <= 0) return top
  const label = makeOther ? makeOther(rest.length) : {}
  return [...top, {
    name: label.name || '其他',
    title: label.title || '',
    path: '__treemap_other__',
    isDir: false,
    isOther: true,
    otherCount: rest.length,
    allocated: restBytes,
    category: '其他',
  }]
}

// 矩形内缩后的描边几何：小块内缩后宽高可能 <= 0，
// 返回 null 让调用方跳过，避免负宽高/负半径进 Canvas 绘制异常。
export function insetGeometry(rect, inset, maxRadius = 7) {
  const w = rect.w - inset * 2
  const h = rect.h - inset * 2
  if (!(w > 0) || !(h > 0)) return null
  return {
    x: rect.x + inset,
    y: rect.y + inset,
    w,
    h,
    r: Math.max(0, Math.min(maxRadius, w / 2, h / 2)),
  }
}

// 现代线性卡片分级：块越大信息越全，小块只留名字和大小，
// 再小只留名字，最小块不画文字（悬停浮层看详情）。
// 阈值按卡片内边距 + 字号排版高度算，改排版时同步这里。
export function cardTier(w, h) {
  if (w >= 168 && h >= 124) return 'L'   // 图标 + 占比胶囊 + 副标题 + 大号大小 + 进度线
  if (w >= 104 && h >= 76) return 'M'    // 名称 + 副标题 + 大小 + 进度线
  if (w >= 60 && h >= 46) return 'S'     // 名称 + 大小
  if (w >= 42 && h >= 40) return 'XS'    // 灰底小卡：名称 + 大小
  if (w >= 34 && h >= 16) return 'tiny'  // 只留名称
  return 'none'
}
