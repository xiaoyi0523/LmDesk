// MysqlView 场景链意图消费（由 MysqlView.vue 内联拆出；designer 在组件中
// 后声明，经 setDesigner 回调写入，避免 TDZ）。
import { onMounted, onUnmounted } from 'vue'
import { takePendingIntent, markIntentConsumed } from '../../app-intent.js'
import { t as $t } from '../../locales/index.js'

export function useMysqlIntent({ props, db, setDesigner, fillSql, openQuery, pickDb,
  openDataByName, erFocus, tab }) {
  // 场景链：open-designer 预填索引 / open-query 只填 SQL 不执行 /
  // open-table 打开数据 / open-er 切 ER 图定位（阶段 2）
  function applyDbIntent(intent) {
    if (!intent) return false
    const mine = !intent.target?.assetId
      || String(intent.target.assetId) === String(props.asset?.raw?.id ?? props.asset?.id)
    if (!mine) return false
    if (intent.kind === 'open-designer') {
      if (intent.target.db) db.value = intent.target.db
      setDesigner({ table: intent.target.table || '',
        schema: intent.target.schema || intent.target.db || db.value || '',
        prefill: intent.payload?.prefill || null })
      return true
    }
    if (intent.kind === 'open-query') {
      if (intent.payload?.sql)
        fillSql(intent.payload.sql, $t('已预填 SQL，确认后点运行执行'))
      else openQuery()
      return true
    }
    if (intent.kind === 'open-table' && intent.target.table) {
      if (intent.target.db && intent.target.db !== db.value)
        pickDb(intent.target.db)
      openDataByName(intent.target.table)
      return true
    }
    if (intent.kind === 'open-er') {
      if (intent.target.db && intent.target.db !== db.value)
        pickDb(intent.target.db)
      erFocus.value = intent.payload?.highlight || intent.target.table || ''
      tab.value = $t('ER 图')
      return true
    }
    return false
  }
  function onDbIntent(e) {
    if (applyDbIntent(e.detail?.intent)) e.detail.ack?.()
  }
  onMounted(() => {
    addEventListener('lmdesk:intent', onDbIntent)
    const pending = takePendingIntent({ kinds: ['open-designer', 'open-query', 'open-table', 'open-er'],
      assetId: props.asset?.raw?.id ?? props.asset?.id })
    if (pending && markIntentConsumed(pending.id)) applyDbIntent(pending)
  })
  onUnmounted(() => removeEventListener('lmdesk:intent', onDbIntent))
}
