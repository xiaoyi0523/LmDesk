// RedisView Blob 格式查看/编辑（参考实现 BlobDataView advanced 形态，原 RedisView.vue 内联拆出，逻辑逐字保留）。
import { ref, computed } from 'vue'
import { friendlyError } from '../../utils/errors.js'
import { redisGetFormatted, redisSetFormatted } from '../../api/tauri.js'
import { t as $t } from '../../locales/index.js'

export function useRedisBlob({ current, real, values, rawAsset, fmtBytes, notice, stringValue, hashRows, selectKeyReal }) {
  const BLOB_FORMATS = [
    { v: 'text', label: $t('文本') }, { v: 'json', label: 'JSON' }, { v: 'xml', label: 'XML' },
    { v: 'php', label: $t('PHP序列化') }, { v: 'msgpack', label: 'MsgPack' },
    { v: 'java', label: $t('Java序列化') }, { v: 'binary', label: $t('二进制') }, { v: 'hex', label: $t('十六进制') },
  ]
  const blobFormat = ref('auto'), blobDetected = ref(''), blobText = ref('')
  const blobSize = ref(0), blobErr = ref(''), blobLoading = ref(false)
  const blobField = ref(''), hashBlobOpen = ref(false)
  const blobLabel = (v) => BLOB_FORMATS.find(f => f.v === v)?.label || v
  const blobHint = computed(() => {
    const f = blobFormat.value === 'auto' ? blobDetected.value : blobFormat.value
    return {
      text: $t('按 UTF-8 文本编辑，保存真回写（保留 TTL）'),
      json: $t('JSON 树编辑，保存时校验合法性后回写'),
      xml: $t('XML 文本编辑，保存时后端校验后回写'),
      php: $t('PHP 序列化解码为 JSON 树编辑，保存重新序列化回写'),
      msgpack: $t('MsgPack 解码为 JSON 树编辑，保存重新编码回写'),
      java: $t('Java 序列化解码为 JSON 树编辑（勿改 $java_meta 结构），保存重建序列化流回写'),
      binary: $t('二进制以 Base64 编辑，保存解码为原始字节回写'),
      hex: $t('十六进制编辑（可带空格），保存解码为原始字节回写'),
    }[f] || $t('选择格式或自动识别后编辑，保存真回写')
  })
  function mockDetect(text) {
    const t = String(text || '').trim()
    if (/^(N;|[bidsaOCE]:)/.test(t)) return 'php'
    if ((t.startsWith('{') || t.startsWith('['))) { try { JSON.parse(t); return 'json' } catch {} }
    if (t.startsWith('<')) return 'xml'
    return 'text'
  }
  async function loadBlob(field) {
    const k = current.value; if (!k) return
    blobErr.value = ''; blobLoading.value = true
    const want = blobFormat.value
    try {
      if (!real.value) {
        const raw = field ? (hashRows.value.find(r => r.field === field)?.value ?? '')
          : (values[k.key] ?? stringValue.value ?? '')
        blobDetected.value = mockDetect(raw)
        blobSize.value = new Blob([raw]).size
        blobText.value = want === 'hex'
          ? [...new TextEncoder().encode(raw)].map(b => b.toString(16).padStart(2, '0')).join(' ')
          : want === 'binary' ? btoa(unescape(encodeURIComponent(raw))) : raw
        return
      }
      const backendFmt = want === 'auto' ? null : want === 'hex' ? 'binary' : want
      const r = await redisGetFormatted(rawAsset(), k.key, field || null, backendFmt)
      blobDetected.value = r?.detected || r?.format || ''
      blobSize.value = r?.size ?? 0
      if (want === 'hex') blobText.value = (r?.value?.$binary_hex || '').replace(/(..)/g, '$1 ').trim()
      else if (want === 'binary') blobText.value = r?.value?.$binary_b64 || ''
      else blobText.value = r?.text ?? (typeof r?.value === 'string' ? r.value : JSON.stringify(r?.value, null, 2))
      if (!field && (r?.format === 'text' || r?.format === 'json')) stringValue.value = blobText.value
    } catch (e) { blobErr.value = $t('按格式读取失败：') + friendlyError(e) }
    finally { blobLoading.value = false }
  }
  function blobPayload() {
    const f = blobFormat.value === 'auto' ? (blobDetected.value || 'text') : blobFormat.value
    if (f === 'hex') return { format: 'binary', value: { $binary_hex: blobText.value.replace(/\s+/g, '') } }
    if (f === 'binary') return { format: 'binary', value: { $binary_b64: blobText.value.trim() } }
    if (f === 'text' || f === 'xml') return { format: f, value: blobText.value }
    // json/php/msgpack/java：编辑的是 JSON 树
    return { format: f, value: JSON.parse(blobText.value) }
  }
  async function saveBlob(field) {
    const k = current.value; if (!k) return false
    let payload
    try { payload = blobPayload() } catch (e) { blobErr.value = $t('JSON 树不合法，未保存：') + e.message; return false }
    if (!real.value) {
      if (field) { const r = hashRows.value.find(x => x.field === field); if (r) r.value = blobText.value }
      else { values[k.key] = blobText.value; stringValue.value = blobText.value }
      notice.value = $t('设置成功（模拟）'); return true
    }
    const r = await redisSetFormatted(rawAsset(), k.key, field || null, payload.format, payload.value)
    blobSize.value = r?.size ?? blobSize.value
    k.size = fmtBytes(blobSize.value)
    if (!field) stringValue.value = blobText.value
    notice.value = $t('设置成功（') + blobLabel(payload.format) + '，' + blobSize.value + $t(' 字节）')
    return true
  }
  function formatBlobText() {
    try { blobText.value = JSON.stringify(JSON.parse(blobText.value), null, 2) }
    catch { notice.value = $t('当前内容不是 JSON 树，无格式化动作') }
  }
  function compactBlobText() {
    try { blobText.value = JSON.stringify(JSON.parse(blobText.value)) }
    catch { blobText.value = blobText.value.replace(/>\s+</g, '><').trim() }
  }
  async function openHashBlob() { hashBlobOpen.value = true; blobFormat.value = 'auto'; await loadBlob(blobField.value) }
  async function saveHashBlob() {
    try { if (await saveBlob(blobField.value)) { hashBlobOpen.value = false; if (real.value) await selectKeyReal(current.value) } }
    catch (e) { blobErr.value = $t('保存失败：') + friendlyError(e) }
  }
  return { BLOB_FORMATS, blobFormat, blobDetected, blobText, blobSize, blobErr, blobLoading, blobField, hashBlobOpen, blobLabel, blobHint, loadBlob, saveBlob, formatBlobText, compactBlobText, openHashBlob, saveHashBlob }
}
