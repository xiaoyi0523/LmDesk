/** 转义后给 JSON 文本上色（键 / 字符串 / 数字 / 字面量） */
function escapeHtml(s) {
  return String(s)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
}

/**
 * @param {string} src 已格式化的 JSON 文本
 * @returns {string} 安全 HTML
 */
export function highlightJson(src) {
  const s = String(src ?? '')
  if (!s) return ''
  return s.replace(
    /("(?:\\.|[^"\\])*")(\s*:)?|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)|\b(true|false|null)\b/g,
    (all, str, colon, num, lit) => {
      if (str !== undefined) {
        const cls = colon != null ? 'tok-key' : 'tok-str'
        return `<span class="${cls}">${escapeHtml(str)}</span>${colon != null ? escapeHtml(colon) : ''}`
      }
      if (num !== undefined) return `<span class="tok-num">${escapeHtml(num)}</span>`
      if (lit !== undefined) return `<span class="tok-lit">${escapeHtml(lit)}</span>`
      return escapeHtml(all)
    },
  )
}
