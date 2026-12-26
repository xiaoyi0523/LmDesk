// 异步请求统一层：防抖、取消（AbortController + 序号双保险）、
// 迟到响应丢弃、超时。替代各视图手写的 seq/loadSeq/refreshSeq 序号逻辑，
// 语义等价或更好：begin() 使旧 token 失效并 abort 旧控制器；
// run() 迟到时返回 { stale:true } 不抛错，当前请求的错误照常抛出；
// 超时 abort 并抛 code='TIMEOUT' 的错误，调用方按普通失败处理。
import { ref, getCurrentScope, onScopeDispose } from 'vue'
import { t as $t } from '../locales/index.js'

export class AsyncTimeoutError extends Error {
  constructor(ms) {
    super($t('请求超时（{0} ms）', [ms]))
    this.name = 'AsyncTimeoutError'
    this.code = 'TIMEOUT'
  }
}
export const isTimeoutError = (e) => e?.code === 'TIMEOUT'

/**
 * opts: { debounceMs, timeoutMs }（run 时可逐次覆盖）。
 * 返回 { pending, seq, begin, isCurrent, invalidate, cancel, run, debounced }
 * token: { seq, signal, stale() }，与旧手写序号的 stale 检查同形。
 */
export function useAsyncRequest(opts = {}) {
  const pending = ref(false)
  let seq = 0
  let controller = null
  let debounceTimer = null
  let debounceReject = null

  function begin() {
    const mySeq = ++seq
    controller?.abort()
    controller = typeof AbortController !== 'undefined'
      ? new AbortController() : null
    pending.value = true
    return {
      seq: mySeq,
      signal: controller?.signal,
      stale: () => mySeq !== seq,
    }
  }
  const isCurrent = (token) =>
    !!token && (typeof token === 'number' ? token === seq : token.seq === seq)
  /** 失效在途请求（卸载/切连接）：序号递增 + abort，迟到响应被丢弃。 */
  function invalidate() {
    seq++
    controller?.abort()
    controller = null
    pending.value = false
    if (debounceTimer) { clearTimeout(debounceTimer); debounceTimer = null }
    debounceReject?.(Object.assign(new Error($t('已取消')), { code: 'CANCELLED' }))
    debounceReject = null
  }
  const cancel = invalidate

  /**
   * 执行 fn(token)。结果 { stale:false, value, token } 或 { stale:true, token }；
   * 当前请求的错误抛出，迟到请求的错误吞掉转 stale（不盖新状态）。
   */
  async function run(fn, runOpts = {}) {
    const token = begin()
    const timeoutMs = runOpts.timeoutMs ?? opts.timeoutMs ?? 0
    let timer = null
    try {
      const task = Promise.resolve().then(() => fn(token))
      const value = timeoutMs > 0
        ? await Promise.race([
            task,
            new Promise((_, reject) => {
              timer = setTimeout(() => {
                if (isCurrent(token)) controller?.abort()
                reject(new AsyncTimeoutError(timeoutMs))
              }, timeoutMs)
            }),
          ])
        : await task
      if (token.stale()) return { stale: true, token }
      return { stale: false, value, token }
    } catch (e) {
      if (token.stale() && !isTimeoutError(e)) return { stale: true, token }
      throw e
    } finally {
      if (timer) clearTimeout(timer)
      if (isCurrent(token)) pending.value = false
    }
  }

  /**
   * 防抖执行：窗口内多次调用只跑最后一次 fn；被合并掉的调用
   * resolve { stale:true, debounced:true }，不悬挂不抛错。
   */
  function debounced(fn, runOpts = {}) {
    const wait = runOpts.debounceMs ?? opts.debounceMs ?? 300
    if (debounceTimer) clearTimeout(debounceTimer)
    debounceReject?.(null) // 标记上一等待者被合并
    return new Promise((resolve, reject) => {
      let settled = false
      debounceReject = (cancelErr) => {
        if (settled) return
        settled = true
        if (cancelErr) reject(cancelErr)
        else resolve({ stale: true, debounced: true })
      }
      debounceTimer = setTimeout(() => {
        debounceTimer = null
        debounceReject = null
        run(fn, runOpts).then(
          (r) => { if (!settled) { settled = true; resolve(r) } },
          (e) => { if (!settled) { settled = true; reject(e) } },
        )
      }, wait)
    })
  }

  if (getCurrentScope()) onScopeDispose(invalidate)
  return {
    pending, begin, isCurrent, invalidate, cancel, run, debounced,
    get seq() { return seq },
  }
}

/** 非组件上下文（纯逻辑模块）用的别名，行为一致。 */
export const createAsyncRequest = useAsyncRequest
