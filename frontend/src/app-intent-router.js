// 场景意图路由器装配（阶段 0 地基 + 阶段 2/3 落点）：模块只发意图，
// 路由器选三通道（已挂载事件/pending/hash）并兜底；openTarget 按
// kind 打开标签或面板，目标不存在由 assetExists 拦截。
// 阶段 3：confirm-execute 落审计带 source；派发记使用习惯供首页排序。
import { createIntentRouter, registerIntentRouter, emitIntentEvent,
  setPendingDraft } from './app-intent.js'
import { setAppHash, hashSetting } from './app-route.js'
import { monitorState, syncSources } from './api/monitor-store.js'
import { auditAppend } from './api/safety-tasks.js'
import { recordSceneUsage } from './scene-actions2.js'
import { t as $t } from './locales/index.js'
import { contextFromIntent, storeAiAsk } from './ai-context.js'

export function installIntentRouter({
  groups, allFlatAssets, activeTab, feedOpen, scheduleOpen,
  showToast, openAsset, openMonitor, openSchedule, openAiPanel,
  tunnelOpen, transferPanelOpen, openAssetForm, openAiFusion,
}) {
  const findAsset = (id) => id == null ? null
    : groups.value.flatMap(g => g.assets)
      .find(a => String(a.id) === String(id)) || null
  const router = createIntentRouter({
    emit: emitIntentEvent,
    toast: showToast,
    setHash: setAppHash,
    // 无 assetId 或设置/草稿类不校验连接存在
    assetExists: (id) => !!findAsset(id),
    onMissingTarget: () => { activeTab.value = null; feedOpen.value = false },
    onDispatch: (intent) => {
      recordSceneUsage(intent.kind)
      recordSceneUsage(`${intent.source?.module || ''}:${intent.kind}`)
    },
    onConfirmExecute: (intent) => {
      // 意图审计：只记 kind+目标+source，敏感 payload 不落明文
      auditAppend({
        project: '', asset_id: String(intent.target?.assetId || ''),
        asset_name: '', env: '',
        target: [intent.target?.db, intent.target?.table,
          intent.target?.taskId, intent.target?.containerId]
          .filter(Boolean).join('/'),
        entrypoint: 'scene', action: intent.kind,
        result: 'unknown', task_id: intent.target?.taskId || '',
        source: `${intent.source?.module || ''}:${intent.source?.label || ''}`,
        detail: $t("confirm-execute 已派发（来源 {0}）", [intent.source?.label || intent.source?.module || '']),
      }).catch(() => {})
    },
    openTarget: (intent) => {
      const t = intent.target || {}
      const asset = findAsset(t.assetId)
      switch (intent.kind) {
        case 'open-monitor': {
          syncSources(allFlatAssets.value)
          const src = monitorState.sources
            .find(s => s.id === (t.monitorSourceId || 'local'))
          if (src) openMonitor(src, t.monitorTab || 'overview')
          else showToast($t('监控数据源不存在（连接可能已删除）'))
          break }
        case 'open-automation-draft': {
          const draft = intent.payload?.draft || null
          if (draft) setPendingDraft(draft)
          openSchedule(null, draft)
          break }
        case 'open-run':
        case 'retry-run':
          openSchedule(t.taskId || null)
          break
        case 'ask-ai': {
          // 类型化信封落预填通道：asset_id/选中对象/时间范围/证据
          // 快照/权限一并保留，不再只剩文本+资产名
          const ctx = (intent.context || intent.payload?.context)
            ? { ...(intent.context || intent.payload.context), asset_name: asset?.name || (intent.context || intent.payload.context).asset_name,
                asset_kind: asset?.type || asset?.kind || (intent.context || intent.payload.context).asset_kind }
            : contextFromIntent(intent, asset)
          if (ctx.text || ctx.asset_id || ctx.evidence.length) storeAiAsk(ctx)
