// DbGenericView 查询辅助：保存查询落库（wb_snippets + 旧 localStorage
// 一次性迁移校验）与 mongosh 宽松解析（原 DbGenericView.vue 拆出）。
import { ref, onMounted } from 'vue'
import { wbSnippetsList, wbSnippetSave } from '../../api/db-workbench.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
import { planSavedQueryMigration, verifySavedQueryMigration } from './saved-query-migration.js'

export { parseMongosh } from './mongo-query.js'

export function useSavedQueries({ props, type, real, toast }) {
  const savedQueries = ref([])
  const savedQueryCategory = 'saved-query:' + (props.asset?.id || type)
  const savedQueriesState = ref('loading') // loading|ready|error 三态
  async function loadSavedQueries() {
    const legacyKey = 'lmdesk-saved-queries-' + (props.asset?.id || type)
    let legacy
    try { legacy = JSON.parse(localStorage.getItem(legacyKey) || '[]') } catch { legacy = [] }
    if (!Array.isArray(legacy)) legacy = []
    if (!real) { savedQueries.value = legacy; savedQueriesState.value = 'ready'; return }
    try {
      let snippets = (await wbSnippetsList()).filter(x => x.category === savedQueryCategory)
      if (legacy.length) {
        // 迁移前先备份旧数据（审计 P1-8）：已有不同备份不覆盖，另存带时间戳的
        const backupKey = legacyKey + '-backup'
        const raw = localStorage.getItem(legacyKey)
        const oldBackup = localStorage.getItem(backupKey)
        if (oldBackup !== raw)
          localStorage.setItem(oldBackup ? backupKey + '-' + Date.now() : backupKey, raw)
        // 名称+内容+连接核验：同名不同内容保留冲突副本，不丢弃
        const plan = planSavedQueryMigration(legacy, snippets, savedQueryCategory)
        for (const q of plan.toSave)
          await wbSnippetSave({ id: '', name: q.name, category: savedQueryCategory, sql: q.sql, updated_at: 0 })
        snippets = (await wbSnippetsList()).filter(x => x.category === savedQueryCategory)
        const missing = verifySavedQueryMigration(plan.expected, snippets, savedQueryCategory)
        if (!missing.length) {
          localStorage.removeItem(legacyKey) // 确认无丢失才删旧，备份保留
          if (plan.conflicts.length)
            toast($t('保存查询迁移完成，{0} 条同名不同内容已保留为冲突副本', [plan.conflicts.length]))
        } else toast($t('保存查询迁移条数不一致，旧数据已保留'))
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
