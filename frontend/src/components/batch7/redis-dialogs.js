// RedisView 添加键 / TTL / 删除 / 清空弹窗逻辑（原 RedisView.vue 内联拆出，逻辑逐字保留）。
import { ref, reactive } from 'vue'
import { friendlyError } from '../../utils/errors.js'
import { fmtCell } from '../../api/real.js'
import { redisSet, redisDelete, redisTtl } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'

export function useRedisDialogs({ real, errMsg, rawAsset, q, execLines, loadKeys, keys, selectKey, values, notice, fail, checked, current, dbs, db, loadDbs }) {
  // 添加键
  const addOpen = ref(false); const newKey = reactive({ name: '', type: 'string', value: '', ttl: -1 })
  async function doAdd() {
    const name = newKey.name.trim()
    if (real.value) {
      errMsg.value = ''
      try {
        if (newKey.type === 'string') await redisSet(rawAsset(), name, newKey.value)
        else if (newKey.type === 'hash') {
          let obj; try { obj = JSON.parse(newKey.value || '{}') } catch { errMsg.value = $t('错误：hash 值需填 JSON 对象'); return }
          const entries = Object.entries(obj)
          if (!entries.length) { errMsg.value = $t('错误：hash 值不能为空'); return }
          await execLines(['HSET ' + q(name) + ' ' + entries.map(([f, v]) => q(f) + ' ' + q(fmtCell(v))).join(' ')])
        } else {
          const items = newKey.value.split(/[\n,]/).map(s => s.trim()).filter(Boolean)
          if (!items.length) { errMsg.value = $t('错误：值不能为空（每行一个成员）'); return }
          const cmd = newKey.type === 'list' ? 'RPUSH' : newKey.type === 'set' ? 'SADD' : 'ZADD'
          const args = newKey.type === 'zset' ? items.map((m, i) => i + ' ' + q(m)).join(' ') : items.map(q).join(' ')
          await execLines([cmd + ' ' + q(name) + ' ' + args])
        }
        if (newKey.ttl > 0) await execLines(['EXPIRE ' + q(name) + ' ' + Math.floor(newKey.ttl)], { skipPreview: true })
        addOpen.value = false
        Object.assign(newKey, { name: '', type: 'string', value: '', ttl: -1 })
        await loadKeys(true)
        const created = keys.value.find(x => x.key === name)
        if (created) selectKey(created)
        notice.value = $t('创建成功')
      } catch (e) { fail(e) }
      return
    }
    const k = { key: name, type: newKey.type, ttl: newKey.ttl, size: Math.max(1, newKey.value.length) + ' B' }
    keys.value.unshift(k); if (k.type === 'string') values[k.key] = newKey.value
    addOpen.value = false; selectKey(k); notice.value = $t('创建成功')
    Object.assign(newKey, { name: '', type: 'string', value: '', ttl: -1 })
  }
  // TTL
  const ttlOpen = ref(false); const ttlTarget = ref(null); const ttlSeconds = ref(-1); const ttlAt = ref(''); const ttlError = ref('')
  const ttlPresets = [{ label: $t('永久'), value: -1 }, { label: '30s', value: 30 }, { label: '1m', value: 60 }, { label: '5m', value: 300 }, { label: '1h', value: 3600 }, { label: '1d', value: 86400 }]
  function openTtl(k) { ttlTarget.value = k; ttlSeconds.value = k.ttl; ttlAt.value = ''; ttlError.value = ''; ttlOpen.value = true }
  async function doSetTtl() {
    if (ttlAt.value) {
      const diff = Math.floor((new Date(ttlAt.value).getTime() - Date.now()) / 1000)
      if (isNaN(diff)) { ttlError.value = $t('时间格式错误'); return }
      if (diff <= 0) { ttlError.value = $t('不能设置为当前时间之前'); return }
      ttlSeconds.value = diff
    }
    if (real.value && ttlTarget.value) {
      // 无专用 expire 命令，经 dbExecute 发 EXPIRE / PERSIST（驱动 execute 支持）
      errMsg.value = ''
      try {
        const secs = Math.floor(ttlSeconds.value)
        await execLines([secs < 0 ? 'PERSIST ' + q(ttlTarget.value.key) : 'EXPIRE ' + q(ttlTarget.value.key) + ' ' + secs])
        ttlTarget.value.ttl = await redisTtl(rawAsset(), ttlTarget.value.key)
        ttlOpen.value = false; notice.value = $t('设置成功')
      } catch (e) { ttlError.value = friendlyError(e) }
      return
    }
    if (ttlTarget.value) ttlTarget.value.ttl = ttlSeconds.value
    ttlOpen.value = false; notice.value = $t('设置成功')
  }
  // 删除 / 清空
  const deleteOpen = ref(false); const deleteTargets = ref([])
  function askDelete(list) { deleteTargets.value = list; deleteOpen.value = true }
  function askDeleteChecked() { askDelete([...checked.value]) }
  async function doDelete() {
    const targets = [...deleteTargets.value]
    if (real.value) {
      errMsg.value = ''; let done = 0
      try {
        for (let i = 0; i < targets.length; i++) {
          done += await redisDelete(rawAsset(), targets[i], { skipPreview: i > 0 })
        }
        deleteOpen.value = false; checked.value = new Set()
        await loadKeys(true); loadDbs()
        notice.value = $t('删除成功，共删除 ') + done + $t(' 个键')
      } catch (e) { deleteOpen.value = false; fail(e); loadKeys(true) }
      return
    }
    keys.value = keys.value.filter(k => !targets.includes(k.key))
    if (current.value && targets.includes(current.value.key)) current.value = null
    checked.value = new Set(); deleteOpen.value = false; notice.value = $t('删除成功，共删除 ') + targets.length + $t(' 个键')
  }
  const clearOpen = ref(false); const clearText = ref('')
  async function doClear() {
    if (real.value) {
      errMsg.value = ''
      try {
        await execLines(['FLUSHDB'])
        clearOpen.value = false; clearText.value = ''
        await loadKeys(true); loadDbs(); notice.value = $t('清除完毕')
      } catch (e) { clearOpen.value = false; fail(e) }
      return
    }
    keys.value = []; current.value = null; dbs.value[db.value].keys = 0; clearOpen.value = false; clearText.value = ''; notice.value = $t('清除完毕')
  }
  return { addOpen, newKey, doAdd, ttlOpen, ttlTarget, ttlSeconds, ttlAt, ttlError, ttlPresets, openTtl, doSetTtl, deleteOpen, deleteTargets, askDelete, askDeleteChecked, doDelete, clearOpen, clearText, doClear }
}
