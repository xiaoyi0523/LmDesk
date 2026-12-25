// LLMWindow 纯工具：图片转 data URL、累计用量与用量圈计算
// （由 LLMWindow.vue 内联拆出，计算口径与原 computed 一致）。
import { estimateTokensMessages } from '../../api/ai.js'
import { t as $t } from '../../locales/index.js'

// 图片转 base64 data URL 真传模型；大图先缩到最长边 1568 并转 jpeg 压缩
export function fileToDataUrl(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onerror = () => reject(new Error($t('读取文件失败')))
    reader.onload = () => {
      const raw = String(reader.result || '')
      if (file.size < 800 * 1024 || file.type === 'image/gif') return resolve(raw)
      const img = new Image()
      img.onerror = () => resolve(raw)
      img.onload = () => {
        const scale = Math.min(1, 1568 / Math.max(img.width, img.height))
        if (scale >= 1 && file.size < 2 * 1024 * 1024) return resolve(raw)
        const canvas = document.createElement('canvas')
        canvas.width = Math.round(img.width * scale); canvas.height = Math.round(img.height * scale)
        canvas.getContext('2d').drawImage(img, 0, 0, canvas.width, canvas.height)
        resolve(canvas.toDataURL('image/jpeg', 0.85))
      }
      img.src = raw
    }
    reader.readAsDataURL(file)
  })
}

export function computeUsageTotal(messages, activeSession) {
  let prompt = 0, completion = 0, total = 0, seen = false
  for (const m of messages) {
    const u = m.usage; if (!u) continue
    seen = true
    prompt += u.prompt_tokens ?? u.prompt ?? 0
    completion += u.completion_tokens ?? u.completion ?? 0
    total += u.total_tokens ?? u.total ?? 0
  }
  if (seen) return { prompt, completion, total }
  // 消息还没加载时用会话列表聚合的落库累计
  const sess = activeSession
  if (sess?.total_tokens) return { prompt: sess.prompt_tokens || 0,
    completion: sess.completion_tokens || 0, total: sess.total_tokens }
  return null
}

// 用量圈（A16）：上下文占用只用最后一轮 prompt usage；后端 Done usage
// 是全轮累计（add_usage），只能单独展示为累计用量，绝不拿来算占用
// 百分比（旧实现会错误显示接近/超过 100%）。无最后一轮 usage（后端
// 尚未补 last_usage、历史消息只有累计）时按历史 token 估算并标注。
export function computeUsageRing(messages, models, modelId) {
  const model = models.find(m => m.id === modelId)
  const window_ = model?.context_window || 128000
  const lastMsg = [...messages].reverse().find(m => m.lastUsage || m.usage)
  const last = lastMsg?.lastUsage || null
  const cum = lastMsg?.usage || null
  const cumPrompt = cum ? (cum.prompt_tokens ?? cum.prompt ?? 0) : null
  const cumCompletion = cum ? (cum.completion_tokens ?? cum.completion ?? 0) : null
  if (last) {
    const used = last.prompt_tokens ?? last.prompt ?? 0
    return { pct: Math.min(100, Math.round(used / window_ * 100)), used, window: window_,
      estimated: false, lastPrompt: used,
      lastCompletion: last.completion_tokens ?? last.completion ?? 0, cumPrompt, cumCompletion }
  }
  const used = estimateTokensMessages(messages)
  return { pct: Math.min(100, Math.round(used / window_ * 100)), used, window: window_,
    estimated: true, lastPrompt: null, lastCompletion: null, cumPrompt, cumCompletion }
}

/** 过程展示的上下文注入项：@ 连接（含表结构状态）、拖入引用、场景信封、当前连接。 */
export function buildContextItems({ mentionAssets = [], dropRefs = [], pendingContext = null, asset = null, t }) {
  const fmt = (k, params) => (t ? t(k, params) : k)
  return [
    ...mentionAssets.map(e => ({ kind: 'database', source: e.asset.name,
      label: e.asset.name + (e.status === 'ready' ? fmt('（{0} 张表结构）', [e.tables])
        : e.status === 'error' ? fmt('（表结构拉取失败）') : '') })),
    ...dropRefs.map(r => ({ kind: r.kind, label: r.label, source: r.label })),
    ...(pendingContext ? [{ kind: 'context',
      label: [pendingContext.asset_name, pendingContext.selection?.table].filter(Boolean).join(' · ') || fmt('场景上下文'),
      source: pendingContext.selection?.table ? pendingContext.selection.table + ' 表' : '' }] : []),
    ...(!mentionAssets.length && asset
      ? [{ kind: 'database', label: asset.name, source: asset.name }] : []),
  ].filter(i => i.label)
}
