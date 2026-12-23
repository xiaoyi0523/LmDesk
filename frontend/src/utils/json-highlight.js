/**
 * JSON 只读高亮：返回 token 分段 [{ cls, text }]，模板用 v-for 渲染
 * 文本节点（不走 v-html，无 XSS 面）。cls 为空串表示普通文本。
 * @param {string} src 已格式化的 JSON 文本
 * @returns {{ cls: string, text: string }[]}
 */
export function jsonTokens(src) {
  const s = String(src ?? '')
  if (!s) return []
  const tokens = []
  const push = (cls, text) => { if (text) tokens.push({ cls, text }) }
  const re = /("(?:\\.|[^"\\])*")(\s*:)?|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)|\b(true|false|null)\b/g
  let last = 0, m
  while ((m = re.exec(s))) {
    push('', s.slice(last, m.index))
    if (m[1] !== undefined) {
      push(m[2] != null ? 'tok-key' : 'tok-str', m[1])
      if (m[2] != null) push('', m[2])
    } else if (m[3] !== undefined) push('tok-num', m[3])
    else push('tok-lit', m[4])
    last = m.index + m[0].length
  }
  push('', s.slice(last))
  return tokens
}
