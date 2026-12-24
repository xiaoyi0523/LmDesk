// Ftp 纯工具：大小/时间格式化与本地/远程路径拼接（由 Ftp.vue 内联拆出）。
export function fmtSize(n){
  if(n==null || isNaN(n)) return '—'
  const u=['B','KB','MB','GB','TB']; let i=0, v=Number(n)
  while(v>=1024 && i<u.length-1){ v/=1024; i++ }
  return (i? v.toFixed(1) : v) + ' ' + u[i]
}
export const sepOf = (path) => path && path.includes('\\') && !path.includes('/') ? '\\' : '/'
export function joinPath(base, name){
  if(!base) return name
  const sep = sepOf(base)
  return base.replace(/[\\/]+$/, '') + sep + name
}
export function parentPath(path){
  if(!path) return ''
  const p = path.replace(/[\\/]+$/, '')
  const i = Math.max(p.lastIndexOf('/'), p.lastIndexOf('\\'))
  if(i < 0) return ''
  if(i === 0) return '/'
  const parent = p.slice(0, i)
  return /^[A-Za-z]:$/.test(parent) ? parent + '\\' : parent
}
export function fmtMtime(v){
  if(v == null || v === '') return '—'
  const d = typeof v === 'number' ? new Date(v < 1e12 ? v * 1000 : v) : new Date(v)
  return isNaN(d) ? String(v) : d.toLocaleString('zh-CN', { hour12: false }).slice(0, 16)
}
