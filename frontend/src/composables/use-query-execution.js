// 查询执行统一层：执行、取消、超时、请求顺序（新查询使旧响应失效）。
// MySQL 与通用数据库查询页共用；结果绑定原始语句/连接/库/时间到
// resultMeta，供结果头展示与核对。后端无取消命令时 cancel 只失效
// 前端响应（迟到丢弃），不谎称已停掉服务端执行。
import { ref } from 'vue'
import { useAsyncRequest, isTimeoutError } from './use-async-request.js'
import { publishTabStatus, publishExecContext } from '../utils/tab-status.js'

export { isTimeoutError }

/**
 * opts: { assetName(), dbLabel(), timeoutMs }
 * beginQuery(sqlText) 兼容旧 query-run.js 形态 { seq, stale, meta, signal }；
 * execute(sqlText, fn) 一步执行：fn(token) 返回结果，迟到返回 { stale:true }。
 */
export function useQueryExecution(opts = {}) {
  const req = useAsyncRequest({ timeoutMs: opts.timeoutMs ?? 0 })
  const queryRunning = ref(false)
  const resultMeta = ref(null)
  const lastError = ref(null)

  const assetId = () => opts.assetId?.()
  function beginQuery(sqlText) {
    const token = req.begin()
    queryRunning.value = true
    publishTabStatus(assetId(), { running: true, startedAt: Date.now() })
    publishExecContext(assetId(), { database: opts.dbLabel?.() || '',
      connected: true })
    lastError.value = null
    return {
      seq: token.seq,
      signal: token.signal,
      stale: token.stale,
      meta: {
        seq: token.seq,
        sql: sqlText,
        asset: opts.assetName?.() || '',
        db: opts.dbLabel?.() || '',
        at: new Date().toLocaleTimeString('zh-CN', { hour12: false }),
      },
    }
  }
  /** 当前 token 收尾时关 running；迟到 token 不动新查询的状态。 */
  function finish(token) {
    if (token && !token.stale()) {
      queryRunning.value = false
      publishTabStatus(assetId(), { running: false })
    }
  }
  function cancelQuery() {
    req.invalidate()
    queryRunning.value = false
    publishTabStatus(assetId(), { running: false })
  }
  async function execute(sqlText, fn, runOpts = {}) {
    queryRunning.value = true
    lastError.value = null
    const t0 = Date.now()
    let started = null
    try {
      const r = await req.run((token) => {
        started = {
          seq: token.seq, signal: token.signal, stale: token.stale,
          meta: {
            seq: token.seq, sql: sqlText,
            asset: opts.assetName?.() || '', db: opts.dbLabel?.() || '',
            at: new Date().toLocaleTimeString('zh-CN', { hour12: false }),
          },
        }
        return fn(started)
      }, runOpts)
      if (r.stale) return { stale: true, meta: started?.meta }
      resultMeta.value = started.meta
      return { stale: false, value: r.value, meta: started.meta, ms: Date.now() - t0 }
    } catch (e) {
      if (started && !started.stale()) {
        lastError.value = e
        resultMeta.value = started.meta
      }
      throw e
    } finally {
      if (started) finish(started)
      else queryRunning.value = false
    }
  }
  return {
    queryRunning, resultMeta, lastError,
    beginQuery, finish, cancelQuery, execute,
    get seq() { return req.seq },
  }
}
