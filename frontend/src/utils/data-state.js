// 异常与空数据七种状态统一口径（第 4 批）：首次加载/正常/暂无数据/
// 无搜索结果/连接失败/权限不足/数据已过期。读取失败绝不装成未配置
// 或暂无数据；过期数据保留展示并明示。DataState.vue 按此渲染。
import { t as $t } from '../locales/index.js'

export const DATA_STATES = {
  loading: { icon: 'mdi-loading', spin: true, title: '正在加载…' },
  ready: { icon: 'mdi-check-circle-outline', title: '' },
  empty: { icon: 'mdi-inbox-outline', title: '暂无数据' },
  'no-result': { icon: 'mdi-magnify-close', title: '没有符合条件的结果' },
  'conn-failed': { icon: 'mdi-lan-disconnect', title: '连接失败',
    tone: 'danger', retry: true },
  forbidden: { icon: 'mdi-lock-outline', title: '权限不足', tone: 'warning' },
  stale: { icon: 'mdi-clock-alert-outline', title: '数据已过期',
    tone: 'warning', retry: true },
}

const FORBIDDEN_RE = /permission|forbidden|denied|unauthorized|权限|无权|拒绝访问/i
const CONN_RE = /connect|timeout|timed out|unreachable|refused|连接|超时|不可达/i

/**
 * 状态判定（纯函数）：输入各视图已有信号，输出七种之一。
 * error 优先于空数据（失败不像未配置）；有旧数据+刷新失败=过期。
 */
export function classifyDataState({ loading = false, loaded = false,
  count = 0, query = '', error = '', stale = false } = {}) {
  const err = String(error?.message || error || '')
  if (err && count > 0) return 'stale'
  if (err) return FORBIDDEN_RE.test(err) ? 'forbidden' : 'conn-failed'
  if (stale && count > 0) return 'stale'
  if (loading && !loaded) return 'loading'
  if (count > 0) return 'ready'
  if (loading) return 'loading'
  if (String(query || '').trim()) return 'no-result'
  return 'empty'
}

export const dataStateMeta = (state) => {
  const m = DATA_STATES[state] || DATA_STATES.empty
  return { ...m, title: m.title ? $t(m.title) : '' }
}
export { CONN_RE }
