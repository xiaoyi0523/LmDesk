// DbGenericView 查询辅助：保存查询落库（wb_snippets + 旧 localStorage
// 一次性迁移校验）与 mongosh 宽松解析（原 DbGenericView.vue 拆出）。
import { ref, onMounted } from 'vue'
import { wbSnippetsList, wbSnippetSave } from '../../api/db-workbench.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

export function useSavedQueries({ props, type, real, toast }) {
  const savedQueries = ref([])
  const savedQueryCategory = 'saved-query:' + (props.asset?.id || type)
  const savedQueriesState = ref('loading') // loading|ready|error 三态
  async function loadSavedQueries() {
    const legacyKey = 'lmdesk-saved-queries-' + (props.asset?.id || type)
    let legacy = []
    try { legacy = JSON.parse(localStorage.getItem(legacyKey) || '[]') } catch { legacy = [] }
    if (!real) { savedQueries.value = legacy; savedQueriesState.value = 'ready'; return }
    try {
      let snippets = (await wbSnippetsList()).filter(x => x.category === savedQueryCategory)
      if (legacy.length) {
        for (const q of legacy) {
          if (!snippets.some(x => x.name === q.name))
            await wbSnippetSave({ id: '', name: q.name, category: savedQueryCategory, sql: q.stmt || '', updated_at: 0 })
        }
        snippets = (await wbSnippetsList()).filter(x => x.category === savedQueryCategory)
        if (snippets.length >= legacy.length) localStorage.removeItem(legacyKey)
        else toast($t('保存查询迁移条数不一致，旧数据已保留'))
      }
      savedQueries.value = snippets.map(x => ({ name: x.name, stmt: x.sql, updated: '', created: '', comment: '' }))
      savedQueriesState.value = 'ready'
    } catch (e) {
      savedQueries.value = legacy
      savedQueriesState.value = 'error'
      toast($t('保存查询加载失败（显示本地旧数据）：') + errText(e))
    }
  }
  onMounted(loadSavedQueries)
  async function saveSavedQuery(name, sqlText) {
    if (real) {
      const existing = (await wbSnippetsList()).find(x => x.category === savedQueryCategory && x.name === name)
      await wbSnippetSave({ id: existing?.id || '', name, category: savedQueryCategory, sql: sqlText, updated_at: 0 })
      await loadSavedQueries()
    } else {
      const now = new Date().toLocaleString('zh-CN', { hour12: false }).replace(/\//g, '-')
      savedQueries.value = [{ name, stmt: sqlText, updated: now, created: now, comment: '' },
        ...savedQueries.value.filter(q => q.name !== name)]
      localStorage.setItem('lmdesk-saved-queries-' + (props.asset?.id || type), JSON.stringify(savedQueries.value))
    }
  }
  return { savedQueries, savedQueriesState, loadSavedQueries, saveSavedQuery }
}

export function parseMongosh(text) {
  const m = text.trim().match(/^db\.([A-Za-z0-9_]+)\.(find|aggregate)\s*\(/)
  if (!m) throw new Error($t('Mongo 查询仅支持 db.<集合>.find({...}).sort({...}).limit(n) 与 db.<集合>.aggregate([...])'))
  const extract = (start) => {
    let depth = 0, inStr = null
    for (let i = start; i < text.length; i++) {
      const ch = text[i]
      if (inStr) { if (ch === '\\') i++; else if (ch === inStr) inStr = null; continue }
      if (ch === '"' || ch === "'") inStr = ch
      else if ('([{'.includes(ch)) depth++
      else if (')]}'.includes(ch)) { depth--; if (depth === 0) return { arg: text.slice(start + 1, i), end: i } }
    }
    throw new Error($t('括号不匹配'))
  }
  const relaxed = (t) => {
    t = (t || '').trim(); if (!t) return {}
    try { return JSON.parse(t) } catch { /* 非严格 JSON，走宽松解析 */ }
    return JSON.parse(t.replace(/'([^'\\]*)'/g, (_, s) => JSON.stringify(s))
      .replace(/([{,]\s*)([A-Za-z_$][\w$]*)\s*:/g, '$1"$2":').replace(/,\s*([}\]])/g, '$1'))
  }
  const first = extract(text.indexOf('(', m.index)), rest = text.slice(first.end + 1)
  const sortM = rest.match(/\.sort\s*\(/), limitM = rest.match(/\.limit\s*\(\s*(\d+)\s*\)/)
  return {
    coll: m[1], method: m[2], arg: relaxed(first.arg),
    sort: sortM ? relaxed(extract(text.indexOf('(', m.index) + first.end + 1 + rest.indexOf('(', sortM.index)).arg) : null,
    limit: limitM ? Number(limitM[1]) : 50,
  }
}
