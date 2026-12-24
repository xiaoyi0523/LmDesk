import { t as $t } from '../locales/index.js'
/** FTP / 文件双栏拖放共享状态（Canvas 列表自定义拖，不走 HTML5 DnD） */
import { reactive } from 'vue'

/** side -> { getVisible, getRoot, isGrid } */
export const fbRegistry = new Map()

export const fileDnd = reactive({
  active: false,
  side: '',       // local | remote
  path: '',       // 源目录
  rows: [],       // 被拖文件行
  x: 0,
  y: 0,
  label: '',
  overSide: '',   // 当前悬停栏
  overPath: '',
  overDir: null,  // 悬停文件夹行（可拖入）
})

export function hitFolderInPane(side, clientX, clientY) {
  const reg = fbRegistry.get(side)
  if (!reg) return null
  const root = reg.getRoot?.()
  const visible = reg.getVisible?.() || []
  if (!root) return null
  if (reg.isGrid?.()) {
    const item = document.elementFromPoint(clientX, clientY)?.closest?.('.grid-item')
    if (!item || !root.contains(item)) return null
    const name = item.querySelector(':scope > span')?.textContent
    return visible.find(f => f.name === name && f.dir && f.name !== '..') || null
  }
  const scroll = root.querySelector('.cg-scroll')
  if (!scroll) return null
  const under = document.elementFromPoint(clientX, clientY)
  if (!under || !root.contains(under)) return null
  const rect = scroll.getBoundingClientRect()
  const y = clientY - rect.top + scroll.scrollTop
  if (y < 30) return null
  const di = Math.floor((y - 30) / 30)
  const f = visible[di]
  return f?.dir && f.name !== '..' ? f : null
}

export function beginFileDnd({ side, path, rows, x, y }) {
  const list = (rows || []).filter(r => r && r.name && r.name !== '..')
  if (!list.length) return false
  fileDnd.active = true
  fileDnd.side = side
  fileDnd.path = path || ''
  fileDnd.rows = list
  fileDnd.label = list.length === 1 ? list[0].name : $t("{0} 项", [list.length])
  fileDnd.x = x
  fileDnd.y = y
  fileDnd.overSide = ''
  fileDnd.overPath = ''
  fileDnd.overDir = null
  document.documentElement.classList.add('fb-dnd-active')
  return true
}

export function moveFileDnd(x, y) {
  fileDnd.x = x
  fileDnd.y = y
}

export function setFileDndOver({ side, path, dir }) {
  fileDnd.overSide = side || ''
  fileDnd.overPath = path || ''
  fileDnd.overDir = dir || null
}

export function endFileDnd() {
  const snap = {
    active: fileDnd.active,
    side: fileDnd.side,
    path: fileDnd.path,
    rows: [...fileDnd.rows],
    label: fileDnd.label,
    overSide: fileDnd.overSide,
    overPath: fileDnd.overPath,
    overDir: fileDnd.overDir,
    x: fileDnd.x,
    y: fileDnd.y,
  }
  fileDnd.active = false
  fileDnd.rows = []
  fileDnd.overSide = ''
  fileDnd.overPath = ''
  fileDnd.overDir = null
  document.documentElement.classList.remove('fb-dnd-active')
  return snap
}
