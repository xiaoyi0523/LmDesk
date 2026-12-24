import { t as $t, currentLocale } from '../locales/index.js'
// 统一错误提示：把后端/驱动抛出的英文或原始报错映射成当前界面语言的可读提示，
// 原始信息以「详情」形式保留，方便排查。后端返回中文时：中文界面原样展示，
// 英文界面先过 BACKEND_ZH_EN 词典（整句/短语替换）再展示。
const RULES = [
  [/连接库未解锁|未解锁|locked|vault.*lock/i, '连接库尚未解锁，请先输入主密码解锁'],
  [/主密码.*(错误|不正确)|wrong password|invalid password|decrypt|解密失败|aead|chacha/i, '主密码不正确，或连接库文件已损坏'],
  [/connection refused|connect.*refused|os error 111|10061/i, '连接被拒绝：目标端口未开放，或服务未启动，请检查主机与端口'],
  [/timed? ?out|deadline exceeded|os error 110|10060/i, '连接超时：请检查网络、防火墙与主机地址是否可达'],
  [/no route to host|network is unreachable|os error 101|10051/i, '网络不可达：请检查网络连接与目标地址'],
  [/name or service not known|nodename nor servname|dns|failed to lookup|no such host|getaddrinfo/i, '主机名无法解析：请检查主机地址填写是否正确'],
  [/permission denied|os error 13|access is denied/i, '权限不足：当前账号无权执行此操作'],
  [/access denied for user|authentication failed|auth failed|password authentication|invalid credentials|login failed|1045|28P01/i, '登录失败：用户名或密码不正确，或该账号无远程登录权限'],
  [/unknown database|database .* does not exist|1049|3D000/i, '数据库不存在：请检查数据库名称'],
  [/doesn'?t exist|does not exist|no such table|unknown table|1146|42P01/i, '目标对象不存在：表或集合可能已被删除，请刷新后重试'],
  [/duplicate entry|duplicate key|unique constraint|already exists|1062|23505/i, '数据已存在：唯一键冲突，请勿重复添加'],
  [/foreign key constraint|1451|1452|23503/i, '外键约束冲突：有关联数据引用，无法直接删除或修改'],
  [/syntax error|you have an error in your sql|1064|42601/i, 'SQL 语法错误：请检查语句写法'],
  [/no such file|file not found|os error 2\b|ENOENT/i, '文件不存在：请检查路径是否正确'],
  [/address already in use|os error 98|10048/i, '端口已被占用：请换一个端口或关闭占用进程'],
  [/certificate|ssl|tls handshake/i, 'TLS/SSL 握手失败：请检查证书与加密设置'],
  [/host key|REMOTE HOST IDENTIFICATION/i, 'SSH 主机密钥校验未通过：服务器密钥可能已变更，确认无误后再信任'],
  [/connection (reset|closed|aborted)|broken pipe|os error 104|10054/i, '连接已被对方关闭：服务可能重启或网络中断，请重试'],
  [/too many connections|1040|53300/i, '连接数已达上限：请稍后重试或调大服务端连接上限'],
  [/read.?only|readonly/i, '当前为只读状态，无法写入'],
  [/disk.*full|no space left|os error 28/i, '磁盘空间不足'],
  [/invalid port|port.*out of range/i, '端口不合法：请输入 1–65535 之间的整数'],
  [/not connected|未连接|connection.*not.*established/i, '尚未连接：请先建立连接'],
]
// 后端中文报错 → 英文（英文界面用）：先整句命中，再按短语逐段替换（长词优先）
const BACKEND_ZH_EN = [
  ['连接库未解锁', 'Vault is locked'], ['连接库尚未解锁', 'Vault is locked'],
  ['主密码不正确', 'Incorrect master password'], ['主密码错误', 'Incorrect master password'],
  ['解密失败', 'Decryption failed'], ['加密失败', 'Encryption failed'],
  ['连接被拒绝', 'Connection refused'], ['连接超时', 'Connection timed out'],
  ['连接失败', 'Connection failed'], ['连接已断开', 'Connection disconnected'],
  ['连接已关闭', 'Connection closed'], ['尚未连接', 'Not connected'], ['未连接', 'Not connected'],
  ['网络不可达', 'Network unreachable'], ['主机名无法解析', 'Cannot resolve hostname'],
  ['认证失败', 'Authentication failed'], ['登录失败', 'Login failed'],
  ['用户名或密码不正确', 'Incorrect username or password'], ['密码不正确', 'Incorrect password'],
  ['权限不足', 'Permission denied'], ['无权', 'No permission'], ['只读模式', 'Read-only mode'],
  ['只读', 'Read-only'], ['文件不存在', 'File not found'], ['目录不存在', 'Directory not found'],
  ['数据库不存在', 'Database does not exist'], ['表不存在', 'Table does not exist'],
  ['对象不存在', 'Object does not exist'], ['不存在', 'does not exist'],
  ['已存在', 'already exists'], ['唯一键冲突', 'Unique key conflict'],
  ['外键约束', 'Foreign key constraint'], ['语法错误', 'Syntax error'],
  ['端口已被占用', 'Port already in use'], ['端口不合法', 'Invalid port'],
  ['磁盘空间不足', 'Insufficient disk space'], ['空间不足', 'Insufficient space'],
  ['证书', 'certificate'], ['密钥', 'key'], ['操作超时', 'Operation timed out'],
  ['未知错误', 'Unknown error'], ['超时', 'timed out'],
  ['参数错误', 'Invalid parameter'], ['参数不合法', 'Invalid parameter'],
  ['不支持', 'not supported'], ['未找到', 'not found'], ['找不到', 'not found'],
  ['操作失败', 'Operation failed'], ['执行失败', 'Execution failed'],
  ['保存失败', 'Save failed'], ['加载失败', 'Load failed'], ['读取失败', 'Read failed'],
  ['写入失败', 'Write failed'], ['删除失败', 'Delete failed'], ['创建失败', 'Create failed'],
  ['更新失败', 'Update failed'], ['导入失败', 'Import failed'], ['导出失败', 'Export failed'],
  ['备份失败', 'Backup failed'], ['恢复失败', 'Restore failed'], ['同步失败', 'Sync failed'],
  ['传输失败', 'Transfer failed'], ['上传失败', 'Upload failed'], ['下载失败', 'Download failed'],
  ['请求失败', 'Request failed'], ['解析失败', 'Parse failed'], ['校验失败', 'Validation failed'],
  ['已取消', 'Cancelled'], ['取消', 'cancel'], ['失败', 'failed'], ['错误', 'error'],
  ['请先解锁', 'Please unlock first'], ['请先连接', 'Please connect first'],
  ['请检查', 'Please check'], ['请重试', 'Please retry'], ['稍后重试', 'retry later'],
  ['连接库', 'vault'], ['主密码', 'master password'], ['连接', 'connection'],
  ['数据库', 'database'], ['数据表', 'table'], ['表', 'Table'], ['文件', 'file'], ['目录', 'directory'],
  ['主机', 'host'], ['端口', 'port'], ['用户', 'user'], ['密码', 'password'],
  ['详情', 'Details'], ['未知', 'Unknown'],
]
export function translateBackendError(raw) {
  if (currentLocale() !== 'en-US' || !/[一-鿿]/.test(raw)) return raw
  // 前端/后端整句已收录语言包时优先整句译文，避免短语拼接残留中文
  const exact = $t(raw)
  if (exact !== raw) return exact
  let out = raw
  for (const [zh, en] of BACKEND_ZH_EN) out = out.split(zh).join(en)
  return out.replace(/：/g, ': ').replace(/（/g, ' (').replace(/）/g, ')')
    .replace(/，/g, ', ').replace(/。/g, '. ').replace(/「/g, '"').replace(/」/g, '"').trim()
}
export function rawErrorText(e) {
  if (e == null) return ''
  if (typeof e === 'string') return e
  if (e.message) return String(e.message)
  try { return JSON.stringify(e) } catch { return String(e) }
}
// 返回当前语言的友好提示；原始信息不同时附在「详情」里保留（英文界面详情也过词典）。
export function friendlyError(e, fallback) {
  const fb = fallback ?? $t('操作失败，请稍后重试')
  const raw = rawErrorText(e).trim()
  if (!raw) return fb
  for (const [re, key] of RULES) {
    if (re.test(raw)) {
      const msg = $t(key)
      return raw === msg ? msg : $t('{0}（详情：{1}）', [msg, translateBackendError(raw)])
    }
  }
  if (/[一-鿿]/.test(raw)) return translateBackendError(raw)
  return $t('{0}（详情：{1}）', [fb, raw])
}
export const errText = (e) => friendlyError(e)
