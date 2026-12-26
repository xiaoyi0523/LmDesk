// 快捷命令的校验与本地存储读写（纯函数，storage 可注入便于单测）。
// 存储损坏（JSON 解析失败/形态不对）时不抛异常：原始数据备份到
// 独立 key 保留，主 key 重置为空列表，界面照常初始化。
export const QUICK_CMDS_KEY = 'lmdesk-quick-commands'
export const QUICK_CMDS_BACKUP_KEY = 'lmdesk-quick-commands.corrupt-backup'

/** 保存前统一校验（按钮与 Enter 共用）：名称、命令都不能为空。
 *  返回 { ok, name, command } 或 { ok:false, reason:'empty-name'|'empty-command' } */
export function validateQuickCmd(form) {
  const name = String(form?.name || '').trim()
  const command = String(form?.command || '').trim()
  if (!name) return { ok: false, reason: 'empty-name', name, command }
  if (!command) return { ok: false, reason: 'empty-command', name, command }
  return { ok: true, name, command }
}

function sanitize(list) {
  if (!Array.isArray(list)) return null
  return list
    .filter(q => q && typeof q === 'object'
      && typeof q.name === 'string' && typeof q.command === 'string')
    .map(q => ({ id: String(q.id || ''), name: q.name, command: q.command }))
}

/** 读取快捷命令列表。损坏数据先备份再重置，绝不抛异常。 */
export function loadQuickCmds(storage) {
  let raw = null
  try { raw = storage?.getItem(QUICK_CMDS_KEY) } catch { return [] }
  if (raw == null || raw === '') return []
  let clean = null
  try { clean = sanitize(JSON.parse(raw)) } catch { clean = null }
  if (clean) return clean
  // 损坏：备份原始串（已有备份不覆盖，另存带时间戳的 key），主 key 重置
  try {
    const existing = storage.getItem(QUICK_CMDS_BACKUP_KEY)
    const backupKey = existing == null
      ? QUICK_CMDS_BACKUP_KEY
      : `${QUICK_CMDS_BACKUP_KEY}-${Date.now()}`
    storage.setItem(backupKey, raw)
    storage.setItem(QUICK_CMDS_KEY, '[]')
  } catch { /* 存储不可用时静默，仍返回空列表初始化 */ }
  return []
}

export function saveQuickCmds(storage, list) {
  try { storage?.setItem(QUICK_CMDS_KEY, JSON.stringify(list || [])) }
  catch { /* 存储满/不可用不阻断界面 */ }
}
