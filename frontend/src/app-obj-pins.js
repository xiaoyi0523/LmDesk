// 左侧树 / 对象列表共用的表对象置顶（按 连接+库+分类+名称 持久化）
import { ref } from 'vue'
import { storage } from './utils/storage.js'

const STORAGE = 'lmdesk-obj-pins'
export const objPinsVersion = ref(0)

function readPins() {
  return new Set(storage.read(STORAGE, [], { validate: Array.isArray }))
}
let pins = readPins()

export function objPinKey(assetId, db, cat, name) {
  return [assetId, db || '', cat || '', name || ''].join('\0')
}
export function isObjPinned(assetId, db, cat, name) {
  return pins.has(objPinKey(assetId, db, cat, name))
}
export function toggleObjPin(assetId, db, cat, name) {
  const k = objPinKey(assetId, db, cat, name)
  if (pins.has(k)) pins.delete(k)
  else pins.add(k)
  storage.write(STORAGE, [...pins], { validate: Array.isArray })
  objPinsVersion.value++
  return pins.has(k)
}
/** 置顶项排前，其余保持相对顺序 */
export function sortObjsByPin(list, assetId, db, cat, getName = o => o.name) {
  void objPinsVersion.value
  const top = [], rest = []
  for (const o of list || []) (isObjPinned(assetId, db, cat, getName(o)) ? top : rest).push(o)
  return top.length ? [...top, ...rest] : (list || [])
}
