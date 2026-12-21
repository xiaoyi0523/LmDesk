// node:test 共用浏览器全局 stub：localStorage / dispatchEvent。
// 在 import 被测模块前调用（部分模块 import 期读 localStorage）。
export function installBrowserStubs() {
  const store = new Map()
  globalThis.localStorage = {
    getItem: (k) => (store.has(k) ? store.get(k) : null),
    setItem: (k, v) => store.set(String(k), String(v)),
    removeItem: (k) => store.delete(k),
    clear: () => store.clear(),
  }
  const events = []
  globalThis.dispatchEvent = (e) => { events.push(e); return true }
  return { store, events }
}
