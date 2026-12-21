// Tauri 命令桥底层：独立成文件，避免 tauri.js（写入口守卫）与
// safety-tasks.js（审计/任务落盘）互相 import 形成循环依赖。
const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

export async function invoke(cmd, args) {
  if (!inTauri) return null
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke(cmd, args)
}
export const inTauriEnv = () => inTauri
