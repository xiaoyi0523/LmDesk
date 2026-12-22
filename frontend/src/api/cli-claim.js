// CLI claim 只读镜像状态（审计四-9）：被 CLI 认领的连接在界面只读，
// 横幅提示并可释放；CLI send 的文本经事件写入对应终端。
import { reactive } from 'vue'
import { invoke, inTauriEnv } from './tauri.js'

// assetId(String) -> { name, pid }
export const cliClaims = reactive({})

export function markClaimed(asset, pid) {
  if (!asset) return
  cliClaims[String(asset.id)] = { name: asset.name, pid: pid || 0 }
}
export function markReleasedByName(name) {
  for (const [id, c] of Object.entries(cliClaims))
    if (c.name === name) delete cliClaims[id]
}
export function claimOf(assetId) {
  return assetId == null ? null : cliClaims[String(assetId)] || null
}
export async function releaseClaim(assetId) {
  const c = claimOf(assetId)
  if (!c) return false
  if (inTauriEnv()) await invoke('cli_claim_release', { name: c.name })
  delete cliClaims[String(assetId)]
  return true
}
