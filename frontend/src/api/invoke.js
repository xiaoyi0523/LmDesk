// Tauri 命令桥底层：独立成文件，避免 tauri.js（写入口守卫）与
// safety-tasks.js（审计/任务落盘）互相 import 形成循环依赖。
import { t as $t } from '../locales/index.js'
const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

// SSH 主机密钥真校验：后端认证前阻断并返回 HOST_KEY_UNKNOWN/CHANGED
// 结构化错误；这里弹窗让用户核对指纹，确认后写入信任库并自动重试
// （跳板链逐跳确认，最多 10 跳）。取消则原样抛错，不静默放行。
function parseHostKeyError(err) {
  const msg = String(err?.message || err || '')
  const m = msg.match(/HOST_KEY_(UNKNOWN|CHANGED):(\{.*\})/s)
  if (!m) return null
  try {
    return { kind: m[1].toLowerCase(), payload: JSON.parse(m[2]) }
  } catch { return null }
}

async function confirmHostKey({ kind, payload }) {
  const info = payload.info || payload
  const host = `${info.host}:${info.port}`
  if (kind === 'unknown') {
    return window.confirm(
      $t("首次连接 {0}\n主机密钥算法：{1}\n指纹：{2}\n\n", [host, info.algorithm, info.fingerprint]) +
      '请与服务器管理员核对指纹一致后再信任。信任后将写入本机信任库，后续自动严格校验。\n\n信任并继续连接？')
  }
  const expected = payload.expected_fingerprint || payload.existing?.fingerprint || '（未知）'
  const first = window.confirm(
    $t("⚠️ 主机密钥已变更：{0}\n算法：{1}\n旧指纹：{2}\n新指纹：{3}\n\n", [host, info.algorithm, expected, info.fingerprint]) +
    '这可能是服务器重装/密钥轮换，也可能是中间人攻击。连接已被阻断，凭据未发送。\n\n确认已核实变更原因，更新信任记录？')
  if (!first) return false
  return window.confirm($t("再次确认：将 {0} 的信任指纹更新为 {1}？此操作会写入审计日志。", [host, info.fingerprint]))
}

export async function invoke(cmd, args) {
  if (!inTauri) return null
  const { invoke: rawInvoke } = await import('@tauri-apps/api/core')
  for (let attempt = 0; attempt < 12; attempt++) {
    try {
      return await rawInvoke(cmd, args)
    } catch (err) {
      const parsed = parseHostKeyError(err)
      if (!parsed || cmd === 'host_key_trust') throw err
      const info = parsed.payload.info || parsed.payload
      const ok = await confirmHostKey(parsed)
      if (!ok) throw new Error($t("主机密钥未确认，已取消连接 {0}:{1}", [info.host, info.port]), { cause: err })
      await rawInvoke('host_key_trust', { info, note: '' })
      // 信任后重试原命令（下一跳未知时继续弹窗）
    }
  }
  throw new Error('主机密钥确认次数过多（跳板链过长或反复变更）')
}
export const inTauriEnv = () => inTauri
