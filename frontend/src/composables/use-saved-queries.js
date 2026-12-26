// 已保存查询统一层：保存、分类、旧 localStorage 迁移、冲突处理。
// 真环境落 wb_snippets（category 按连接隔离 saved-query:<连接id>），
// 模拟环境走统一存储层；迁移逻辑复用 saved-query-migration.js 的
// 计划/核验（同名不同内容保留冲突副本，确认无丢失才删旧键）。
import { ref, computed, onMounted, getCurrentScope } from 'vue'
import { wbSnippetsList, wbSnippetSave, wbSnippetDelete } from '../api/db-workbench.js'
import { errText } from '../utils/errors.js'
import { t as $t } from '../locales/index.js'
import { storage } from '../utils/storage.js'
import {
  planSavedQueryMigration, verifySavedQueryMigration,
} from '../components/batch2/saved-query-migration.js'

export { planSavedQueryMigration, verifySavedQueryMigration }

const isQueryList = (v) => Array.isArray(v)
  && v.every((q) => q && typeof q.name === 'string')

/**
 * opts: { assetId, type, real, toast, category? }
 * 兼容旧签名 { props, type, real, toast }（props.asset.id 取连接）。
 */
export function useSavedQueries(opts = {}) {
  const assetId = opts.assetId ?? opts.props?.asset?.id ?? opts.type
  const real = !!opts.real
  const toast = opts.toast || (() => {})
  const savedQueries = ref([])
  const savedQueryCategory = opts.category || 'saved-query:' + assetId
  const legacyKey = 'lmdesk-saved-queries-' + assetId
  const savedQueriesState = ref('loading') // loading|ready|error 三态
  // 分类视图：按 category 前缀分组（当前连接一组，后续多分类直接扩展）
  const byCategory = computed(() => ({ [savedQueryCategory]: savedQueries.value }))

  function readLegacy() {
    const v = storage.read(legacyKey, [], { validate: isQueryList })
    return Array.isArray(v) ? v : []
  }

  async function loadSavedQueries() {
    const legacy = readLegacy()
    if (!real) {
      savedQueries.value = legacy
      savedQueriesState.value = 'ready'
      return savedQueries.value
    }
    try {
      let snippets = (await wbSnippetsList())
        .filter((x) => x.category === savedQueryCategory)
      if (legacy.length) {
        // 迁移前先备份旧数据：已有不同备份不覆盖，另存带时间戳的
        const raw = storage.readString(legacyKey)
        if (raw) storage.backupCorrupt(legacyKey, raw)
        const plan = planSavedQueryMigration(legacy, snippets, savedQueryCategory)
        for (const q of plan.toSave)
          await wbSnippetSave({ id: '', name: q.name, category: savedQueryCategory, sql: q.sql, updated_at: 0 })
        snippets = (await wbSnippetsList())
          .filter((x) => x.category === savedQueryCategory)
        const missing = verifySavedQueryMigration(plan.expected, snippets, savedQueryCategory)
        if (!missing.length) {
          storage.remove(legacyKey) // 确认无丢失才删旧，备份保留
          if (plan.conflicts.length)
            toast($t('保存查询迁移完成，{0} 条同名不同内容已保留为冲突副本', [plan.conflicts.length]))
        } else toast($t('保存查询迁移条数不一致，旧数据已保留'))
      }
      savedQueries.value = snippets.map((x) => ({
        name: x.name, stmt: x.sql, updated: '', created: '', comment: '',
      }))
      savedQueriesState.value = 'ready'
    } catch (e) {
      savedQueries.value = legacy
      savedQueriesState.value = 'error'
      toast($t('保存查询加载失败（显示本地旧数据）：') + errText(e))
    }
    return savedQueries.value
  }

  async function saveSavedQuery(name, sqlText) {
    if (real) {
      const existing = (await wbSnippetsList())
        .find((x) => x.category === savedQueryCategory && x.name === name)
      await wbSnippetSave({
        id: existing?.id || '', name,
        category: savedQueryCategory, sql: sqlText, updated_at: 0,
      })
      await loadSavedQueries()
    } else {
      const now = new Date().toLocaleString('zh-CN', { hour12: false })
        .replace(/\//g, '-')
      savedQueries.value = [
        { name, stmt: sqlText, updated: now, created: now, comment: '' },
        ...savedQueries.value.filter((q) => q.name !== name),
      ]
      storage.write(legacyKey, savedQueries.value, { validate: isQueryList })
    }
    return savedQueries.value
  }

  /** 删除：真环境走 wb_snippet_delete，模拟环境删本地。 */
  async function removeSavedQuery(name) {
    if (real) {
      const hit = (await wbSnippetsList())
        .find((x) => x.category === savedQueryCategory && x.name === name)
      if (!hit) return false
      await wbSnippetDelete(hit.id)
      await loadSavedQueries()
      return true
    }
    savedQueries.value = savedQueries.value.filter((q) => q.name !== name)
    storage.write(legacyKey, savedQueries.value, { validate: isQueryList })
    return true
  }

  if (getCurrentScope()) onMounted(loadSavedQueries)
  return {
    savedQueries, savedQueriesState, savedQueryCategory, byCategory,
    loadSavedQueries, saveSavedQuery, removeSavedQuery,
  }
}
