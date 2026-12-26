// 全局搜索「传输文件」结果的路径解析与去重（纯函数，可单测）。
// 传输任务的 localPath 在 Windows 上是反斜杠路径（C:\Users\…），
// remotePath 是 POSIX 路径；两者都可能混用分隔符，统一按最后
// 一个分隔符切分文件名与所在目录，目录保留原始分隔符写法。

/** 切分路径为 { name, dir }：
 *  /a/b.txt → { b.txt, /a }；/b.txt → { b.txt, / }
 *  C:\Users\b.txt → { b.txt, C:\Users }；C:\b.txt → { b.txt, C:\ }
 *  \\srv\share\b.txt → { b.txt, \\srv\share }；b.txt → { b.txt, '' } */
export function parseFilePath(path) {
  const raw = String(path || '')
  const trimmed = raw.replace(/[\\/]+$/, '')
  if (!trimmed) return { name: raw, dir: '' }
  const idx = Math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\'))
  if (idx < 0) return { name: trimmed, dir: '' }
  const name = trimmed.slice(idx + 1)
  let dir = trimmed.slice(0, idx)
  if (!dir) dir = trimmed[idx] // POSIX 根目录下文件：/b.txt → /
  else if (/^[A-Za-z]:$/.test(dir)) dir += trimmed[idx] // 盘符根：C:\b.txt → C:\
  return { name, dir }
}

const isWindowsPath = (p) => /^[A-Za-z]:[\\/]/.test(p) || p.startsWith('\\\\')

/** 去重键：连接 ID + 方向（local/remote）+ 路径。
 *  同一路径出现在不同连接、或本地与远端两侧，是不同文件不能合并；
 *  Windows 路径大小写/分隔符写法不同视为同一路径。 */
export function transferFileKey(assetId, side, path) {
  const p = String(path || '')
  const norm = isWindowsPath(p) ? p.replace(/\\/g, '/').toLowerCase() : p
  return `${assetId ?? ''}\0${side}\0${norm}`
}

/** 从传输任务里挑出命中关键词的文件条目并去重。
 *  返回 [{ key, path, side, assetId, assetName, name, dir }] */
export function transferFileEntries(tasks, keyword) {
  const kw = String(keyword || '').toLowerCase()
  const seen = new Set()
  const out = []
  for (const t of Array.isArray(tasks) ? tasks : []) {
    for (const [path, side] of [[t?.localPath, 'local'], [t?.remotePath, 'remote']]) {
      if (!path || typeof path !== 'string') continue
      if (kw && !path.toLowerCase().includes(kw)) continue
      const key = transferFileKey(t.assetId, side, path)
      if (seen.has(key)) continue
      seen.add(key)
      const { name, dir } = parseFilePath(path)
      out.push({ key, path, side, assetId: t.assetId ?? null,
        assetName: t.assetName || '', name, dir })
    }
  }
  return out
}
