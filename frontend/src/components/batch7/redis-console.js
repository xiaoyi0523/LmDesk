// RedisView 控制台命令执行（真模式走驱动 execute，模拟模式本地应答；原 RedisView.vue 内联拆出）。
import { nextTick } from 'vue'
import { friendlyError } from '../../utils/errors.js'
import { fmtCell } from '../../api/real.js'

export function useRedisConsole({ cmd, cmdHistory, consoleLines, real, selectDb, execLines, loadKeys, values, keys, consoleBody }) {
  let histIdx = -1
  async function runCmd() {
    const raw = cmd.value.trim(); if (!raw) return
    cmdHistory.value.unshift(raw); histIdx = -1
    consoleLines.value.push({ kind: 'cmd', text: '> ' + raw })
    if (real.value) {
      cmd.value = ''
      const sel = raw.match(/^SELECT\s+(\d+)$/i)
      if (sel) { selectDb(Math.min(15, Number(sel[1]))); consoleLines.value.push({ kind: 'res', text: 'OK' }) }
      else {
        try {
          const rows = await execLines([raw])
          const flat = (rows[0] || []).map(fmtCell)
          consoleLines.value.push({ kind: 'res', text: flat.length ? flat.join('\n') : '(nil)' })
          if (/^(SET|DEL|HSET|HDEL|SADD|SREM|ZADD|ZREM|LPUSH|RPUSH|EXPIRE|PERSIST|RENAME|FLUSHDB|FLUSHALL)\b/i.test(raw)) loadKeys(true)
        } catch (e) { consoleLines.value.push({ kind: 'err', text: '(error) ' + friendlyError(e) }) }
      }
      nextTick(() => { if (consoleBody.value) consoleBody.value.scrollTop = consoleBody.value.scrollHeight })
      return
    }
    const [op, arg] = raw.split(/\s+/)
    const up = op.toUpperCase()
    let out
    if (up === 'PING') out = 'PONG'
    else if (up === 'GET') out = values[arg] ?? '(nil)'
    else if (up === 'TTL') { const k = keys.value.find(x => x.key === arg); out = '(integer) ' + (k ? k.ttl : -2) }
    else if (up === 'TYPE') { const k = keys.value.find(x => x.key === arg); out = k ? k.type : 'none' }
    else if (up === 'DBSIZE') out = '(integer) ' + keys.value.length
    else if (up === 'SELECT') { selectDb(Math.min(15, Math.max(0, Number(arg) || 0))); out = 'OK' }
    else if (up === 'INFO') out = 'redis_version:7.2.4\nused_memory_human:128.4M\nconnected_clients:23'
    else out = '(error) ERR unknown command \'' + op + '\''
    consoleLines.value.push({ kind: out.startsWith('(error)') ? 'err' : 'res', text: out })
    cmd.value = ''
    nextTick(() => { if (consoleBody.value) consoleBody.value.scrollTop = consoleBody.value.scrollHeight })
  }
  function historyUp() { if (cmdHistory.value.length) { histIdx = Math.min(histIdx + 1, cmdHistory.value.length - 1); cmd.value = cmdHistory.value[histIdx] } }
  return { runCmd, historyUp }
}
