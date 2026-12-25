// CLI claim 只读镜像状态：被 CLI 认领的连接在界面只读，横幅提示并可
// 强制释放。所有增删一律按不可变 asset_id 精确匹配（审计 C02），
// 同名连接互不影响，绝不按名称清认领。
import { reactive } from 'vue'
import { invoke, inTauriEnv } from './tauri.js'

// assetId(String) -> { name, holder_label, lease_id, pid }
// pid 字段保留给横幅展示持有者标签（holder_label），无标签时为 '-'
export const cliClaims = reactive({})

export function markClaimed(asset, holderLabel, leaseId) {
  if (!asset || asset.id == null) return
  const label = holderLabel == null || holderLabel === '' ? '-' : String(holderLabel)
  cliClaims[String(asset.id)] = {
    name: asset.name || '',
    holder_label: label,
    lease_id: leaseId || null,
    pid: label,
  }
}

export function markReleasedById(assetId) {
  if (assetId == null) return
  delete cliClaims[String(assetId)]
}

/** 窗口重建后用后端 cli_claims() 全量恢复认领状态（审计 C14）。
 *  条目字段兼容 asset_id/id、holder_label、lease_id、name。 */
export function syncClaims(list) {
  for (const id of Object.keys(cliClaims)) delete cliClaims[id]
  for (const item of Array.isArray(list) ? list : []) {
    const id = item?.asset_id ?? item?.id
    if (id == null || id === '') continue
    const label = item.holder_label == null || item.holder_label === ''
      ? '-' : String(item.holder_label)
    cliClaims[String(id)] = {
      name: item.name || '',
      holder_label: label,
      lease_id: item.lease_id || null,
      pid: label,
    }
  }
}

export function claimOf(assetId) {
  return assetId == null ? null : cliClaims[String(assetId)] || null
}

/** 界面强制释放：调后端 cli_force_release(asset_id)，成功才清本地。 */
export async function releaseClaim(assetId) {
  const c = claimOf(assetId)
  if (!c) return false
  if (inTauriEnv()) await invoke('cli_force_release', { assetId: String(assetId) })
  delete cliClaims[String(assetId)]
  return true
}
