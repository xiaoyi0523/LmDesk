// 文件导航统一层：当前路径、历史（前进/后退栈）、最近路径、
// 目录加载序号（快速切目录/切连接时旧响应晚返回不得覆盖新目录）。
// SSH 文件页（ShellView）迁移使用；加载函数由调用方注入，
// 本层只管导航状态与迟到丢弃，不碰协议细节。
import { ref, computed } from 'vue'
import { useAsyncRequest } from './use-async-request.js'

/**
 * opts: { initialPath, maxRecent }
 * navigate(path, loadFn?)：入后退栈、清前进栈、记最近路径，
 *   loadFn(token) 的迟到结果返回 { stale:true }。
 * goBack/goForward(loadFn?)：栈间移动并加载，栈空返回 null。
 */
export function useFileNavigation(opts = {}) {
  const currentPath = ref(opts.initialPath || '')
  const pathInput = ref(opts.initialPath || '')
  const backStack = ref([])
  const forwardStack = ref([])
  const recentPaths = ref([])
  const loading = ref(false)
  const req = useAsyncRequest()
  const maxRecent = opts.maxRecent ?? 20

  const canBack = computed(() => backStack.value.length > 0)
  const canForward = computed(() => forwardStack.value.length > 0)

  function remember(path) {
    recentPaths.value = [path, ...recentPaths.value.filter((p) => p !== path)]
      .slice(0, maxRecent)
  }

  async function load(path, loadFn) {
    currentPath.value = path
    pathInput.value = path
    remember(path)
    if (!loadFn) return { stale: false, path }
    loading.value = true
    try {
      const r = await req.run((token) => loadFn(path, token))
      return { ...r, path }
    } finally {
      if (!req.pending.value) loading.value = false
    }
  }

  async function navigate(path, loadFn, { push = true } = {}) {
    if (!path) return null
    if (push && currentPath.value && currentPath.value !== path) {
      backStack.value.push(currentPath.value)
      forwardStack.value = []
    }
    return load(path, loadFn)
  }
  async function goBack(loadFn) {
    const prev = backStack.value.pop()
    if (!prev) return null
    if (currentPath.value) forwardStack.value.push(currentPath.value)
    return load(prev, loadFn)
  }
  async function goForward(loadFn) {
    const next = forwardStack.value.pop()
    if (!next) return null
    if (currentPath.value) backStack.value.push(currentPath.value)
    return load(next, loadFn)
  }
  /** 切连接/卸载：失效在途加载，历史栈保留（同连接回来可继续后退）。 */
  function invalidate() { req.invalidate(); loading.value = false }
  function reset(path = '') {
    invalidate()
    backStack.value = []
    forwardStack.value = []
    currentPath.value = path
    pathInput.value = path
  }
  return {
    currentPath, pathInput, backStack, forwardStack, recentPaths,
    loading, canBack, canForward,
    navigate, goBack, goForward, invalidate, reset,
    isCurrent: req.isCurrent,
  }
}
