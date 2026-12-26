// 编辑器草稿：按 连接/库/编辑器 保存与恢复，走统一存储层
// （连接隔离命名空间 conn:<id>，键 query-draft:<db>:<editor>）。
// 防抖落盘，空草稿自动清除；恢复时校验结构，损坏由存储层备份重置。
import { ref, watch, getCurrentScope, onScopeDispose } from 'vue'
import { storage as defaultStorage } from '../utils/storage.js'

const draftKey = (db, editor) =>
  `query-draft:${db || ''}:${editor || 'main'}`

const isDraft = (v) => !!v && typeof v === 'object'
  && typeof v.text === 'string' && typeof v.savedAt === 'number'

/**
 * opts: { assetId, db()|db, editor, storage, debounceMs }
 * 返回 { text, restored, saveNow, clear, load }
 * text 可直接 v-model 到编辑器；watch 防抖自动保存。
 */
export function useQueryDraft(opts = {}) {
  const store = (opts.storage || defaultStorage)
    .forConnection(opts.assetId ?? 'default')
  const editor = opts.editor || 'main'
  const dbOf = () => (typeof opts.db === 'function' ? opts.db() : opts.db) || ''
  const text = ref('')
  const restored = ref(false)
  let timer = null
  let suppress = false

  function load() {
    const d = store.read(draftKey(dbOf(), editor), null, { validate: isDraft })
    suppress = true
    text.value = d?.text || ''
    restored.value = !!d?.text
    suppress = false
    return text.value
  }
  function saveNow() {
    if (timer) { clearTimeout(timer); timer = null }
    if (!text.value) { store.remove(draftKey(dbOf(), editor)); return true }
    return store.write(draftKey(dbOf(), editor),
      { text: text.value, savedAt: Date.now() }, { validate: isDraft })
  }
  function clear() {
    if (timer) { clearTimeout(timer); timer = null }
    suppress = true
    text.value = ''
    restored.value = false
    suppress = false
    store.remove(draftKey(dbOf(), editor))
  }
  watch(text, () => {
    if (suppress) return
    if (timer) clearTimeout(timer)
    timer = setTimeout(saveNow, opts.debounceMs ?? 600)
  })
  if (getCurrentScope()) onScopeDispose(() => { if (timer) saveNow() })
  if (opts.autoload !== false) load()
  return { text, restored, load, saveNow, clear }
}

/** 纯函数版读写（非组件上下文/单测）：同键规则。 */
export function saveQueryDraft(store, { assetId, db, editor, text }) {
  const s = (store || defaultStorage).forConnection(assetId ?? 'default')
  if (!text) { s.remove(draftKey(db, editor)); return true }
  return s.write(draftKey(db, editor),
    { text, savedAt: Date.now() }, { validate: isDraft })
}
export function loadQueryDraft(store, { assetId, db, editor }) {
  const s = (store || defaultStorage).forConnection(assetId ?? 'default')
  return s.read(draftKey(db, editor), null, { validate: isDraft })?.text || ''
}
