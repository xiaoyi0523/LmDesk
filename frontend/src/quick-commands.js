// 快捷命令的校验与本地存储读写（走统一存储层 utils/storage.js）。
// 存储损坏（JSON 解析失败/形态不对）时不抛异常：原始数据备份到
// 独立 key 保留，主 key 重置为空列表，界面照常初始化。
import { createStorage, storage } from './utils/storage.js'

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
  if (!Array.isArray(list)) return []
  return list
    .filter(q => q && typeof q === 'object'
      && typeof q.name === 'string' && typeof q.command === 'string')
    .map(q => ({ id: String(q.id || ''), name: q.name, command: q.command }))
}

const storeOf = (backend) =>
  backend ? createStorage({ backend }) : storage

/** 读取快捷命令列表。损坏数据先备份再重置，绝不抛异常。 */
export function loadQuickCmds(backend) {
  return sanitize(storeOf(backend).read(QUICK_CMDS_KEY, [],
    { validate: Array.isArray }))
}

export function saveQuickCmds(backend, list) {
  // 写入失败由存储层回调 toast 提示，不阻断界面
  return storeOf(backend).write(QUICK_CMDS_KEY, sanitize(list),
    { validate: Array.isArray })
}
