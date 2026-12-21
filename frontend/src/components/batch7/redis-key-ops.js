// RedisView 键值读取/保存、导出导入、重命名（原 RedisView.vue 内联拆出，逻辑逐字保留）。
import { friendlyError } from '../../utils/errors.js'
import { fmtCell } from '../../api/real.js'
import { redisTtl, redisStreamRange, redisExport, redisImport, redisSetJson } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'

export function useRedisKeyOps({ real, rawAsset, q, execLines, hashRows, members, zsetRows, blobFormat, loadBlob, blobErr, stringValue, notice, loadInspect, streamLoading, streamErr, streamEntries, streamCount, fail, exporting, importing, importFileRef, sim, scanPattern, db, loadKeys, loadDbs, current, renameTo, values, errMsg, saveBlob, inspect, jsonText, addStreamEntry, lastQueryTruncated, keyLoadEpoch }) {
  let origFields = [], origMembers = []
  let loadEpoch = 0
  let membersTruncated = false
  let savedTtl = -1
  async function selectKeyReal(k) {
    errMsg.value = ''
    const epoch = ++loadEpoch
    if (keyLoadEpoch) keyLoadEpoch.value = epoch
    membersTruncated = false
    try {
      const ttl = await redisTtl(rawAsset(), k.key); k.ttl = ttl; savedTtl = ttl
      if (k.type === 'hash') {
        const rows = await execLines(['HGETALL ' + q(k.key)])
        if (epoch !== loadEpoch) return
        const flat = (rows[0] || []).map(fmtCell)
        hashRows.value = []; for (let i = 0; i + 1 < flat.length; i += 2) hashRows.value.push({ field: flat[i], value: flat[i + 1] })
        origFields = hashRows.value.map(r => r.field)
        membersTruncated = !!(lastQueryTruncated?.value)
      } else if (k.type === 'list' || k.type === 'set') {
        const rows = await execLines([(k.type === 'list' ? 'LRANGE ' + q(k.key) + ' 0 -1' : 'SMEMBERS ' + q(k.key))])
        if (epoch !== loadEpoch) return
        members.value = (rows[0] || []).map(fmtCell); origMembers = [...members.value]
        membersTruncated = !!(lastQueryTruncated?.value)
        if (membersTruncated) notice.value = $t('列表已截断，禁止整键回写；请缩小扫描上限或分批编辑')
      } else if (k.type === 'zset') {
        const rows = await execLines(['ZRANGE ' + q(k.key) + ' 0 -1 WITHSCORES'])
        if (epoch !== loadEpoch) return
        const flat = rows[0] || []; zsetRows.value = []
        for (let i = 0; i + 1 < flat.length; i += 2) zsetRows.value.push({ member: fmtCell(flat[i]), score: Number(flat[i + 1]) })
        origMembers = zsetRows.value.map(r => r.member)
        membersTruncated = !!(lastQueryTruncated?.value)
      } else if (k.type === 'stream') {
        await loadStream(k)
      } else if (k.type === 'string' || k.type === 'none') {
        blobFormat.value = 'auto'
        await loadBlob()
        if (epoch !== loadEpoch) return
        if (blobErr.value) { stringValue.value = ''; notice.value = $t('键不存在或值为空') }
      } else {
        stringValue.value = ''
        await loadInspect(k)
      }
    } catch (e) { if (epoch === loadEpoch) fail(e) }
  }
  async function loadStream(k) {
    if (!real.value || !k) return
    streamLoading.value = true; streamErr.value = ''
    try {
      const rows = await redisStreamRange(rawAsset(), k.key, Math.max(1, Math.min(1000, streamCount.value || 50)))
      streamEntries.value = (rows || []).map(e => Array.isArray(e)
        ? { id: fmtCell(e[0]), fields: (e[1] || []).map(fv => [fmtCell(fv[0]), fmtCell(fv[1])]) }
        : { id: fmtCell(e.id), fields: Object.entries(e.fields || e.values || {}).map(([f, v]) => [f, fmtCell(v)]) })
    } catch (e) { streamEntries.value = []; streamErr.value = $t('读取 Stream 失败：') + friendlyError(e) }
    finally { streamLoading.value = false }
  }
  // 导出：真模式 redisExport 下载 JSON；导入：选文件读文本 redisImport 后刷新
  async function exportData() {
    if (!real.value) { sim($t('导出数据')); return }
    if (exporting.value) return
    exporting.value = true; errMsg.value = ''
    try {
      const pattern = scanPattern()
      const json = await redisExport(rawAsset(), pattern)
      const text = typeof json === 'string' ? json : JSON.stringify(json, null, 2)
      const blob = new Blob([text], { type: 'application/json;charset=utf-8' })
      const a = document.createElement('a')
      a.href = URL.createObjectURL(blob); a.download = 'redis-export-db' + db.value + '.json'; a.click()
      URL.revokeObjectURL(a.href)
      notice.value = $t('已导出 DB') + db.value + $t('（模式 ') + pattern + '）'
    } catch (e) { fail(e) } finally { exporting.value = false }
  }
  function importData() {
    if (!real.value) { sim($t('导入数据')); return }
    importFileRef.value?.click()
  }
  async function onImportFile(e) {
    const f = e.target.files?.[0]; e.target.value = ''
    if (!f || importing.value) return
    importing.value = true; errMsg.value = ''
    try {
      const text = await f.text()
      const n = await redisImport(rawAsset(), text)
      notice.value = $t('导入完成，共 ') + n + $t(' 条')
      await loadKeys(true); loadDbs()
    } catch (err) { fail(err) } finally { importing.value = false }
  }
  function selectKey(k) {
    current.value = k; renameTo.value = k.key; notice.value = ''
    if (real.value) { selectKeyReal(k); return }
    if (k.type === 'string') { stringValue.value = values[k.key] ?? ('value-of-' + k.key); blobFormat.value = 'auto'; loadBlob() }
    else if (k.type === 'hash') hashRows.value = k.key.startsWith('cart')
      ? [{ field: '8642', value: '2' }, { field: '1024', value: '1' }, { field: 'total', value: '¥259.00' }]
      : [{ field: 'name', value: $t('张三') }, { field: 'level', value: 'VIP3' }, { field: 'points', value: '12840' }, { field: 'city', value: $t('武汉') }]
    else if (k.type === 'list') members.value = ['order:10001', 'order:10002', 'order:10003', 'order:10004']
    else if (k.type === 'set') members.value = [$t('数码'), $t('服饰'), $t('食品'), $t('家居'), $t('运动')]
    else if (k.type === 'stream') streamEntries.value = [
      { id: '1734681600000-0', fields: [['event', 'order.created'], ['orderId', '10001']] },
      { id: '1734681660000-0', fields: [['event', 'order.paid'], ['orderId', '10001'], ['amount', '259.00']] },
    ]
    else zsetRows.value = [{ member: 'user:5001', score: 9821 }, { member: 'user:5002', score: 9102 }, { member: 'user:5018', score: 8766 }, { member: 'user:5033', score: 8201 }]
  }
  async function doRename() {
    if (!current.value || !renameTo.value.trim() || renameTo.value === current.value.key) return
    const target = renameTo.value.trim()
    if (real.value) {
      errMsg.value = ''
      try {
        // B14: 默认 RENAMENX，目标已存在须显式确认后才覆盖
        const nx = await execLines(['RENAMENX ' + q(current.value.key) + ' ' + q(target)])
        const ok = Number((nx[0] || [])[0]) === 1
        if (!ok) {
          if (!confirm($t('目标键「{0}」已存在，确定覆盖？', [target]))) {
            notice.value = $t('已取消重命名'); return
          }
          await execLines(['RENAME ' + q(current.value.key) + ' ' + q(target)])
        }
        current.value.key = target; notice.value = $t('重命名成功')
      } catch (e) { fail(e) }
      return
    }
    if (values[target] !== undefined && !confirm($t('目标键「{0}」已存在，确定覆盖？', [target]))) {
      notice.value = $t('已取消重命名'); return
    }
    values[target] = values[current.value.key]; delete values[current.value.key]
    current.value.key = target; notice.value = $t('重命名成功')
  }
  async function saveValue() {
    if (!current.value) return
    if (current.value.type === 'stream') { await addStreamEntry(); return }
    if (!real.value) {
      if (current.value.type === 'string') { await saveBlob(); return }
      notice.value = $t('设置成功'); return
    }
    errMsg.value = ''; const k = current.value
    // A07: 截断后的 list/set/zset/hash 禁止整键回写，避免丢掉尾部与 TTL
    if (membersTruncated && ['list', 'set', 'zset', 'hash'].includes(k.type)) {
      errMsg.value = $t('结果已截断，禁止整键覆盖保存（会丢失未加载成员与过期时间）')
      return
    }
    const prevTtl = savedTtl
    try {
      if (k.type === 'string' || k.type === 'none') {
        if (!await saveBlob()) return
        k.type = 'string'
      } else if (k.type === 'hash') {
        const rows = hashRows.value.filter(r => r.field !== '')
        const removed = origFields.filter(f => !rows.some(r => r.field === f))
        const lines = []
        if (rows.length) lines.push('HSET ' + q(k.key) + ' ' + rows.map(r => q(r.field) + ' ' + q(r.value)).join(' '))
        if (removed.length) lines.push('HDEL ' + q(k.key) + ' ' + removed.map(q).join(' '))
        if (!lines.length) lines.push('DEL ' + q(k.key))
        await execLines(lines); origFields = rows.map(r => r.field)
      } else if (k.type === 'list') {
        const lines = ['DEL ' + q(k.key)]
        if (members.value.length) lines.push('RPUSH ' + q(k.key) + ' ' + members.value.map(q).join(' '))
        await execLines(lines); origMembers = [...members.value]
      } else if (k.type === 'set') {
        const removed = origMembers.filter(m => !members.value.includes(m))
        const lines = []
        if (members.value.length) lines.push('SADD ' + q(k.key) + ' ' + members.value.map(q).join(' '))
        if (removed.length) lines.push('SREM ' + q(k.key) + ' ' + removed.map(q).join(' '))
        if (!lines.length) lines.push('DEL ' + q(k.key))
        await execLines(lines); origMembers = [...members.value]
      } else if (k.type === 'zset') {
        const removed = origMembers.filter(m => !zsetRows.value.some(r => r.member === m))
        const lines = []
        if (zsetRows.value.length) lines.push('ZADD ' + q(k.key) + ' ' + zsetRows.value.map(r => Number(r.score) + ' ' + q(r.member)).join(' '))
        if (removed.length) lines.push('ZREM ' + q(k.key) + ' ' + removed.map(q).join(' '))
        if (!lines.length) lines.push('DEL ' + q(k.key))
        await execLines(lines); origMembers = zsetRows.value.map(r => r.member)
      } else if (inspect.value?.editable) {
        await redisSetJson(rawAsset(), k.key, jsonText.value)
        await loadInspect(k)
      } else { notice.value = inspect.value?.edit_hint || ($t('模块类型 ') + k.type + $t(' 无通用编辑方式')); return }
      // A07: DEL+重建会丢掉 TTL，按保存前的到期点恢复
      if (prevTtl > 0 && ['list', 'set', 'zset', 'hash'].includes(k.type)) {
        await execLines(['EXPIRE ' + q(k.key) + ' ' + Math.floor(prevTtl)])
      }
      k.ttl = await redisTtl(rawAsset(), k.key); savedTtl = k.ttl
      notice.value = $t('设置成功')
    } catch (e) { fail(e) }
  }
  async function copyText(t) { try { await navigator.clipboard.writeText(t); notice.value = $t('已复制') } catch { notice.value = $t('复制失败') } }
  return { selectKeyReal, loadStream, exportData, importData, onImportFile, selectKey, doRename, saveValue, copyText }
}
