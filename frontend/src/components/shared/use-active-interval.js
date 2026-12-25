// P11 KeepAlive 轮询治理：UI-only 定时器只在「已挂载 + 页签激活 +
// 应用可见 + 业务开关开」时运行。KeepAlive 停用页不走 onUnmounted，
// 旧写法仅卸载清理会让隐藏页继续轮询（Redis TTL/自动刷新、Docker 日志、
// SSH 指标、表数据自动刷新…）；此处 onDeactivated 停、onActivated 恢复，
// 应用切后台（document.hidden）同样暂停。用户显式后台任务（备份/传输/
// 自动化 Worker 等）不走本 composable，不受影响。
import { ref, watch, isRef, onMounted, onUnmounted, onActivated, onDeactivated } from 'vue'

/** 纯判定（单测覆盖）：四条件全真才轮询。 */
export function shouldPoll({ mounted, active, hidden, enabled }) {
  return !!(mounted && active && !hidden && enabled)
}

/**
 * @param fn 轮询回调
 * @param delay 毫秒数或返回毫秒数的函数（每次启动时取值）
 * @param enabled boolean | Ref<boolean> | () => boolean，业务开关（如自动刷新）
 * @param opts.onResume 暂停后恢复时回调（入参暂停毫秒数），供 TTL 补扣/立即刷新
 * @returns {{ running: Ref<boolean>, sync: () => void }}
 */
export function useActiveInterval(fn, delay, enabled = true, opts = {}) {
  let timer = null, mounted = false, active = true, pausedAt = 0
  const running = ref(false)
  const enabledVal = () => isRef(enabled) ? !!enabled.value
    : typeof enabled === 'function' ? !!enabled() : !!enabled
  const delayVal = () => typeof delay === 'function' ? delay() : delay
  function sync() {
    const want = shouldPoll({
      mounted, active,
      hidden: typeof document !== 'undefined' && document.hidden,
      enabled: enabledVal(),
    })
    if (want && !timer) {
      timer = setInterval(fn, delayVal())
      if (pausedAt) { const elapsed = Date.now() - pausedAt; pausedAt = 0; opts.onResume?.(elapsed) }
    } else if (!want && timer) { clearInterval(timer); timer = null; pausedAt = Date.now() }
    running.value = !!timer
  }
  const onVisibility = () => sync()
  onMounted(() => {
    mounted = true
    if (typeof document !== 'undefined') document.addEventListener('visibilitychange', onVisibility)
    sync()
  })
  onActivated(() => { active = true; sync() })
  onDeactivated(() => { active = false; sync() })
  onUnmounted(() => {
    mounted = false
    if (typeof document !== 'undefined') document.removeEventListener('visibilitychange', onVisibility)
    sync()
  })
  if (isRef(enabled)) watch(enabled, sync)
  return { running, sync }
}
