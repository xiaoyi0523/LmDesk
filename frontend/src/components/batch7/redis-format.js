// RedisView 纯格式化工具：类型配色、命令参数引号转义、字节/TTL/到期时间文本
// （由 RedisView.vue 内联拆出；ttlText 调用时取当前语言，与原内联一致）。
import { t as $t } from '../../locales/index.js'

export const typeChip = { string:['#E3EEFC','#3671E8'], hash:['#F0E6FA','#8E44AD'], list:['#FBE7E7','#D64545'], set:['#E2F4E9','#2E9E5B'], zset:['#FBF0DC','#C47B12'], stream:['#E3EEFC','#3671E8'], dir:['#FBF0DC','#C47B12'], none:['#EEE','#999'] }

// dbExecute 走 Redis 驱动 execute：逐行解析命令（支持引号），故参数需引号转义
/** B14: 保留换行/回车为转义，避免改写未修改字段 */
export const q = (s) => '"' + String(s).replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/\r/g, '\\r').replace(/\n/g, '\\n') + '"'

export const fmtBytes = (n) => n == null || isNaN(n) ? '-' : n < 1024 ? n + ' B' : n < 1048576 ? (n / 1024).toFixed(1) + ' KB' : (n / 1048576).toFixed(1) + ' MB'

export function ttlText(ttl) {
  if (ttl == null) return $t('未知')
  if (ttl === -2) return $t('不存在')
  if (ttl === -1) return $t('永久')
  if (ttl === 0) return $t('已过期')
  if (ttl < 60) return ttl + $t(' 秒')
  if (ttl < 3600) return Math.floor(ttl / 60) + $t(' 分 ') + (ttl % 60) + $t(' 秒')
  if (ttl < 86400) return Math.floor(ttl / 3600) + $t(' 时 ') + Math.floor((ttl % 3600) / 60) + $t(' 分')
  return Math.floor(ttl / 86400) + $t(' 天 ') + Math.floor((ttl % 86400) / 3600) + $t(' 时')
}

export function expireAt(k) {
  if (k.ttl == null || k.ttl < 0) return '-'
  const d = new Date(Date.now() + k.ttl * 1000)
  const p2 = (n) => String(n).padStart(2, '0')
  return d.getFullYear() + '-' + p2(d.getMonth() + 1) + '-' + p2(d.getDate()) + ' ' + p2(d.getHours()) + ':' + p2(d.getMinutes())
}
