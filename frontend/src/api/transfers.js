import { reactive } from 'vue'
import { onEvent, transferCancel } from './tauri.js'
import { t as $t } from '../locales/index.js'

// 全局文件传输任务（顶栏下载图标的传输面板数据源）
// 状态对齐原版五页签：running 进行中 / queued 队列中 / paused 已暂停 / failed 失败 / done 已完成
// 每任务生成 transferId 传给后端命令，进度事件按 transfer_id 归属，取消走 transfer_cancel 真中止。
export const transferTasks = reactive([])
export const transferPanelOpen = reactive({ open: false })
let seq = 0
let listening = false
let current = null // 串行队列当前任务（无 transfer_id 的旧事件兜底归属）

async function ensureListener() {
  if (listening) return
  listening = true
  await onEvent('transfer-progress', (p) => {
    const tid = p?.transfer_id ?? p?.transferId ?? null
    const task = tid
      ? transferTasks.find(t => t.transferId === tid)
      : current
    if (!task || task.status !== 'running') return
    const now = Date.now()
    const dt = (now - task._lastAt) / 1000
    if (dt > 0.2) {
      task.speed = Math.max(0, (p.transferred - task._lastBytes) / dt)
      task._lastAt = now
      task._lastBytes = p.transferred
    }
    task.transferred = p.transferred
    if (p.total) task.total = p.total
  })
}

function bytesOf(result) {
  if (typeof result === 'number') return result
  if (result && typeof result === 'object') return result.bytes ?? result.total ?? 0
  return 0
}

// run: (transferId, task) => Promise<bytes|{bytes,files?,dirs?}>，真上传/下载命令
export async function startTransfer({ name, assetName, direction, run, onTask }) {
  await ensureListener()
  const transferId = `lm-${Date.now().toString(36)}-${++seq}-${Math.random().toString(36).slice(2, 8)}`
  const task = reactive({
    id: seq, transferId, name, assetName: assetName || '', direction, // 'upload' | 'download'
    status: 'queued', transferred: 0, total: 0, speed: 0, error: '',
    startedAt: 0, finishedAt: 0, _lastAt: 0, _lastBytes: 0, _cancelRequested: false,
  })
  transferTasks.unshift(task)
  onTask?.(task)
  // 串行：等当前任务结束
  while (current && current.status === 'running') await new Promise(r => setTimeout(r, 200))
  if (task._cancelRequested || task.status === 'paused') { task.status = 'paused'; return task }
  task.status = 'running'
  task.startedAt = Date.now()
  task._lastAt = Date.now()
  current = task
  try {
    const result = await run(transferId, task)
    if (task._cancelRequested) {
      task.status = 'paused'; task.error = $t('已取消')
    } else {
      const bytes = bytesOf(result)
      if (bytes) { task.total = Math.max(task.total, bytes); task.transferred = bytes }
      task.result = result
      task.status = 'done'
    }
  } catch (e) {
    const msg = String(e?.message || e)
    if (task._cancelRequested || /已取消|cancel/i.test(msg)) {
      task.status = 'paused'; task.error = $t('已取消')
    } else {
      task.status = 'failed'; task.error = msg
    }
  } finally {
    task.finishedAt = Date.now()
    task.speed = 0
    if (current === task) current = null
  }
  return task
}

// 真取消：队列中直接阻止执行；进行中调后端 transfer_cancel 中止
// （后端在下一块边界停并清理半成品，原命令以「传输已取消」报错，
// startTransfer 据此落到已暂停页签）。浏览器预览无后端时置标志位，
// 模拟 run 轮询 task._cancelRequested 自行中止。
export async function cancelTransfer(task) {
  if (!task || !['queued', 'running'].includes(task.status)) return false
  task._cancelRequested = true
  if (task.status === 'queued') { task.status = 'paused'; task.error = $t('已取消'); return true }
  let hit = false
  try { hit = !!(await transferCancel(task.transferId)) } catch { /* 后端已结束/不可用 */ }
  // 立即给用户反馈；run 的最终结果在 startTransfer 里仍按取消落位
  task.status = 'paused'; task.error = $t('已取消'); task.speed = 0
  return hit
}
export function clearFinishedTransfers() {
  for (let i = transferTasks.length - 1; i >= 0; i--) {
    if (['done', 'failed', 'paused'].includes(transferTasks[i].status)) transferTasks.splice(i, 1)
  }
}
export function fmtSize(n) {
  if (!n) return '0 B'
  const u = ['B', 'KB', 'MB', 'GB']; let i = 0
  while (n >= 1024 && i < 3) { n /= 1024; i++ }
  return n.toFixed(i ? 1 : 0) + ' ' + u[i]
}
if (typeof window !== 'undefined') window.__transfers = { transferTasks, startTransfer, cancelTransfer }
